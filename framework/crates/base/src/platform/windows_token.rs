//! Windows account identities for local access checks.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetSecurityInfo, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSID, TOKEN_INFORMATION_CLASS,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The account SID in an aligned token buffer that owns its storage.
pub(crate) struct TokenUserSid(Vec<usize>);

impl TokenUserSid {
    pub(crate) fn current() -> io::Result<Self> {
        // SAFETY: the pseudo handle of this process needs no closing.
        Self::of_process(unsafe { GetCurrentProcess() })
    }

    pub(super) fn of_process(process: HANDLE) -> io::Result<Self> {
        token_info(process, TokenUser).map(Self)
    }

    pub(crate) fn as_raw(&self) -> PSID {
        // SAFETY: the buffer holds a TOKEN_USER and the SID it points to.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    pub(crate) fn to_sid_string(&self) -> io::Result<String> {
        let mut text = null_mut();
        // SAFETY: this value owns the SID; the output slot is writable.
        if unsafe { ConvertSidToStringSidW(self.as_raw(), &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _owned = Local(text.cast());
        // SAFETY: ConvertSidToStringSidW returns a NUL-terminated UTF-16 string.
        let length = (0..)
            .find(|&index| unsafe { *text.add(index) } == 0)
            .expect("ConvertSidToStringSidW returns a NUL-terminated string");
        Ok(String::from_utf16_lossy(unsafe {
            std::slice::from_raw_parts(text, length)
        }))
    }
}

#[cfg(test)]
impl TokenUserSid {
    /// This process's account with the next relative ID: another account of the same machine or
    /// domain.
    pub(super) fn another() -> io::Result<Self> {
        use windows_sys::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount};
        let mut account = Self::current()?;
        // SAFETY: the buffer holds a TOKEN_USER and the SID it points to, whose last
        // sub-authority is the account's relative ID.
        unsafe {
            let sid = (*account.0.as_mut_ptr().cast::<TOKEN_USER>()).User.Sid;
            let count = *GetSidSubAuthorityCount(sid);
            assert!(count > 0, "an account's SID ends with its relative ID");
            let id = GetSidSubAuthority(sid, u32::from(count) - 1);
            *id = (*id).wrapping_add(1);
        }
        Ok(account)
    }
}

/// Whether Windows records `account` as owner of the connected pipe.
///
/// # Safety
/// `account` must point to a valid SID for the duration of the call.
pub(super) unsafe fn pipe_owned_by(pipe: BorrowedHandle<'_>, account: PSID) -> io::Result<bool> {
    let mut owner = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: the handle is borrowed and the output slots are writable.
    let status = unsafe {
        GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(i32::from_ne_bytes(
            status.to_ne_bytes(),
        )));
    }
    let _descriptor = Local(descriptor);
    // SAFETY: the descriptor owns the returned SID and the caller keeps the account SID live.
    Ok(!owner.is_null() && unsafe { EqualSid(owner, account) } != 0)
}

/// Token information of `process`, stored in an aligned buffer.
pub(crate) fn token_info(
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
pub(crate) struct Local(pub(crate) *mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the allocation is this value's own.
        unsafe { LocalFree(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;

    use crate::platform::sockets;
    use crate::platform::sockets::ClientSocket;
    use crate::platform::system::random_u64;

    #[test]
    fn sec_15_pipe_owner_must_match_the_account_sid() {
        let name = format!(
            r"\\.\pipe\facade-framework-owner-test-{}-{:016x}",
            std::process::id(),
            random_u64()
        );
        let path = Path::new(&name);
        let _server = sockets::server_pipe(path).unwrap();
        let client = ClientSocket::connect(path).unwrap();
        let account = TokenUserSid::current().unwrap();
        let other: Vec<u16> = "S-1-5-21-1-2-3-1234"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut other_sid = null_mut();
        // SAFETY: the SID string is NUL-terminated and the result slot is writable.
        assert_ne!(
            unsafe { ConvertStringSidToSidW(other.as_ptr(), &mut other_sid) },
            0,
        );
        let other_sid = Local(other_sid);
        // SAFETY: both SID values own the storage returned by Windows.
        unsafe {
            assert!(pipe_owned_by(client.handle(), account.as_raw()).unwrap());
            assert!(!pipe_owned_by(client.handle(), other_sid.0).unwrap());
        }
    }
}
