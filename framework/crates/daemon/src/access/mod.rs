//! Handles requests from local clients, MCP relays and other machines.

mod calls;
mod mcp;
mod relays;
mod server;
mod topics;

pub(crate) use server::bind;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use facade_base::api_v1::{self, ApiVersion, daemon as wire};
use facade_base::process::ProcessIdentity;
use facade_base::sockets::{DaemonListener, ServerReader, ServerWriter};
use serde_json::Value;
use tokio::io::BufReader;
use tokio::sync::watch;

use crate::access::relays::Bindings;
use crate::access::server::{
    CallStatus, Client, RelayHandshake, Service, ShellWatch, Watch, WhenFull,
};
use crate::access::topics::ViewerBinding;
use crate::bus::Bus;
use crate::control::Control;
use crate::network::{MachineStream, Network};
use crate::records::api::{self, Cancel};
use crate::records::{AgentHandle, Records, Work, WorkGuard};

/// The daemon's interface for local clients, MCP relays and other machines.
pub(crate) struct Access {
    records: Arc<Records>,
    network: Arc<Network>,
    bus: Arc<Bus>,
    control: Arc<Control>,
    relay_bindings: Bindings,
    /// `framework/results/`, MCP results too long to return inline.
    results: PathBuf,
    /// What each open watch lets go of when it ends, by its viewer number.
    watch_ends: Mutex<HashMap<u64, ViewerBinding>>,
}

impl Access {
    /// Creates the daemon's request handlers. `framework` is the `framework/` folder in this Facade
    /// home.
    pub(crate) fn new(
        framework: &Path,
        records: Arc<Records>,
        network: Arc<Network>,
        bus: Arc<Bus>,
        control: Arc<Control>,
    ) -> Self {
        Self {
            relay_bindings: Bindings::new(records.store().native_relay_table()),
            results: mcp::results_folder(framework),
            watch_ends: Mutex::default(),
            records,
            network,
            bus,
            control,
        }
    }

    /// Indexes `agent` by its run's process identity, `process`, if a relay that predates relay
    /// bindings may still serve the run (SEC-25).
    pub(crate) fn remember_legacy_run(&self, agent: &AgentHandle, process: &ProcessIdentity) {
        self.relay_bindings
            .remember_legacy_run(agent.id(), process, agent.rule());
    }

    /// Deletes MCP result files that have expired as of `now`. Removes bindings for relays that
    /// have ended or belong to a different process scope.
    pub(crate) fn sweep(&self, now: SystemTime) {
        mcp::clean_results(&self.results, now, &|number| self.bus.keeps(number));
        self.relay_bindings.sweep();
    }

    /// Serves clients on `listener`. Calls `ready` before accepting the first connection. While
    /// `closing` is true, the server sets `paused` to true and drops new connections without
    /// serving them.
    pub(crate) async fn serve(
        self: Arc<Self>,
        listener: DaemonListener,
        closing: watch::Receiver<bool>,
        paused: watch::Sender<bool>,
        ready: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        server::serve(listener, self, closing, paused, ready).await
    }
}

impl Service for Access {
    type Hold = ();
    type Work = WorkGuard;
    type Machine = MachineStream;

    async fn machine_hello(
        self: &Arc<Self>,
        hello: wire::HelloParams,
        api_version: ApiVersion,
        _peer_pid: Option<u32>,
    ) -> Result<(wire::HelloResult, Self::Machine), api_v1::ErrorBody> {
        self.network.machine_hello_plan(hello, api_version)
    }

    async fn machine_connect(
        self: &Arc<Self>,
        client: &Client,
        args: wire::MachineConnectArgs,
    ) -> Result<(wire::MachineConnectResult, Self::Machine), api_v1::ErrorBody> {
        if client.kind != wire::ClientKind::Terminal {
            return Err(api::error(
                "refused",
                "Only a terminal client can open an SSH connection",
            ));
        }
        self.network.machine_connect_plan(args)
    }

    async fn serve_machine(
        self: &Arc<Self>,
        machine: Self::Machine,
        read: BufReader<ServerReader>,
        write: ServerWriter,
    ) -> anyhow::Result<()> {
        self.network
            .serve_machine_stream(machine, read, write)
            .await
    }

    async fn hello(
        self: &Arc<Self>,
        hello: wire::HelloParams,
        api_version: ApiVersion,
        _peer_pid: Option<u32>,
    ) -> Result<(wire::HelloResult, Client, ()), api_v1::ErrorBody> {
        let result = wire::HelloResult {
            api_version,
            build: facade_base::build::id(),
            machine_id: self.records.machine_id().to_owned(),
            pid: std::process::id(),
            agent_count: self.records.active_count() as u64,
            keeper: self.control.keeper(),
            machine: None,
            topics: wire::topic_names(hello.kind),
            ops: wire::operation_names(hello.kind),
            // DAPI-8, STORE-16. Recovery paths are for the local Shell.
            project_restore_warnings: if hello.kind == wire::ClientKind::Terminal {
                self.control.project_restore_warnings()
            } else {
                Vec::new()
            },
        };
        let client = Client {
            kind: hello.kind,
            api_version,
        };
        Ok((result, client, ()))
    }

    async fn call(
        self: &Arc<Self>,
        client: &Client,
        call: wire::DaemonCall,
        when_full: WhenFull,
        cancel: Cancel,
        status: CallStatus,
    ) -> Result<Value, api_v1::ErrorBody> {
        let caller = self.local_caller(client).map_err(api::project_error)?;
        self.run_api_call(&caller, call, when_full, cancel, None, status)
            .await
    }

    async fn watch(
        self: &Arc<Self>,
        client: &Client,
        watch: wire::DaemonWatch,
        viewer: u64,
    ) -> Result<Watch, api_v1::ErrorBody> {
        let caller = self.local_caller(client).map_err(api::project_error)?;
        self.start_watch(&caller, watch, viewer, false)
            .await
            .map_err(api::project_error)
    }

    async fn watch_shell(
        self: &Arc<Self>,
        client: &Client,
        args: wire::AttachArgs,
        viewer: u64,
    ) -> Result<ShellWatch, api_v1::ErrorBody> {
        let caller = self.local_caller(client).map_err(api::project_error)?;
        self.start_shell_watch(&caller, args, viewer)
            .await
            .map_err(api::project_error)
    }

    async fn unwatch(self: &Arc<Self>, _client: &Client, _topic: &str, viewer: u64) {
        self.end_viewer(viewer).await;
    }

    async fn resize_viewer(
        self: &Arc<Self>,
        client: &Client,
        viewer: u64,
        size: api_v1::Size,
        colors: Option<wire::TerminalColors>,
    ) -> Result<(), api_v1::ErrorBody> {
        let Some(_active) = self.records.lifecycle().begin(Work::Call) else {
            return Err(api::error(
                "unavailable",
                "Facade Framework is shutting down",
            ));
        };
        let caller = self.local_caller(client).map_err(api::project_error)?;
        self.resize_active_viewer(&caller, viewer, size, colors)
            .await
            .map_err(api::project_error)
    }

    async fn relay(
        self: &Arc<Self>,
        params: Value,
        peer_pid: Option<u32>,
    ) -> Result<RelayHandshake, api_v1::ErrorBody> {
        self.accept_relay(params, peer_pid)
            .await
            .map_err(api::project_error)
    }

    fn closing(&self) -> watch::Receiver<Option<String>> {
        self.records.lifecycle().closing()
    }

    fn draining(&self) -> Option<api_v1::ErrorBody> {
        self.records.lifecycle().draining()
    }

    fn work(&self) -> Option<WorkGuard> {
        self.records.lifecycle().begin(Work::Connection)
    }

    fn relay_run_ended(&self, work: &mut WorkGuard) {
        work.relay_run_ended();
    }
}
