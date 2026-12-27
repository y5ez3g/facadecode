//! The coordinator uses the same Shell launcher and daemon connection as the ramp.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::{started_ref, stderr, stdout, test_binaries};

use super::super::Wire;
use super::ledger::{AgentId, Reader};

#[derive(Clone, Debug)]
pub(super) struct Agent {
    pub id: AgentId,
    pub address: String,
    pub profile: String,
    pub model: Option<String>,
}

impl AgentId {
    pub fn reference(&self) -> Value {
        json!({"agent_id": self.agent, "machine_id": self.machine})
    }
}

pub(super) fn test_home(path: &Path) -> Result<PathBuf> {
    // The home's paths reach each CLI's tool settings. Windows spells them without the `\\?\`
    // prefix, as a login's own home is, and the paths it compares with them the same way.
    let selected =
        facade_base::files::real_path(path).context("resolve the explicit relay test home")?;
    let login = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .context("relay needs the login home to verify its isolation")?;
    let login = facade_base::files::real_path(&PathBuf::from(login))?;
    let daily = login.join(".facade");
    let resolved_daily = facade_base::files::real_path(&daily).unwrap_or_else(|_| daily.clone());
    ensure!(
        selected != login && !selected.starts_with(daily) && !selected.starts_with(resolved_daily),
        "relay needs a separate, prepared test home"
    );
    ensure!(
        selected.join("facade.json").is_file(),
        "relay needs a prepared facade.json"
    );
    let framework = selected.join("framework");
    if framework.exists() {
        ensure!(
            facade_base::files::real_path(&framework)?.starts_with(&selected),
            "the relay's framework state must stay in its test home"
        );
    }
    Ok(selected)
}

pub(super) struct Host {
    pub home: PathBuf,
    shell_home: PathBuf,
    workdir: PathBuf,
    _lease: File,
    pub reader: Reader,
    pub wire: Wire,
    owned: Vec<String>,
    environment: Option<Vec<(OsString, OsString)>>,
}

#[derive(Debug)]
pub(super) struct TargetWall {
    pub machine: String,
    detail: String,
}

impl std::fmt::Display for TargetWall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for TargetWall {}

impl Host {
    pub fn open(path: &Path, workdir: &Path) -> Result<Self> {
        Self::open_with_environment(path, workdir, None)
    }

    pub fn open_with_environment(
        path: &Path,
        workdir: &Path,
        environment: Option<Vec<(OsString, OsString)>>,
    ) -> Result<Self> {
        let home = test_home(path)?;
        let workdir = workdir
            .canonicalize()
            .context("resolve the relay workspace")?;
        ensure!(workdir.is_dir(), "relay workspace must be a directory");
        let lease = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(home.join("relay-harness.lock"))?;
        lease
            .try_lock()
            .context("the relay already has a controller for this test home")?;
        if home.join("framework/facade.db").is_file() {
            ensure!(
                !Reader::open(&home)?.has_active_agents()?,
                "start with no active agents in the relay test home"
            );
        }
        let command = |args: &[&str]| {
            let active = facade_base::service::active_installation_home(&home);
            command_in(
                active.as_deref().unwrap_or(&home),
                &workdir,
                args,
                environment.as_deref(),
            )
        };
        let daemon = command(&["daemon", "--detach"]).output()?;
        ensure!(
            daemon.status.success(),
            "start the test daemon: {}",
            stderr(&daemon).trim()
        );
        let socket_home =
            facade_base::service::active_installation_home(&home).unwrap_or_else(|| home.clone());
        let wire = Wire::open_socket(&facade_base::paths::daemon_socket_for(&socket_home)?)
            .context("connect to the prepared test daemon")?;
        let reader = Reader::open(&home)?;
        ensure!(
            !reader.has_active_agents()?,
            "start with no active agents in the relay test home"
        );
        ensure!(
            wire.hello["machine_id"] == reader.machine,
            "the daemon and the inbox disagree on the test machine identity"
        );
        let selected = command(&["--version"]).output()?;
        ensure!(
            selected.status.success(),
            "read the selected Facade package version"
        );
        let version = stdout(&selected);
        let selected = version.trim().strip_prefix("facade ").context("build ID")?;
        ensure!(
            wire.hello["build"] == selected,
            "the prepared daemon's build differs from the selected package"
        );
        let host = Self {
            home,
            shell_home: socket_home,
            workdir,
            _lease: lease,
            reader,
            wire,
            owned: Vec::new(),
            environment,
        };
        host.wire
            .output
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(190)))?;
        Ok(host)
    }

    pub fn start(
        &mut self,
        name: &str,
        profile: &str,
        machine: Option<&str>,
        workdir: &str,
    ) -> Result<Agent> {
        let output = self
            .start_command(name, profile, machine, workdir)
            .output()?;
        self.started(profile, machine, &output)
    }

    /// `facade start -d` for one agent, to run beside other starts.
    pub fn start_command(
        &self,
        name: &str,
        profile: &str,
        machine: Option<&str>,
        workdir: &str,
    ) -> Command {
        let mut args = vec!["start", "-d", "--workdir", workdir, "--name", name];
        if let Some(machine) = machine {
            args.extend(["--machine", machine]);
        }
        args.push(profile);
        self.command(&args)
    }

    /// The agent a [`Host::start_command`] started, which the host then stops with the rest.
    pub fn started(
        &mut self,
        profile: &str,
        machine: Option<&str>,
        output: &std::process::Output,
    ) -> Result<Agent> {
        ensure!(
            output.status.success(),
            "{profile} on {}: {}",
            machine.unwrap_or("local"),
            stderr(output).trim()
        );
        let address = started_ref(&stdout(output)).to_owned();
        self.owned.push(address.clone());
        let agent = self.inspect(&address)?;
        let reference = &agent["reference"];
        let machine = reference["machine_id"]
            .as_str()
            .context("start returned no machine")?;
        let id = reference["agent_id"]
            .as_str()
            .context("start returned no agent ID")?;
        Ok(Agent {
            id: AgentId {
                machine: machine.into(),
                agent: id.into(),
            },
            address,
            profile: profile.into(),
            model: agent["model"].as_str().map(str::to_owned),
        })
    }

    pub fn inspect(&mut self, address: &str) -> Result<Value> {
        let reply = self.wire.call("agent.inspect", json!({"target": address}));
        let agent = reply["result"]["agent"].clone();
        ensure!(
            agent.is_object(),
            "{address}: inspect failed: {}",
            reply["error"]
        );
        Ok(agent)
    }

    pub fn remote_selector(&mut self, name: &str, expected_id: &str) -> Result<String> {
        let response = self.wire.call("machine.list", json!({}));
        let machines = response["result"]["machines"]
            .as_array()
            .context("read the test machine roster")?;
        let matches: Vec<_> = machines
            .iter()
            .filter(|item| item["name"] == name || item["selector"] == name)
            .collect();
        let [machine] = matches.as_slice() else {
            bail!("the configured zigzag machine is not unique in the test roster");
        };
        ensure!(
            machine["machine_id"] == expected_id,
            "the Facade route points to a different home from the station worker"
        );
        Ok(machine["selector"]
            .as_str()
            .context("machine selector")?
            .to_owned())
    }

    pub fn ready(&mut self, agents: &[Agent], wait: Duration) -> Result<()> {
        let by = Instant::now() + wait;
        let mut pending: Vec<_> = agents.iter().collect();
        while !pending.is_empty() {
            let mut starting = Vec::new();
            for agent in pending {
                let info = self.inspect(&agent.address).map_err(|error| TargetWall {
                    machine: agent.id.machine.clone(),
                    detail: format!("{error:#}"),
                })?;
                let state = info["state"].as_str().unwrap_or("unknown");
                match state {
                    "idle" | "just_done" if info["tools_state"] == "available" => {
                        ensure!(
                            info["yolo"] == true,
                            "{} {}: the relay test home must enable YOLO (MSG-6)",
                            agent.profile,
                            agent.address
                        );
                    }
                    "ended" | "waiting_for_you" => {
                        return Err(agent_wall(agent, state, &info).into());
                    }
                    _ => {
                        if Instant::now() >= by {
                            return Err(agent_wall(agent, state, &info).into());
                        }
                        starting.push(agent);
                    }
                }
            }
            pending = starting;
            if !pending.is_empty() {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Ok(())
    }

    pub fn send(
        &mut self,
        messages: impl IntoIterator<Item = (AgentId, String, String)>,
        wait_for: &str,
    ) -> Result<()> {
        let mut calls = std::collections::HashMap::new();
        for (to, text, ticket) in messages {
            let id = self.wire.send_call(
                "agent.send",
                json!({
                    "to": to.reference(), "text": text, "wait_for": wait_for,
                    "time_left_ms": 30_000, "request_id": ticket,
                }),
            );
            calls.insert(id, to);
        }
        let mut failure = None;
        while !calls.is_empty() {
            let frame = self
                .wire
                .next_answer()
                .context("the relay's daemon connection closed")?;
            let Some(id) = frame["id"].as_u64() else {
                continue;
            };
            let Some(to) = calls.remove(&id) else {
                continue;
            };
            let result = &frame["result"];
            let delivery = &result["message"]["delivery"];
            let status = delivery["status"].as_str();
            let accepted = result["withdrawn"] != true
                && (status == Some("success")
                    || (wait_for == "inbox" && status == Some("pending")));
            if !accepted && failure.is_none() {
                failure = Some(TargetWall {
                    machine: to.machine,
                    detail: format!(
                        "relay control send to {}: {}, {}",
                        to.agent, frame["error"], delivery
                    ),
                });
            }
        }
        if let Some(reason) = failure {
            return Err(reason.into());
        }
        Ok(())
    }

    pub fn command(&self, args: &[&str]) -> Command {
        command_in(
            &self.shell_home,
            &self.workdir,
            args,
            self.environment.as_deref(),
        )
    }

    pub fn pid(&self, service: &str) -> Option<i32> {
        service_pid(&self.home, service).ok()
    }

    pub fn stop(&mut self) -> Result<()> {
        let mut failures = Vec::new();
        for addresses in std::mem::take(&mut self.owned).chunks(32) {
            let mut args = vec!["stop"];
            args.extend(addresses.iter().map(String::as_str));
            if self
                .command(&args)
                .output()
                .is_ok_and(|out| out.status.success())
            {
                continue;
            }
            // SHELL-13 keeps the successful receipts when one target fails.
            for address in addresses {
                if self
                    .inspect(address)
                    .is_ok_and(|info| info["state"] == "ended")
                {
                    continue;
                }
                match self.command(&["stop", address]).output() {
                    Ok(out) if out.status.success() => continue,
                    Ok(out) => failures.push(format!("{address}: {}", stderr(&out).trim())),
                    Err(error) => failures.push(format!("{address}: {error}")),
                }
                self.owned.push(address.clone());
            }
        }
        ensure!(
            failures.is_empty(),
            "stop the relay's agents: {}",
            failures.join(", ")
        );
        Ok(())
    }

    pub fn confirm_cleanup(&mut self, run: &str) -> Result<()> {
        ensure!(
            self.reader.active_run_ids(run)?.is_empty(),
            "the coordinator still has active relay agents"
        );
        self.owned.clear();
        Ok(())
    }
}

fn agent_wall(agent: &Agent, state: &str, info: &Value) -> TargetWall {
    TargetWall {
        machine: agent.id.machine.clone(),
        detail: format!(
            "{} {}: {state} {}",
            agent.profile, agent.address, info["state_detail"]
        ),
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("relay cleanup: {error:#}");
        }
    }
}

pub(super) fn command(home: &Path, workdir: &Path, args: &[&str]) -> Command {
    let active = facade_base::service::active_installation_home(home);
    command_in(active.as_deref().unwrap_or(home), workdir, args, None)
}

fn command_in(
    home: &Path,
    workdir: &Path,
    args: &[&str],
    environment: Option<&[(OsString, OsString)]>,
) -> Command {
    let mut command = Command::new(&test_binaries().facade);
    if let Some(environment) = environment {
        command.env_clear().envs(environment.iter().cloned());
    }
    command
        .args(args)
        .env("FACADE_HOME", home)
        .env_remove("FACADE_AGENT")
        .current_dir(workdir)
        .stdin(Stdio::null());
    command
}

pub(super) fn service_pid(home: &Path, service: &str) -> Result<i32> {
    let path = home.join(format!("framework/{service}.lock"));
    let bytes = std::fs::read(path).with_context(|| format!("read {service} lock"))?;
    let data: Value =
        serde_json::from_slice(&bytes).with_context(|| format!("parse {service} lock"))?;
    let pid = data["pid"]
        .as_i64()
        .with_context(|| format!("{service} has no recorded PID"))?;
    Ok(i32::try_from(pid)?)
}
