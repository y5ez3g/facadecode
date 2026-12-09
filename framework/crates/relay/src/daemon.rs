//! The relay's link to the daemon: it connects, checks that the daemon runs as the relay's own
//! user before it says anything, says hello, and responds to `closing`.

use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

#[cfg(windows)]
use crate::windows::{Account, Events, OpeningStream, Stream};
#[cfg(unix)]
use nix::unistd::Uid;

use crate::jsonrpc::{self, Message};
use crate::lines::Lines;
use crate::startup::{self, Ticket};

#[cfg(unix)]
type OpeningStream = UnixStream;
/// The user a daemon end must run as.
#[cfg(unix)]
struct Account(Uid);

const PRODUCT_NAME: &str = "Facade Framework";
const HOME_KEY_REPORT: &str = "facade-startup-home-key ";

/// The version of the relay contract, the part of the daemon protocol the relay speaks.
const RELAY_CONTRACT: u32 = 1;
/// The relay's response to `closing`: it sends that daemon nothing after it.
const CLOSING_RESPONSE: &[u8] = b"{\"jsonrpc\":\"2.0\",\"method\":\"closing\",\"params\":{}}\n";

/// What the hello tells the daemon about the relay's process, which the CLI started.
#[derive(Clone)]
pub(crate) struct RelayHelloParams {
    /// Its words after its program.
    pub(crate) args: Vec<String>,
    /// Its environment's UTF-8 variables. They may hold keys, so only the relay's own user's
    /// daemon gets them.
    pub(crate) env: Vec<(String, String)>,
    /// The folder it runs in, where it can be read.
    pub(crate) cwd: Option<String>,
    /// It connected to a daemon before, so its CLI has the tools already.
    pub(crate) reconnect: bool,
}

impl RelayHelloParams {
    /// The hello as a line.
    fn to_line(&self) -> Vec<u8> {
        let args: Vec<String> = self.args.iter().map(|arg| jsonrpc::string(arg)).collect();
        let env: Vec<String> = (self.env.iter())
            .map(|(name, value)| format!("{}:{}", jsonrpc::string(name), jsonrpc::string(value)))
            .collect();
        let cwd = self.cwd.as_deref().map_or("null".into(), jsonrpc::string);
        format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"hello\",\
             \"params\":{{\"relay\":{RELAY_CONTRACT},\"args\":[{}],\
             \"env\":{{{}}},\"cwd\":{cwd},\"reconnect\":{}}}}}\n",
            args.join(","),
            env.join(","),
            self.reconnect,
        )
        .into_bytes()
    }
}

/// A connection to a daemon that took the relay's hello.
pub(crate) struct DaemonLink {
    #[cfg(unix)]
    pub(crate) stream: UnixStream,
    #[cfg(windows)]
    pub(crate) stream: Stream,
    /// What the daemon sent that is no whole line yet.
    pub(crate) lines: Lines,
    pub(crate) request_context: bool,
}

pub(crate) struct OpeningLink {
    stream: OpeningStream,
    lines: Lines,
    request_context: bool,
}

impl OpeningLink {
    /// Connects to the daemon at the socket and completes the MCP hello.
    /// Fails, saying why, where no daemon listens there, it runs as another user, or it refuses
    /// the hello, as it does before the agent is listed; the relay then tries again. Where no one
    /// listens, the error's kind is `NotFound` or `ConnectionRefused`.
    pub(crate) fn open(
        socket: &Path,
        hello: &RelayHelloParams,
        startup: Option<(&Path, &Ticket)>,
        installation: Option<&Path>,
        until: Option<Instant>,
    ) -> io::Result<OpeningLink> {
        #[cfg(unix)]
        let account = Account(Uid::current());
        #[cfg(windows)]
        let account = Account::current().map_err(|err| cannot_reach(socket, &err))?;
        Self::open_as(&account, socket, hello, startup, installation, until)
    }

    /// [`OpeningLink::open`], to a daemon end that must run as `account`: the relay's own (SEC-15).
    fn open_as(
        account: &Account,
        socket: &Path,
        hello: &RelayHelloParams,
        startup: Option<(&Path, &Ticket)>,
        installation: Option<&Path>,
        until: Option<Instant>,
    ) -> io::Result<OpeningLink> {
        let at = socket.display();
        let fail = |what: String| io::Error::other(what);
        // Its kind tells the relay whether anyone listens there.
        crate::perf::perf_mark!("c4.relay.connect", crate::perf::agent());
        #[cfg(unix)]
        let connection = UnixStream::connect(socket);
        #[cfg(windows)]
        let connection = OpeningStream::connect(socket, until, account);
        let mut stream = connection.map_err(|err| cannot_reach(socket, &err))?;
        #[cfg(unix)]
        verify_peer_user(&stream, socket, account.0)?;
        if let Some((framework, expected)) = startup {
            #[cfg(unix)]
            let pid = peer_pid(&stream)?;
            #[cfg(windows)]
            let pid = stream.peer_pid;
            if !expected.lock_matches(framework, pid) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "The daemon at the socket differs from the startup candidate",
                ));
            }
        }
        let installation = installation
            .map(|framework| {
                #[cfg(unix)]
                let pid = peer_pid(&stream)?;
                #[cfg(windows)]
                let pid = stream.peer_pid;
                let holder = startup::daemon_lock(framework)
                    .filter(|holder| holder.0 == pid)
                    .ok_or_else(installation_changed)?;
                Ok::<_, io::Error>((framework, holder))
            })
            .transpose()?;
        #[cfg(unix)]
        if let Some(until) = until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            allow_after_hang_up(&stream, stream.set_write_timeout(Some(left)))?;
        }
        crate::perf::perf_mark!("c4.relay.hello", crate::perf::agent());
        stream.write_all(&hello.to_line()).map_err(|err| {
            fail(format!(
                "Could not initialize the connection to {PRODUCT_NAME} at {at}: {err}"
            ))
        })?;
        let (lines, response) = read_hello_response(&mut stream, socket, until)?;
        crate::perf::perf_mark!("c4.relay.hello_answer", crate::perf::agent());
        if jsonrpc::read(&response)
            != (Message::Response {
                id: b"1",
                error: false,
            })
        {
            let said = String::from_utf8_lossy(&response);
            return Err(fail(format!(
                "{PRODUCT_NAME} at {at} rejected the initial connection request: {}",
                said.trim_end()
            )));
        }
        if let Some((framework, expected)) = startup {
            #[cfg(unix)]
            let pid = peer_pid(&stream)?;
            #[cfg(windows)]
            let pid = stream.peer_pid;
            if !expected.lock_matches(framework, pid) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "The daemon changed during the initial connection request",
                ));
            }
        }
        if let Some((framework, holder)) = installation
            && startup::daemon_lock(framework).as_ref() != Some(&holder)
        {
            return Err(installation_changed());
        }
        #[cfg(unix)]
        if until.is_some() {
            allow_after_hang_up(&stream, stream.set_read_timeout(None))?;
            allow_after_hang_up(&stream, stream.set_write_timeout(None))?;
        }
        if until.is_some_and(|until| Instant::now() >= until) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let request_context = jsonrpc::supports_request_context(&response);
        Ok(OpeningLink {
            stream,
            lines,
            request_context,
        })
    }

    /// Takes the proved link into the original relay loop before any queued MCP work is sent.
    pub(crate) fn attach(
        self,
        startup: Option<(&Path, &Ticket)>,
        #[cfg(windows)] events: &mut Events,
    ) -> io::Result<DaemonLink> {
        if let Some((framework, expected)) = startup {
            #[cfg(unix)]
            let pid = peer_pid(&self.stream)?;
            #[cfg(windows)]
            let pid = self.stream.peer_pid;
            if !expected.lock_matches(framework, pid) || expected.expired() {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "The startup socket no longer belongs to the current candidate",
                ));
            }
        }
        #[cfg(unix)]
        let stream = self.stream;
        #[cfg(windows)]
        let stream = Stream::attach(self.stream, events)?;
        Ok(DaemonLink {
            stream,
            lines: self.lines,
            request_context: self.request_context,
        })
    }
}

fn read_hello_response(
    stream: &mut OpeningStream,
    socket: &Path,
    until: Option<Instant>,
) -> io::Result<(Lines, Vec<u8>)> {
    let at = socket.display();
    let mut lines = Lines::default();
    loop {
        if let Some(line) = lines.next_line() {
            return Ok((lines, line));
        }
        if let Some(until) = until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            #[cfg(unix)]
            allow_after_hang_up(stream, stream.set_read_timeout(Some(left)))?;
        }
        match lines.fill(stream) {
            Ok(0) => {
                return Err(io::Error::other(format!(
                    "{PRODUCT_NAME} at {at} closed before it responded"
                )));
            }
            Ok(_) => {}
            Err(err) => {
                return Err(io::Error::other(format!(
                    "{PRODUCT_NAME} at {at} did not respond: {err}"
                )));
            }
        }
    }
}

impl DaemonLink {
    /// Responds to the daemon's `closing`.
    pub(crate) fn respond_to_closing(&mut self) -> io::Result<()> {
        self.stream.write_all(CLOSING_RESPONSE)
    }
}

/// macOS refuses to change a timeout, with `EINVAL`, once the other end has closed. A read then
/// returns at once, with what that end sent or none, and a write fails, so the read or write says
/// what happened. A refusal for any other reason stays an error.
#[cfg(unix)]
fn allow_after_hang_up(stream: &UnixStream, changed: io::Result<()>) -> io::Result<()> {
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use std::os::fd::AsFd;

    let Err(err) = changed else {
        return Ok(());
    };
    let mut reads = [PollFd::new(stream.as_fd(), PollFlags::POLLIN)];
    let hung_up = err.kind() == io::ErrorKind::InvalidInput
        && poll(&mut reads, PollTimeout::ZERO).is_ok()
        && (reads[0].revents()).is_some_and(|events| events.contains(PollFlags::POLLHUP));
    if hung_up { Ok(()) } else { Err(err) }
}

fn installation_changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "The daemon at the socket does not hold this installation's lock",
    )
}

pub(crate) struct StartReport {
    pub(crate) ticket: Option<Ticket>,
    pub(crate) socket: Option<std::path::PathBuf>,
}

/// The Shell launcher beside this relay.
pub(crate) fn facade_program() -> io::Result<PathBuf> {
    std::env::current_exe()
        .map_err(|err| {
            io::Error::other(format!(
                "Could not locate the facade-mcp program folder: {err}"
            ))
        })
        .map(|program| {
            program.with_file_name(if cfg!(windows) {
                "facade.exe"
            } else {
                "facade"
            })
        })
}

/// Runs the background entry from the relay's own folder and reads its startup report.
pub(crate) fn start_facade(
    program: &Path,
    home: &Path,
    installed: bool,
) -> io::Result<StartReport> {
    let mut command = Command::new(program);
    #[cfg(windows)]
    crate::windows::no_window(&mut command);
    if home.is_absolute() {
        command.env("FACADE_HOME", home);
    }
    if installed {
        command.env("FACADE_STARTUP_SELECT_HOME", "1");
    } else {
        command.env_remove("FACADE_STARTUP_SELECT_HOME");
    }
    let mut child = command
        .args(["daemon", "--detach"])
        .env("FACADE_STARTUP_REPORT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|err| io::Error::other(format!("Could not run {}: {err}", program.display())))?;
    let mut stdout = String::new();
    let read = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("Missing startup output pipe"))?
        .take(16 * 1024 + 1)
        .read_to_string(&mut stdout);
    let status = child.wait().map_err(|err| {
        io::Error::other(format!("Could not wait for {}: {err}", program.display()))
    })?;
    read.map_err(|err| {
        io::Error::other(format!(
            "Could not read the startup response from {}: {err}",
            program.display()
        ))
    })?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "{} daemon --detach failed: {status}",
            program.display()
        )));
    }
    for line in stdout.lines().filter(|line| {
        !line.starts_with("facade-startup-locked ") && !line.starts_with(HOME_KEY_REPORT)
    }) {
        eprintln!("{line}");
    }
    let key = installed
        .then(|| {
            stdout
                .lines()
                .find_map(|line| line.strip_prefix(HOME_KEY_REPORT))
        })
        .flatten();
    let socket = key
        .map(|key| {
            if key.len() != 10
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                return Err(io::Error::other(
                    "Invalid Facade Framework startup home key",
                ));
            }
            Ok(crate::socket::socket_for_key(key))
        })
        .transpose()?;
    Ok(StartReport {
        ticket: Ticket::from_stdout(&stdout),
        socket,
    })
}

#[cfg(unix)]
fn peer_pid(stream: &UnixStream) -> io::Result<u32> {
    use nix::sys::socket::{getsockopt, sockopt};
    #[cfg(target_os = "linux")]
    let pid = getsockopt(stream, sockopt::PeerCredentials)?.pid();
    #[cfg(target_os = "macos")]
    let pid = getsockopt(stream, sockopt::LocalPeerPid)?;
    u32::try_from(pid).map_err(|_| io::Error::other("The daemon socket has no peer process"))
}

fn cannot_reach(socket: &Path, err: &io::Error) -> io::Error {
    io::Error::new(
        err.kind(),
        format!(
            "Could not reach {PRODUCT_NAME} at {}: {err}",
            socket.display()
        ),
    )
}

/// The relay may send its hello only to a process running as `account`, its own user.
#[cfg(unix)]
fn verify_peer_user(stream: &UnixStream, socket: &Path, account: Uid) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    let user = {
        use nix::sys::socket::{getsockopt, sockopt::PeerCredentials};
        getsockopt(stream, PeerCredentials).map(|peer| Uid::from_raw(peer.uid()))
    };
    #[cfg(not(target_os = "linux"))]
    let user = nix::unistd::getpeereid(stream).map(|(user, _group)| user);
    let at = socket.display();
    let user = user.map_err(|err| {
        io::Error::other(format!(
            "Could not identify the owner of {PRODUCT_NAME} at {at}: {err}"
        ))
    })?;
    if user != account {
        return Err(io::Error::other(format!(
            "The {PRODUCT_NAME} instance at {at} belongs to another user account"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::RelayHelloParams;

    /// SEC-15: the relay says nothing, not even its hello with the CLI's environment, to a daemon
    /// end that runs as another user. Naming another user as the relay's makes the test's own
    /// listener another user's.
    #[cfg(unix)]
    #[test]
    fn sec_15_the_relay_says_nothing_to_another_user_s_daemon() -> std::io::Result<()> {
        use std::io::{self, BufRead, BufReader};
        use std::os::unix::net::UnixListener;
        use std::path::PathBuf;
        use std::time::{Duration, Instant};

        use nix::unistd::Uid;

        use super::{Account, OpeningLink};

        struct Folder(PathBuf);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        // A short path: a socket's must stay within 103 bytes.
        let folder = std::env::temp_dir().join(format!("facade-relay-{}", std::process::id()));
        let folder = Folder(folder);
        let _ = std::fs::remove_dir_all(&folder.0);
        std::fs::create_dir(&folder.0)?;
        let socket = folder.0.join("d");
        let listener = UnixListener::bind(&socket)?;
        // The daemon end's first line, or all it heard before the relay closed the connection.
        // The relay's deadline bounds the wait.
        let heard = || -> io::Result<Vec<u8>> {
            let (stream, _) = listener.accept()?;
            let mut line = Vec::new();
            BufReader::new(stream).read_until(b'\n', &mut line)?;
            Ok(line)
        };
        let hello = RelayHelloParams {
            args: vec!["--guest".into(), "codex".into()],
            env: vec![("FACADE_TEST_VALUE".into(), "kept".into())],
            cwd: None,
            reconnect: false,
        };
        let own = Uid::current();
        let other = Uid::from_raw(own.as_raw().wrapping_add(1));
        for (account, admitted) in [(Account(own), true), (Account(other), false)] {
            let until = Some(Instant::now() + Duration::from_secs(10));
            let (said, opened) = std::thread::scope(|scope| {
                let daemon = scope.spawn(heard);
                let opened = OpeningLink::open_as(&account, &socket, &hello, None, None, until);
                (daemon.join(), opened)
            });
            let said = said.map_err(|_| io::Error::other("the daemon end panicked"))??;
            let Err(refused) = opened else {
                panic!("the test's daemon end sends no response, so no link opens");
            };
            let (said, refused) = (String::from_utf8_lossy(&said), refused.to_string());
            if admitted {
                assert_eq!(said, String::from_utf8_lossy(&hello.to_line()));
                assert_eq!(
                    refused,
                    format!(
                        "Facade Framework at {} closed before it responded",
                        socket.display()
                    )
                );
            } else {
                assert_eq!(said, "", "the relay spoke to another user's daemon");
                assert_eq!(
                    refused,
                    format!(
                        "The Facade Framework instance at {} belongs to another user account",
                        socket.display()
                    )
                );
            }
        }
        Ok(())
    }

    /// macOS refuses to set a timeout once the daemon end has closed: the relay still reads what
    /// that end sent, and else says that it closed.
    #[cfg(unix)]
    #[test]
    fn the_relay_reads_what_a_closed_daemon_end_sent() -> std::io::Result<()> {
        use std::io::{self, Write};
        use std::os::unix::net::UnixStream;
        use std::path::Path;
        use std::time::{Duration, Instant};

        use super::read_hello_response;

        let socket = Path::new("d");
        let until = Some(Instant::now() + Duration::from_secs(10));

        let (mut relay, daemon) = UnixStream::pair()?;
        drop(daemon);
        let Err(closed) = read_hello_response(&mut relay, socket, until) else {
            panic!("the daemon end sent nothing");
        };
        assert_eq!(
            closed.to_string(),
            "Facade Framework at d closed before it responded"
        );

        let answer: &[u8] = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}";
        let (mut relay, mut daemon) = UnixStream::pair()?;
        daemon.write_all(answer)?;
        daemon.write_all(b"\n")?;
        drop(daemon);
        let (_, line) = read_hello_response(&mut relay, socket, until)?;
        assert_eq!(line.trim_ascii_end(), answer);
        super::allow_after_hang_up(&relay, relay.set_read_timeout(None))?;
        super::allow_after_hang_up(&relay, relay.set_write_timeout(None))?;

        // A refusal while the daemon end is open stays an error.
        let (relay, _daemon) = UnixStream::pair()?;
        let refused = io::Error::from(io::ErrorKind::InvalidInput);
        assert!(super::allow_after_hang_up(&relay, Err(refused)).is_err());
        Ok(())
    }

    #[test]
    fn a_relay_sends_the_v1_hello_and_reconnect_frames() {
        let mut hello = RelayHelloParams {
            args: vec!["--guest".into(), "codex".into()],
            env: vec![("FACADE_TEST_VALUE".into(), "line\n\"quoted\" ☃".into())],
            cwd: Some("/work folder".into()),
            reconnect: false,
        };
        let mut frames = hello.to_line();
        hello.cwd = None;
        hello.reconnect = true;
        frames.extend(hello.to_line());
        let expected = include_str!("../tests/fixtures/relay-hello.jsonl").replace("\r\n", "\n");
        assert_eq!(frames.as_slice(), expected.as_bytes());
    }
}
