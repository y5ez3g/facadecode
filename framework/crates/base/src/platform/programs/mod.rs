//! Locates programs, builds commands to run them and formats commands for display. Quotes arguments
//! for POSIX shells and PowerShell and encodes PowerShell scripts.

#[cfg(windows)]
mod windows;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

#[cfg(windows)]
pub(crate) use windows::quoted;
#[cfg(windows)]
pub use windows::{on_path, program_of, quoted_command, runnable};

/// The command prefix that [`encoded_powershell`] puts before the encoded script.
const ENCODED_POWERSHELL: &str = "powershell.exe -NoProfile -NonInteractive -EncodedCommand ";

/// The program a `command` names (SET-7, SET-9, SET-13, SET-14). A bare name, without `/`, is returned as it
/// is, for the `PATH` to find. `~` and `~/…` are under `HOME` as `env`, the environment it starts
/// with, gives it, else as this process has it. Any other relative path is from its folder `cwd`,
/// and an absolute one is itself.
#[cfg(unix)]
pub fn program_of(command: &str, env: &BTreeMap<String, String>, cwd: &str) -> String {
    let home_relative = match command.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            Some(rest.trim_start_matches('/'))
        }
        _ => None,
    };
    let path = match home_relative {
        Some(rest) => {
            let home = match env.get("HOME") {
                Some(home) => home.clone(),
                None => std::env::var("HOME").unwrap_or_default(),
            };
            Path::new(&home).join(rest)
        }
        None if !command.contains('/') => return command.to_string(),
        None => Path::new(cwd).join(command),
    };
    path.to_string_lossy().into_owned()
}

/// Where `program` is found on `path`, the first entry that holds a file by that name that can
/// run. A relative entry, the empty one too, is from `folder`; without a `PATH`, `/usr/bin` and
/// `/bin` are searched.
#[cfg(unix)]
pub fn on_path(program: &str, path: Option<&str>, folder: &Path) -> Option<PathBuf> {
    let entries = path.unwrap_or("/usr/bin:/bin").split(':');
    let mut candidates = entries.map(|entry| folder.join(entry).join(program));
    candidates.find(|candidate| runnable(candidate))
}

/// Whether `file` is a file someone may run.
#[cfg(unix)]
pub fn runnable(file: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(file) else {
        return false;
    };
    meta.is_file() && meta.permissions().mode() & 0o111 != 0
}

/// The name of the program at `path`, as a person calls it: its file name, without the extension
/// that makes it runnable on Windows (`.exe`, `.com`, `.cmd` or `.bat`, in any case), so that
/// `C:\bin\codex.cmd` is `codex` as `/usr/bin/codex` is.
pub fn program_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    #[cfg(windows)]
    if let Some((stem, extension)) = name.rsplit_once('.')
        && ["exe", "com", "cmd", "bat"].contains(&extension.to_ascii_lowercase().as_str())
        && !stem.is_empty()
    {
        return stem.to_string();
    }
    name.into_owned()
}

/// What runs `program` itself, where it is a wrapper: npm's wrapper of a Node script becomes
/// `[node, script]`, with Node beside the wrapper, else on `env`'s `PATH` where it is a program of
/// its own; a wrapper of a native program becomes that program. Anything else, and every program on
/// Unix, is `[program]`. `cwd` is the folder relative entries of the `PATH` are from.
pub fn direct_command(program: &Path, env: &BTreeMap<String, String>, cwd: &Path) -> Vec<String> {
    #[cfg(unix)]
    {
        let _ = (env, cwd);
        vec![program.to_string_lossy().into_owned()]
    }
    #[cfg(windows)]
    windows::direct_command(program, env, cwd)
}

/// Whether the resolved file has a native executable header, including a universal Mach-O.
pub fn has_native_executable_header(path: &Path) -> bool {
    let mut header = [0; 4];
    if File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_err()
    {
        return false;
    }
    if cfg!(windows) {
        return header.starts_with(b"MZ");
    }
    matches!(
        &header,
        b"\x7fELF"
            | b"\xcf\xfa\xed\xfe"
            | b"\xfe\xed\xfa\xcf"
            | b"\xca\xfe\xba\xbe"
            | b"\xbe\xba\xfe\xca"
            | b"\xca\xfe\xba\xbf"
            | b"\xbf\xba\xfe\xca"
    )
}

/// Shows the final program and arguments in the launch platform's command-line syntax.
/// Uses the launch environment for lookup and includes the keeper's batch wrapper on Windows.
/// The caller must redact any sensitive arguments before showing or storing the result.
pub fn display_command(
    program: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: &Path,
) -> Option<String> {
    if program.is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        let executable = if program.contains('/') {
            let path = cwd.join(program);
            runnable(&path).then_some(path)?
        } else {
            on_path(program, env.get("PATH").map(String::as_str), cwd)?
        };
        let words = std::iter::once(executable.to_str()?).chain(args.iter().map(String::as_str));
        if words.clone().any(|word| word.contains('\0')) {
            return None;
        }
        Some(words.map(quote_word).collect::<Vec<_>>().join(" "))
    }
    #[cfg(windows)]
    {
        let (_, command) = quoted_command(program, args, env, cwd).ok()?;
        String::from_utf16(command.strip_suffix(&[0])?).ok()
    }
}

/// A single POSIX shell word, with special characters and empty arguments preserved.
#[cfg(unix)]
fn quote_word(word: &str) -> String {
    if !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&byte))
    {
        word.to_owned()
    } else {
        shell_word(word)
    }
}

/// `text` as one word of a POSIX shell command.
pub fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// One literal PowerShell argument, including apostrophes and shell metacharacters.
pub fn powershell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// A PowerShell script carried without quotes through either PowerShell or cmd.exe.
pub fn encoded_powershell(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!("{ENCODED_POWERSHELL}{}", STANDARD.encode(&bytes))
}

/// A command that runs `program` for the daemon, such as Git, or a CLI's own program as it adds
/// its integration. On Windows it opens no console window.
pub fn command(program: impl AsRef<OsStr>) -> std::process::Command {
    #[cfg(unix)]
    return std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let mut command = std::process::Command::new(program);
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
}
