//! Connects a client to the keeper or the daemon over a Unix socket or, on Windows, a named pipe.

#[cfg(windows)]
mod windows;

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(windows)]
pub use windows::ClientSocket;

/// A blocking client's end of a socket. On Unix it is the standard library's `UnixStream`. On
/// Windows it is a named pipe's client end with the same methods, which checks that the server
/// runs as this user before `connect` returns.
#[cfg(unix)]
pub type ClientSocket = std::os::unix::net::UnixStream;

/// Opens the client's socket within the deadline. A busy endpoint can be retried by the caller.
pub fn connect_client_until(path: &Path, until: Instant) -> io::Result<ClientSocket> {
    connect_time_left(until)?;
    #[cfg(unix)]
    let socket = connect_unix_client_until(path, until)?;
    #[cfg(windows)]
    let socket = ClientSocket::try_connect(path)?;
    connect_time_left(until)?;
    Ok(socket)
}

fn connect_time_left(until: Instant) -> io::Result<Duration> {
    let remaining = until.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(remaining)
}

#[cfg(unix)]
fn connect_unix_client_until(path: &Path, until: Instant) -> io::Result<ClientSocket> {
    use std::os::fd::{AsFd, AsRawFd, FromRawFd, IntoRawFd};

    use nix::errno::Errno;
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use nix::sys::socket::{UnixAddr, connect, getsockopt, sockopt::SocketError};

    let addr = UnixAddr::new(path)?;
    let socket = {
        #[cfg(target_os = "macos")]
        let _forks = loop {
            connect_time_left(until)?;
            match crate::platform::process::FORK_LOCK.try_lock() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    let remaining = connect_time_left(until)?;
                    std::thread::sleep(remaining.min(Duration::from_millis(1)));
                }
            }
        };
        tokio::net::UnixSocket::new_stream()?
    };
    connect_time_left(until)?;
    match connect(socket.as_raw_fd(), &addr) {
        Ok(()) => {}
        Err(Errno::EINPROGRESS) => {
            let mut fds = [PollFd::new(socket.as_fd(), PollFlags::POLLOUT)];
            loop {
                let remaining = connect_time_left(until)?;
                let millis = remaining.as_nanos().div_ceil(1_000_000);
                let timeout = PollTimeout::try_from(millis).unwrap_or(PollTimeout::MAX);
                match poll(&mut fds, timeout) {
                    Ok(0) | Err(Errno::EINTR) => continue,
                    Ok(_) => break,
                    Err(error) => return Err(error.into()),
                }
            }
            connect_time_left(until)?;
            let error = getsockopt(&socket, SocketError)?;
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
        }
        Err(error) => return Err(error.into()),
    }
    // SAFETY: into_raw_fd transfers ownership of the connected stream descriptor.
    let stream = unsafe { ClientSocket::from_raw_fd(socket.into_raw_fd()) };
    stream.set_nonblocking(false)?;
    Ok(stream)
}

/// Clears the timeouts shared by the client's read and write handles.
pub fn clear_client_timeouts(socket: &ClientSocket) -> io::Result<()> {
    allow_timeout_on_hangup(socket, socket.set_read_timeout(None)).and(allow_timeout_on_hangup(
        socket,
        socket.set_write_timeout(None),
    ))
}

/// macOS can reject a timeout change with EINVAL after the peer closes. A read-side hangup
/// confirms that any remaining bytes can be read without waiting for the peer.
pub fn allow_timeout_on_hangup(socket: &ClientSocket, changed: io::Result<()>) -> io::Result<()> {
    #[cfg(unix)]
    if changed
        .as_ref()
        .is_err_and(|error| error.raw_os_error() == Some(libc::EINVAL))
    {
        use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
        use std::os::fd::AsFd;

        let mut reads = [PollFd::new(socket.as_fd(), PollFlags::POLLIN)];
        if poll(&mut reads, PollTimeout::ZERO).is_ok()
            && reads[0]
                .revents()
                .is_some_and(|events| events.contains(PollFlags::POLLHUP))
        {
            return Ok(());
        }
    }
    #[cfg(windows)]
    let _ = socket;
    changed
}

/// Signals EOF to the peer on Unix while keeping the read side open.
/// Windows named pipes have no half-close, so their readers stay connected.
pub fn shutdown_write_if_supported(socket: &ClientSocket) -> io::Result<()> {
    #[cfg(unix)]
    return socket.shutdown(std::net::Shutdown::Write);
    #[cfg(windows)]
    {
        let _ = socket;
        Ok(())
    }
}

/// Whether `error` says the other end of a connection went away, by a raw code that the standard
/// library gives no kind of its own: `EIO` on Unix; `ERROR_BROKEN_PIPE`, `ERROR_NO_DATA` and
/// `ERROR_PIPE_NOT_CONNECTED` on Windows.
pub fn is_connection_lost(error: &io::Error) -> bool {
    #[cfg(unix)]
    return error.raw_os_error() == Some(libc::EIO);
    #[cfg(windows)]
    windows::is_connection_lost(error)
}
