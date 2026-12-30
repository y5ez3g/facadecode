//! A PTY master.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};

use nix::fcntl::{FcntlArg, OFlag};
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

use super::WriteObservation;

/// The PTY master.
#[derive(Debug)]
pub(super) struct Master(OwnedFd);

impl Master {
    pub(super) fn try_clone(&self) -> io::Result<Master> {
        self.0.try_clone().map(Master)
    }

    pub(super) fn let_go_before_stop(&mut self) {}

    pub(super) fn size(&self) -> Option<(u16, u16)> {
        size_of_terminal(self.0.as_fd())
    }
}

impl From<OwnedFd> for Master {
    fn from(master: OwnedFd) -> Master {
        Master(master)
    }
}

impl From<Master> for OwnedFd {
    fn from(master: Master) -> OwnedFd {
        master.0
    }
}

impl AsFd for Master {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// The size of the terminal `fd`, where it has one.
fn size_of_terminal(fd: BorrowedFd<'_>) -> Option<(u16, u16)> {
    let mut dimensions = nix::pty::Winsize::default();
    nix::ioctl_read_bad!(read_size, libc::TIOCGWINSZ, nix::pty::Winsize);
    // SAFETY: fd stays open during the call and dimensions is writable winsize storage.
    unsafe { read_size(fd.as_raw_fd(), &mut dimensions) }.ok()?;
    match (dimensions.ws_col, dimensions.ws_row) {
        (0, _) | (_, 0) => None,
        size => Some(size),
    }
}

/// Sets the size of the terminal `fd`.
fn set_size_of_terminal(fd: BorrowedFd<'_>, cols: u16, rows: u16) -> io::Result<()> {
    let dimensions = nix::pty::Winsize {
        ws_col: cols,
        ws_row: rows,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    nix::ioctl_write_ptr_bad!(resize, libc::TIOCSWINSZ, nix::pty::Winsize);
    // SAFETY: dimensions is a live winsize and fd stays open during the call.
    unsafe { resize(fd.as_raw_fd(), &dimensions) }?;
    Ok(())
}

/// How long a write waits after the terminal took nothing before it tries again.
const FULL_WAIT: std::time::Duration = std::time::Duration::from_millis(5);

/// A copy of the master's descriptor, nonblocking, on tokio's reactor.
pub(super) struct Io(AsyncFd<File>);

/// A master reads EIO once the CLI's side closed: that is the end of its output.
fn end_of_output(read: io::Result<usize>) -> io::Result<usize> {
    match read {
        Err(error) if is_end(&error) => Ok(0),
        read => read,
    }
}

fn is_end(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::EIO)
}

impl Io {
    pub(super) fn new(master: &Master) -> io::Result<Io> {
        let file = File::from(master.0.try_clone()?);
        nix::fcntl::fcntl(&file, FcntlArg::F_SETFL(OFlag::O_NONBLOCK))?;
        let interest = Interest::READABLE | Interest::WRITABLE;
        // SAFETY: the File is owned by the AsyncFd, so it stays open, and the same descriptor, for
        // as long as it is registered.
        let registered = unsafe { AsyncFd::register_with_interest(file, interest) };
        registered.map(Io).map_err(io::Error::from)
    }

    pub(super) async fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let mut ready = self.0.readable().await?;
            match ready.try_io(|file| end_of_output(file.get_ref().read(buf))) {
                Ok(read) => return read,
                Err(_would_block) => continue,
            }
        }
    }

    pub(super) fn try_read(&self, buf: &mut [u8]) -> io::Result<usize> {
        end_of_output(self.0.get_ref().read(buf))
    }

    pub(super) fn queued_output_bytes(&self) -> io::Result<usize> {
        let mut fds = [PollFd::new(self.0.get_ref().as_fd(), PollFlags::POLLIN)];
        let ready = poll(&mut fds, PollTimeout::ZERO)?;
        if fds[0]
            .revents()
            .is_some_and(|flags| flags.contains(PollFlags::POLLHUP))
        {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        // Darwin's output queue can also contain flow-stopped bytes.
        if cfg!(target_os = "macos") && ready == 0 {
            return Ok(0);
        }
        self.output_byte_count()
    }

    fn output_byte_count(&self) -> io::Result<usize> {
        let mut bytes: libc::c_int = 0;
        // The Darwin PTY master reads the tty output queue. FIONREAD measures the CLI's input.
        #[cfg(target_os = "macos")]
        nix::ioctl_read_bad!(queued, libc::TIOCOUTQ, libc::c_int);
        #[cfg(not(target_os = "macos"))]
        nix::ioctl_read_bad!(queued, libc::FIONREAD, libc::c_int);
        // SAFETY: the descriptor stays open and bytes is writable count storage.
        unsafe { queued(self.0.get_ref().as_raw_fd(), &mut bytes) }.map_err(|error| {
            let error = io::Error::from(error);
            if is_end(&error) {
                io::ErrorKind::UnexpectedEof.into()
            } else {
                error
            }
        })?;
        usize::try_from(bytes).map_err(|_| io::Error::other("invalid queued terminal byte count"))
    }

    pub(super) async fn stop_reading(&mut self) -> io::Result<()> {
        Ok(())
    }

    pub(super) async fn write(
        &self,
        bytes: &[u8],
        check: Option<WriteObservation<'_>>,
    ) -> io::Result<Option<usize>> {
        loop {
            let mut ready = self.0.writable().await?;
            let attempt = |file: &AsyncFd<File>| {
                let before = check.and_then(|_| self.output_byte_count().ok());
                if check.is_some_and(|check| !check.permits(before)) {
                    return Ok(None);
                }
                let n = file.get_ref().write(bytes)?;
                if n > 0
                    && let Some(check) = check
                {
                    check.issued(before);
                }
                Ok(Some(n))
            };
            match ready.try_io(attempt) {
                Ok(written) => return written,
                // A full PTY master can go on reporting writable while a write would block, as
                // Linux 7.0's does: wait a moment before trying again rather than spin.
                Err(_would_block) => tokio::time::sleep(FULL_WAIT).await,
            }
        }
    }

    pub(super) fn set_size(&self, _master: &Master, cols: u16, rows: u16) {
        let _ = set_size_of_terminal(self.0.get_ref().as_fd(), cols, rows);
    }
}

/// A PTY whose sides are closed on exec from the moment they open, so that no child process
/// another test starts meanwhile holds one and keeps the terminal open.
#[cfg(any(test, feature = "test-support"))]
pub(super) fn test_terminal(cols: u16, rows: u16) -> io::Result<(Master, TestCli)> {
    // ptsname names the CLI side in a buffer of its own, which a call on another thread could
    // overwrite meanwhile.
    static NAMING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let master = nix::pty::posix_openpt(OFlag::O_RDWR | OFlag::O_NOCTTY | OFlag::O_CLOEXEC)?;
    nix::pty::grantpt(&master)?;
    nix::pty::unlockpt(&master)?;
    let name = {
        let _naming = NAMING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: the name is copied out of ptsname's buffer before another call, which the lock
        // keeps out.
        unsafe { nix::pty::ptsname(&master) }?
    };
    let cli = nix::fcntl::open(
        name.as_str(),
        OFlag::O_RDWR | OFlag::O_NOCTTY | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    )?;
    set_size_of_terminal(cli.as_fd(), cols, rows)?;
    // Raw, as a CLI sets its terminal: bytes pass as they are, without waiting for a newline,
    // echoing or turning \r into \n.
    let mut modes = nix::sys::termios::tcgetattr(&cli)?;
    nix::sys::termios::cfmakeraw(&mut modes);
    nix::sys::termios::tcsetattr(&cli, nix::sys::termios::SetArg::TCSANOW, &modes)?;
    let master = OwnedFd::from(master);
    Ok((Master(master), TestCli(File::from(cli))))
}

/// The CLI side of a test PTY.
#[cfg(any(test, feature = "test-support"))]
pub(super) struct TestCli(File);

#[cfg(any(test, feature = "test-support"))]
impl TestCli {
    pub(super) fn try_clone(&self) -> io::Result<TestCli> {
        self.0.try_clone().map(TestCli)
    }

    pub(super) fn read_input(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }

    pub(super) fn write_output(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(bytes)
    }

    pub(super) fn size(&self) -> (u16, u16) {
        size_of_terminal(self.0.as_fd()).unwrap_or((0, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;
    use std::time::Duration;

    #[tokio::test]
    async fn the_master_counts_cli_output_with_other_input_pending() {
        let (master, mut cli) = test_terminal(80, 24).unwrap();
        let io = Io::new(&master).unwrap();
        assert_eq!(io.write(b"x", None).await.unwrap(), Some(1));
        let mut fds = [PollFd::new(cli.0.as_fd(), PollFlags::POLLIN)];
        assert_eq!(poll(&mut fds, PollTimeout::from(5_000_u16)).unwrap(), 1);
        assert!(fds[0].revents().unwrap().contains(PollFlags::POLLIN));
        assert_eq!(io.queued_output_bytes().unwrap(), 0);

        let output = b"the CLI frame";
        cli.write_output(output).unwrap();
        let _readable = tokio::time::timeout(Duration::from_secs(5), io.0.readable())
            .await
            .expect("the frame is readable at the PTY master")
            .unwrap();
        assert_eq!(io.queued_output_bytes().unwrap(), output.len());

        let prefix = OnceLock::new();
        assert_eq!(
            io.write(b"\r", Some(WriteObservation::Prefix(&prefix)))
                .await
                .unwrap(),
            Some(1)
        );
        assert_eq!(prefix.into_inner(), Some(Some(output.len())));
    }
}
