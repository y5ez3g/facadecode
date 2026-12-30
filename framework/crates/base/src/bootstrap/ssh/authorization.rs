//! Adds and removes entries for other machines' public keys in the SSH authorization file. On
//! Windows, editing this file may require administrator permission (SEC-33).

use std::io;
use std::path::{Path, PathBuf};
use std::{fmt, fs};

use anyhow::{Context, ensure};

use super::files::{self, Access, AppendedLines, TextFile};
use super::{keys::PublicKey, os};
use crate::model::machine::is_full_id;

/// The file listing the SSH public keys authorized for this account.
pub struct AuthorizationFile {
    path: PathBuf,
    access: Access,
}

/// SEC-33: an Administrators authorization file needs a different process token to update it.
#[derive(Debug)]
pub struct AdministratorRequiredError(PathBuf);

impl AdministratorRequiredError {
    /// Returns the path of the authorization file that requires administrator privileges.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl fmt::Display for AdministratorRequiredError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "writing {} requires an Administrator terminal",
            self.0.display()
        )
    }
}

impl std::error::Error for AdministratorRequiredError {}

/// Finds the authorization file for this account.
pub fn authorization_file() -> anyhow::Result<AuthorizationFile> {
    let (path, access) = os::authorization_path()?;
    Ok(AuthorizationFile { path, access })
}

/// The exit code of an edit that left the file as it was.
pub const KEY_EDIT_UNCHANGED: i32 = 3;

/// SEC-47: one edit of the lines the key file keeps for one machine, which the program makes again
/// with administrator permission where Windows needs it.
pub enum KeyEdit {
    /// A request to add a machine's key.
    Add {
        /// The machine's ID.
        machine_id: String,
        /// The machine's name as written in the file.
        name: String,
        /// The Base64-encoded data from the machine's Ed25519 public key.
        key: String,
    },
    /// A request to remove the keys added for a machine.
    Remove {
        /// The machine's ID.
        machine_id: String,
    },
}

impl KeyEdit {
    /// The edit that authorizes the dedicated key `public_key` of a machine.
    pub fn add(machine_id: &str, machine_name: &str, public_key: &str) -> anyhow::Result<Self> {
        let line = PublicKey::parse(public_key)?.line();
        let key = line
            .split_whitespace()
            .nth(1)
            .context("incomplete SSH key")?;
        Self::parse(&["add", machine_id, &marker_name(machine_name), key].map(str::to_owned))
    }

    /// Returns an edit that removes the keys added for the machine identified by `machine_id`.
    pub fn remove(machine_id: &str) -> anyhow::Result<Self> {
        Self::parse(&["remove", machine_id].map(str::to_owned))
    }

    /// `add <MACHINE ID> <NAME> <KEY>` or `remove <MACHINE ID>`, and nothing else.
    pub fn parse(words: &[String]) -> anyhow::Result<Self> {
        match words {
            [action, id] if action == "remove" => Ok(Self::Remove {
                machine_id: full_id(id)?,
            }),
            [action, id, name, key] if action == "add" => {
                ensure!(*name == marker_name(name), "unexpected machine name");
                ensure!(
                    key.bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"+/=".contains(&byte)),
                    "unexpected SSH key"
                );
                let line = format!("ssh-ed25519 {key}");
                ensure!(
                    PublicKey::parse(&line)?.kind == "ssh-ed25519",
                    "unexpected SSH key"
                );
                Ok(Self::Add {
                    machine_id: full_id(id)?,
                    name: name.clone(),
                    key: key.clone(),
                })
            }
            _ => anyhow::bail!("unexpected SSH key edit"),
        }
    }

    /// Makes the edit in this process, answering whether the file changed. The edit names the
    /// file itself.
    pub fn apply(&self) -> anyhow::Result<bool> {
        let (path, access) = os::fixed_authorization_path()?;
        let file = AuthorizationFile { path, access };
        match self {
            Self::Add {
                machine_id,
                name,
                key,
            } => file
                .authorize(&format!("ssh-ed25519 {key}"), name, machine_id)
                .map(|change| change.is_some()),
            Self::Remove { machine_id } => file.revoke_peer(machine_id),
        }
    }

    /// Has this program make the edit with administrator permission, which Windows asks the
    /// person for. Answers whether the file changed, or None where permission was not given or
    /// the edit failed.
    pub fn apply_elevated(&self) -> Option<bool> {
        let mut words = vec!["machine".to_owned(), "authorized-keys".to_owned()];
        match self {
            Self::Add {
                machine_id,
                name,
                key,
            } => words.extend([
                "add".to_owned(),
                machine_id.clone(),
                name.clone(),
                key.clone(),
            ]),
            Self::Remove { machine_id } => {
                words.extend(["remove".to_owned(), machine_id.clone()]);
            }
        }
        match os::run_elevated(&words)? {
            0 => Some(true),
            code if code == KEY_EDIT_UNCHANGED as u32 => Some(false),
            _ => None,
        }
    }
}

impl AuthorizationFile {
    /// Returns the path of the SSH authorization file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether this is the file for the Windows Administrators group.
    pub fn administrators(&self) -> bool {
        self.access.administrators()
    }

    /// Adds `key` with the machine's name and ID. Returns `Ok(None)` if the file already contains
    /// the key.
    pub fn authorize(
        &self,
        key: &str,
        machine_name: &str,
        machine_id: &str,
    ) -> anyhow::Result<Option<AuthorizationChange>> {
        let machine_id = full_id(machine_id)?;
        let key = PublicKey::parse(key)?;
        ensure!(
            key.kind == "ssh-ed25519",
            "expected a dedicated Ed25519 SSH public key"
        );
        let name = marker_name(machine_name);
        self.with_path_context((|| {
            files::ensure_directory(
                self.path.parent().expect("authorization path has a parent"),
                self.access,
            )?;
            let _lock = files::lock(&self.lock_path(), self.access)?;
            let mut file = TextFile::read(&self.path)?;
            if file
                .bytes
                .split(|&byte| byte == b'\n')
                .any(|line| contains_key(line, &key))
            {
                return Ok(None);
            }
            let entry = format!("{} # facade:{name}:{machine_id}\n", key.line());
            let added = AppendedLines::append(&mut file.bytes, vec![entry.into_bytes()]);
            file.write(&self.path, self.access)?;
            Ok(Some(AuthorizationChange {
                file: AuthorizationFile {
                    path: self.path.clone(),
                    access: self.access,
                },
                added,
            }))
        })())
    }

    /// Removes the keys added for the machine identified by `machine_id`. Returns whether the file
    /// changed.
    pub fn revoke_peer(&self, machine_id: &str) -> anyhow::Result<bool> {
        let machine_id = full_id(machine_id)?;
        self.with_path_context((|| {
            match fs::symlink_metadata(&self.path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                result => {
                    result?;
                }
            }
            let _lock = files::lock(&self.lock_path(), self.access)?;
            let mut file = TextFile::read(&self.path)?;
            let kept: Vec<u8> = file
                .bytes
                .split_inclusive(|&byte| byte == b'\n')
                .filter(|line| !belongs_to(line, &machine_id))
                .flatten()
                .copied()
                .collect();
            if kept.len() == file.bytes.len() {
                return Ok(false);
            }
            file.bytes = kept;
            file.write(&self.path, self.access)?;
            Ok(true)
        })())
    }

    fn lock_path(&self) -> PathBuf {
        self.path.with_extension("facade-lock")
    }

    fn with_path_context<T>(&self, result: anyhow::Result<T>) -> anyhow::Result<T> {
        if self.administrators()
            && let Err(error) = &result
            && error.downcast_ref::<io::Error>().is_some_and(|error| {
                // A filtered Administrators token rejects the group owner with error 1307.
                error.kind() == io::ErrorKind::PermissionDenied
                    || matches!(error.raw_os_error(), Some(1300 | 1307 | 1314))
            })
        {
            return Err(AdministratorRequiredError(self.path.clone()).into());
        }
        result.with_context(|| format!("updating {}", self.path.display()))
    }
}

/// The entry added by a call to [`AuthorizationFile::authorize`].
pub struct AuthorizationChange {
    file: AuthorizationFile,
    added: AppendedLines,
}

impl AuthorizationChange {
    /// Removes the added entry if it is still in the file and unchanged.
    pub fn rollback(self) -> anyhow::Result<()> {
        self.file.with_path_context((|| {
            let _lock = files::lock(&self.file.lock_path(), self.file.access)?;
            let mut file = TextFile::read(&self.file.path)?;
            if self.added.remove(&mut file.bytes) {
                file.write(&self.file.path, self.file.access)?;
            }
            Ok(())
        })())
    }
}

fn full_id(id: &str) -> anyhow::Result<String> {
    ensure!(is_full_id(id), "expected a full Facade machine ID");
    Ok(id.to_ascii_lowercase())
}

fn marker_name(name: &str) -> String {
    let mut name: String = name
        .bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                byte
            } else {
                b'-'
            }
        })
        .skip_while(|&byte| byte == b'-')
        .take(64)
        .map(char::from)
        .collect();
    if name.is_empty() {
        name.push_str("machine");
    }
    name
}

fn contains_key(line: &[u8], key: &PublicKey<'_>) -> bool {
    let line = line.trim_ascii_start();
    if line.starts_with(b"#") {
        return false;
    }
    let Some((first, rest)) = option_field(line) else {
        return false;
    };
    let mut fields = rest
        .split(|byte| byte.is_ascii_whitespace())
        .filter(|word| !word.is_empty());
    let Some(second) = fields.next() else {
        return false;
    };
    key.matches(first, second)
        || fields
            .next()
            .is_some_and(|third| key.matches(second, third))
}

/// The first field can be a comma-separated set of options with quoted spaces.
fn option_field(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut quoted = false;
    let mut escaped = false;
    for (at, &byte) in line.iter().enumerate() {
        if escaped {
            escaped = false;
        } else if byte == b'\\' && quoted {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if !quoted && byte.is_ascii_whitespace() {
            return Some(line.split_at(at));
        }
    }
    None
}

fn belongs_to(line: &[u8], id: &str) -> bool {
    let Ok(line) = std::str::from_utf8(line.trim_ascii_end()) else {
        return false;
    };
    let Some((key, marker)) = line.split_once(" # facade:") else {
        return false;
    };
    let Some((name, marked_id)) = marker.split_once(':') else {
        return false;
    };
    name.bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && marked_id.eq_ignore_ascii_case(id)
        && PublicKey::parse(key)
            .is_ok_and(|parsed| parsed.kind == "ssh-ed25519" && parsed.line() == key)
}

#[cfg(test)]
mod tests {
    use super::full_id;

    #[test]
    fn authorized_keys_names_a_machine_by_its_full_id_in_lowercase() {
        let id = full_id("3F9A2C1D-0B1E-4C2D-8E3F-A1B2C3D4E5F6").unwrap();
        assert_eq!(id, "3f9a2c1d-0b1e-4c2d-8e3f-a1b2c3d4e5f6");
        let error = full_id("3f9a2c1d").unwrap_err();
        assert_eq!(error.to_string(), "expected a full Facade machine ID");
    }
}
