use crate::registry::to_wide_null;
use std::io;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use windows_sys::core::{w, GUID};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
    ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::System::Power::{
    PowerEnumerate, PowerGetActiveScheme, PowerSetActiveScheme, ACCESS_SCHEME,
};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    HKEY_USERS, REG_BINARY, REG_DWORD, REG_NONE, REG_QWORD, REG_SZ, RRF_NOEXPAND, RRF_RT_ANY,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

pub(super) fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

// A second instance must not replace the saved original between backup and verification.
pub(super) struct ChangeGuard(HANDLE);

impl ChangeGuard {
    pub(super) fn acquire() -> io::Result<Self> {
        let handle = unsafe { CreateMutexW(null(), 0, w!("Global\\Dopamine.TweakPC")) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let guard = Self(handle);
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err(io::Error::other(
                "Another Dopamine window is changing settings.",
            ));
        }
        Ok(guard)
    }
}

impl Drop for ChangeGuard {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Value {
    // REG_NONE in the backup means the original value did not exist.
    Absent,
    Number(u32),
    Wide(u64),
    Text(String),
    Plan(u128),
}

#[derive(Clone, Copy)]
pub(super) enum Location<'a> {
    Registry(&'a str, &'a str),
    PowerPlan,
}

// The power editor and the previous backup format use unqualified HKCU paths.
fn split_path(path: &str) -> (HKEY, &str) {
    match path.split_once('\\') {
        Some(("HKLM", key)) => (HKEY_LOCAL_MACHINE, key),
        Some(("HKU", key)) => (HKEY_USERS, key),
        Some(("HKCU", key)) => (HKEY_CURRENT_USER, key),
        _ => (HKEY_CURRENT_USER, path),
    }
}

impl Location<'_> {
    pub(super) fn read(self) -> io::Result<Option<Value>> {
        let Self::Registry(key, name) = self else {
            return Ok(Some(Value::Plan(active_scheme()?)));
        };

        let (root, key) = split_path(key);
        let mut data = vec![0u8; MAX_VALUE_BYTES];
        let mut size = data.len() as u32;
        let mut kind = 0;
        let code = unsafe {
            RegGetValueW(
                root,
                to_wide_null(key).as_ptr(),
                to_wide_null(name).as_ptr(),
                RRF_RT_ANY | RRF_NOEXPAND,
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(code)?;
        data.truncate(size as usize);
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Unexpected setting format.");
        let value = match kind {
            REG_NONE if data.is_empty() => Value::Absent,
            REG_DWORD => Value::Number(u32::from_le_bytes(data.try_into().map_err(|_| invalid())?)),
            REG_QWORD => Value::Wide(u64::from_le_bytes(data.try_into().map_err(|_| invalid())?)),
            REG_BINARY => Value::Plan(u128::from_be_bytes(data.try_into().map_err(|_| invalid())?)),
            REG_SZ if size % 2 == 0 => {
                let mut words: Vec<u16> = data
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                if words.pop() != Some(0) || words.contains(&0) {
                    return Err(invalid());
                }
                Value::Text(String::from_utf16(&words).map_err(|_| invalid())?)
            }
            _ => return Err(invalid()),
        };
        Ok(Some(value))
    }

    pub(super) fn write(self, value: Option<&Value>) -> io::Result<()> {
        let Self::Registry(key, name) = self else {
            let Some(Value::Plan(id)) = value else {
                return Err(io::Error::other("Invalid power plan."));
            };
            return check(unsafe { PowerSetActiveScheme(null_mut(), &GUID::from_u128(*id)) });
        };

        let (root, key) = split_path(key);
        let key = to_wide_null(key);
        let name = to_wide_null(name);
        let Some(value) = value else {
            let code = unsafe { RegDeleteKeyValueW(root, key.as_ptr(), name.as_ptr()) };
            return if code == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                check(code)
            };
        };
        let (kind, bytes) = match value {
            Value::Absent => (REG_NONE, Vec::new()),
            Value::Wide(n) => (REG_QWORD, n.to_le_bytes().to_vec()),
            Value::Number(n) => (REG_DWORD, n.to_le_bytes().to_vec()),
            Value::Text(text) => (
                REG_SZ,
                to_wide_null(text)
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            ),
            Value::Plan(id) => (REG_BINARY, id.to_be_bytes().to_vec()),
        };
        if bytes.len() > MAX_VALUE_BYTES {
            return Err(io::Error::other("The setting is too large to verify."));
        }
        check(unsafe {
            RegSetKeyValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                kind,
                if bytes.is_empty() {
                    null()
                } else {
                    bytes.as_ptr().cast()
                },
                bytes.len() as u32,
            )
        })
    }
}

const MAX_VALUE_BYTES: usize = 64 * 1024;

pub(super) const fn guid_id(guid: GUID) -> u128 {
    ((guid.data1 as u128) << 96)
        | ((guid.data2 as u128) << 80)
        | ((guid.data3 as u128) << 64)
        | u64::from_be_bytes(guid.data4) as u128
}

pub(super) fn active_scheme() -> io::Result<u128> {
    let mut plan = null_mut();
    check(unsafe { PowerGetActiveScheme(null_mut(), &mut plan) })?;
    if plan.is_null() {
        return Err(io::Error::other(
            "Windows did not return an active power plan.",
        ));
    }
    let id = guid_id(unsafe { *plan });
    unsafe { LocalFree(plan.cast()) };
    Ok(id)
}

pub(super) fn power_schemes() -> io::Result<Vec<u128>> {
    let mut plans = Vec::new();
    loop {
        let mut plan = GUID::from_u128(0);
        let mut size = size_of::<GUID>() as u32;
        let code = unsafe {
            PowerEnumerate(
                null_mut(),
                null(),
                null(),
                ACCESS_SCHEME,
                plans.len() as u32,
                (&mut plan as *mut GUID).cast(),
                &mut size,
            )
        };
        if code == ERROR_NO_MORE_ITEMS {
            return Ok(plans);
        }
        check(code)?;
        plans.push(guid_id(plan));
    }
}
