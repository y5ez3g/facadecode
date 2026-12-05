//! The flower driver's last-resort stop on Windows (ENG-25). Creation time is checked on the
//! handle that will terminate the process; its original observation still records the exit.

use std::io;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};

use facade_base::unix_process::ProcessObservation;
use windows_sys::Win32::Foundation::{FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

pub(super) fn force(watch: &ProcessObservation) -> io::Result<bool> {
    if watch.ended()? == Some(true) {
        return Ok(false);
    }
    let result = open(watch.identity().pid)
        .and_then(|process| terminate_same(process.as_handle(), &watch.identity().birth));
    match result {
        Err(_) if watch.ended()? == Some(true) => Ok(false),
        result => result,
    }
}

fn open(pid: u32) -> io::Result<OwnedHandle> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
    // SAFETY: OpenProcess returns a new, noninheritable handle or null.
    let raw = unsafe { OpenProcess(access, 0, pid) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: this newly acquired handle has no other owner.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn terminate_same(process: BorrowedHandle<'_>, expected_birth: &str) -> io::Result<bool> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: this handle grants query access and the four FILETIME outputs are writable.
    if unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // The same representation as base's Windows ProcessIdentity: decimal FILETIME ticks.
    let birth = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    if birth.to_string() != expected_birth {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the termination handle's creation time differs from the recorded birth",
        ));
    }
    if ended(process)? {
        return Ok(false);
    }
    // SAFETY: this exact handle has just proved the recorded birth and grants terminate access.
    if unsafe { TerminateProcess(process.as_raw_handle(), 0) } == 0 {
        let error = io::Error::last_os_error();
        return if ended(process)? {
            Ok(false)
        } else {
            Err(error)
        };
    }
    Ok(true)
}

fn ended(process: BorrowedHandle<'_>) -> io::Result<bool> {
    // SAFETY: process grants synchronize access and stays open throughout this zero-time wait.
    match unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Child;
    use std::time::Duration;

    use facade_base::unix_process::Observed;
    use facade_scenarios::{TestHome, process_identity, test_binaries};

    struct Worker(Child);

    impl Worker {
        fn start(home: &TestHome) -> Self {
            Self(
                home.command(&test_binaries().fakecli)
                    .env("FAKECLI_SLEEPER", "1")
                    .spawn()
                    .unwrap(),
            )
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn eng_25_the_termination_handle_checks_birth_and_the_original_observation_sees_exit() {
        let home = TestHome::new("flower-force");
        let mut worker = Worker::start(&home);
        let mut control = Worker::start(&home);
        let identity = process_identity(worker.0.id() as i32);
        let Observed::Watching(watch) = ProcessObservation::open(&identity).unwrap() else {
            panic!("the worker is running")
        };
        let control_identity = process_identity(control.0.id() as i32);
        let handle = open(control_identity.pid).unwrap();
        let wrong_birth = format!("{}0", control_identity.birth);
        let error = terminate_same(handle.as_handle(), &wrong_birth).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(control.0.try_wait().unwrap().is_none());

        assert!(force(&watch).unwrap());
        assert!(watch.wait(Duration::from_secs(5)).unwrap());
        worker.0.wait().unwrap();
        assert!(
            !force(&watch).unwrap(),
            "an ended process was not forced again"
        );
        assert!(control.0.try_wait().unwrap().is_none());
    }
}
