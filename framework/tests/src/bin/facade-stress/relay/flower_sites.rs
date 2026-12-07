//! FW-253: one controller, one remote station, one metered model gateway.
//! The stations own local CLI environments, guards, clocks and PID/birth cleanup.

use super::super::flower_evidence::sites as accounting;
use super::super::ledger::AgentId;
use super::super::stations::{self, Pipe};
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Site {
    role: String,
    root: PathBuf,
    home: PathBuf,
    bin_dir: PathBuf,
    seats: usize,
    #[serde(default)]
    min_available_mb: Option<u64>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    local: Site,
    remote: Site,
    /// Ends in facade-stress --flower-worker. {gateway_port} is the US loopback port.
    worker: Vec<String>,
    /// The EU loopback port reserved for the reverse forward; absent for local fake stations.
    #[serde(default)]
    gateway_port: Option<u16>,
    /// SSH arguments to `facade machine connect --home <remote.home>`.
    connect: Vec<String>,
}

impl Plan {
    pub(super) fn validate(&self, plan: &super::Plan) -> Result<()> {
        ensure!(
            !plan.hour_observation,
            "hour_observation does not support sites"
        );
        ensure!(
            plan.codex_home.is_none(),
            "codex_home does not support sites"
        );
        ensure!(
            plan.agents == [self.local.seats + self.remote.seats] && !plan.start_only,
            "two sites need one total seat level and a flower load"
        );
        ensure!(
            !self.worker.is_empty() && !self.connect.is_empty(),
            "two sites need worker and connect commands"
        );
        ensure!(
            self.local.role != self.remote.role,
            "site roles must differ"
        );
        for site in [&self.local, &self.remote] {
            ensure!(
                stations::role_name(&site.role) && site.seats > 0,
                "invalid site role or empty share"
            );
            ensure!(
                site.root.is_absolute() && site.home.is_absolute() && site.bin_dir.is_absolute(),
                "site paths must be absolute"
            );
        }
        if self.gateway_port.is_some() {
            let forward = format!(
                "127.0.0.1:{}:127.0.0.1:{{gateway_port}}",
                self.gateway_port.unwrap_or_default()
            );
            ensure!(
                self.gateway_port != Some(0)
                    && self
                        .worker
                        .windows(2)
                        .any(|args| args[0] == "-R" && args[1] == forward)
                    && self
                        .worker
                        .iter()
                        .any(|arg| arg == "ExitOnForwardFailure=yes"
                            || arg == "-oExitOnForwardFailure=yes"),
                "the remote worker needs its explicit loopback reverse forward"
            );
        } else {
            ensure!(
                CLIS.iter().all(|cli| plan
                    .clis
                    .get(*cli)
                    .is_some_and(|entry| entry["type"] == "fake")),
                "only local fake stations may omit the reverse gateway forward"
            );
            ensure!(
                !self.worker.iter().any(|arg| arg.contains("{gateway_port}")),
                "the gateway forward needs a reserved remote port"
            );
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
struct Config {
    run: String,
    plan: super::Plan,
    site: Site,
    first_seat: usize,
    gateway_port: u16,
}

fn reply(phase: &str, result: Result<Value>) -> Result<()> {
    let row = match result {
        Ok(value) => json!({"phase": phase, "result": value}),
        Err(error) => json!({"phase": phase, "error": format!("{error:#}")}),
    };
    let mut out = std::io::stdout().lock();
    writeln!(out, "{row}")?;
    out.flush()?;
    Ok(())
}

/// The input reader can cancel a long start/opening through the existing guard loop.
pub(crate) fn worker() -> Result<()> {
    facade_base::limits::raise_open_files();
    let mut lines = BufReader::new(std::io::stdin()).lines();
    let config: Config = serde_json::from_str(&lines.next().context("worker configuration")??)?;
    // SAFETY: no worker thread exists yet. The station chooses only its explicit test package.
    unsafe {
        std::env::remove_var("FACADE_HOME");
        std::env::remove_var("FACADE_AGENT");
        std::env::remove_var("CARGO");
        std::env::remove_var("FACADE_FLOWER_KEY_FILE");
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let signal = cancelled.clone();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for line in lines {
            let command = line
                .ok()
                .and_then(|line| serde_json::from_str::<Value>(&line).ok());
            let Some(command) = command else {
                break;
            };
            if command["phase"] == "cancel" {
                signal.store(true, Ordering::Relaxed);
            }
            if send.send(command).is_err() {
                break;
            }
        }
        signal.store(true, Ordering::Relaxed);
    });
    let prepared = Worker::prepare(config, cancelled);
    match prepared {
        Ok(mut station) => {
            let identity =
                stations::identity(station.host.as_ref().context("host")?, &station.site.role)?;
            reply(
                "prepared",
                Ok(json!({"identity": identity,
                "package_folder_hash": folder_hash(&station.site.bin_dir),
                "cli_versions": cli_versions(&station.run.plan, &station.run.base, &station.run.root)})),
            )?;
            station.serve(receive)
        }
        Err(error) => {
            reply("prepared", Err(error))?;
            Ok(())
        }
    }
}

struct Worker {
    site: Site,
    run: Run,
    host: Option<Host>,
    seats: Vec<Seat>,
    samples: Samples,
    port: u16,
    link: Option<Child>,
    window: Option<Window>,
    load_began: Option<Instant>,
    sample_at: Instant,
    failure: Option<String>,
    opening_since: Option<String>,
}

impl Worker {
    fn prepare(mut config: Config, cancelled: Arc<AtomicBool>) -> Result<Self> {
        let mut site = config.site;
        ensure!(
            !site.root.exists() || fs::read_dir(&site.root)?.next().is_none(),
            "site root must be new or empty"
        );
        fs::create_dir_all(&site.root)?;
        let nested_home = site
            .home
            .strip_prefix(&site.root)
            .ok()
            .map(Path::to_path_buf);
        // Match the single-machine runner: the listed work folder and the process cwd must
        // name the same path, including macOS's /var -> /private/var alias, and Windows spells
        // it without the `\\?\` prefix.
        site.root = facade_base::files::real_path(&site.root)?;
        environment::check_root(&site.root)?;
        if let Some(relative) = nested_home {
            site.home = site.root.join(relative);
        }
        if site.home.exists() {
            // Validate the existing home before any setting write; a prepared home must agree.
            super::super::host::test_home(&site.home)?;
            let settings: Value =
                serde_json::from_slice(&fs::read(site.home.join("facade.json"))?)?;
            ensure!(
                settings == config.plan.settings(),
                "prepared site's settings differ from the plan"
            );
        } else {
            ensure!(
                site.home.starts_with(&site.root),
                "a new home must be inside the new site root"
            );
            fs::create_dir_all(&site.home)?;
            fs::write(
                site.home.join("facade.json"),
                config.plan.settings().to_string(),
            )?;
        }
        facade_scenarios::use_installed_build(&site.bin_dir, &site.root.join("programs"));
        config.plan.min_available_mb = site
            .min_available_mb
            .unwrap_or(config.plan.min_available_mb);
        let base = environment::passed();
        let events = Events::create(&site.root.join("events.jsonl"))?;
        let mut seats = Vec::new();
        for (index, cli) in seat_clis(&config.plan.mix, site.seats)
            .into_iter()
            .enumerate()
        {
            let key = format!("seat-{:03}", config.first_seat + index);
            let seat = Seat::new(key.clone(), cli, site.root.join("seats").join(key));
            stage(&config.plan, &seat, config.gateway_port)?;
            seats.push(seat);
        }
        let mut controller = base.clone();
        controller.extend(environment::profile(&site.root.join("controller"))?);
        let host = Host::open_with_environment(&site.home, &site.root, Some(controller))?;
        let run = Run {
            id: config.run,
            plan: config.plan,
            root: site.root.clone(),
            script: PathBuf::new(),
            base,
            events: events.clone(),
            choice: Choice(0),
            forwarded: 0,
            swapped_out_at_start: perf::memory_pressure().swapped_out_mb,
            watch: None,
            cancelled: Some(cancelled),
        };
        let samples = Samples::new(events, site.seats);
        Ok(Self {
            site,
            run,
            host: Some(host),
            seats,
            samples,
            port: config.gateway_port,
            link: None,
            window: None,
            load_began: None,
            sample_at: Instant::now(),
            failure: None,
            opening_since: None,
        })
    }

    fn serve(&mut self, receive: Receiver<Value>) -> Result<()> {
        loop {
            match receive.recv_timeout(Duration::from_millis(100)) {
                Ok(command) => {
                    let phase = command["phase"].as_str().context("station phase")?;
                    if phase == "cancel" {
                        continue;
                    }
                    if phase == "stop" {
                        let result = self.finish();
                        reply("stop", result)?;
                        return Ok(());
                    }
                    let result = self.phase(phase, &command);
                    if let Err(error) = &result {
                        self.failure = Some(format!("{error:#}"));
                    }
                    reply(phase, result)?;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.finish()?;
                    return Ok(());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.failure.is_none() {
                let phase = if self.load_began.is_some() {
                    "load"
                } else {
                    "waiting for the controller"
                };
                let observed = memory_guard(&self.run, phase).and_then(|()| {
                    if self.load_began.is_some() {
                        sample_due(
                            &mut self.samples,
                            &self.site.home,
                            "load",
                            &mut self.sample_at,
                            self.run.plan.sample_seconds,
                        )
                    } else {
                        Ok(())
                    }
                });
                if let Err(error) = observed {
                    self.failure = Some(format!("{error:#}"));
                    reply("halt", Err(error))?;
                }
            }
        }
    }

    fn phase(&mut self, phase: &str, command: &Value) -> Result<Value> {
        let host = self.host.as_mut().context("station already stopped")?;
        match phase {
            "connect" => {
                let args: Vec<String> = serde_json::from_value(command["args"].clone())?;
                let mut words = vec!["machine", "connect", "--home"];
                words.push(command["home"].as_str().context("peer home")?);
                words.extend(args.iter().map(String::as_str));
                self.link = Some(
                    host.command(&words)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::inherit())
                        .spawn()?,
                );
                Ok(json!({}))
            }
            "start" => {
                start(
                    &self.run,
                    host,
                    &mut self.seats,
                    self.port,
                    &mut self.samples,
                )?;
                Ok(
                    json!({"seats": self.seats, "start": start_summary(&self.site.home, &self.seats)}),
                )
            }
            "route" => {
                let peer = command["machine"].as_str().context("peer identity")?;
                let deadline = Instant::now() + Duration::from_secs(self.run.plan.ready_seconds);
                loop {
                    memory_guard(&self.run, "route")?;
                    let reply = host.wire.call("machine.list", json!({}));
                    let selector = reply["result"]["machines"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|machine| machine["machine_id"] == peer)
                        .and_then(|machine| machine["selector"].as_str())
                        .map(str::to_owned);
                    if let Some(selector) = selector {
                        host.remote_selector(&selector, peer)?;
                        return Ok(json!({"machine": peer}));
                    }
                    if let Some(link) = &mut self.link {
                        ensure!(
                            link.try_wait()?.is_none(),
                            "Facade connection ended before the peer route appeared"
                        );
                    }
                    ensure!(
                        Instant::now() < deadline,
                        "the Facade route does not reach the peer worker's home"
                    );
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            "roster" => {
                let expected: Vec<AgentId> = serde_json::from_value(command["agents"].clone())?;
                let deadline = Instant::now() + Duration::from_secs(self.run.plan.ready_seconds);
                loop {
                    memory_guard(&self.run, "roster")?;
                    let reply = host.wire.call("agent.list", json!({}));
                    if let Some(listed) = reply["result"]["agents"].as_array() {
                        let actual: HashSet<_> = listed
                            .iter()
                            .filter(|a| a["state"] != "ended")
                            .filter_map(|a| {
                                Some(AgentId {
                                    machine: a["reference"]["machine_id"].as_str()?.into(),
                                    agent: a["reference"]["agent_id"].as_str()?.into(),
                                })
                            })
                            .collect();
                        if actual == expected.iter().cloned().collect() {
                            return Ok(json!({"agents": expected}));
                        }
                    }
                    ensure!(
                        Instant::now() < deadline,
                        "global roster differs from the two assigned shares"
                    );
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            "opening" => {
                self.opening_since = Some(iso_now());
                let (seconds, errors) = opening(&self.run, host, &mut self.samples, &self.seats)?;
                Ok(json!({"seconds": seconds, "ended_on_error": errors}))
            }
            "begin" => {
                opening_guard(
                    host,
                    &self.seats,
                    self.opening_since.as_deref().context("opening boundary")?,
                )?;
                self.window = Some(Window {
                    run: self.run.id.clone(),
                    flowers: self.run.plan.flowers,
                    since: iso_now(),
                    until: String::new(),
                    seconds: 0.0,
                });
                self.load_began = Some(Instant::now());
                Ok(json!({"since": self.window.as_ref().map(|w| &w.since)}))
            }
            "seed" => {
                let messages: Vec<(AgentId, String, String)> =
                    serde_json::from_value(command["messages"].clone())?;
                host.send(messages, "inbox")?;
                Ok(json!({}))
            }
            "end" => {
                if let Some(began) = self.load_began.take()
                    && let Some(window) = &mut self.window
                {
                    window.until = iso_now();
                    window.seconds = began.elapsed().as_secs_f64();
                }
                Ok(json!({"load": self.window}))
            }
            "drain" => {
                let since = &self.window.as_ref().context("no load")?.since;
                drain(&self.run, host, &mut self.samples, since)
            }
            _ => bail!("unknown flower station phase {phase}"),
        }
    }

    fn finish(&mut self) -> Result<Value> {
        if let Some(mut link) = self.link.take() {
            let _ = link.kill();
            let _ = link.wait();
        }
        if let Some(began) = self.load_began.take()
            && let Some(window) = &mut self.window
        {
            window.until = iso_now();
            window.seconds = began.elapsed().as_secs_f64();
        }
        let host = self.host.take().context("station already stopped")?;
        let stop = stop_scope(&self.run, host, &mut self.samples, &self.seats, "--local");
        let evidence = self
            .window
            .take()
            .map(|window| {
                accounting::collect(
                    &self.site.role,
                    &self.site.home,
                    &self.seats,
                    window,
                    &self.site.root.join("evidence"),
                )
            })
            .transpose();
        let (snapshot, evidence_error) = match evidence {
            Ok(snapshot) => (snapshot, None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        Ok(
            json!({"stop": stop, "resources": self.samples.summary(&self.seats),
            "snapshot": snapshot, "evidence_error": evidence_error, "failure": self.failure}),
        )
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.host.is_some() {
            let _ = self.finish();
        }
    }
}

struct Station {
    pipe: Pipe,
    role: String,
    stopped: bool,
    stop_seconds: u64,
}

impl Station {
    fn launch(command: &[String], config: Config) -> Result<Self> {
        let mut pipe = Pipe::open(command, &[], true)?;
        pipe.send(&serde_json::to_value(&config)?)?;
        Ok(Self {
            pipe,
            role: config.site.role,
            stopped: false,
            stop_seconds: config.plan.stop_seconds,
        })
    }
    fn send(&mut self, phase: &str, mut fields: Value) -> Result<()> {
        fields["phase"] = json!(phase);
        self.pipe
            .send(&fields)
            .with_context(|| format!("{} {phase}", self.role))
    }
}

impl Drop for Station {
    fn drop(&mut self) {
        if !self.stopped {
            let _ = self.send("cancel", json!({}));
            let _ = self.send("stop", json!({}));
            let deadline = Instant::now() + Duration::from_secs(self.stop_seconds * 3 + 30);
            while Instant::now() < deadline {
                match self.pipe.poll() {
                    Ok(Some(line))
                        if serde_json::from_str::<Value>(&line)
                            .is_ok_and(|v| v["phase"] == "stop") =>
                    {
                        break;
                    }
                    Ok(_) => std::thread::sleep(Duration::from_millis(100)),
                    Err(_) => break,
                }
            }
        }
    }
}

fn collect(
    stations: &mut [Station],
    phase: &str,
    seconds: u64,
    gateway: Option<&Gateway>,
) -> Result<Vec<Value>> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut answers = vec![None; stations.len()];
    loop {
        if let Some(reason) = gateway.and_then(Gateway::halt) {
            bail!("gateway stopped during {phase}: {reason}");
        }
        for (station, answer) in stations.iter_mut().zip(&mut answers) {
            if answer.is_some() && phase == "stop" {
                continue;
            }
            if let Some(line) = station.pipe.poll()? {
                let row: Value = serde_json::from_str(&line)?;
                if phase != "stop" {
                    ensure!(
                        row.get("error").is_none(),
                        "{}: {}",
                        station.role,
                        row["error"]
                    );
                }
                if row["phase"] != phase {
                    continue;
                }
                ensure!(
                    row.get("error").is_none(),
                    "{} {phase}: {}",
                    station.role,
                    row["error"]
                );
                *answer = Some(row["result"].clone());
                if phase == "stop" {
                    station.stopped = true;
                }
            }
        }
        if answers.iter().all(Option::is_some) {
            return Ok(answers.into_iter().flatten().collect());
        }
        ensure!(Instant::now() < deadline, "station phase {phase} timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn command(
    stations: &mut [Station],
    phase: &str,
    fields: Value,
    seconds: u64,
    gateway: Option<&Gateway>,
) -> Result<Vec<Value>> {
    let mut failure = None;
    for station in stations.iter_mut() {
        if let Err(error) = station.send(phase, fields.clone()) {
            failure.get_or_insert(error);
        }
    }
    if let Some(error) = failure {
        return Err(error);
    }
    collect(stations, phase, seconds, gateway)
}

pub(super) fn run(options: &SuiteOptions, mut plan: super::Plan) -> Result<bool> {
    let sites = plan.sites.clone().context("two-site plan")?;
    fs::create_dir_all(&options.out)?;
    let root = options.out.join("controller");
    ensure!(!root.exists(), "controller folder must be new");
    fs::create_dir_all(&root)?;
    let root = facade_base::files::real_path(&root)?;
    environment::check_root(&root)?;
    let base = environment::passed();
    plan.python = environment::resolve(&plan.python, &base, &std::env::current_dir()?)?;
    let millis = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    plan.seed = Some(plan.seed.unwrap_or(millis));
    let id = format!("flower-{millis:x}-{:x}", std::process::id());
    let script = root.join("flower_gateway.py");
    fs::write(&script, GATEWAY)?;
    let events = Events::create(&options.out.join("events.jsonl"))?;
    let run = Run {
        id: id.clone(),
        plan: plan.clone(),
        root,
        script,
        base,
        events,
        choice: Choice(plan.seed.unwrap_or(millis)),
        forwarded: 0,
        swapped_out_at_start: None,
        watch: None,
        cancelled: None,
    };
    let mut gateway = Gateway::start(&run, plan.request_cap, plan.agents[0], &run.root)?;
    let local_command = vec![
        std::env::current_exe()?.to_string_lossy().into_owned(),
        "--flower-worker".into(),
    ];
    let remote_command: Vec<_> = sites
        .worker
        .iter()
        .map(|arg| arg.replace("{gateway_port}", &gateway.port.to_string()))
        .collect();
    let mut stations = Vec::new();
    for (site, command, first, port) in [
        (&sites.local, &local_command, 1, gateway.port),
        (
            &sites.remote,
            &remote_command,
            sites.local.seats + 1,
            sites.gateway_port.unwrap_or(gateway.port),
        ),
    ] {
        stations.push(Station::launch(
            command,
            Config {
                run: id.clone(),
                plan: plan.clone(),
                site: site.clone(),
                first_seat: first,
                gateway_port: port,
            },
        )?);
    }
    let mut mix = BTreeMap::<&str, usize>::new();
    for site in [&sites.local, &sites.remote] {
        for cli in seat_clis(&plan.mix, site.seats) {
            *mix.entry(cli).or_default() += 1;
        }
    }
    let mut level = json!({"agents": plan.agents[0], "flowers": plan.flowers, "seconds": plan.seconds,
        "start_only": false, "mix": mix, "topology": "two_sites_one_gateway", "outcome": "running"});
    let mut manifest = perf::manifest(
        &options.role,
        Map::from_iter([
            ("suite".into(), json!("flower")),
            ("run".into(), json!(id)),
            ("build".into(), json!(build_version())),
            ("topology".into(), json!("two_sites_one_gateway")),
        ]),
    );
    let mut recorded = serde_json::to_value(&plan)?;
    for key in ["sites", "root", "python", "clis"] {
        recorded.as_object_mut().map(|plan| plan.remove(key));
    }
    recorded["sites"] = json!([&sites.local, &sites.remote].map(|site| json!({"role": site.role,
        "seats": site.seats, "min_available_mb": site.min_available_mb.unwrap_or(plan.min_available_mb)})));
    manifest["plan"] = recorded;
    let loaded = drive(
        &mut stations,
        &mut gateway,
        &run,
        &sites,
        &mut level,
        &mut manifest,
    );
    gateway.seal();
    let failed = loaded.is_err();
    for station in &mut stations {
        if failed {
            let _ = station.send("cancel", json!({}));
        }
        let _ = station.send("end", json!({}));
    }
    let ended = collect(&mut stations, "end", 10, None);
    level["windows_by_site"] = json!(ended.as_ref().ok());
    let drained = if !failed && ended.is_ok() {
        command(
            &mut stations,
            "drain",
            json!({}),
            plan.drain_seconds + 10,
            None,
        )
    } else {
        Ok(Vec::new())
    };
    level["drain"] = json!(drained.as_ref().ok());
    let stopped = command(
        &mut stations,
        "stop",
        json!({}),
        plan.stop_seconds * 3 + 30,
        None,
    );
    let (meter, _) = gateway.finish();
    level["gateway"] = meter;
    let mut outcome = match loaded {
        Ok(None) => "complete".to_owned(),
        Ok(Some(reason)) => format!("stopped early: {reason}"),
        Err(error) => format!("failed: {error:#}"),
    };
    for (phase, error) in [("end", ended.err()), ("drain", drained.err())] {
        if let Some(error) = error {
            outcome = format!("failed: {phase}: {error:#}; previous outcome: {outcome}");
        }
    }
    match stopped {
        Ok(results) => {
            let snapshots: Result<Vec<accounting::Snapshot>> = results
                .iter()
                .map(|row| {
                    serde_json::from_value(row["snapshot"].clone())
                        .context("station evidence unavailable")
                })
                .collect();
            level["sites"] = json!(results.iter().zip([&sites.local, &sites.remote]).map(|(row, site)|
                json!({"role": site.role, "stop": row["stop"], "resources": row["resources"],
                    "evidence_error": row["evidence_error"], "failure": row["failure"]})).collect::<Vec<_>>());
            let clean_stop = results.iter().all(|row| {
                row["stop"]["errors"] == json!([])
                    && row["stop"]["forced"] == 0
                    && row["stop"]["still_running"] == 0
                    && row["stop"]["seats_without_receipt"] == 0
                    && row["stop"]["replacements"] == json!([])
            });
            if !clean_stop {
                outcome = format!("failed: station cleanup; previous outcome: {outcome}");
            }
            for (row, site) in results.iter().zip([&sites.local, &sites.remote]) {
                if let Some(failure) = row["failure"].as_str() {
                    outcome = format!(
                        "failed: {}: {failure}; previous outcome: {outcome}",
                        site.role
                    );
                }
            }
            match snapshots.and_then(|snapshots| {
                accounting::summarize(&snapshots, &run.events, plan.agents[0])
            }) {
                Ok(deliveries) => {
                    if outcome == "complete"
                        && (deliveries["bidirectional"] != true
                            || deliveries["transport_clean"] != true
                            || deliveries["exactly_once"] != true
                            || deliveries["moving_share"]
                                .as_f64()
                                .is_none_or(|share| share < evidence::MOVING_LINE))
                    {
                        outcome = "inconclusive: delivery, bidirectional or moving-load evidence did not pass".into();
                    }
                    level["deliveries"] = deliveries;
                }
                Err(error) => {
                    outcome = format!("failed: evidence: {error:#}; previous outcome: {outcome}");
                }
            }
        }
        Err(error) => {
            outcome =
                format!("failed: cleanup unconfirmed: {error:#}; previous outcome: {outcome}");
        }
    }
    level["outcome"] = json!(outcome);
    perf::write_json(&options.out.join("manifest.json"), &manifest)?;
    evidence::write_reports(&options.out, &manifest, &[level], &iso_now())?;
    Ok(outcome == "complete")
}

fn drive(
    stations: &mut [Station],
    gateway: &mut Gateway,
    run: &Run,
    sites: &Plan,
    level: &mut Value,
    manifest: &mut Value,
) -> Result<Option<String>> {
    let prepared = collect(stations, "prepared", run.plan.ready_seconds, Some(gateway))?;
    let first = &prepared[0]["identity"];
    let second = &prepared[1]["identity"];
    ensure!(
        first["machine"] != second["machine"] && first["build"] == second["build"],
        "stations need distinct identities and the same Facade build"
    );
    manifest["sites"] = json!(prepared);
    stations[0].send(
        "connect",
        json!({"home": sites.remote.home, "args": sites.connect}),
    )?;
    collect(&mut stations[..1], "connect", 30, Some(gateway))?;
    stations[0].send("route", json!({"machine": second["machine"]}))?;
    stations[1].send("route", json!({"machine": first["machine"]}))?;
    level["routes_by_site"] = json!(collect(
        stations,
        "route",
        run.plan.ready_seconds,
        Some(gateway)
    )?);
    let starts = command(
        stations,
        "start",
        json!({}),
        run.plan.ready_seconds + 30,
        Some(gateway),
    )?;
    let members: Vec<AgentId> = starts
        .iter()
        .flat_map(|row| row["seats"].as_array().into_iter().flatten())
        .map(|seat| {
            Ok(AgentId {
                machine: seat["machine"].as_str().context("seat machine")?.into(),
                agent: seat["id"].as_str().context("seat id")?.into(),
            })
        })
        .collect::<Result<_>>()?;
    ensure!(members.len() == run.plan.agents[0], "wrong seat count");
    level["starts_by_site"] = json!(starts);
    command(
        stations,
        "roster",
        json!({"agents": members}),
        run.plan.ready_seconds,
        Some(gateway),
    )?;
    // Each site checks its own opening window. Do not send a controller timestamp to a peer.
    let opening = command(
        stations,
        "opening",
        json!({}),
        run.plan.ready_seconds + 30,
        Some(gateway),
    )?;
    level["opening_by_site"] = json!(opening);
    command(stations, "begin", json!({}), 30, Some(gateway))?;
    let mut choice = Choice(run.plan.seed.unwrap_or(0));
    let seeds: Vec<_> = (1..=run.plan.flowers)
        .map(|n| {
            (
                members[choice.below(members.len())].clone(),
                format!("FLOWER {} {n}", run.id),
                format!("{}-flower-{n}", run.id),
            )
        })
        .collect();
    let began = Instant::now();
    stations[0].send("seed", json!({"messages": seeds}))?;
    collect(&mut stations[..1], "seed", 40, Some(gateway))?;
    while began.elapsed() < Duration::from_secs(run.plan.seconds) {
        if let Some(reason) = gateway.halt() {
            return Ok(Some(reason));
        }
        for station in stations.iter_mut() {
            if let Some(line) = station.pipe.poll()? {
                let row: Value = serde_json::from_str(&line)?;
                ensure!(
                    row.get("error").is_none(),
                    "{}: {}",
                    station.role,
                    row["error"]
                );
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    level["controller_load_seconds"] = json!(began.elapsed().as_secs_f64());
    Ok(None)
}
