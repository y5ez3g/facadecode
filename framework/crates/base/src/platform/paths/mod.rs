//! Paths for the Facade home, its folders and the daemon and keeper sockets. On Unix, the sockets
//! are files in the user's socket folder. On Windows, they are named pipes.

mod installation;

use std::ffi::OsString;
use std::fmt::{self, Write};
#[cfg(unix)]
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub(crate) use installation::{home as installation_home, installed_bin};

/// The Facade home. `FACADE_HOME` names it as an absolute path. The installed Shell supplies
/// its own home there when unset. Otherwise the default is `.facade` in `HOME` or `USERPROFILE`.
/// An empty `FACADE_HOME` counts as unset.
pub fn facade_home() -> anyhow::Result<PathBuf> {
    home_from(|name| std::env::var_os(name))
}

pub(crate) fn home_from(
    mut variable: impl FnMut(&str) -> Option<OsString>,
) -> anyhow::Result<PathBuf> {
    match variable("FACADE_HOME").map(PathBuf::from) {
        Some(named) if named.as_os_str().is_empty() => {}
        Some(named) if named.is_absolute() => return Ok(named),
        Some(named) => anyhow::bail!(
            "FACADE_HOME must be an absolute path; received {}",
            named.display()
        ),
        None => {}
    }
    let user = ["HOME", "USERPROFILE"]
        .into_iter()
        .find_map(variable)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Could not locate the Facade Framework data folder because HOME and USERPROFILE are \
                 not set.\n  Tip: Please set FACADE_HOME to an absolute path."
            )
        })?;
    Ok(PathBuf::from(user).join(".facade"))
}

/// `framework/` in the Facade home, where the Facade Framework keeps its records, screens, logs and the services'
/// locks.
pub fn framework_folder() -> anyhow::Result<PathBuf> {
    facade_home().map(|home| home.join("framework"))
}

/// The ten hexadecimal digits that tell `home`'s sockets from another home's: the first five
/// bytes of the SHA-256 of its path. The path is taken as written, with symbolic links left
/// alone, and as UTF-8, any other bytes replaced as [`Path::to_string_lossy`] replaces them.
pub fn home_key(home: &Path) -> String {
    let digest = Sha256::digest(home.to_string_lossy().as_bytes());
    digest[..5].iter().fold(String::new(), |mut key, byte| {
        let _ = write!(key, "{byte:02x}");
        key
    })
}

/// The keeper socket of this process's home.
pub fn keeper_socket() -> anyhow::Result<PathBuf> {
    keeper_socket_for(&facade_home()?)
}

/// The daemon socket of this process's home.
pub fn daemon_socket() -> anyhow::Result<PathBuf> {
    daemon_socket_for(&facade_home()?)
}

/// The keeper socket of `home`, whatever this process's `FACADE_HOME` is.
pub fn keeper_socket_for(home: &Path) -> anyhow::Result<PathBuf> {
    socket_for(home, "keeper")
}

/// The daemon socket of `home`, whatever this process's `FACADE_HOME` is.
pub fn daemon_socket_for(home: &Path) -> anyhow::Result<PathBuf> {
    socket_for(home, "daemon")
}

/// The endpoint used by the daemon from before the Core-to-Framework rename.
pub(crate) fn legacy_daemon_socket_for(home: &Path) -> PathBuf {
    let key = home_key(home);
    #[cfg(unix)]
    return PathBuf::from(format!("/tmp/facade-core-{}/daemon-{key}.sock", uid()));
    #[cfg(windows)]
    return PathBuf::from(format!(r"\\.\pipe\facade-core-daemon-{key}"));
}

/// `<service>-<home key>.sock` in the socket folder.
#[cfg(unix)]
fn socket_for(home: &Path, service: &str) -> anyhow::Result<PathBuf> {
    Ok(socket_dir()?.join(format!("{service}-{}.sock", home_key(home))))
}

/// `\\.\pipe\facade-framework-<service>-<home key>`.
#[cfg(windows)]
fn socket_for(home: &Path, service: &str) -> anyhow::Result<PathBuf> {
    Ok(PathBuf::from(format!(
        r"\\.\pipe\facade-framework-{service}-{}",
        home_key(home)
    )))
}

/// The user this process runs as.
#[cfg(unix)]
fn uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// `/tmp/facade-framework-<uid>/`, this user's socket folder, made where it is missing. Its path is
/// short, so a socket's path in it stays within every system's limit. A folder another user owns,
/// or that is not a folder, is refused; one others may open is made private again. Unix only.
/// The folder is what keeps other users' processes from the daemon's socket: the daemon checks no
/// peer's user itself (DAPI-3, SEC-14).
#[cfg(unix)]
pub(crate) fn socket_dir() -> anyhow::Result<PathBuf> {
    user_socket_dir(Path::new("/tmp"), uid())
}

/// `facade-framework-<user>/` in `root`, made and checked for `user` as [`socket_dir`] says.
#[cfg(unix)]
fn user_socket_dir(root: &Path, user: u32) -> anyhow::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let dir = root.join(format!("facade-framework-{user}"));
    if let Err(err) = std::fs::DirBuilder::new().mode(0o700).create(&dir)
        && err.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(err.into());
    }
    let meta = std::fs::symlink_metadata(&dir)?;
    anyhow::ensure!(
        meta.is_dir() && meta.uid() == user,
        "cannot use {}: it is not a folder owned by this user",
        dir.display()
    );
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

/// The path of a Facade home cannot go on a command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HomePathError;

impl fmt::Display for HomePathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the remote data folder path must be absolute and use UTF-8 encoding")
    }
}

impl std::error::Error for HomePathError {}

/// Refuses an empty path and one that contains a NUL character.
pub(crate) fn check_home(home: &str) -> Result<(), HomePathError> {
    if home.is_empty() || home.contains('\0') {
        return Err(HomePathError);
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn home_hex(home: &str) -> Result<String, HomePathError> {
    check_home(home)?;
    Ok(home.bytes().map(|byte| format!("{byte:02x}")).collect())
}

/// Decodes a Facade home path from a hexadecimal string representing its UTF-8 bytes.
pub fn decode_home_hex(hex: &str) -> Result<String, HomePathError> {
    if hex.is_empty()
        || !hex.len().is_multiple_of(2)
        || !hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(HomePathError);
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).map_err(|_| HomePathError))
        .collect::<Result<Vec<_>, _>>()?;
    let home = String::from_utf8(bytes).map_err(|_| HomePathError)?;
    if home.contains('\0') {
        return Err(HomePathError);
    }
    Ok(home)
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;

    use super::{uid, user_socket_dir};
    use crate::test_support::TestFolder;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// DAPI-3, SEC-14: another user's process cannot reach the daemon's socket, because the folder
    /// it is in lets in its own user alone. Naming another user as the one a folder of this test
    /// must belong to makes it another user's folder.
    #[test]
    fn dapi_3_the_socket_folder_lets_in_its_own_user_alone() {
        let root = TestFolder::new("socket-folder");
        let user = uid();
        let dir = user_socket_dir(&root, user).unwrap();
        assert_eq!(dir, root.join(format!("facade-framework-{user}")));
        assert_eq!(mode(&dir), 0o700, "a new folder is its user's alone");

        fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();
        user_socket_dir(&root, user).unwrap();
        assert_eq!(
            mode(&dir),
            0o700,
            "a folder others may open is made private again"
        );

        let other = user.wrapping_add(1);
        fs::create_dir(root.join(format!("facade-framework-{other}"))).unwrap();
        let refused = user_socket_dir(&root, other).unwrap_err().to_string();
        assert!(
            refused.contains("not a folder owned by this user"),
            "{refused}"
        );

        for (case, place) in [("file", "a file"), ("link", "a symbolic link to a folder")] {
            let root = root.join(case);
            fs::create_dir(&root).unwrap();
            let path = root.join(format!("facade-framework-{user}"));
            match case {
                "file" => fs::write(&path, "").unwrap(),
                _ => symlink(&dir, &path).unwrap(),
            }
            let refused = user_socket_dir(&root, user).unwrap_err().to_string();
            assert!(
                refused.contains("not a folder owned by this user"),
                "{place}: {refused}"
            );
        }
    }
}
