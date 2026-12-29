//! Creates private files and folders, checks that a folder exists, reads small files, lists folder
//! contents, compares paths and saves changes to disk. Opens SQLite databases in read-only mode.

#[cfg(windows)]
mod windows;

use std::error::Error;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, OpenFlags};

/// The shared files a run can read (START-39). Only confirmed paths can be cleaned up.
/// Nothing here is written to disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedFiles {
    files: Vec<PathBuf>,
    possible: Vec<PathBuf>,
}

impl SharedFiles {
    /// Registers the project's files by the real path of their containing project.
    pub fn in_project(folder: &Path, names: &[&str]) -> Self {
        let folder = real_path(folder).unwrap_or_else(|_| folder.to_owned());
        let files = names.iter().map(|name| folder.join(name)).collect();
        Self {
            files,
            possible: Vec::new(),
        }
    }

    /// Registers another file the driver can identify.
    pub fn add(&mut self, path: PathBuf) {
        self.files.push(path);
    }

    /// Protects a file a recovered run may read without claiming the right to remove it.
    pub fn protect(&mut self, path: PathBuf) {
        self.possible.push(path);
    }

    /// The files for which the driver can identify its own entries.
    pub fn paths(&self) -> &[PathBuf] {
        &self.files
    }

    /// Keeps the paths used by either launch plan when a start is retried without tools.
    pub fn include(&mut self, other: Self) {
        for path in other.files {
            if !self.files.contains(&path) {
                self.files.push(path);
            }
        }
        self.possible.extend(other.possible);
    }

    /// Returns the confirmed paths no other run may read. If another run could still
    /// read a file, that run takes over responsibility for its eventual cleanup.
    pub fn release<'a>(mut self, others: impl Iterator<Item = &'a mut Self>) -> Vec<PathBuf> {
        for other in others {
            self.files.retain(|path| {
                if other.files.contains(path) {
                    return false;
                }
                if other.possible.contains(path) {
                    other.files.push(path.clone());
                    return false;
                }
                true
            });
        }
        self.files
    }
}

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

/// Checks that `folder` exists and is a directory. Returns an explanation if the check fails.
pub fn check_folder(folder: &Path) -> Result<(), String> {
    let shown = folder.display();
    match std::fs::metadata(folder) {
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => Err(format!("{shown} is not a folder.")),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Err(format!("The folder {shown} does not exist."))
        }
        Err(error) => Err(format!("Could not read the folder {shown}: {error}")),
    }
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

/// Creates or replaces the file at `path`. Calls `write` to fill a private temporary file in the
/// same folder, then renames it to `path`. The folder must already exist. Readers never see a
/// partial write. If the operation fails, any existing file at `path` remains unchanged.
pub fn replace_private_file(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    replace(path, private_options(), write)
}

fn replace(
    path: &Path,
    mut options: OpenOptions,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let temporary = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed)
    ));
    options.create(true).write(true).truncate(true);
    let mut file = options.open(&temporary)?;
    let replaced = write(&mut file).and_then(|()| {
        drop(file);
        std::fs::rename(&temporary, path)
    });
    if replaced.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    replaced
}

/// Creates or replaces the person's file at `path` with `bytes`. Like [`replace_private_file`],
/// this function writes a temporary file before renaming it into place. It syncs the contents to
/// disk before the rename. On Unix, a replacement keeps the original file's permissions. New files
/// get the usual permissions for the folder.
pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let permissions = match std::fs::metadata(path) {
        // On Windows, the file inherits its access control list from the parent folder.
        Ok(found) => cfg!(unix).then(|| found.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let options = match permissions {
        Some(_) => private_options(),
        None => OpenOptions::new(),
    };
    replace(path, options, |file| {
        file.write_all(bytes)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.sync_all()
    })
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

/// Rejects `path` unless `metadata` identifies a folder owned by the current user. The caller must
/// read `metadata` without following a symbolic link at `path`.
#[cfg(unix)]
pub(crate) fn check_owned_folder(path: &Path, metadata: &Metadata) -> anyhow::Result<()> {
    use std::os::unix::fs::MetadataExt;

    // SAFETY: getuid has no preconditions and cannot fail.
    let user = unsafe { libc::getuid() };
    anyhow::ensure!(
        metadata.is_dir() && metadata.uid() == user,
        "Could not use {}. The path must point to a folder that belongs to your current user account.\n  \
         Tip: Please check that this is a folder, not a file or symbolic link. If it belongs to another \
         account, change its owner to the account running Facade Framework.",
        path.display()
    );
    Ok(())
}

/// Whether two paths lead to one file or folder.
pub fn same_path(first: &Path, second: &Path) -> bool {
    first == second
        || first
            .canonicalize()
            .is_ok_and(|first| second.canonicalize().is_ok_and(|second| first == second))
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

/// Hands what was written to `file` to the disk, which keeps it through a crash of any program or
/// of the system. On macOS a power failure can still lose what the disk holds in its cache:
/// [`File::sync_all`] waits for that too, which takes about 4 ms.
pub fn sync_to_disk(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    return nix::unistd::fsync(file).map_err(io::Error::from);
    #[cfg(windows)]
    file.sync_all()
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

/// An error reading a file or folder, together with its path.
#[derive(Debug)]
pub struct ReadError {
    /// The path of the file or folder that could not be read.
    pub path: PathBuf,
    /// The underlying error.
    pub error: Box<dyn Error + Send + Sync>,
}

impl ReadError {
    /// Creates a `ReadError` for `path` from the underlying `error`.
    pub fn new(path: &Path, error: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self {
            path: path.to_path_buf(),
            error: error.into(),
        }
    }
}

/// Reads metadata if the path exists.
pub fn metadata(path: &Path) -> Result<Option<Metadata>, ReadError> {
    if_present(path, std::fs::metadata(path))
}

/// Treats a missing path as absent and reports other I/O errors.
pub fn if_present<T>(path: &Path, result: io::Result<T>) -> Result<Option<T>, ReadError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ReadError::new(path, error)),
    }
}

/// Opens `path` and returns the file and its metadata. Returns `Ok(None)` if the path is missing or
/// does not point to a regular file.
pub(super) fn open_regular(path: &Path) -> Result<Option<(File, Metadata)>, ReadError> {
    let Some(meta) = metadata(path)?.filter(Metadata::is_file) else {
        return Ok(None);
    };
    Ok(if_present(path, File::open(path))?.map(|file| (file, meta)))
}

/// Returns the contents of a regular file only if it fits within the byte limit.
pub fn read_small(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, ReadError> {
    let Some((file, _)) = open_regular(path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ReadError::new(path, error))?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// Returns the paths of entries in `dir` whose names `take` accepts. Skips names that are not valid
/// UTF-8. Returns an empty list if `dir` is missing.
pub fn directory_entries(
    dir: &Path,
    take: impl Fn(&str) -> bool,
) -> Result<Vec<PathBuf>, ReadError> {
    let mut paths = Vec::new();
    if let Some(entries) = if_present(dir, std::fs::read_dir(dir))? {
        for entry in entries {
            let entry = entry.map_err(|error| ReadError::new(dir, error))?;
            if entry.file_name().to_str().is_some_and(&take) {
                paths.push(entry.path());
            }
        }
    }
    Ok(paths)
}

/// Opens the SQLite database at `path` in read-only mode. Returns `Ok(None)` if the file is
/// missing. If the write-ahead log (WAL) is missing or empty, opens the database as immutable so
/// SQLite creates no journal or shared-memory files. If the WAL is nonempty, opens the database
/// with its WAL so committed changes are visible.
pub fn open_database(path: &Path) -> Result<Option<Connection>, ReadError> {
    if metadata(path)?.is_none() {
        return Ok(None);
    }
    let mut wal = OsString::from(path.as_os_str());
    wal.push("-wal");
    let has_wal = metadata(Path::new(&wal))?.is_some_and(|meta| meta.len() > 0);
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = if has_wal {
        Connection::open_with_flags(path, flags)
    } else {
        let uri =
            immutable_uri(path).ok_or_else(|| ReadError::new(path, "the path is not UTF-8"))?;
        Connection::open_with_flags(uri, flags | OpenFlags::SQLITE_OPEN_URI)
    };
    connection
        .map(Some)
        .map_err(|error| ReadError::new(path, error))
}

/// Decodes a `file:` URL into an absolute path. Returns `None` if the URL does not identify an
/// absolute path on this system.
pub fn file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:")?;
    let rest = rest.split(['?', '#']).next()?;
    let (host, encoded) = match rest.strip_prefix("//") {
        Some(authority) => authority.split_at(authority.find('/')?),
        None => ("", rest),
    };
    let mut bytes = encoded.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            let high = (bytes.next()? as char).to_digit(16)?;
            let low = (bytes.next()? as char).to_digit(16)?;
            let decoded = (high * 16 + low) as u8;
            if decoded == b'/' || (cfg!(windows) && decoded == b'\\') {
                return None;
            }
            decoded
        } else {
            byte
        };
        if byte == 0 {
            return None;
        }
        decoded.push(byte);
    }
    let decoded = String::from_utf8(decoded).ok()?;
    let local = host.is_empty() || host.eq_ignore_ascii_case("localhost");
    let path = match local {
        true if cfg!(windows) => PathBuf::from(decoded.strip_prefix('/')?),
        true => PathBuf::from(decoded),
        false if cfg!(windows) => PathBuf::from(format!("//{host}{decoded}")),
        false => return None,
    };
    path.is_absolute().then_some(path)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestFolder, is_private};

    #[test]
    fn a_failed_rename_keeps_the_old_file() {
        let folder = TestFolder::new("replaced-file");
        let (file, taken) = (folder.join("record"), folder.join("taken"));
        let write = |path: &Path, text: &str| {
            replace_private_file(path, |file| file.write_all(text.as_bytes()))
        };
        write(&file, "first").unwrap();
        write(&file, "second").unwrap();
        let unfinished = replace_private_file(&file, |file| {
            file.write_all(b"third")?;
            Err(io::Error::other("the disk is full"))
        });
        assert!(unfinished.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        assert!(is_private(&file).unwrap());

        std::fs::create_dir(&taken).unwrap();
        std::fs::write(taken.join("kept"), "").unwrap();
        assert!(write(&taken, "a folder is in its place").is_err());
        assert!(taken.join("kept").exists());
        let left = std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(left, 2, "no temporary file is left");

        assert!(write(&folder.join("missing/record"), "").is_err());
        assert!(!folder.join("missing").exists());
    }

    #[cfg(unix)]
    #[test]
    fn only_a_folder_this_user_owns_passes_the_owner_check() {
        let folder = TestFolder::new("owned-folder");
        let (link, file) = (folder.join("link"), folder.join("file"));
        std::os::unix::fs::symlink(&*folder, &link).unwrap();
        std::fs::write(&file, "").unwrap();
        let check = |path: &Path| {
            check_owned_folder(path, &std::fs::symlink_metadata(path).unwrap())
                .map_err(|error| error.to_string())
        };
        check(&folder).unwrap();
        for path in [&link, &file] {
            let refusal = check(path).unwrap_err();
            let start = format!("Could not use {}. The path must point", path.display());
            assert!(refusal.starts_with(&start), "{refusal}");
        }
        // SAFETY: getuid has no preconditions and cannot fail.
        let root = unsafe { libc::getuid() } == 0;
        assert_eq!(check(Path::new("/")).is_ok(), root, "root owns /");
    }

    /// On Unix, replacing a file preserves its permissions. Creating a file gives it the usual
    /// permissions for a new file in that folder.
    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let folder = TestFolder::new("replaced-permissions");
        let file = folder.join("config");
        let mode = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
        std::fs::write(&file, "any").unwrap();
        let any = mode();
        std::fs::remove_file(&file).unwrap();
        replace_file(&file, b"first").unwrap();
        assert_eq!(mode(), any);
        for kept in [0o644, 0o664, 0o640, 0o400] {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(kept)).unwrap();
            replace_file(&file, b"second").unwrap();
            assert_eq!(mode(), kept);
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    }
}
