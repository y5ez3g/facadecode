//! Composes a launch as the daemon does, from the parts these tests vary.
#![allow(dead_code, reason = "each user varies some of the parts")]

use std::path::Path;

use facade_base::model::error::{ErrorBody, Reason};
use facade_kernel::catalog::{Cli, Env};
use facade_kernel::launch::{CommandLine, GivenTools, LaunchOrigin, Run, RunServer, plan};
use facade_kernel::mcp::Relay;

/// Who starts a run, and whether its destination has YOLO on.
#[derive(Clone, Copy)]
pub struct LaunchPolicy<'a> {
    pub origin: LaunchOrigin,
    pub unattended: bool,
    /// The folder the run starts in, where YOLO is on.
    pub yolo: Option<&'a Path>,
}

/// Where a run reports its session.
#[derive(Clone, Copy)]
pub struct SessionReport<'a> {
    pub facade: &'a str,
    pub file: &'a Path,
    pub cwd: &'a Path,
}

impl SessionReport<'_> {
    pub fn folder(&self) -> &Path {
        self.file.parent().unwrap()
    }
}

/// The relay of a run, and the folders and program it runs with.
#[derive(Clone, Copy)]
pub struct Server<'a> {
    pub program: &'a str,
    pub folder: &'a Path,
    pub instructions: &'a str,
    pub cwd: &'a Path,
    pub facade: &'a str,
    pub credential: &'a str,
    /// The run's agent.
    pub agent: &'a str,
    /// The Facade home.
    pub home: &'a str,
}

/// The tools of a run with `server`, and with no file of the person's that names a Facade server.
pub fn given_by(server: RunServer) -> GivenTools {
    GivenTools::Injected {
        server,
        config: None,
    }
}

/// The tools of a run with its own server, by its usual name.
pub fn facade_server() -> GivenTools {
    given_by(RunServer::Default)
}

/// The tools of a run with its own server, by `name`.
pub fn server_named(name: &str) -> GivenTools {
    given_by(RunServer::Named(name.into()))
}

/// The tools of a run with its own server, where the person's configuration file `config` names a
/// Facade server too.
pub fn facade_server_beside(config: &Path) -> GivenTools {
    GivenTools::Injected {
        server: RunServer::Default,
        config: Some(config.into()),
    }
}

/// What a test asks for: a start, or a resume of a session.
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    pub cli: &'a Cli,
    pub resume: Option<&'a str>,
    pub words: &'a [String],
    pub session: Option<&'a SessionReport<'a>>,
    pub server: Option<&'a Server<'a>>,
    pub env: &'a Env,
    pub policy: LaunchPolicy<'a>,
}

impl Asked<'_> {
    /// The launch, where `installed` says whether the relay's program exists. It starts in YOLO's
    /// folder, else in the server's or the session's.
    pub fn compose(&self, installed: impl FnOnce() -> bool) -> Result<CommandLine, ErrorBody> {
        let (session, server) = (self.session, self.server);
        let cwd = (self.policy.yolo)
            .or(server.map(|server| server.cwd))
            .or(session.map(|session| session.cwd));
        let folder = (server.map(|server| server.folder)).or(session.map(SessionReport::folder));
        let facade = (server.map(|server| server.facade)).or(session.map(|session| session.facade));
        let run = Run {
            cli: self.cli,
            words: self.words,
            resume: self.resume,
            origin: self.policy.origin,
            unattended: self.policy.unattended,
            yolo: self.policy.yolo.is_some(),
            cwd: cwd.unwrap_or(Path::new("/nowhere/project")),
            folder: folder.unwrap_or(Path::new("/nowhere/run")),
            env: self.env,
            facade: facade.unwrap_or("/opt/facade"),
            session_file: session.map(|session| session.file),
            relay: server.map(|server| Relay {
                program: server.program,
                credential: server.credential,
                agent: server.agent,
                home: server.home,
                instructions: server.instructions,
            }),
        };
        plan(&run, installed)
    }
}

/// The launch of a new session.
pub fn start(
    cli: &Cli,
    words: &[String],
    session: Option<&SessionReport>,
    server: Option<&Server>,
    env: &Env,
    policy: LaunchPolicy,
) -> CommandLine {
    let asked = Asked {
        cli,
        resume: None,
        words,
        session,
        server,
        env,
        policy,
    };
    asked.compose(|| true).unwrap()
}

/// The launch that resumes session `id`. None for a CLI whose sessions are not resumed.
pub fn resume(
    cli: &Cli,
    id: &str,
    words: &[String],
    session: Option<&SessionReport>,
    server: Option<&Server>,
    env: &Env,
    policy: LaunchPolicy,
) -> Option<CommandLine> {
    let asked = Asked {
        cli,
        resume: Some(id),
        words,
        session,
        server,
        env,
        policy,
    };
    match asked.compose(|| true) {
        Err(error) if error.data.reason == Reason::Unavailable => None,
        launch => Some(launch.unwrap()),
    }
}
