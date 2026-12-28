//! Verify live routes and ask each machine on a saved path to open its own connection.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use facade_base::api_v1::daemon::{
    Caller, ForwardParams, ForwardRequest, InternalEnsureRoute, InternalEnsureRouteArgs,
};
use facade_base::api_v1::{CallParams, EmptyResult, ErrorBody, Operation, decode_arguments};
use facade_base::model::machine::{ExecutionOutcome, MachineIdentity, Unreached};
use facade_base::ssh::RemoteStart;
use serde_json::json;

use crate::network::connections::topology::{LinkRecheck, Topology};
use crate::network::session::Reply;
use crate::network::wire::is_uuid_v4;
use crate::network::{
    connections::{Connections, QueryRoute, SessionId},
    wire,
};

/// What a forwarded `internal.ensure_route` asks for.
pub(super) fn requested(wake: bool) -> RemoteStart {
    if wake {
        RemoteStart::WakeOrInstall
    } else {
        RemoteStart::ConnectOnly
    }
}

/// What an attempt may do on a machine reached through another, or on a machine on the way to the
/// target: it may wake that machine but never installs or upgrades it. This is the one place that
/// keeps installation to the direct connection.
pub(super) fn passing_through(start: RemoteStart) -> RemoteStart {
    start.min(RemoteStart::WakeOnly)
}

fn ensure_route(start: RemoteStart, route: Vec<String>, caller: Caller) -> ForwardParams {
    ForwardParams {
        route,
        caller,
        request: ForwardRequest::Call(CallParams {
            op: InternalEnsureRoute::NAME.to_owned(),
            args: json!(InternalEnsureRouteArgs {
                wake: start != RemoteStart::ConnectOnly
            }),
        }),
        time_left_ms: None,
        from_name: None,
        start_result: None,
    }
}

impl Connections {
    /// The replacement can route immediately. Only a response on the earlier stream can put
    /// that stream back in the route table. The earlier session owns the check until it answers,
    /// closes, or is checked again on a subsequent reconnect.
    pub(super) fn recheck_earlier_link(
        &self,
        state: &mut Topology,
        id: SessionId,
        replacement: SessionId,
    ) {
        let caller = Caller::Terminal {
            machine_id: state.local.machine_id.clone(),
        };
        let link = state.links.get_mut(&id).expect("earlier link");
        let machine = MachineIdentity {
            machine_id: link.remote.machine_id.clone(),
            name: link.remote.name.clone(),
        };
        let route = vec![machine.machine_id.clone()];
        let request = ensure_route(RemoteStart::ConnectOnly, route, caller);
        let Ok(mut pending) = link.peer.request(request, None, machine) else {
            self.withdraw_link(state, id, None);
            return;
        };
        let connections = Arc::downgrade(&self.0);
        let task = tokio::spawn(async move {
            if !matches!(pending.answer(None).await, Ok(Reply::Call { .. })) {
                return;
            }
            let Some(connections) = connections.upgrade() else {
                return;
            };
            let mut state = connections.state.lock().unwrap();
            if let Some(link) = state.links.get_mut(&id)
                && link
                    .recheck
                    .as_ref()
                    .is_some_and(|check| check.replacement == replacement)
            {
                link.recheck = None;
                state.publish(&connections.events, None);
            }
        });
        link.recheck = Some(LinkRecheck { replacement, task });
    }

    pub(in crate::network) fn remember_route(&self, machine_id: String, route: Vec<String>) {
        let mut state = self.0.state.lock().unwrap();
        let mut seen = BTreeSet::from([state.local.machine_id.as_str()]);
        if route.len() > 1
            && route.last() == Some(&machine_id)
            && route
                .iter()
                .all(|hop| is_uuid_v4(hop) && seen.insert(hop.as_str()))
        {
            state.remembered_routes.insert(machine_id, route);
        }
    }

    pub(in crate::network) fn query_machines(&self) -> BTreeMap<String, QueryRoute> {
        self.0.state.lock().unwrap().query_machines()
    }

    pub(in crate::network) fn remembered_query_retired(&self, machine_id: &str) -> bool {
        let state = self.0.state.lock().unwrap();
        !state.remembered_routes.contains_key(machine_id)
            && state.route(machine_id).is_none()
            && state.advertised_wake_path(machine_id).is_none()
    }

    /// Opens the route to `machine_id` as far as `start` allows. A machine on the way to it only
    /// wakes.
    pub(in crate::network) async fn open_route(
        &self,
        machine_id: &str,
        caller: &Caller,
        start: RemoteStart,
    ) -> Result<(), ErrorBody> {
        let (peer, route, identity) = loop {
            let (route, remembered, identity) = {
                let state = self.0.state.lock().unwrap();
                // An open route serves as it is, except to upgrade an older machine an agent will
                // run on: that reopens its saved connection through the install path.
                let upgrade = start == RemoteStart::WakeOrInstall && state.runs_older(machine_id);
                if machine_id == state.local.machine_id
                    || (state.route(machine_id).is_some() && !upgrade)
                {
                    return Ok(());
                }
                let identity = state.identity(machine_id);
                match state.wake_path(machine_id) {
                    Some(route) => {
                        let remembered = state.remembered_routes.get(machine_id) == Some(&route);
                        (route, remembered, identity)
                    }
                    None => {
                        drop(state);
                        return Err(no_saved_connection(self.named(identity)));
                    }
                }
            };
            let identity = self.named(identity);
            let first = &route[0];
            let first_start = if route.len() == 1 {
                start
            } else {
                passing_through(start)
            };
            if let Err(error) = self.open_saved_hop(first, first_start, caller).await {
                if route.len() == 1 {
                    return Err(error);
                }
                let hop = self.0.state.lock().unwrap().identity(first);
                return Err(through_saved_hop(identity, &self.named(hop).name, error));
            }
            if route.len() == 1 {
                return Ok(());
            }
            let state = self.0.state.lock().unwrap();
            if start == RemoteStart::ConnectOnly && state.route(machine_id).is_some() {
                return Ok(());
            }
            // NET-4. Opening the first hop can retire this path or reveal a replacement for it.
            // Select again so a wake uses the updated path or reports the usual missing route.
            if remembered && state.remembered_routes.get(machine_id) != Some(&route) {
                continue;
            }
            let link = state.direct_link(first).ok_or_else(|| {
                wire::unavailable(
                    identity.clone(),
                    ExecutionOutcome::NotExecuted,
                    "The first machine on the saved route disconnected.",
                )
            })?;
            break (link.peer.clone(), route, identity);
        };
        let forward = ensure_route(start, route, caller.clone());
        match peer
            .request(forward, None, identity.clone())?
            .answer(None)
            .await?
        {
            Reply::Call { result, .. } => {
                decode_arguments::<EmptyResult>(result?)?;
            }
            Reply::Watch { .. } => {
                return Err(ErrorBody::invalid_argument(match start {
                    RemoteStart::ConnectOnly => "Expected a probe response.",
                    RemoteStart::WakeOnly | RemoteStart::WakeOrInstall => {
                        "Expected a wake response."
                    }
                }));
            }
        };
        if self.0.state.lock().unwrap().route(machine_id).is_some() {
            Ok(())
        } else {
            Err(wire::unavailable(
                identity,
                ExecutionOutcome::NotExecuted,
                "The saved route was not established.",
            ))
        }
    }
}

/// The error for a machine that is not connected and that this machine has no saved
/// connection to. A model reads only this sentence; the command line adds what to run, from
/// `unreached`.
fn no_saved_connection(machine: MachineIdentity) -> ErrorBody {
    let message = format!(
        "Could not reach {}: it is not connected, and this machine has no saved connection to it. The request did not run.",
        machine.name
    );
    let mut error = wire::unavailable(machine, ExecutionOutcome::NotExecuted, "");
    error.message = message;
    wire::detail(&mut error, "unreached", json!(Unreached::NoSavedConnection));
    error
}

/// The error for a machine reached through another machine, `hop`, whose own saved connection
/// failed or needs an SSH login. It names both, since only the first hop broke.
fn through_saved_hop(machine: MachineIdentity, hop: &str, mut error: ErrorBody) -> ErrorBody {
    let failed = error.data.reason == "unavailable";
    if !failed && error.data.reason != "ssh_interaction_required" {
        return error;
    }
    error.message = format!(
        "Could not reach {} through {hop}: {}",
        machine.name,
        error.message.trim_end()
    );
    if failed {
        wire::detail(&mut error, "machine", json!(machine));
        wire::detail(&mut error, "unreached", json!(Unreached::SavedHop));
    }
    error
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Why a machine could not be reached travels as `unreached`, through a peer's projection and
    /// back, beside the sentence a model reads.
    #[test]
    fn an_unreached_machine_says_why_in_a_field() {
        let machine = |name: &str| MachineIdentity {
            machine_id: format!("{name}-id"),
            name: name.into(),
        };
        let unsaved = no_saved_connection(machine("laptop"));
        let first_hop = wire::unavailable(machine("middle"), ExecutionOutcome::NotExecuted, "");
        let through = through_saved_hop(machine("provider"), "middle", first_hop);
        for (error, unreached) in [
            (unsaved, Unreached::NoSavedConnection),
            (through, Unreached::SavedHop),
        ] {
            let received = crate::records::api::received_error(error);
            assert_eq!(received.data.unreached, Some(unreached));
            let projected = crate::records::api::project_error(received);
            assert_eq!(
                projected.data.details.unwrap()["unreached"],
                json!(unreached),
                "{}",
                projected.message
            );
        }
        let login = wire::error("ssh_interaction_required", "SSH authentication failed.");
        let login = through_saved_hop(machine("provider"), "middle", login);
        assert_eq!(
            crate::records::api::project_error(crate::records::api::received_error(login)),
            wire::error(
                "ssh_interaction_required",
                "Could not reach provider through middle: SSH authentication failed."
            )
        );
    }
}
