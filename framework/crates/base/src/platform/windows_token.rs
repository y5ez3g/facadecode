//! Windows account identities for local access checks.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{
    GetTokenInformation, PSID, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The account SID in an aligned token buffer that owns its storage.
pub(super) struct TokenUserSid(Vec<usize>);

impl TokenUserSid {
    pub(super) fn current() -> io::Result<Self> {
        // SAFETY: the pseudo handle of this process needs no closing.
        Self::of_process(unsafe { GetCurrentProcess() })
    }

    pub(super) fn of_process(process: HANDLE) -> io::Result<Self> {
        token_info(process, TokenUser).map(Self)
    }

    pub(super) fn as_raw(&self) -> PSID {
        // SAFETY: the buffer holds a TOKEN_USER and the SID it points to.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    pub(super) fn to_sid_string(&self) -> io::Result<String> {
        let mut text = null_mut();
        // SAFETY: this value owns the SID; the output slot is writable.
        if unsafe { ConvertSidToStringSidW(self.as_raw(), &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _owned = Local(text.cast());
        // SAFETY: ConvertSidToStringSidW returns a NUL-terminated UTF-16 string.
        let length = (0..)
            .find(|&index| unsafe { *text.add(index) } == 0)
            .unwrap();
        Ok(String::from_utf16_lossy(unsafe {
            std::slice::from_raw_parts(text, length)
        }))
    }
}

/// Token information of `process`, stored in an aligned buffer.
pub(super) fn token_info(
    process: HANDLE,
    class: TOKEN_INFORMATION_CLASS,
) -> io::Result<Vec<usize>> {
    let mut token = null_mut();
    // SAFETY: the process is open with query access and the output slot is writable.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a successful OpenProcessToken returned a handle we own.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut length = 0;
    // SAFETY: a null buffer with length zero asks for the necessary size.
    unsafe { GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &mut length) };
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
    // SAFETY: the buffer is aligned and holds at least length writable bytes.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            buffer.as_mut_ptr().cast(),
            length,
            &mut length,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

/// Owns a LocalAlloc allocation returned by a security API.
pub(super) struct Local(pub(super) *mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the allocation is this value's own.
        unsafe { LocalFree(self.0) };
    }
}
