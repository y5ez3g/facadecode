//! Samples the local test processes and streams inbox increments with their original clocks.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use facade_scenarios::perf::{ProcessRoots, ProcessSampler, Sample};
use facade_scenarios::serde_json::Value;
use serde::{Deserialize, Serialize};

use super::host::service_pid;
use super::ledger::{AgentRoot, Batch, Reader};
use super::turns::Watch;

#[derive(Serialize, Deserialize)]
pub(super) struct Capture {
    pub batch: Batch,
    pub resource: Option<Value>,
    pub ended: Option<String>,
}

pub(super) struct Observer {
    pub home: PathBuf,
    pub reader: Reader,
    role: String,
    level: usize,
    tag: String,
    sampler: ProcessSampler,
    agents: Vec<AgentRoot>,
    roots: ProcessRoots,
    watch: Option<Watch>,
    watch_issue: Option<String>,
    next_resource: Instant,
    index: u32,
}

impl Observer {
    pub fn open(
        home: &Path,
        role: &str,
        level: usize,
        tag: &str,
        run: &str,
        agents: Vec<AgentRoot>,
    ) -> Result<Self> {
        let reader = Reader::open(home)?;
        let mut roots = ProcessRoots::default();
        roots.daemon(service_pid(home, "daemon").map_err(|error| format!("{error:#}")));
        roots.keeper(service_pid(home, "keeper").map_err(|error| format!("{error:#}")));
        for agent in &agents {
            let pid = reader
                .registered_pid(run, &agent.id)
                .map_err(|error| format!("{}: {error:#}", agent.id));
            roots.agent(&agent.profile, pid);
        }
        let (watch, watch_issue) = match Watch::start(home, &reader.machine, &agents, tag) {
            Ok(watch) => (Some(watch), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        Ok(Self {
            home: home.to_path_buf(),
            reader,
            role: role.to_owned(),
            level,
            tag: tag.to_owned(),
            sampler: ProcessSampler::default(),
            agents,
            roots,
            watch,
            watch_issue,
            next_resource: Instant::now(),
            index: 0,
        })
    }

    pub fn poll(&mut self, phase: &str) -> Result<Capture> {
        let mut batch = self.reader.poll(&self.tag)?;
        batch.subscription_issue = self.watch_issue.take();
        for update in self.watch.iter().flat_map(Watch::drain) {
            match update {
                Ok(update) => batch.observations.push(update),
                Err(issue) => batch.subscription_issue = Some(issue),
            }
        }
        let now = Instant::now();
        let (resource, ended) = if now >= self.next_resource {
            self.next_resource = now + Duration::from_secs(1);
            let ended = self.reader.first_exit(&self.agents)?;
            (Some(self.resource(phase).to_json()), ended)
        } else {
            (None, None)
        };
        Ok(Capture {
            batch,
            resource,
            ended,
        })
    }

    fn resource(&mut self, phase: &str) -> Sample {
        let mut sample = Sample::new(
            "relay",
            &format!("relay.L{}.resources.{}.{}", self.level, self.role, phase),
            1,
            self.index,
        );
        self.index += 1;
        match self.sampler.sample_registered(&self.roots) {
            Ok((at_ns, parts)) => {
                sample.at_ns = at_ns;
                sample.parts = parts;
            }
            Err(error) => sample = sample.failed(format!("process sample: {error}")),
        }
        sample
    }
}
