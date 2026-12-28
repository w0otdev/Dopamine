//! Dopamine runs elevated, whereas a per-user uninstall registration can
//! be edited by a normal process. Ask Windows to launch it as the signed-in
//! user. ShellExecute in that context can still show a vendor's own UAC prompt.

use crate::registry::to_wide_null;
use crate::tweaks::{system_dir, POWERSHELL};
use std::ffi::OsString;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr::null;
use windows_sys::Win32::Foundation::{
    ERROR_BAD_IMPERSONATION_LEVEL, ERROR_DIRECTORY, ERROR_PRIVILEGE_NOT_HELD, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessAsUserW, CreateProcessWithTokenW, GetExitCodeProcess, WaitForSingleObject,
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, INFINITE, PROCESS_INFORMATION, STARTUPINFOW,
};

const START: &str = r#"
$ErrorActionPreference = 'Stop'
try {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.UseShellExecute = $true
    $info.FileName = $env:DOPAMINE_UNINSTALL_EXE
    $info.Arguments = $env:DOPAMINE_UNINSTALL_ARGS
    $info.WorkingDirectory = [Environment]::CurrentDirectory
    $env:DOPAMINE_UNINSTALL_EXE = $null
    $env:DOPAMINE_UNINSTALL_ARGS = $null
    $process = [Diagnostics.Process]::Start($info)
    if ($null -eq $process) { exit 1 }
    $process.WaitForExit()
    exit $process.ExitCode
} catch {
    $reason = $_.Exception.GetBaseException()
    if ($reason.NativeErrorCode) { exit $reason.NativeErrorCode }
    exit 1
}
"#;

// Keep every byte of the registered argument string out of the script, even
// for a quoted path containing PowerShell operators. The block is child-local.
fn environment(exe: &Path, args: &str) -> Vec<u16> {
    let mut entries: Vec<_> = std::env::vars_os()
        .filter(|(k, _)| {
            !k.eq_ignore_ascii_case("DOPAMINE_UNINSTALL_EXE")
                && !k.eq_ignore_ascii_case("DOPAMINE_UNINSTALL_ARGS")
        })
        .collect();
    entries.push((
        OsString::from("DOPAMINE_UNINSTALL_EXE"),
        exe.as_os_str().to_owned(),
    ));
    entries.push((
        OsString::from("DOPAMINE_UNINSTALL_ARGS"),
        OsString::from(args),
    ));
    entries.sort_by_cached_key(|(k, _)| k.to_ascii_uppercase());
    let mut block = Vec::new();
    for (key, value) in entries {
        block.extend(key.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Direct,
    SystemDirectory,
    SecondaryLogon,
}

// Prefer the desktop user's primary token directly. A handle commits this
// request. Never retry after a wait failure, cancellation or child exit.
fn start_helper<T>(mut start: impl FnMut(Method) -> io::Result<T>) -> io::Result<T> {
    let error = match start(Method::Direct) {
        Ok(process) => return Ok(process),
        Err(error) => error,
    };
    match error.raw_os_error().map(|n| n as u32) {
        Some(ERROR_DIRECTORY) => start(Method::SystemDirectory),
        Some(ERROR_PRIVILEGE_NOT_HELD | ERROR_BAD_IMPERSONATION_LEVEL) => {
            start(Method::SecondaryLogon)
        }
        _ => Err(error),
    }
}

fn spawn(
    token: &OwnedHandle,
    runner: &Path,
    block: &[u16],
    method: Method,
) -> io::Result<OwnedHandle> {
    // Both APIs use the verified desktop user's primary token. Keep both
    // working directories outside any vendor-provided path.
    let directory = if method == Method::Direct {
        runner
            .parent()
            .ok_or_else(|| io::Error::other("Missing PowerShell directory."))?
    } else {
        system_dir()
    };
    let program = to_wide_null(&runner.to_string_lossy());
    let working = to_wide_null(&directory.to_string_lossy());
    // Windows may modify this buffer, so build a fresh copy on each attempt.
    let mut command = to_wide_null(&format!(
        r#""{}" -NoLogo -NoProfile -NonInteractive -Command "{START}""#,
        runner.display()
    ));
    let flags = CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW;
    unsafe {
        let mut info: PROCESS_INFORMATION = zeroed();
        let mut startup: STARTUPINFOW = zeroed();
        startup.cb = size_of::<STARTUPINFOW>() as u32;
        let created = if method != Method::SecondaryLogon {
            CreateProcessAsUserW(
                token.as_raw_handle(),
                program.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                flags,
                block.as_ptr().cast(),
                working.as_ptr(),
                &startup,
                &mut info,
            )
        } else {
            CreateProcessWithTokenW(
                token.as_raw_handle(),
                0,
                program.as_ptr(),
                command.as_mut_ptr(),
                flags,
                block.as_ptr().cast(),
                working.as_ptr(),
                &startup,
                &mut info,
            )
        };
        if created == 0 {
            return Err(io::Error::last_os_error());
        }
        drop(OwnedHandle::from_raw_handle(info.hThread));
        Ok(OwnedHandle::from_raw_handle(info.hProcess))
    }
}

fn wait(process: OwnedHandle) -> io::Result<u32> {
    unsafe {
        let mut code = 0;
        if WaitForSingleObject(process.as_raw_handle(), INFINITE) != WAIT_OBJECT_0
            || GetExitCodeProcess(process.as_raw_handle(), &mut code) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(code)
    }
}

pub(super) fn launch_elevated(exe: &Path, args: &str) -> io::Result<u32> {
    let runner = system_dir().join(POWERSHELL);
    let mut command = Command::new(&runner);
    command
        .current_dir(system_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", START])
        .env("DOPAMINE_UNINSTALL_EXE", exe)
        .env("DOPAMINE_UNINSTALL_ARGS", args);
    let mut child = match command.spawn() {
        Err(error) if error.raw_os_error() == Some(ERROR_DIRECTORY as i32) => {
            let parent = runner
                .parent()
                .ok_or_else(|| io::Error::other("Missing PowerShell directory."))?;
            command.current_dir(parent).spawn()?
        }
        result => result?,
    };
    let status = child.wait().map_err(|error| {
        io::Error::other(format!("Could not verify uninstaller exit · {error}"))
    })?;
    Ok(status.code().map_or(1, |code| code as u32))
}

pub(super) fn launch(exe: &Path, args: &str) -> io::Result<u32> {
    let token = match crate::desktop::standard_user_token() {
        Ok(token) => token,
        Err(_) if crate::desktop::shell_is_same_elevated_user() => {
            return launch_elevated(exe, args);
        }
        Err(error) => return Err(io::Error::other(format!("Windows desktop · {error}"))),
    };
    let runner = system_dir().join(POWERSHELL);
    let block = environment(exe, args);
    let process = start_helper(|method| spawn(&token, &runner, &block, method)).map_err(
        |error| match error.raw_os_error().map(|n| n as u32) {
            Some(ERROR_BAD_IMPERSONATION_LEVEL) => {
                io::Error::other("Windows 1346 · Restart Windows Explorer and try again.")
            }
            Some(code) => io::Error::other(format!(
                "Windows {code} · Uninstaller could not start. {error}"
            )),
            None => error,
        },
    )?;
    wait(process)
        .map_err(|error| io::Error::other(format!("Could not verify uninstaller exit · {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_is_limited_to_one_failed_start_and_never_an_exit_code() {
        for code in [2, 5, 1223, 1602] {
            let result = start_helper::<()>(|method| {
                assert_eq!(method, Method::Direct);
                Err(io::Error::from_raw_os_error(code))
            });
            assert_eq!(result.unwrap_err().raw_os_error(), Some(code));
        }
        for (code, retry) in [
            (267, Method::SystemDirectory),
            (1314, Method::SecondaryLogon),
            (1346, Method::SecondaryLogon),
        ] {
            let mut calls = Vec::new();
            let result = start_helper::<()>(|method| {
                calls.push(method);
                Err(io::Error::from_raw_os_error(code))
            });
            assert_eq!(calls, [Method::Direct, retry]);
            assert_eq!(result.unwrap_err().raw_os_error(), Some(code));
            let result = start_helper(|method| {
                assert_eq!(method, Method::Direct);
                Ok(code)
            });
            assert_eq!(result.unwrap(), code);
        }
    }

    // Fixed probe only. It verifies the mock child is running as a standard
    // user, the launch parameters were cleared, and its exit code propagates.
    const PROBE: &str = concat!(
        r#"-NoProfile -NonInteractive -WindowStyle Hidden -Command ""#,
        "$who = [Security.Principal.WindowsIdentity]::GetCurrent(); ",
        "$user = [Security.Principal.WindowsPrincipal]::new($who); ",
        "if ($user.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { exit 2 }; ",
        "if ($env:DOPAMINE_UNINSTALL_EXE -or $env:DOPAMINE_UNINSTALL_ARGS) { exit 3 }; ",
        r#"exit 37""#,
    );

    #[test]
    fn real_desktop_token_launches_a_standard_user_probe() -> io::Result<()> {
        assert_eq!(launch(&system_dir().join(POWERSHELL), PROBE)?, 37);
        Ok(())
    }

    #[test]
    fn current_token_launch_clears_env_and_propagates_exit_code() -> io::Result<()> {
        let expect_admin = if crate::scanner::is_process_elevated() {
            "$true"
        } else {
            "$false"
        };
        let probe = format!(
            concat!(
                r#"-NoProfile -NonInteractive -WindowStyle Hidden -Command ""#,
                "$who = [Security.Principal.WindowsIdentity]::GetCurrent(); ",
                "$user = [Security.Principal.WindowsPrincipal]::new($who); ",
                "$isAdmin = $user.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator); ",
                "if ($isAdmin -ne {expect_admin}) {{ exit 2 }}; ",
                "if ($env:DOPAMINE_UNINSTALL_EXE -or $env:DOPAMINE_UNINSTALL_ARGS) {{ exit 3 }}; ",
                r#"exit 41""#,
            ),
            expect_admin = expect_admin,
        );
        assert_eq!(launch_elevated(&system_dir().join(POWERSHELL), &probe)?, 41);
        Ok(())
    }

    #[test]
    fn invalid_directory_recovers_with_the_same_desktop_token_as_production() -> io::Result<()> {
        let runner = system_dir().join(POWERSHELL);
        let block = environment(&runner, PROBE);
        let token = crate::desktop::standard_user_token()?;
        let process = start_helper(|method| match method {
            Method::Direct => Err(io::Error::from_raw_os_error(267)),
            Method::SystemDirectory => spawn(&token, &runner, &block, method),
            Method::SecondaryLogon => {
                panic!("Directory errors must use a different working directory")
            }
        })?;
        assert_eq!(wait(process)?, 37);
        Ok(())
    }
}
