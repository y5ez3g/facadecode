//! Files and folders only this user may read, and how paths are compared.
//!
//! On Unix, private means mode 0600 for a file and 0700 for a folder. On Windows Facade Framework sets no
//! access list: each file and folder inherits its folder's, and the default home is private through
//! the user's profile.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;

/// Whether the current system can use `name` as one directory component.
pub fn valid_folder_name(name: &str) -> bool {
    if matches!(name, "" | "." | "..")
        || name.contains('\0')
        || name.contains(std::path::is_separator)
    {
        return false;
    }
    #[cfg(windows)]
    {
        if name.ends_with(['.', ' ']) || name.contains(|c: char| c < ' ' || "<>:\"|?*".contains(c))
        {
            return false;
        }
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let numbered_port = stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9');
        !(numbered_port || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()))
    }
    #[cfg(unix)]
    true
}

/// Opens `path` for writing, empty, made private where it is new.
pub fn create_private_file(path: &Path) -> io::Result<File> {
    private_options()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
}

/// Options that make a file private where they create it: mode 0600 on Unix, nothing on Windows.
pub fn private_options() -> OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = OpenOptions::new();
        options.mode(0o600);
        options
    }
    #[cfg(windows)]
    OpenOptions::new()
}

/// Makes the folder `path`, private, where it is missing; its parent must exist.
pub fn create_private_folder(path: &Path) -> io::Result<()> {
    folder_builder(false).create(path)
}

/// Makes the folder `path` and every missing folder above it, private.
pub fn create_private_folder_all(path: &Path) -> io::Result<()> {
    folder_builder(true).create(path)
}

fn folder_builder(recursive: bool) -> std::fs::DirBuilder {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

/// Makes the file or folder `path` this user's alone: 0600 for a file and 0700 for a folder on
/// Unix; nothing on Windows.
pub fn make_private(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if std::fs::metadata(path)?.is_dir() {
            0o700
        } else {
            0o600
        };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(windows)]
    std::fs::metadata(path).map(drop)
}

/// Whether neither the group nor others have any access to `path` on Unix; always true on
/// Windows.
pub fn is_private(path: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(std::fs::metadata(path)?.permissions().mode() & 0o077 == 0)
    }
    #[cfg(windows)]
    std::fs::metadata(path).map(|_| true)
}

/// Makes what was written into the folder `path`, such as a new or renamed file, last through a
/// crash: Unix syncs the folder itself; Windows needs nothing, as NTFS journals its metadata in
/// order.
pub fn sync_folder(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return File::open(path)?.sync_all();
    #[cfg(windows)]
    {
        let _ = path;
        Ok(())
    }
}

/// `path` with its links resolved. Windows leaves out the `\\?\` prefix where the path does not
/// need it, so that it compares with what Git and editors print.
pub fn real_path(path: &Path) -> io::Result<PathBuf> {
    #[cfg(unix)]
    return std::fs::canonicalize(path);
    #[cfg(windows)]
    windows::real_path(path)
}

/// SQLite's URI for a quiet database.
pub fn immutable_uri(path: &Path) -> Option<String> {
    Some(format!("{}?immutable=1", sqlite_file_uri(path)?))
}

/// Encodes a path as a SQLite file URI so connection parameters can be appended safely.
pub fn sqlite_file_uri(path: &Path) -> Option<String> {
    let raw = path.to_str()?;
    let windows;
    let raw = if cfg!(windows) {
        windows = raw.replace('\\', "/");
        windows.strip_prefix("//?/").unwrap_or(&windows)
    } else {
        raw
    };
    let mut uri = String::from("file://");
    if cfg!(windows) {
        if let Some(unc) = raw.strip_prefix("UNC/") {
            uri.push_str("//");
            encode_uri_path(&mut uri, unc);
            return Some(uri);
        }
        if !raw.starts_with('/') {
            uri.push('/');
        }
    }
    encode_uri_path(&mut uri, raw);
    Some(uri)
}

fn encode_uri_path(uri: &mut String, path: &str) {
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            uri.push(byte as char);
        } else {
            write!(uri, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
}

/// The form in which two folders are compared: two folders are the same where their keys are.
/// Windows folds letter case and `/` into `\`; Unix keeps the path as written.
pub fn folder_key(path: &Path) -> String {
    #[cfg(unix)]
    return path.to_string_lossy().into_owned();
    #[cfg(windows)]
    windows::folder_key(path)
}

/// Links directory `link` to existing directory `target`: a Unix directory symlink or a Windows
/// NTFS junction, which needs no administrator rights. Never follows `link` into a target.
pub fn create_directory_link(target: &Path, link: &Path) -> io::Result<()> {
    let target = std::fs::canonicalize(target)?;
    #[cfg(unix)]
    return std::os::unix::fs::symlink(&target, link);
    #[cfg(windows)]
    windows::create_junction(&target, link)
}

/// Removes the directory link at `path` without touching its target. Refuses an ordinary file or
/// folder with `InvalidInput`, and does nothing where `path` does not exist.
pub fn remove_directory_link(path: &Path) -> io::Result<()> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    #[cfg(unix)]
    {
        if !metadata.file_type().is_symlink() {
            return Err(not_a_link(path));
        }
        std::fs::remove_file(path)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            return Err(not_a_link(path));
        }
        // symlink_metadata().is_dir() is false for a junction; RemoveDirectoryW removes a directory
        // junction itself, and 267 (ERROR_DIRECTORY) means a file link, removed with DeleteFileW.
        match std::fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.raw_os_error() == Some(267) => std::fs::remove_file(path),
            Err(error) => Err(error),
        }
    }
}

#[cfg(any(unix, windows))]
fn not_a_link(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{} is not a directory link", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TestFolder;

    #[test]
    fn a_directory_link_reads_and_unlinks_without_touching_its_target() {
        let root = TestFolder::new("directory-link");
        let target = root.join("target");
        let link = root.join("link");
        std::fs::create_dir_all(target.join("nested")).unwrap();
        std::fs::write(target.join("marker.txt"), b"original").unwrap();
        std::fs::write(target.join("nested/keep.txt"), b"nested").unwrap();

        assert_eq!(
            remove_directory_link(&target).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        create_directory_link(&target, &link).unwrap();
        assert_eq!(
            std::fs::read_to_string(link.join("marker.txt")).unwrap(),
            "original"
        );
        std::fs::write(link.join("written-through.json"), "{}").unwrap();
        assert!(target.join("written-through.json").is_file());

        remove_directory_link(&link).unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert_eq!(
            std::fs::read_to_string(target.join("marker.txt")).unwrap(),
            "original"
        );
        assert!(target.join("nested/keep.txt").is_file());
        assert!(target.join("written-through.json").is_file());
        remove_directory_link(&link).unwrap();
        assert_eq!(
            remove_directory_link(&target).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(target.join("marker.txt").is_file());
    }
}
