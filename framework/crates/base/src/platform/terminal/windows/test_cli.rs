//! A terminal whose CLI side a unit test plays.

use std::io;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND,
    ReadFile, WriteFile,
};
use windows_sys::Win32::System::JobObjects::CreateJobObjectW;
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
};

use super::{CHUNK_BYTES, Master, is_end, lock};

/// A test terminal: three pipes whose server ends are the CLI's, synchronous, and whose client
/// ends are Facade Framework's, overlapped, as a pseudo console's are, and a job.
pub(in crate::platform::terminal) fn test_terminal(
    cols: u16,
    rows: u16,
) -> io::Result<(Master, TestCli)> {
    let name = format!(
        r"\\.\pipe\facade-test-terminal-{}-{:016x}",
        std::process::id(),
        crate::platform::system::random_u64()
    );
    let (cli_input, input) = pipe(&format!("{name}-input"), PIPE_ACCESS_INBOUND, GENERIC_WRITE)?;
    let (cli_output, output) = pipe(
        &format!("{name}-output"),
        PIPE_ACCESS_OUTBOUND,
        GENERIC_READ,
    )?;
    let (cli_signal, signal) = pipe(
        &format!("{name}-signal"),
        PIPE_ACCESS_INBOUND,
        GENERIC_WRITE,
    )?;
    // SAFETY: a new unnamed job, or null.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: job is a handle the call just returned and nothing else owns.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let master = Master::from_handles(input, output, Some(signal), job);
    let cli = TestCli {
        input: cli_input,
        output: cli_output,
        signal: cli_signal,
        size: Arc::new(Mutex::new((cols, rows))),
    };
    Ok((master, cli))
}

/// A named pipe `name`: its server end with `server_access`, and its client end opened overlapped
/// with `client_access`.
fn pipe(
    name: &str,
    server_access: u32,
    client_access: u32,
) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT;
    let bytes = CHUNK_BYTES as u32;
    // SAFETY: wide is a NUL-terminated name; the call returns a new handle or INVALID_HANDLE_VALUE.
    let server = unsafe {
        CreateNamedPipeW(
            wide.as_ptr(),
            server_access,
            mode,
            1,
            bytes,
            bytes,
            0,
            std::ptr::null(),
        )
    };
    let server = owned(server)?;
    // SAFETY: as above.
    let client = unsafe {
        CreateFileW(
            wide.as_ptr(),
            client_access,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        )
    };
    Ok((server, owned(client)?))
}

fn owned(raw: HANDLE) -> io::Result<OwnedHandle> {
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: raw is a handle a call just returned and nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

/// The CLI side of a test terminal's pipes.
pub(in crate::platform::terminal) struct TestCli {
    input: OwnedHandle,
    output: OwnedHandle,
    signal: OwnedHandle,
    /// Shared by every copy, as each may read the signal pipe.
    size: Arc<Mutex<(u16, u16)>>,
}

impl TestCli {
    /// Another end of the same CLI side.
    pub(in crate::platform::terminal) fn try_clone(&self) -> io::Result<TestCli> {
        Ok(TestCli {
            input: self.input.try_clone()?,
            output: self.output.try_clone()?,
            signal: self.signal.try_clone()?,
            size: Arc::clone(&self.size),
        })
    }

    pub(in crate::platform::terminal) fn read_input(
        &mut self,
        buf: &mut [u8],
    ) -> io::Result<usize> {
        match read_now(self.input.as_handle(), buf) {
            Err(error) if is_end(&error) => Ok(0),
            read => read,
        }
    }

    pub(in crate::platform::terminal) fn write_output(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut left = bytes;
        while !left.is_empty() {
            let mut written = 0u32;
            let length = u32::try_from(left.len()).unwrap_or(u32::MAX);
            // SAFETY: the handle is open and synchronous; left is readable for length bytes.
            let done = unsafe {
                WriteFile(
                    self.output.as_raw_handle(),
                    left.as_ptr(),
                    length,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if done == 0 {
                return Err(io::Error::last_os_error());
            }
            left = &left[written as usize..];
        }
        Ok(())
    }

    /// The last resize packet on the signal pipe, or the size the terminal was made with.
    pub(in crate::platform::terminal) fn size(&self) -> (u16, u16) {
        let mut waiting = 0u32;
        // SAFETY: the handle is open; only the count of bytes waiting is asked for.
        let peeked = unsafe {
            PeekNamedPipe(
                self.signal.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut waiting,
                std::ptr::null_mut(),
            )
        };
        let whole = (waiting as usize / 6) * 6;
        if peeked != 0 && whole > 0 {
            let mut packets = vec![0u8; whole];
            if read_now(self.signal.as_handle(), &mut packets).ok() == Some(whole) {
                let last = &packets[whole - 6..];
                let value = |at: usize| u16::from_le_bytes([last[at], last[at + 1]]);
                *lock(&self.size) = (value(2), value(4));
            }
        }
        *lock(&self.size)
    }
}

/// One synchronous read of `file`.
fn read_now(file: BorrowedHandle<'_>, buf: &mut [u8]) -> io::Result<usize> {
    let mut read = 0u32;
    let length = u32::try_from(buf.len()).unwrap_or(u32::MAX);
    // SAFETY: the handle is open and synchronous; buf is writable for length bytes.
    let done = unsafe {
        ReadFile(
            file.as_raw_handle(),
            buf.as_mut_ptr(),
            length,
            &mut read,
            std::ptr::null_mut(),
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(read as usize)
}
