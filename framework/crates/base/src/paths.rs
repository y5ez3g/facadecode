//! Paths for the Facade home, its folders and the daemon and keeper sockets. On Unix, the sockets
//! are files in the user's socket folder. On Windows, they are named pipes.

use std::ffi::OsString;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

mod installation;

pub use crate::platform::socket_paths::{
    daemon_socket, daemon_socket_for, keeper_socket, keeper_socket_for,
};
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
