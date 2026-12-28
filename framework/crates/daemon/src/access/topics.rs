//! Snapshots and incremental changes for the current daemon protocol.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use facade_base::api_v1::daemon::{AgentsChange, AgentsSnapshot};
use facade_base::api_v1::{
    Size, Topic,
    daemon::{self as wire, Caller},
};
use facade_base::model::agent::{AgentRef, AgentsUpdate, AttachmentInfo, AttachmentKind};
use facade_base::model::error::{AgentRemoval, ErrorBody, Reason};
use facade_base::model::terminal::TerminalColors;
use facade_base::process::{ProcessExit, ProcessState};
use facade_base::ssh::RemoteStart;
use facade_base::task::blocking_in_place;
use serde_json::{Value, json};
use tokio::sync::{broadcast::error::RecvError, mpsc, oneshot};
use tokio::time::Instant;

use crate::access::Access;
use crate::access::server::{ShellWatch, Watch, WatchChange};
use crate::control::check_size;
use crate::network::{AgentAddresses, OperationTarget, Reach, WatchRoute};
use crate::records::api::decode_value;
use crate::records::{AgentHandle, RemovalCause, api};
use facade_kernel::runtime::{ResizeError, Seat, View, Viewer, ViewerChange};

const SCREEN_SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(10);
const CHANGES_WAITING: usize = 64;

type ExitNotice = oneshot::Receiver<Instant>;

#[derive(Clone)]
pub(super) struct ViewerBinding {
    caller: Caller,
    target: ViewerTarget,
}

#[derive(Clone)]
enum ViewerTarget {
    Local(AgentHandle, Arc<Seat>),
    Remote {
        reference: AgentRef,
        attach: wire::AttachBinding,
        route: WatchRoute,
        changes: mpsc::Sender<WatchChange>,
    },
}

impl Access {
    pub(super) async fn start_watch(
        self: &Arc<Self>,
        caller: &Caller,
        topic: wire::DaemonWatch,
        viewer: u64,
        forwarded: bool,
    ) -> Result<Watch, ErrorBody> {
        match topic {
            wire::DaemonWatch::Attach(args) => self
                .start_attach_watch(caller, args, viewer, forwarded, false)
                .await
                .map(|(watch, _)| watch),
            wire::DaemonWatch::Agents(_)
                if !forwarded || matches!(caller, Caller::Terminal { .. }) =>
            {
                self.watch_agent_records(caller, !forwarded)
            }
            wire::DaemonWatch::Machines(_) if !forwarded => self.watch_machines(matches!(
                caller,
                Caller::Terminal { .. } | Caller::Ide { .. }
            )),
            _ => Err(ErrorBody::refused(
                "This topic has no forwarded subscription",
            )),
        }
    }

    pub(super) async fn start_shell_watch(
        self: &Arc<Self>,
        caller: &Caller,
        args: wire::AttachArgs,
        viewer: u64,
    ) -> Result<ShellWatch, ErrorBody> {
        if !matches!(caller, Caller::Terminal { .. }) {
            return Err(ErrorBody::refused(
                "Only a terminal can open a dedicated Attach",
            ));
        }
        let (watch, exit) = self
            .start_attach_watch(caller, args, viewer, false, true)
            .await?;
        Ok(ShellWatch {
            watch,
            exit: exit.expect("a dedicated Attach has an exit notice"),
        })
    }

    async fn start_attach_watch(
        self: &Arc<Self>,
        caller: &Caller,
        args: wire::AttachArgs,
        viewer: u64,
        forwarded: bool,
        exit_notice: bool,
    ) -> Result<(Watch, Option<ExitNotice>), ErrorBody> {
        crate::network::require_person(caller)?;
        if args.allow_ended && !matches!(args.target, wire::AgentTarget::Reference(_)) {
            return Err(ErrorBody::invalid_argument(
                "An ended screen needs an exact agent reference",
            ));
        }
        let reference = if forwarded {
            match &args.target {
                wire::AgentTarget::Reference(reference)
                    if reference.machine_id == self.records.machine_id() =>
                {
                    api::agent_ref(reference.clone())
                }
                _ => {
                    return Err(ErrorBody::invalid_argument(
                        "A forwarded Attach needs the exact local reference",
                    ));
                }
            }
        } else {
            let operation = OperationTarget::Attach {
                allow_ended: args.allow_ended,
                shell: matches!(caller, Caller::Terminal { .. }),
            };
            self.network
                .addressed_agent(caller, args.target.clone(), operation)
                .await?
        };
        if reference.machine_id != self.records.machine_id() {
            self.watch_remote_screen(reference, caller.clone(), args, viewer, exit_notice)
                .await
        } else {
            self.watch_local_screen(caller, &reference, args, viewer, exit_notice)
                .await
        }
    }

    pub(super) async fn end_viewer(&self, viewer: u64) {
        let ending = self.watch_ends.lock().unwrap().remove(&viewer);
        if let Some(ViewerBinding {
            target: ViewerTarget::Local(_, seat),
            ..
        }) = ending
        {
            seat.leave().await;
        }
    }

    pub(super) fn attach_binding(&self, viewer: u64) -> Option<wire::AttachBinding> {
        let local = self
            .watch_ends
            .lock()
            .unwrap()
            .get(&viewer)
            .is_some_and(|watched| matches!(watched.target, ViewerTarget::Local(..)));
        local.then(|| wire::AttachBinding {
            viewer,
            boot_id: self.network.local_hello().boot_id,
        })
    }

    fn viewer_target(&self, caller: &Caller, viewer: u64) -> Result<ViewerTarget, ErrorBody> {
        self.watch_ends
            .lock()
            .unwrap()
            .get(&viewer)
            .filter(|watched| &watched.caller == caller)
            .map(|watched| watched.target.clone())
            .ok_or_else(viewer_ended)
    }

    pub(super) async fn resize_active_viewer(
        &self,
        caller: &Caller,
        viewer: u64,
        size: Size,
        colors: Option<wire::TerminalColors>,
    ) -> Result<(), ErrorBody> {
        match self.viewer_target(caller, viewer)? {
            ViewerTarget::Local(agent, seat) => {
                self.resize_local_viewer(caller, &agent, &seat, size, colors)
                    .await
            }
            ViewerTarget::Remote {
                reference,
                attach,
                route,
                changes,
            } => {
                check_size(size.cols, size.rows)?;
                let result = route
                    .resize(
                        caller,
                        wire::InternalAttachResizeArgs {
                            viewer: attach.viewer,
                            boot_id: attach.boot_id,
                            size,
                            colors,
                        },
                        SCREEN_SNAPSHOT_TIMEOUT,
                    )
                    .await
                    .map_err(|error| self.network.remote_error(&reference.machine_id, error));
                if let Err(error) = &result
                    && matches!(error.data.reason, Reason::Unavailable | Reason::NotFound)
                {
                    self.end_viewer(viewer).await;
                    let _ = changes
                        .send(WatchChange::Ended(api::project_error(error.clone())))
                        .await;
                }
                result
            }
        }
    }

    pub(super) async fn resize_forwarded_viewer(
        &self,
        caller: &Caller,
        args: wire::InternalAttachResizeArgs,
    ) -> Result<(), ErrorBody> {
        if args.boot_id != self.network.local_hello().boot_id {
            return Err(viewer_ended());
        }
        let ViewerTarget::Local(agent, seat) = self.viewer_target(caller, args.viewer)? else {
            return Err(viewer_ended());
        };
        self.resize_local_viewer(caller, &agent, &seat, args.size, args.colors)
            .await
    }
    async fn resize_local_viewer(
        &self,
        caller: &Caller,
        agent: &AgentHandle,
        seat: &Seat,
        size: Size,
        colors: Option<wire::TerminalColors>,
    ) -> Result<(), ErrorBody> {
        self.network
            .local_target(caller, &agent.info().reference(), OperationTarget::Resize)
            .map_err(|error| match error.data.reason {
                Reason::Ended | Reason::NotFound => viewer_ended(),
                _ => error,
            })?;
        check_size(size.cols, size.rows)?;
        let colors = terminal_colors(caller, colors)?;
        let resized = seat.resize(size, colors).await;
        resized.map_err(|error| match error {
            ResizeError::Gone => viewer_ended(),
            ResizeError::Refused(error) => error,
        })
    }

    async fn watch_local_screen(
        self: &Arc<Self>,
        caller: &Caller,
        reference: &AgentRef,
        args: wire::AttachArgs,
        viewer: u64,
        exit_notice: bool,
    ) -> Result<(Watch, Option<ExitNotice>), ErrorBody> {
        let operation = OperationTarget::Attach {
            allow_ended: args.allow_ended,
            // A dedicated Shell Attach uses the ordinary topic at its remote holder.
            shell: matches!(caller, Caller::Terminal { .. }),
        };
        let agent = self.network.local_target(caller, reference, operation)?;
        self.watch_agent_screen(&agent, caller, args, viewer, exit_notice)
            .await
            .map_err(|error| self.network.with_agent_error(&agent, error))
    }

    async fn watch_agent_screen(
        self: &Arc<Self>,
        agent: &AgentHandle,
        caller: &Caller,
        args: wire::AttachArgs,
        viewer: u64,
        exit_notice: bool,
    ) -> Result<(Watch, Option<ExitNotice>), ErrorBody> {
        if let Some(size) = args.size {
            check_size(size.cols, size.rows)?;
        }
        let reference = agent.info().reference();
        let address = self.network.agent_address(&reference)?;
        let kind = match caller {
            Caller::Terminal { .. } => Some(AttachmentKind::Shell),
            Caller::Ide { .. } => Some(AttachmentKind::VsCode),
            Caller::Agent { .. } => None,
        };
        let view = View {
            viewer,
            name: args.viewer,
            attachment: kind.map(|kind| AttachmentInfo {
                kind,
                machine_id: caller.machine_id().to_owned(),
            }),
            allow_ended: args.allow_ended,
            report_activity: args.report_activity,
            size: args.size,
            keep_scrollback: args.keep_scrollback,
            include_scrollback: args.include_scrollback,
            exit_notice,
        };
        let attached = tokio::time::timeout(SCREEN_SNAPSHOT_TIMEOUT, agent.runs()?.attach(view));
        let Viewer {
            snapshot: drawn,
            changes: mut feed,
            exit,
            seat,
        } = attached.await.map_err(|_| {
            ErrorBody::new(
                Reason::Unavailable,
                format!("{address} did not render its screen"),
            )
        })??;
        let stalled = feed.stalled();
        let ended = drawn.process == ProcessState::Ended || drawn.exit.is_some();
        if ended && !args.allow_ended {
            return Err(ErrorBody::new(
                Reason::Ended,
                format!("{address} has already stopped"),
            ));
        }
        let snapshot = wire::ScreenSnapshot {
            reference: api::wire_ref(&reference),
            address,
            name: Some(agent.info().name),
            size: Size {
                cols: drawn.cols,
                rows: drawn.rows,
            },
            redraw: facade_base::base64::encode(&drawn.redraw),
            exit_status: drawn.exit.as_ref().and_then(shell_exit_status),
            exit: drawn.exit,
            process: Some(if ended {
                ProcessState::Ended
            } else {
                drawn.process
            }),
            working: drawn.working,
            narrow_selector: drawn.narrow_selector,
        };
        let snapshot = api::value_of(snapshot);
        let (changes, sent) = mpsc::channel(CHANGES_WAITING);
        let watch = Watch {
            snapshot,
            changes: sent,
        };
        if ended {
            return Ok((watch, exit));
        }
        self.watch_ends.lock().unwrap().insert(
            viewer,
            ViewerBinding {
                caller: caller.clone(),
                target: ViewerTarget::Local(agent.clone(), Arc::new(seat)),
            },
        );
        let access = self.clone();
        tokio::spawn(async move {
            let forward = async {
                while let Some(change) = feed.recv().await {
                    let update = screen_change(change);
                    let removed = update == wire::ScreenChange::Removed;
                    if !send(&changes, api::value_of(update)).await || removed {
                        return;
                    }
                }
            };
            tokio::select! {
                () = forward => {}
                () = changes.closed() => {}
                _ = stalled => { let _ = changes.send(WatchChange::Disconnect).await; }
            }
            access.end_viewer(viewer).await;
        });
        Ok((watch, exit))
    }

    async fn watch_remote_screen(
        self: &Arc<Self>,
        reference: AgentRef,
        caller: Caller,
        args: wire::AttachArgs,
        viewer: u64,
        exit_notice: bool,
    ) -> Result<(Watch, Option<ExitNotice>), ErrorBody> {
        self.network
            .open_route(&reference.machine_id, &caller, RemoteStart::WakeOnly)
            .await?;
        let address = self.network.agent_address(&reference)?;
        let request = wire::ForwardParams {
            route: Vec::new(),
            caller: caller.clone(),
            request: wire::ForwardRequest::Watch(wire::WatchParams {
                topic: wire::AttachTopic::NAME.into(),
                args: api::value_of(wire::AttachArgs {
                    target: wire::AgentTarget::Reference(api::wire_ref(&reference)),
                    size: args.size,
                    viewer: args.viewer,
                    keep_scrollback: args.keep_scrollback,
                    include_scrollback: args.include_scrollback,
                    allow_ended: args.allow_ended,
                    report_activity: args.report_activity,
                }),
            }),
            time_left_ms: None,
            from_name: None,
            start_result: None,
        };
        let deadline = Some(Instant::now() + SCREEN_SNAPSHOT_TIMEOUT);
        let (subscription, mut exit) = if exit_notice {
            let (notice, exit) = oneshot::channel();
            let mut notice = Some(notice);
            let observe = move |at, change: &Value| {
                if change.get("kind").and_then(Value::as_str) == Some("exit")
                    && let Some(notice) = notice.take()
                {
                    let _ = notice.send(at);
                }
            };
            let subscription = self
                .network
                .watch(
                    &reference.machine_id,
                    request,
                    deadline,
                    Some(Box::new(observe)),
                )
                .await;
            (subscription, Some(exit))
        } else {
            let subscription = self
                .network
                .watch(&reference.machine_id, request, deadline, None)
                .await;
            (subscription, None)
        };
        let mut subscription = subscription?;
        let mut snapshot: wire::ScreenSnapshot =
            decode_value(std::mem::take(&mut subscription.snapshot))?;
        if snapshot.reference.machine_id != reference.machine_id
            || snapshot.reference.agent_id != reference.agent_id
        {
            return Err(ErrorBody::refused(
                "The machine opened a different terminal",
            ));
        }
        snapshot.address = address;
        let (changes, sent) = mpsc::channel(CHANGES_WAITING);
        let ended = snapshot.process == Some(ProcessState::Ended) || snapshot.exit.is_some();
        let watch = Watch {
            snapshot: api::value_of(snapshot),
            changes: sent,
        };
        if ended {
            if exit_notice {
                let (notice, ended) = oneshot::channel();
                let _ = notice.send(Instant::now());
                exit = Some(ended);
            }
            return Ok((watch, exit));
        }
        let attach = subscription.view.take().ok_or_else(|| {
            ErrorBody::invalid_argument("The machine did not confirm its Attach viewer")
        })?;
        self.watch_ends.lock().unwrap().insert(
            viewer,
            ViewerBinding {
                caller,
                target: ViewerTarget::Remote {
                    reference: reference.clone(),
                    attach,
                    route: subscription.route(),
                    changes: changes.clone(),
                },
            },
        );
        let access = self.clone();
        tokio::spawn(async move {
            let forward = async {
                while let Some(change) = subscription.next().await {
                    match change {
                        Ok(value) => {
                            if changes.send(WatchChange::Change(value)).await.is_err() {
                                return;
                            }
                        }
                        Err(error) => {
                            let error = access.network.remote_error(&reference.machine_id, error);
                            let _ = changes
                                .send(WatchChange::Ended(api::project_error(error)))
                                .await;
                            return;
                        }
                    }
                }
                let _ = changes.send(WatchChange::Disconnect).await;
            };
            tokio::select! { () = forward => {}, () = changes.closed() => {} }
            access.end_viewer(viewer).await;
        });
        Ok((watch, exit))
    }
    fn watch_agent_records(
        self: &Arc<Self>,
        caller: &Caller,
        include_remote: bool,
    ) -> Result<Watch, ErrorBody> {
        let mut local = self.records.subscribe();
        let mut remote = (include_remote && !matches!(caller, Caller::Agent { yolo: false, .. }))
            .then(|| self.network.subscribe_agents());
        let mut machine_changes = include_remote.then(|| self.network.subscribe_machines());
        let reach = Reach::from(caller);
        let mut addresses = self.network.agent_addresses()?;
        let mut local_selector = addresses.selector(self.records.machine_id())?;
        let agents = self.watched_local_agents(&reach, &mut addresses)?;
        let mut listed = agents
            .iter()
            .map(|agent| agent.reference.agent_id.clone())
            .collect::<HashSet<_>>();
        let machines = if remote.is_some() {
            self.network.remote_agent_states()
        } else {
            Vec::new()
        };
        let snapshot = AgentsSnapshot { agents, machines };
        let access = self.clone();
        let (changes, sent) = mpsc::channel(CHANGES_WAITING);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    update = local.recv() => {
                        let update = match update {
                            Ok(AgentsUpdate::Updated { agent }) if reach.reaches(&agent) => {
                                let Ok(agent) = access.network.public_agent(*agent) else {
                                    let _ = changes.send(WatchChange::Disconnect).await;
                                    return;
                                };
                                listed.insert(agent.reference.agent_id.clone());
                                AgentsChange::Updated { agent: Box::new(agent) }
                            }
                            Ok(AgentsUpdate::Removed { machine_id, agent_id }) if listed.remove(&agent_id) => {
                                let cause = blocking_in_place(|| access.records.store().removal_cause(&agent_id));
                                let cause = match cause {
                                    Ok(Some(RemovalCause::Expired)) => AgentRemoval::Expired,
                                    Ok(Some(RemovalCause::Removed)) | Ok(None) => AgentRemoval::Removed,
                                    Err(_) => {
                                        let _ = changes.send(WatchChange::Disconnect).await;
                                        return;
                                    }
                                };
                                AgentsChange::Removed { machine_id, agent_id, cause }
                            }
                            Ok(_) => continue,
                            Err(RecvError::Lagged(_)) => {
                                let _ = changes.send(WatchChange::Disconnect).await;
                                return;
                            }
                            Err(RecvError::Closed) => return,
                        };
                        if !send(&changes, api::value_of(update)).await { return; }
                    }
                    update = watch_update(&mut remote) => {
                        match update {
                            Ok(update) => {
                                if !send(&changes, api::value_of(update)).await { return; }
                            }
                            Err(_) => {
                                let _ = changes.send(WatchChange::Disconnect).await;
                                return;
                            }
                        }
                    }
                    update = watch_update(&mut machine_changes) => {
                        if matches!(update, Err(RecvError::Closed)) { return; }
                        // LIFE-2, DAPI-19. A peer's addition or rename can change the local selector too.
                        let refreshed = (|| {
                            let mut addresses = access.network.agent_addresses()?;
                            let selector = addresses.selector(access.records.machine_id())?;
                            if selector == local_selector { return Ok(Vec::new()); }
                            local_selector = selector;
                            access.watched_local_agents(&reach, &mut addresses)
                        })();
                        let Ok(agents) = refreshed else {
                            let _ = changes.send(WatchChange::Disconnect).await;
                            return;
                        };
                        for agent in agents {
                            if listed.contains(&agent.reference.agent_id) && !send(&changes,
                                api::value_of(AgentsChange::Updated { agent: Box::new(agent) }),
                            ).await { return; }
                        }
                    }
                    () = changes.closed() => return,
                }
            }
        });
        Ok(Watch {
            snapshot: api::value_of(snapshot),
            changes: sent,
        })
    }

    fn watched_local_agents(
        &self,
        reach: &Reach,
        addresses: &mut AgentAddresses,
    ) -> Result<Vec<wire::AgentInfo>, ErrorBody> {
        // DAPI-13: the records as the topic publishes them.
        let agents: Vec<_> = self
            .records
            .agents()
            .iter()
            .map(AgentHandle::published)
            .filter(|agent| reach.reaches(agent))
            .collect();
        let mut projection = self.network.agent_projection(&agents, addresses)?;
        agents
            .into_iter()
            .map(|agent| projection.agent(agent))
            .collect()
    }

    fn watch_machines(self: &Arc<Self>, disclose_ssh: bool) -> Result<Watch, ErrorBody> {
        let mut following = self.network.subscribe_machines();
        let snapshot = self.network.machine_roster(disclose_ssh)?;
        let mut known: BTreeMap<_, _> = snapshot
            .iter()
            .map(|row| (row.machine_id.clone(), row.clone()))
            .collect();
        let (changes, sent) = mpsc::channel(CHANGES_WAITING);
        let access = self.clone();
        tokio::spawn(async move {
            loop {
                let next = tokio::select! {
                    next = following.recv() => next,
                    () = changes.closed() => return,
                };
                if matches!(next, Err(RecvError::Closed)) {
                    return;
                }
                let Ok(rows) = access.network.machine_roster(disclose_ssh) else {
                    let _ = changes.send(WatchChange::Disconnect).await;
                    return;
                };
                let current: BTreeMap<_, _> = rows
                    .into_iter()
                    .map(|row| (row.machine_id.clone(), row))
                    .collect();
                for (id, machine) in &current {
                    if known.get(id) != Some(machine)
                        && !send(
                            &changes,
                            json!({ "kind": "updated", "machine": api::project_machine(machine.clone(), disclose_ssh) }),
                        )
                        .await
                    {
                        return;
                    }
                }
                for id in known.keys().filter(|id| !current.contains_key(*id)) {
                    if !send(&changes, json!({ "kind": "removed", "machine_id": id })).await {
                        return;
                    }
                }
                known = current;
            }
        });
        Ok(Watch {
            snapshot: api::value_of(
                snapshot
                    .into_iter()
                    .map(|machine| api::project_machine(machine, disclose_ssh))
                    .collect::<Vec<_>>(),
            ),
            changes: sent,
        })
    }
}

fn terminal_colors(
    caller: &Caller,
    colors: Option<wire::TerminalColors>,
) -> Result<Option<TerminalColors>, ErrorBody> {
    match colors {
        Some(colors) if matches!(caller, Caller::Ide { .. }) => parse_colors(&colors).map(Some),
        Some(_) => Err(ErrorBody::refused("Only an editor sets terminal colors")),
        None => Ok(None),
    }
}

/// `colors` as the screen replies with them; a color that is not `#` and six hexadecimal digits
/// is refused.
fn parse_colors(colors: &wire::TerminalColors) -> Result<TerminalColors, ErrorBody> {
    let color = |name: &str, text: &Option<String>| -> Result<Option<[u8; 3]>, ErrorBody> {
        let Some(text) = text else {
            return Ok(None);
        };
        let digits = text.strip_prefix('#').filter(|digits| {
            digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        let Some(digits) = digits else {
            let message = format!("the {name} color {text:?} is not # and six hexadecimal digits");
            return Err(ErrorBody::invalid_argument(message));
        };
        let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).expect("hex digits");
        Ok(Some([channel(0), channel(2), channel(4)]))
    };
    Ok(TerminalColors {
        foreground: color("foreground", &colors.foreground)?,
        background: color("background", &colors.background)?,
        cursor: color("cursor", &colors.cursor)?,
        ..TerminalColors::default()
    })
}

fn viewer_ended() -> ErrorBody {
    ErrorBody::new(
        Reason::NotFound,
        "This terminal watch ended; reopen it before resizing",
    )
}

async fn watch_update<T: Clone>(
    following: &mut Option<tokio::sync::broadcast::Receiver<T>>,
) -> Result<T, RecvError> {
    match following {
        Some(following) => following.recv().await,
        None => std::future::pending().await,
    }
}

async fn send(changes: &mpsc::Sender<WatchChange>, change: Value) -> bool {
    changes.send(WatchChange::Change(change)).await.is_ok()
}

fn screen_change(change: ViewerChange) -> wire::ScreenChange {
    match change {
        ViewerChange::Redraw { bytes, cols, rows } => wire::ScreenChange::Redraw {
            data: facade_base::base64::encode(&bytes),
            size: Size { cols, rows },
        },
        ViewerChange::Output(bytes) => wire::ScreenChange::Output {
            data: facade_base::base64::encode(&bytes),
        },
        ViewerChange::Activity(working) => wire::ScreenChange::Activity { working },
        ViewerChange::Exit(exit) => wire::ScreenChange::Exit {
            exit_status: shell_exit_status(&exit),
            exit,
        },
        ViewerChange::Removed => wire::ScreenChange::Removed,
    }
}

fn shell_exit_status(exit: &ProcessExit) -> Option<i32> {
    exit.code.or_else(|| {
        exit.signal
            .as_deref()
            .and_then(facade_base::process::signal_number)
            .map(|number| 128 + number)
    })
}
