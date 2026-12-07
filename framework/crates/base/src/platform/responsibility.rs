//! Which program answers to macOS for a process's access to protected folders, such as Desktop.
//! macOS records a responsible process for each process and passes it on at every start, then
//! judges and remembers folder access by that process's program. The keeper is started as its own
//! responsible process, so the daemon and every CLI it starts answer to it, whatever started
//! Facade Framework (START-66).
//!
//! macOS offers this only as the private `responsibility_spawnattrs_setdisclaim`, which Chromium
//! and Electron also call. launchd jobs are their own responsible process too, but they get neither
//! the starter's descriptors nor its environment, which the startup handshake needs. Both calls
//! here are looked up when used. Where macOS lacks either, the keeper starts as in 0.0.4 and its
//! log says so; a start that macOS did not make responsible for itself fails with an error rather
//! than passing on the starter's responsibility unnoticed.

use std::ffi::{CStr, CString, OsString, c_char, c_int, c_void};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

type SetDisclaim = unsafe extern "C" fn(*mut libc::posix_spawnattr_t, c_int) -> c_int;
type ResponsibleFor = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;

const SET_DISCLAIM: &CStr = c"responsibility_spawnattrs_setdisclaim";
const RESPONSIBLE_FOR: &CStr = c"responsibility_get_pid_responsible_for_pid";
/// The test point where a debug build acts as if macOS lacked both calls.
const MISSING_FOR_TEST: &str = "macos-responsibility-missing";

/// The start error where macOS does not report a started keeper as responsible for itself
/// (START-66): the cause, then what to do.
const NOT_OWN: &str = "Facade Framework could not verify that the keeper can request folder access \
                       for itself on macOS. Startup was stopped.\n  Tip: Please update Facade \
                       Framework. If you already have the latest version, report this error to \
                       the Facade Framework maintainers and include your macOS version.";

/// The warning in the keeper's log where macOS lacks either call and the keeper starts as in 0.0.4
/// (START-66). Text pending approval.
pub const MISSING: &str = "macOS did not offer the call that lets the keeper request folder access \
                           for itself, so the keeper was started as in Facade Framework 0.0.4: \
                           macOS judges folder access, such as to Desktop, by the program that \
                           started Facade Framework.";

/// macOS's private calls that start a program as its own responsible process and report which
/// process is responsible for another (START-66).
#[derive(Clone, Copy)]
pub struct Interface {
    set_disclaim: SetDisclaim,
    responsible_for: ResponsibleFor,
}

impl Interface {
    /// Both calls, or None where this macOS lacks either. A debug build lacks them where
    /// `FACADE_TEST_GATES` lists `macos-responsibility-missing`.
    pub fn find() -> Option<Interface> {
        if super::service::listed_for_test(MISSING_FOR_TEST) {
            return None;
        }
        Interface::from(lookup)
    }

    fn from(symbol: impl Fn(&CStr) -> Option<*mut c_void>) -> Option<Interface> {
        let set_disclaim = symbol(SET_DISCLAIM)?;
        let responsible_for = symbol(RESPONSIBLE_FOR)?;
        // SAFETY: libSystem defines these symbols as `int (posix_spawnattr_t *, int)` and
        // `pid_t (pid_t)`.
        unsafe {
            Some(Interface {
                set_disclaim: std::mem::transmute::<*mut c_void, SetDisclaim>(set_disclaim),
                responsible_for: std::mem::transmute::<*mut c_void, ResponsibleFor>(
                    responsible_for,
                ),
            })
        }
    }

    /// The process macOS holds responsible for `pid`, or None where macOS does not say.
    pub fn responsible_for(self, pid: u32) -> Option<u32> {
        // SAFETY: the call only reads the kernel's record of the process.
        let responsible = unsafe { (self.responsible_for)(pid as libc::pid_t) };
        u32::try_from(responsible).ok().filter(|&found| found > 0)
    }

    /// Fails unless macOS holds the keeper `child`, which this process started and has not waited
    /// for, responsible for itself. A keeper that has ended already passes: macOS no longer says
    /// who was responsible for it, and its start fails on its own.
    pub fn check_own(self, child: u32) -> anyhow::Result<()> {
        match self.responsible_for(child) {
            Some(found) if found == child => Ok(()),
            None if ended(child) => Ok(()),
            _ => anyhow::bail!(NOT_OWN),
        }
    }
}

/// The process macOS holds responsible for `pid`, or None where macOS lacks the calls or does not
/// say.
pub fn responsible_for(pid: u32) -> Option<u32> {
    Interface::find()?.responsible_for(pid)
}

/// Whether `child`, which this process started, has ended. It is left to be waited for.
fn ended(child: u32) -> bool {
    // SAFETY: an all-zero siginfo_t is valid, and waitid only fills it in.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: WNOWAIT leaves the child to be waited for, and WNOHANG returns at once.
    let peeked = unsafe {
        libc::waitid(
            libc::P_PID,
            child as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    peeked == 0 && info.si_pid == child as libc::pid_t
}

/// A start prepared before fork that makes the started program responsible for itself. The forked
/// child calls [`OwnStart::exec`] in place of exec, with the same program, arguments and
/// environment.
pub struct OwnStart {
    program: CString,
    _args: Vec<CString>,
    argv: Vec<*mut c_char>,
    _env: Vec<CString>,
    envp: Vec<*mut c_char>,
    attributes: libc::posix_spawnattr_t,
}

// SAFETY: the pointers refer to strings and attributes this value owns, which nothing changes after
// `new`; only a forked child reads them.
unsafe impl Send for OwnStart {}
// SAFETY: as for Send; `exec` only reads.
unsafe impl Sync for OwnStart {}

impl OwnStart {
    /// Prepares `program` with `args` after its own name and exactly the environment `env`.
    pub fn new(
        interface: Interface,
        program: &Path,
        args: &[OsString],
        env: &[(OsString, OsString)],
    ) -> io::Result<Self> {
        let program = c_string(program.as_os_str().as_bytes())?;
        let mut owned_args = vec![program.clone()];
        for arg in args {
            owned_args.push(c_string(arg.as_bytes())?);
        }
        let mut owned_env = Vec::with_capacity(env.len());
        for (name, value) in env {
            let mut entry = name.as_bytes().to_vec();
            entry.push(b'=');
            entry.extend_from_slice(value.as_bytes());
            owned_env.push(c_string(&entry)?);
        }
        let mut start = OwnStart {
            program,
            argv: pointers(&owned_args),
            _args: owned_args,
            envp: pointers(&owned_env),
            _env: owned_env,
            attributes: std::ptr::null_mut(),
        };
        // SAFETY: init allocates the attributes that Drop destroys; a failed init leaves them null,
        // which destroy accepts.
        spawn_result(unsafe { libc::posix_spawnattr_init(&mut start.attributes) })?;
        // SAFETY: the attributes are initialized.
        spawn_result(unsafe {
            libc::posix_spawnattr_setflags(&mut start.attributes, libc::POSIX_SPAWN_SETEXEC as _)
        })?;
        // SAFETY: the attributes are initialized; 1 asks for the program to be its own responsible.
        spawn_result(unsafe { (interface.set_disclaim)(&mut start.attributes, 1) })?;
        Ok(start)
    }

    /// Replaces the calling process with the prepared program, responsible for itself, and returns
    /// only the error of a failed exec. Called in a forked child: posix_spawn only hands the values
    /// prepared in `new` to the kernel, with no allocation or lock.
    pub fn exec(&self) -> io::Error {
        // SAFETY: every pointer refers to a value this start owns; the argument and environment
        // arrays end with a null pointer.
        let code = unsafe {
            libc::posix_spawn(
                std::ptr::null_mut(),
                self.program.as_ptr(),
                std::ptr::null(),
                &self.attributes,
                self.argv.as_ptr(),
                self.envp.as_ptr(),
            )
        };
        io::Error::from_raw_os_error(if code == 0 { libc::EINVAL } else { code })
    }
}

impl Drop for OwnStart {
    fn drop(&mut self) {
        if !self.attributes.is_null() {
            // SAFETY: the attributes were initialized by `new` and are destroyed once.
            unsafe { libc::posix_spawnattr_destroy(&mut self.attributes) };
        }
    }
}

fn lookup(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: dlsym only reads the symbol tables of the loaded images.
    let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!symbol.is_null()).then_some(symbol)
}

fn c_string(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes).map_err(|_| {
        io::Error::other(
            "The program path, an argument, or an environment variable contains a NUL character",
        )
    })
}

fn pointers(strings: &[CString]) -> Vec<*mut c_char> {
    strings
        .iter()
        .map(|string| string.as_ptr().cast_mut())
        .chain(std::iter::once(std::ptr::null_mut()))
        .collect()
}

fn spawn_result(code: c_int) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// START-66: a program started through `OwnStart` answers for itself, not to its starter.
    #[test]
    fn a_program_started_this_way_is_responsible_for_itself() {
        let shell = Path::new("/bin/sh");
        let env = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
        let args = [OsString::from("-c"), OsString::from("sleep 5")];
        let interface = Interface::find().expect("the calls exist on this macOS");
        let start = OwnStart::new(interface, shell, &args, &env).expect("the start is prepared");
        let mut command = Command::new(shell);
        // SAFETY: OwnStart::exec is async-signal-safe.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, move || Err(start.exec()));
        }
        let mut child = command.spawn().expect("the start runs");
        let pid = child.id();
        let checked = interface.check_own(pid);
        let _ = child.kill();
        let _ = child.wait();
        checked.expect("the started program is its own responsible process");
    }

    /// START-66: a program started as usual answers to its starter's responsible process, which
    /// the check refuses; one that has ended passes, and stays to be waited for.
    #[test]
    fn the_check_refuses_an_inherited_responsible_and_passes_an_ended_child() {
        let interface = Interface::find().expect("the calls exist on this macOS");
        let mut inherited = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        let refused = interface.check_own(inherited.id());
        let _ = inherited.kill();
        let _ = inherited.wait();
        assert_eq!(
            refused.map_err(|error| error.to_string()),
            Err(
                "Facade Framework could not verify that the keeper can request folder access for \
                 itself on macOS. Startup was stopped.\n  Tip: Please update Facade Framework. If \
                 you already have the latest version, report this error to the Facade Framework \
                 maintainers and include your macOS version."
                    .into()
            )
        );
        let mut quick = Command::new("/usr/bin/true").spawn().unwrap();
        let started = std::time::Instant::now();
        while !ended(quick.id()) && started.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        interface
            .check_own(quick.id())
            .expect("an ended keeper fails its start on its own");
        assert!(quick.wait().unwrap().success());
    }

    /// START-66: macOS offers the calls only with both of them; where it lacks either, the keeper
    /// starts as in 0.0.4.
    #[test]
    fn the_interface_needs_both_calls() {
        for missing in [SET_DISCLAIM, RESPONSIBLE_FOR] {
            let found = Interface::from(|name| (name != missing).then(|| lookup(name)).flatten());
            assert!(found.is_none(), "{missing:?} is missing");
        }
        assert!(
            Interface::from(lookup).is_some(),
            "both calls exist on this macOS"
        );
    }

    /// START-66: the nested NUL reason names no offending value and adds no Shell formatting.
    #[test]
    fn start_66_nul_inputs_have_the_same_nested_reason() {
        for bytes in [
            b"/tmp/program\0private".as_slice(),
            b"--argument=\0private".as_slice(),
            b"NAME=value\0private".as_slice(),
        ] {
            assert_eq!(
                c_string(bytes).unwrap_err().to_string(),
                "The program path, an argument, or an environment variable contains a NUL character"
            );
        }
    }
}
