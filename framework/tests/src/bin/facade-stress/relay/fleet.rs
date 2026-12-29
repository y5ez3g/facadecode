//! Starts the same number of agents in each prepared test home and interleaves their seats.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use facade_scenarios::perf::Recorder;
use facade_scenarios::serde_json::{self, json};

use super::host::{Agent, Host};
use super::ledger::AgentRoot;
use super::stations::{self, Identity, Link, Network, Plan, RemoteObserver, RemoteSite};
use super::{Options, SiteWall};

pub(super) struct Fleet {
    sites: Vec<Site>,
    ssh_rtt: HashMap<String, Vec<String>>,
    ssh_links: Vec<[String; 2]>,
    network: Network,
}

struct Site {
    id: Identity,
    selector: Option<String>,
    workdir: String,
    worker: Option<RemoteSite>,
    agents: Vec<Agent>,
    probe: Option<Agent>,
}

impl Fleet {
    pub fn open(host: &mut Host, options: &Options, role: &str) -> Result<Self> {
        let local = Site {
            id: stations::identity(host, role)?,
            selector: None,
            workdir: options
                .workdir
                .to_str()
                .context("relay workdir must be UTF-8")?
                .to_owned(),
            worker: None,
            agents: Vec::new(),
            probe: None,
        };
        let mut fleet = Self {
            sites: vec![local],
            ssh_rtt: HashMap::new(),
            ssh_links: Vec::new(),
            network: Network::new(),
        };
        if let Some(path) = &options.zigzag {
            let plan = Plan::read(path, role)?;
            fleet.ssh_rtt = plan.ssh_rtt;
            let mut seen = HashSet::from([host.reader.machine.clone()]);
            for remote in plan.sites {
                let id = remote.identify()?;
                ensure!(
                    seen.insert(id.machine.clone()),
                    "the zigzag sites must have separate machine identities"
                );
                let selector = host
                    .remote_selector(&remote.machine, &id.machine)
                    .with_context(|| format!("{} route verification", id.role))?;
                fleet.sites.push(Site {
                    id,
                    selector: Some(selector),
                    workdir: remote.workdir.clone(),
                    worker: Some(remote),
                    agents: Vec::new(),
                    probe: None,
                });
            }
            fleet.ssh_links = plan.ssh_links.unwrap_or_else(|| {
                fleet
                    .sites
                    .iter()
                    .enumerate()
                    .flat_map(|(i, source)| {
                        fleet.sites[i + 1..]
                            .iter()
                            .map(move |target| [source.id.role.clone(), target.id.role.clone()])
                    })
                    .collect()
            });
        }
        Ok(fleet)
    }

    pub fn note(&self, recorder: &mut Recorder) -> Result<()> {
        let machines: Vec<_> = self.sites.iter().map(|site| &site.id).collect();
        recorder.note("relay_stations", json!(machines))?;
        Ok(())
    }

    pub fn roles(&self) -> HashMap<String, String> {
        self.sites
            .iter()
            .map(|site| (site.id.machine.clone(), site.id.role.clone()))
            .collect()
    }

    pub fn workers(&self) -> impl Iterator<Item = (&str, &RemoteSite)> {
        self.sites
            .iter()
            .filter_map(|site| Some((site.id.machine.as_str(), site.worker.as_ref()?)))
    }

    pub fn local_probe(&self) -> Option<&Agent> {
        self.sites
            .iter()
            .find(|site| site.worker.is_none())?
            .probe
            .as_ref()
    }

    pub fn local_roots(&self) -> Option<Vec<AgentRoot>> {
        let site = self.sites.iter().find(|site| site.worker.is_none())?;
        Some(
            site.members()
                .map(|agent| AgentRoot {
                    id: agent.id.agent.clone(),
                    profile: agent.profile.clone(),
                })
                .collect(),
        )
    }

    pub fn clear(&mut self) {
        for site in &mut self.sites {
            site.agents.clear();
            site.probe = None;
        }
    }

    pub fn stop(&self, host: &mut Host, run: &str) -> Result<()> {
        let Err(primary) = host.stop() else {
            return Ok(());
        };
        let mut remaining = Vec::new();
        for (_, worker) in self.workers() {
            match worker.call::<usize>(&["cleanup", run]) {
                Ok(0) => {}
                Ok(n) => remaining.push(format!("{}: {n} active", worker.role)),
                Err(error) => remaining.push(format!("{}: {error:#}", worker.role)),
            }
        }
        ensure!(
            remaining.is_empty(),
            "{primary:#}. Scoped cleanup: {}",
            remaining.join(", ")
        );
        host.confirm_cleanup(run)
            .with_context(|| format!("{primary:#}"))?;
        Ok(())
    }

    pub fn retire(&mut self, role: &str) -> bool {
        let before = self.sites.len();
        if before < 3 {
            return false;
        }
        self.sites.retain(|site| site.id.role != role);
        let dropped = self.sites.len() < before;
        if dropped {
            if self.network.is_empty() {
                self.ssh_links
                    .retain(|[from, to]| from != role && to != role);
            }
            self.clear();
        }
        dropped
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        host: &mut Host,
        options: &Options,
        level: usize,
        run: &str,
        wave: usize,
        ready: Duration,
    ) -> Result<Vec<Agent>> {
        for site in &mut self.sites {
            ensure_site(
                site.prepare(host, options, level, run, wave, ready),
                &site.id.role,
            )?;
        }
        Ok(interleave(&self.sites, level))
    }

    pub fn observers(
        &self,
        options: &Options,
        level: usize,
        tag: &str,
        run: &str,
    ) -> Result<Vec<RemoteObserver>> {
        let level = level.to_string();
        let bound = options
            .seconds
            .saturating_add(options.idle_seconds)
            .saturating_add(600)
            .to_string();
        let profiles = serde_json::to_string(&options.profiles)?;
        self.sites
            .iter()
            .filter_map(|site| Some((site, site.worker.as_ref()?)))
            .map(|(site, worker)| {
                let probe = site.probe.as_ref().expect("prepared remote probe");
                let ids = site
                    .members()
                    .map(|agent| agent.id.agent.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                ensure_site(
                    worker.start_observer(
                        &site.id.machine,
                        &[
                            tag,
                            run,
                            &level,
                            &probe.id.agent,
                            &probe.address,
                            &bound,
                            &ids,
                            &profiles,
                        ],
                    ),
                    &site.id.role,
                )
            })
            .collect()
    }

    pub fn calibrate(&mut self, host: &mut Host, ready: Duration, out: &Path) -> Result<()> {
        if self.sites.len() < 2 || !self.network.is_empty() {
            return Ok(());
        }
        let links = self.sample_links()?;
        let mut network = Network::new();
        for source in &self.sites {
            let local = source.send_samples(host, source, ready)?;
            for target in self
                .sites
                .iter()
                .filter(|site| site.id.machine != source.id.machine)
            {
                let path = self.link_path(&links, &source.id.role, &target.id.role)?;
                let remote = source.send_samples(host, target, ready)?;
                network.insert(
                    format!("{}-{}", source.id.role, target.id.role),
                    stations::network_summary(&path, &local, &remote),
                );
                std::fs::write(
                    out.join("relay-network.json"),
                    serde_json::to_vec_pretty(&network)?,
                )?;
            }
        }
        self.network = network;
        Ok(())
    }

    fn sample_links(&self) -> Result<Vec<Link>> {
        self.ssh_links
            .iter()
            .map(|[source, target]| {
                let site = self
                    .sites
                    .iter()
                    .find(|site| &site.id.role == source)
                    .context("SSH source role")?;
                let rtt_ms = match &site.worker {
                    Some(worker) => worker.call(&["rtt", target]),
                    None => {
                        let command = self
                            .ssh_rtt
                            .get(target)
                            .with_context(|| format!("no SSH RTT command to {target}"))?;
                        stations::rtt(command)
                    }
                }
                .with_context(|| format!("SSH RTT {source} to {target}"))?;
                ensure!(
                    !rtt_ms.is_empty() && rtt_ms.iter().all(|ms| ms.is_finite() && *ms >= 0.0),
                    "invalid RTT samples"
                );
                Ok(Link {
                    source: source.clone(),
                    target: target.clone(),
                    rtt_ms,
                })
            })
            .collect()
    }

    fn link_path<'a>(&self, links: &'a [Link], from: &str, to: &str) -> Result<Vec<&'a Link>> {
        let edge = |a: &str, b: &str| links.iter().find(|link| link.joins(a, b));
        if let Some(direct) = edge(from, to) {
            return Ok(vec![direct]);
        }
        for via in self.sites.iter().map(|site| site.id.role.as_str()) {
            if let (Some(left), Some(right)) = (edge(from, via), edge(via, to)) {
                return Ok(vec![left, right]);
            }
        }
        anyhow::bail!("no measured SSH path from {from} to {to}")
    }
}

fn ensure_site<T>(result: Result<T>, role: &str) -> Result<T> {
    result.map_err(|error| SiteWall::new(role, format!("{error:#}")).into())
}

impl Site {
    fn members(&self) -> impl Iterator<Item = &Agent> {
        self.agents.iter().chain(self.probe.iter())
    }

    fn prepare(
        &mut self,
        host: &mut Host,
        options: &Options,
        level: usize,
        run: &str,
        wave: usize,
        ready: Duration,
    ) -> Result<()> {
        if self.probe.is_none() {
            let echo = self.start(host, &format!("{run}-{level}-echo"), &options.profiles[3])?;
            host.ready(std::slice::from_ref(&echo), ready)?;
            self.probe = Some(echo);
        }
        while self.agents.len() < level {
            let from = self.agents.len();
            let until = level.min(from.saturating_add(wave));
            for i in from..until {
                let profile = &options.profiles[i % options.profiles.len()];
                let agent = self.start(host, &format!("{run}-{level}-{i}"), profile)?;
                self.agents.push(agent);
            }
            host.ready(&self.agents[from..], ready)?;
        }
        Ok(())
    }

    fn start(&self, host: &mut Host, name: &str, profile: &str) -> Result<Agent> {
        let agent = host.start(name, profile, self.selector.as_deref(), &self.workdir)?;
        ensure!(
            agent.id.machine == self.id.machine,
            "start returned a different station identity"
        );
        Ok(agent)
    }

    fn send_samples(&self, host: &mut Host, target: &Site, ready: Duration) -> Result<Vec<f64>> {
        let probe = target.probe.as_ref().expect("prepared calibration probe");
        let address = &probe.address;
        ensure!(
            address
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"@._-:#".contains(&b)),
            "the calibration probe address cannot be passed to the site worker"
        );
        let mut times = Vec::new();
        for _ in 0..3 {
            host.ready(std::slice::from_ref(probe), ready)?;
            let time = match &self.worker {
                Some(worker) => worker.call(&["send-w", address]),
                None => stations::send_w(&host.home, Path::new(&self.workdir), address),
            }
            .with_context(|| {
                format!("send -w calibration {} to {}", self.id.role, target.id.role)
            })?;
            times.push(time);
        }
        host.ready(std::slice::from_ref(probe), ready)?;
        Ok(times)
    }
}

fn interleave(sites: &[Site], level: usize) -> Vec<Agent> {
    (0..level)
        .flat_map(|index| sites.iter().map(move |site| site.agents[index].clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{
        Round,
        ledger::{AgentId, Batch, Delivery, Ledger},
        native::Calibration,
        report_level,
    };
    use super::*;
    use facade_scenarios::TestHome;
    use std::time::Instant;

    #[test]
    fn an_unresolved_duplicate_blocks_a_clean_level() -> Result<()> {
        let home = TestHome::new("ledger-r1-duplicate");
        let a = AgentId {
            machine: "test".into(),
            agent: "a1".into(),
        };
        let b = AgentId {
            machine: "test".into(),
            agent: "a2".into(),
        };
        let make = |number| {
            serde_json::from_value::<Delivery>(json!({
                "number": number, "sender": &a, "recipient": &b, "request": "same-request",
                "baton": {"id":"fixture-1-f", "value":6},
                "at": "2026-01-01T00:00:00.002Z", "confirmed": "2026-01-01T00:00:00.080Z",
                "status": "success", "reason":null, "withdrawn":false, "text_written":"all",
                "enter_written": true, "typed":true,
            }))
            .unwrap()
        };
        let out = home.folder().join("output");
        let mut recorder = Recorder::create(&out, json!({}))?;
        let mut round = Round::new(None, HashMap::new(), &[], 2, "fixture", &mut recorder)?;
        round.ledger = Ledger::new(
            HashMap::from([("test".into(), "test".into())]),
            HashSet::from([a.clone(), b.clone()]),
            "fixture",
        );
        round.ledger.ingest(
            "test",
            Batch {
                deliveries: vec![make(10), make(11)],
                ..Batch::default()
            },
            |_, _, _| {},
        );
        let fleet = Fleet {
            sites: Vec::new(),
            ssh_rtt: HashMap::new(),
            ssh_links: Vec::new(),
            network: Network::new(),
        };
        let wall = report_level(
            &mut round,
            &[],
            &fleet,
            1.0,
            Instant::now(),
            &Calibration::new(),
        )?;
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out.join("relay-L2.json"))?)?;
        assert_eq!(report["confirmed_forwards"], 2);
        assert_eq!(
            report["duplicate_candidates"][0]["result"],
            "native_evidence_inconclusive"
        );
        assert_eq!(report["unresolved_duplicate_candidates"], 1);
        assert!(
            wall.is_some(),
            "report_level allows clean eligibility with an unresolved duplicate audit"
        );
        Ok(())
    }
}
