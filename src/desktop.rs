//! Windows account checks shared by startup and the Apps removal worker.
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::{
    DuplicateTokenEx, EqualSid, GetTokenInformation, SecurityImpersonation, TokenElevation,
    TokenPrimary, TokenSessionId, TokenType, TokenUser, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

fn process_token(process: HANDLE, access: u32) -> io::Result<OwnedHandle> {
    let mut token = null_mut();
    unsafe {
        if OpenProcessToken(process, access, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(token))
    }
}

fn shell_token(access: u32) -> io::Result<OwnedHandle> {
    let mut pid = 0;
    unsafe {
        let window = GetShellWindow();
        if window.is_null() || GetWindowThreadProcessId(window, &mut pid) == 0 || pid == 0 {
            return Err(io::Error::other("Restart Windows Explorer and try again."));
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = OwnedHandle::from_raw_handle(process);
        process_token(process.as_raw_handle(), access)
    }
}

// TOKEN_USER contains a pointer into its own buffer. Keep both allocations
// alive until EqualSid has compared their contents.
fn token_user(token: &OwnedHandle) -> io::Result<Vec<u64>> {
    let mut buf = vec![0u64; 64];
    let mut len = 0;
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            (buf.len() * size_of::<u64>()) as u32,
            &mut len,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buf)
}

fn same_user(first: &OwnedHandle, second: &OwnedHandle) -> io::Result<bool> {
    let first = token_user(first)?;
    let second = token_user(second)?;
    Ok(unsafe {
        EqualSid(
            (*first.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*second.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        ) != 0
    })
}

/// UAC may have been approved with a different account's credentials.
pub(crate) fn elevated_as_different_user() -> bool {
    let Ok(shell) = shell_token(TOKEN_QUERY) else {
        return false;
    };
    let Ok(own) = process_token(unsafe { GetCurrentProcess() }, TOKEN_QUERY) else {
        return false;
    };
    matches!(same_user(&own, &shell), Ok(false))
}

// TokenType, TokenElevation and TokenSessionId are all one DWORD.
fn token_value(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<u32> {
    let mut value = 0u32;
    let mut length = 0;
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            (&mut value as *mut u32).cast(),
            size_of::<u32>() as u32,
            &mut length,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(value)
}

fn validate_user(
    primary: bool,
    elevated: bool,
    same_account: bool,
    same_session: bool,
) -> io::Result<()> {
    if !same_account || !same_session {
        return Err(io::Error::other(
            "Reopen Dopamine from your current Windows account.",
        ));
    }
    if !primary || elevated {
        return Err(io::Error::other(
            "Start Windows Explorer as a standard user and try again.",
        ));
    }
    Ok(())
}

/// Read the actual interactive user's primary token. A UAC linked token may
/// only support identification and cannot reliably start a process (1346).
pub(crate) fn standard_user_token() -> io::Result<OwnedHandle> {
    let own = process_token(unsafe { GetCurrentProcess() }, TOKEN_QUERY)?;
    let shell = shell_token(TOKEN_QUERY | TOKEN_DUPLICATE)?;
    validate_user(
        token_value(&shell, TokenType)? == TokenPrimary as u32,
        token_value(&shell, TokenElevation)? != 0,
        same_user(&own, &shell)?,
        token_value(&shell, TokenSessionId)? == token_value(&own, TokenSessionId)?,
    )?;
    let mut primary = null_mut();
    unsafe {
        if DuplicateTokenEx(
            shell.as_raw_handle(),
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY,
            null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(primary))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_sessions_standard_primary_token_is_allowed() {
        assert!(validate_user(true, false, true, true).is_ok());
        assert!(validate_user(false, false, true, true).is_err());
        assert!(validate_user(true, true, true, true).is_err());
        assert!(validate_user(true, false, false, true).is_err());
        assert!(validate_user(true, false, true, false).is_err());
    }
}
