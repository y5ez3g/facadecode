//! Paths on Windows.

use std::io;
use std::path::{Path, PathBuf};

/// `path` with its links resolved, without the `\\?\` prefix where the path does not need it.
pub(super) fn real_path(path: &Path) -> io::Result<PathBuf> {
    let resolved = std::fs::canonicalize(path)?;
    let text = resolved.as_os_str().to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return Ok(PathBuf::from(format!(r"\\{unc}")));
    }
    match text.strip_prefix(r"\\?\") {
        Some(plain) if plain.len() < 260 && !plain.contains('/') => Ok(PathBuf::from(plain)),
        _ => Ok(resolved),
    }
}

/// The path with `/` as `\` and its letters in lower case.
pub(super) fn folder_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// Makes `link` an NTFS mount-point junction to `target`, an existing absolute directory. A
/// junction uses no SeCreateSymbolicLinkPrivilege, so it needs no administrator rights.
pub(super) fn create_junction(target: &Path, link: &Path) -> io::Result<()> {
    use std::fs::OpenOptions;

    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const FSCTL_SET_REPARSE_POINT: u32 = 589_988;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    let resolved = std::fs::canonicalize(target)?;
    let plain = resolved.to_string_lossy();
    let substitute = if let Some(unc) = plain.strip_prefix(r"\\?\UNC\") {
        format!(r"\??\UNC\{unc}")
    } else if let Some(rest) = plain.strip_prefix(r"\\?\") {
        format!(r"\??\{rest}")
    } else {
        format!(r"\??\{plain}")
    };
    let print = substitute.strip_prefix(r"\??\").unwrap_or(&substitute);
    let sub_utf16: Vec<u16> = substitute.encode_utf16().collect();
    let print_utf16: Vec<u16> = print.encode_utf16().collect();
    let sub_bytes = sub_utf16.len() * 2;
    let print_bytes = print_utf16.len() * 2;
    // PathBuffer holds the two NUL-terminated wide strings back to back.
    let path_buffer_bytes = sub_bytes + print_bytes + 4;
    let data_length = 8 + path_buffer_bytes;
    if data_length > usize::from(u16::MAX) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("junction target path is too long: {}", target.display()),
        ));
    }
    let mut buffer = Vec::with_capacity(8 + data_length);
    buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend_from_slice(&(data_length as u16).to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&(sub_bytes as u16).to_le_bytes());
    buffer.extend_from_slice(&((sub_bytes + 2) as u16).to_le_bytes());
    buffer.extend_from_slice(&(print_bytes as u16).to_le_bytes());
    for unit in sub_utf16
        .iter()
        .chain(std::iter::once(&0))
        .chain(print_utf16.iter())
        .chain(std::iter::once(&0))
    {
        buffer.extend_from_slice(&unit.to_le_bytes());
    }

    std::fs::create_dir(link)?;
    let set = || -> io::Result<()> {
        let dir = OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(link)?;
        let mut returned = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                dir.as_raw_handle(),
                FSCTL_SET_REPARSE_POINT,
                buffer.as_ptr().cast(),
                buffer.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }();
    if let Err(error) = set {
        let _ = std::fs::remove_dir(link);
        return Err(error);
    }
    Ok(())
}
