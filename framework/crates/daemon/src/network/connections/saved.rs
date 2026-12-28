//! Runs demand-driven attempts for saved SSH connections.

use std::borrow::Cow;
use std::time::SystemTime;

use facade_base::address::{full_machine_id, short_machine_id};
use facade_base::api_v1::ErrorBody;
use facade_base::api_v1::daemon::{
    Caller, ConnectedMachine, MachineConnection, MachineInfo, MachineQuery, MachineState,
    QueryStatus, SshInteraction,
};
use facade_base::model::machine::{ExecutionOutcome, MachineIdentity};
use facade_base::ssh::RemoteStart;
use facade_base::time::iso_time;
use tokio::sync::{oneshot, watch};

use crate::network::connections::topology::{Origin, Saved, Topology, ssh_source};
use crate::network::ssh::{FailedAttempt, Pipes};
use crate::network::wire::Reader;
use crate::network::{
    connections::{Connections, Event, SessionId, advertise, expected},
    wire,
};
use crate::records::{SavedReader, SavedSsh};

pub(super) struct Waiter {
    reply: oneshot::Sender<Result<ConnectedMachine, ErrorBody>>,
    disclose_ssh: bool,
}

impl Waiter {
    fn complete(self, result: Result<ConnectedMachine, ErrorBody>) {
        let _ = self.reply.send(result);
    }

    fn fail(self, failure: &FailedAttempt) {
        let error = failure.for_caller(self.disclose_ssh);
        self.complete(Err(error));
    }
}

impl Connections {
    pub(in crate::network) fn restore_saved_ssh(&self, ssh: SavedSsh, name: Option<String>) {
        let mut state = self.0.state.lock().unwrap();
        self.install_saved(&mut state, ssh).name = name;
        state.publish(&self.0.events, None);
    }

    pub(in crate::network) fn saved_ssh_reader(
        &self,
        machine_id: &str,
        generation: u64,
    ) -> Option<SavedReader> {
        let state = self.0.state.lock().unwrap();
        let saved = state.saved.get(machine_id)?;
        (saved.generation == generation)
            .then_some(saved.reader)
            .flatten()
    }

    fn install_saved<'a>(&self, state: &'a mut Topology, ssh: SavedSsh) -> &'a mut Saved {
        let generation = state.number();
        let machine_id = ssh.config.machine_id.clone();
        state
            .saved
            .entry(machine_id)
            .insert_entry(Saved {
                config: ssh.config,
                argv: ssh.argv,
                reader: ssh.reader,
                generation,
                stop: watch::channel(false).0,
                waiters: Vec::new(),
                connecting: false,
                installing: false,
                name: None,
                last_seen: None,
                failure: None,
                active: None,
            })
            .into_mut()
    }

    pub(super) fn adopt_saved(
        &self,
        state: &mut Topology,
        ssh: SavedSsh,
        id: SessionId,
        remote: &ConnectedMachine,
    ) -> Origin {
        let config = &ssh.config;
        let prior = state.saved.remove(&config.machine_id);
        if let Some(prior) = &prior {
            prior.stop.send_replace(true);
            if let Some(active) = prior.active {
                self.withdraw_link(state, active, None);
            }
        }
        let source = ssh_source(&config.ssh_destination, config.remote_home.as_deref());
        let local = state.local.build.clone();
        let saved = self.install_saved(state, ssh);
        if let Some(prior) = prior {
            saved.waiters = prior.waiters;
        }
        if saved.opened(id, remote, &local) {
            self.start_attempt(saved, RemoteStart::WakeOrInstall);
        }
        Origin::Saved {
            machine_id: remote.machine_id.clone(),
            generation: saved.generation,
            source,
            reader: None,
        }
    }

    pub(super) async fn open_saved_hop(
        &self,
        machine_id: &str,
        attempt: RemoteStart,
        caller: &Caller,
    ) -> Result<(), ErrorBody> {
        let ready = {
            let mut state = self.0.state.lock().unwrap();
            let (reply, ready) = oneshot::channel();
            let waiter = Waiter {
                reply,
                disclose_ssh: matches!(caller, Caller::Terminal { .. } | Caller::Ide { .. })
                    && caller.machine_id() == state.local.machine_id,
            };
            self.queue_saved(&mut state, machine_id, attempt, waiter);
            ready
        };
        ready
            .await
            .map_err(|error| ErrorBody::failed("internal", error.to_string()))??;
        Ok(())
    }

    fn queue_saved(
        &self,
        state: &mut Topology,
        machine_id: &str,
        attempt: RemoteStart,
        waiter: Waiter,
    ) {
        let upgrade = attempt == RemoteStart::WakeOrInstall && state.runs_older(machine_id);
        if !upgrade && let Some(link) = state.direct_link(machine_id) {
            waiter.complete(Ok(link.remote.clone()));
            return;
        }
        let Some(saved) = state.saved.get_mut(machine_id) else {
            waiter.complete(Err(wire::unavailable(
                state.identity(machine_id),
                ExecutionOutcome::NotExecuted,
                "There is no saved connection to this machine.",
            )));
            return;
        };
        if attempt != RemoteStart::ConnectOnly
            && !saved.connecting
            && let Some(failure) = &saved.failure
            && failure.interaction.is_some()
        {
            waiter.fail(failure);
            return;
        }
        saved.waiters.push((attempt, waiter));
        if !saved.connecting {
            self.start_attempt(saved, attempt);
            state.publish(&self.0.events, None);
        } else if attempt == RemoteStart::WakeOrInstall && !saved.installing {
            // A start or resume waits behind a weaker attempt, which cannot upgrade the machine.
            facade_base::test_points::mark_for_test("wake-behind-weaker-attempt");
        }
    }

    pub(super) fn start_attempt(&self, saved: &mut Saved, attempt: RemoteStart) {
        saved.connecting = true;
        saved.installing = attempt == RemoteStart::WakeOrInstall;
        let ssh = SavedSsh {
            config: saved.config.clone(),
            argv: saved.argv.clone(),
            reader: saved.reader,
        };
        let generation = saved.generation;
        let mut stopped = saved.stop.subscribe();
        let connections = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = stopped.wait_for(|stopped| *stopped) => {}
                result = connections.saved_attempt(&ssh, generation, attempt) => {
                    if let Err(failure) = result {
                        connections.saved_failed(&ssh, generation, attempt, failure);
                    }
                }
            }
        });
    }

    pub(in crate::network) fn remove_saved(&self, machine_id: &str) -> bool {
        let mut state = self.0.state.lock().unwrap();
        let Some(saved) = state.saved.remove(machine_id) else {
            return false;
        };
        saved.stop.send_replace(true);
        for (_, waiter) in saved.waiters {
            waiter.complete(Err(ErrorBody::failed(
                "cancelled",
                "The saved connection was removed.",
            )));
        }
        if let Some(id) = saved.active {
            self.withdraw_link(&mut state, id, None);
        }
        state.publish(&self.0.events, None);
        true
    }

    async fn saved_attempt(
        &self,
        ssh: &SavedSsh,
        generation: u64,
        attempt: RemoteStart,
    ) -> Result<(), FailedAttempt> {
        let config = &ssh.config;
        let local = self.local_hello();
        let (
            Pipes {
                read,
                mut write,
                process,
            },
            reader,
            initial_sent,
        ) = Pipes::open(
            ssh,
            &local.build,
            attempt,
            self.control_dir().as_deref(),
            || wire::initial_frames(&local, advertise::encode(self.machines())),
        )
        .await?;
        let mut read = Reader::new(read);
        let mut introduced = false;
        let machine = config.machine_id.as_str();
        let handshaken = async {
            if !initial_sent {
                facade_base::perf_mark!("c6.hello.sent", machine);
                facade_base::perf_count!("ssh.wait", 1);
            }
            let remote =
                wire::introduce(&mut read, &mut write, &local, false, initial_sent).await?;
            facade_base::perf_mark!("c6.hello.answer", machine);
            introduced = true;
            expected(&remote.machine, Some(&config.machine_id))?;
            let origin = Origin::Saved {
                machine_id: config.machine_id.clone(),
                generation,
                source: ssh_source(&config.ssh_destination, config.remote_home.as_deref()),
                reader: Some(reader),
            };
            facade_base::perf_count!("ssh.wait", 1);
            let (registered, output) = self
                .handshake(&mut read, &mut write, remote, origin, initial_sent)
                .await?;
            facade_base::perf_mark!("c6.tables.answer", machine);
            registered.activate()?;
            facade_base::perf_mark!("c6.active", machine);
            Ok::<_, ErrorBody>((registered, output))
        }
        .await;
        match handshaken {
            Ok((registered, output)) => {
                let result = registered.run(read, write, output).await;
                let diagnostics = process.finish().await;
                let failure = match result {
                    Err(error) => Some(FailedAttempt::from_ssh(diagnostics, error, false)),
                    Ok(()) if diagnostics.exit_code() == Some(255) => {
                        Some(FailedAttempt::from_ssh(
                            diagnostics,
                            ErrorBody::failed("unavailable", "The SSH connection failed."),
                            false,
                        ))
                    }
                    Ok(()) => None,
                };
                registered.finish(failure);
                Ok(())
            }
            Err(error) => {
                drop((read, write));
                let diagnostics = process.finish().await;
                let sleeping = attempt == RemoteStart::ConnectOnly
                    && !introduced
                    && error.data.reason == "unavailable"
                    && diagnostics.exit_code() == Some(3);
                Err(FailedAttempt::from_ssh(diagnostics, error, sleeping))
            }
        }
    }

    fn saved_failed(
        &self,
        ssh: &SavedSsh,
        generation: u64,
        attempt: RemoteStart,
        mut failure: FailedAttempt,
    ) {
        let config = &ssh.config;
        let mut state = self.0.state.lock().unwrap();
        let local = state.local.build.clone();
        let live = state
            .direct_link(&config.machine_id)
            .map(|link| link.remote.clone());
        let Some(saved) = state
            .saved
            .get_mut(&config.machine_id)
            .filter(|saved| saved.generation == generation)
        else {
            return;
        };
        saved.connecting = false;
        let name = saved
            .name
            .as_deref()
            .map_or_else(|| Cow::Owned(saved.selector()), Cow::Borrowed);
        failure.describe_saved_login(&name, &config.ssh_destination);
        if failure.sleeping {
            wire::detail(
                &mut failure.error,
                "machines",
                serde_json::json!([saved.sleeping_row()]),
            );
        }
        if failure.error.data.reason == "unavailable" {
            let identity = MachineIdentity {
                machine_id: config.machine_id.clone(),
                name: name.into_owned(),
            };
            wire::detail(
                &mut failure.error,
                "execution",
                serde_json::json!(ExecutionOutcome::NotExecuted),
            );
            wire::detail(&mut failure.error, "machine", serde_json::json!(identity));
        }
        if let Some(remote) = live {
            // The open session keeps serving. A start or resume that needed this attempt's
            // install fails with its error, and a later one tries again.
            let install_failed = (attempt == RemoteStart::WakeOrInstall).then_some(&failure);
            if saved.seen(&remote, &local, install_failed) {
                self.start_attempt(saved, RemoteStart::WakeOrInstall);
            }
            return;
        }
        let retry = answer_failed(&mut saved.waiters, attempt, &failure);
        if !failure.sleeping {
            let _ = self.0.events.send(Event::ConnectionFailed {
                config: config.clone(),
                error: failure.error.clone(),
            });
        }
        saved.failure = Some(failure);
        if let Some(retry) = retry {
            self.start_attempt(saved, retry);
        }
        state.publish(&self.0.events, None);
    }
}

/// Answers each waiter that asked no more than the failed `attempt`, or every waiter when SSH needs
/// a person, and returns the strongest attempt the others still wait for.
fn answer_failed(
    waiters: &mut Vec<(RemoteStart, Waiter)>,
    attempt: RemoteStart,
    failure: &FailedAttempt,
) -> Option<RemoteStart> {
    for (_, waiter) in waiters.extract_if(.., |(wanted, _)| {
        failure.interaction.is_some() || *wanted <= attempt
    }) {
        waiter.fail(failure);
    }
    waiters.retain(|(_, waiter)| !waiter.reply.is_closed());
    waiters.iter().map(|(wanted, _)| *wanted).max()
}

impl Saved {
    pub(in crate::network) fn interaction(&self) -> Option<&SshInteraction> {
        self.failure.as_ref()?.interaction.as_ref()
    }

    /// Answers the waiters a direct route to `remote` serves. A start or resume that can install
    /// (a `WakeOrInstall` waiter) is not served by a build older than `local`: where `install_failed`
    /// says why its install did not happen, it gets that; otherwise it keeps waiting, and this
    /// returns true for the caller to start the install-capable attempt.
    pub(in crate::network) fn seen(
        &mut self,
        remote: &ConnectedMachine,
        local: &str,
        install_failed: Option<&FailedAttempt>,
    ) -> bool {
        self.name = Some(remote.name.clone());
        self.failure = None;
        self.last_seen = Some(SystemTime::now());
        let older =
            facade_base::build::compare(&remote.build, local) == Some(std::cmp::Ordering::Less);
        for (wanted, waiter) in std::mem::take(&mut self.waiters) {
            if !older || wanted != RemoteStart::WakeOrInstall {
                waiter.complete(Ok(remote.clone()));
            } else if let Some(failure) = install_failed {
                waiter.fail(failure);
            } else if !waiter.reply.is_closed() {
                self.waiters.push((wanted, waiter));
            }
        }
        !self.waiters.is_empty()
    }

    /// The saved connection's session `id` to `remote` is open. Returns true where a start or
    /// resume still needs the install-capable attempt.
    pub(in crate::network) fn opened(
        &mut self,
        id: SessionId,
        remote: &ConnectedMachine,
        local: &str,
    ) -> bool {
        // An install that ran and still left an older build did not upgrade it.
        let installed = (self.connecting && self.installing).then(|| {
            FailedAttempt::from(ErrorBody::failed(
                "unavailable",
                format!(
                    "Facade Framework on {} still runs build {} after its upgrade.",
                    remote.name, remote.build
                ),
            ))
        });
        self.active = Some(id);
        self.connecting = false;
        self.seen(remote, local, installed.as_ref())
    }

    fn selector(&self) -> String {
        full_machine_id(&self.config.machine_id)
    }

    fn sleeping_row(&self) -> MachineQuery {
        MachineQuery {
            machine_id: self.config.machine_id.clone(),
            short_id: short_machine_id(&self.config.machine_id),
            name: self.name.clone().unwrap_or_else(|| self.selector()),
            selector: self.selector(),
            build: None,
            state: MachineState::Sleeping,
            status: QueryStatus::Unavailable,
            last_seen: self.last_seen.map(iso_time),
            ssh_error: None,
            error: None,
        }
    }

    pub(super) fn offline(&self, connection: MachineConnection) -> MachineInfo {
        let state = if self.connecting {
            MachineState::Connecting
        } else if self.interaction().is_some() {
            MachineState::SshInteractionRequired
        } else {
            match &self.failure {
                Some(failure) if failure.sleeping => MachineState::Sleeping,
                Some(_) => MachineState::Unreachable,
                None => MachineState::Disconnected,
            }
        };
        MachineInfo {
            machine_id: self.config.machine_id.clone(),
            short_id: short_machine_id(&self.config.machine_id),
            boot_id: None,
            name: self.name.clone().unwrap_or_else(|| self.selector()),
            selector: self.selector(),
            state,
            last_seen: self.last_seen.map(iso_time),
            ssh_error: self.failure.as_ref().and_then(FailedAttempt::ssh_error),
            build: None,
            route: None,
            connections: vec![connection],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::connections::tests::{activate_with_saved, machine_running, saved_ssh};
    use tokio::sync::oneshot::error::TryRecvError;

    type Answer = oneshot::Receiver<Result<ConnectedMachine, ErrorBody>>;

    fn waiters(wanted: &[RemoteStart]) -> (Vec<(RemoteStart, Waiter)>, Vec<Answer>) {
        wanted
            .iter()
            .map(|&attempt| {
                let (reply, answer) = oneshot::channel();
                (
                    (
                        attempt,
                        Waiter {
                            reply,
                            disclose_ssh: false,
                        },
                    ),
                    answer,
                )
            })
            .unzip()
    }

    /// This machine and an older one it has a saved connection to. A query's attempt is under way,
    /// and a start that has to upgrade the machine waits behind it. An attempt is a task of its own,
    /// so none dials before the test yields.
    fn a_start_behind_a_query() -> (Connections, Connections, Answer, Answer) {
        let (local, _) = machine_running("local", 1, "0.1.2+framework.dev");
        let (remote, _) = machine_running("remote", 2, "0.1.1+framework.dev");
        let id = remote.local_hello().machine_id;
        local.restore_saved_ssh(saved_ssh(&remote), None);
        let (waiting, answers) = waiters(&[RemoteStart::WakeOnly, RemoteStart::WakeOrInstall]);
        for (attempt, waiter) in waiting {
            local.queue_saved(&mut local.0.state.lock().unwrap(), &id, attempt, waiter);
        }
        assert_eq!(under_way(&local, &remote), Some(false));
        let [query, start] = <[Answer; 2]>::try_from(answers).unwrap();
        (local, remote, query, start)
    }

    /// Whether the attempt under way can upgrade `remote`; none where no attempt is.
    fn under_way(local: &Connections, remote: &Connections) -> Option<bool> {
        let state = local.0.state.lock().unwrap();
        let saved = &state.saved[&remote.local_hello().machine_id];
        saved.connecting.then_some(saved.installing)
    }

    /// DAPI-44: the machine is added again while a start waits for its upgrade. The new connection
    /// answers the query, and the start gets an attempt over it that can upgrade the machine.
    #[tokio::test]
    async fn dapi_44_a_start_still_upgrades_a_machine_that_is_added_again_while_it_waits() {
        let (local, remote, mut query, mut start) = a_start_behind_a_query();

        let saved = Some(saved_ssh(&remote));
        let (_link, _output) = activate_with_saved(&local, &remote, Origin::Incoming, saved);

        assert_eq!(query.try_recv().unwrap().unwrap(), remote.local_hello());
        assert_eq!(start.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(under_way(&local, &remote), Some(true));
    }

    /// DAPI-44: the machine connects here by itself, and then the attempt a start waits behind
    /// fails. The start gets an attempt that can upgrade the machine. Once that one fails too, the
    /// start gets its error and nothing dials again.
    #[tokio::test]
    async fn dapi_44_a_start_upgrades_after_a_weaker_attempt_failed_and_dials_no_more_after_its_own()
     {
        let (local, remote, mut query, mut start) = a_start_behind_a_query();
        let (_link, _output) = activate_with_saved(&local, &remote, Origin::Incoming, None);
        assert_eq!(query.try_recv().unwrap().unwrap(), remote.local_hello());
        let id = remote.local_hello().machine_id;
        let generation = local.0.state.lock().unwrap().saved[&id].generation;
        let fail = |attempt, message: &str| {
            let failure = FailedAttempt::from(ErrorBody::invalid_argument(message));
            local.saved_failed(&saved_ssh(&remote), generation, attempt, failure);
        };

        fail(RemoteStart::WakeOnly, "the query's attempt failed");
        assert_eq!(start.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(under_way(&local, &remote), Some(true));

        fail(RemoteStart::WakeOrInstall, "the upgrade failed");
        let error = start.try_recv().unwrap().unwrap_err();
        assert_eq!(error.message, "the upgrade failed");
        assert_eq!(under_way(&local, &remote), None);
    }

    fn answered(answers: &mut [Answer]) -> Vec<bool> {
        answers
            .iter_mut()
            .map(|answer| answer.try_recv().is_ok())
            .collect()
    }

    #[test]
    fn a_failed_attempt_answers_weaker_waiters_and_retries_for_the_strongest() {
        use RemoteStart::{ConnectOnly, WakeOnly, WakeOrInstall};
        let error = FailedAttempt::from(ErrorBody::invalid_argument("failed"));
        for (failed, interaction, expected_answered, expected_retry) in [
            // A query that could not serve leaves the explicit wake its own attempt to install.
            (WakeOnly, false, vec![true, false], Some(WakeOrInstall)),
            // A sleeping probe retries as the strongest wake still waiting.
            (ConnectOnly, false, vec![false, false], Some(WakeOrInstall)),
            (WakeOrInstall, false, vec![true, true], None),
            // SSH needing a person answers everyone.
            (ConnectOnly, true, vec![true, true], None),
        ] {
            let case = format!(
                "waiters [WakeOnly, WakeOrInstall] after a failed {failed:?} attempt, interaction \
                 {interaction}"
            );
            let (mut waiting, mut answers) = waiters(&[WakeOnly, WakeOrInstall]);
            let mut failure = FailedAttempt::from(error.error.clone());
            failure.interaction = interaction.then(|| SshInteraction {
                message: "SSH authentication failed.".into(),
                command: Vec::new(),
            });
            let retry = answer_failed(&mut waiting, failed, &failure);
            assert_eq!(
                answered(&mut answers),
                expected_answered,
                "answered: {case}"
            );
            assert_eq!(retry, expected_retry, "retry: {case}");
        }
        let (mut waiting, mut answers) = waiters(&[WakeOnly]);
        assert_eq!(
            answer_failed(&mut waiting, ConnectOnly, &error),
            Some(WakeOnly),
            "a query waiter after a failed passive probe"
        );
        assert_eq!(answered(&mut answers), [false]);
        let (mut waiting, answers) = waiters(&[WakeOrInstall]);
        drop(answers);
        assert_eq!(
            answer_failed(&mut waiting, WakeOnly, &error),
            None,
            "a waiter that went away is not retried for"
        );
    }
}
