//! Windows registry handles scoped to an explicit hive and WOW64 view.
//! A missing registration and an inaccessible one must never be conflated.

use crate::registry::to_wide_null;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND,
    ERROR_SUCCESS, FILETIME,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyExW, RegDeleteValueW, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
    RegQueryInfoKeyW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    KEY_SET_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_DWORD, REG_EXPAND_SZ, REG_LINK,
    REG_OPTION_OPEN_LINK, REG_SZ,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Scope {
    User,
    Machine64,
    Machine32,
}

impl Scope {
    // HKCU\Software is shared between 32 and 64 bit processes.
    pub const ALL: [Self; 3] = [Self::User, Self::Machine64, Self::Machine32];

    pub fn label(self) -> &'static str {
        match self {
            Self::User => "HKCU",
            Self::Machine64 => "HKLM",
            Self::Machine32 => "HKLM (32-bit)",
        }
    }

    fn view(self) -> u32 {
        match self {
            Self::User => 0,
            Self::Machine64 => KEY_WOW64_64KEY,
            Self::Machine32 => KEY_WOW64_32KEY,
        }
    }

    pub fn open(self, path: &str) -> io::Result<Option<Key>> {
        self.lookup(path, KEY_READ)
    }

    fn lookup(self, path: &str, access: u32) -> io::Result<Option<Key>> {
        let hive = if self == Self::User {
            HKEY_CURRENT_USER
        } else {
            HKEY_LOCAL_MACHINE
        };
        let mut key = None;
        let mut parts = path.split('\\').peekable();
        while let Some(part) = parts.next() {
            let parent = key.as_ref().map_or(hive, |k: &Key| k.handle);
            let rights = if parts.peek().is_none() {
                access
            } else {
                KEY_READ
            };
            key = Key::open(parent, self, part, rights)?;
            if key.is_none() {
                return Ok(None);
            }
        }
        Ok(key)
    }

    pub fn delete_value(self, path: &str, name: &str, expected: &Value) -> io::Result<bool> {
        let Some(key) = self.lookup(path, KEY_READ | KEY_SET_VALUE)? else {
            return Ok(false);
        };
        if key.value(name)?.as_ref() != Some(expected) {
            return Ok(false);
        }
        check(unsafe { RegDeleteValueW(key.handle, to_wide_null(name).as_ptr()) })?;
        Ok(true)
    }

    pub fn delete_tree(self, path: &str, expected: &[Node]) -> io::Result<bool> {
        let Some((parent, name)) = path.rsplit_once('\\') else {
            return Ok(false);
        };
        let Some(key) = self.open(parent)? else {
            return Ok(false);
        };
        let Some(root) = key.child(name)? else {
            return Ok(false);
        };
        if root.snapshot()? != expected {
            return Ok(false);
        }
        // Only remove reviewed, empty-of-subkeys nodes, children first. A new subkey
        // makes RegDeleteKeyExW fail instead of silently sweeping it into a tree delete.
        for node in expected.iter().rev() {
            let path = if node.relative.is_empty() {
                name.into()
            } else {
                format!(r"{name}\{}", node.relative)
            };
            let Some(current) = key.descendant(&path)? else {
                return Ok(false);
            };
            let info = current.info()?;
            if info.keys != 0
                || info.values != node.info.values
                || (node.info.keys == 0 && info.written != node.info.written)
            {
                return Ok(false);
            }
            let (parent, leaf) = match path.rsplit_once('\\') {
                Some((parent, leaf)) => {
                    let Some(parent) = key.descendant(parent)? else {
                        return Ok(false);
                    };
                    (Some(parent), leaf)
                }
                None => (None, path.as_str()),
            };
            let handle = parent.as_ref().map_or(key.handle, |p| p.handle);
            check(unsafe { RegDeleteKeyExW(handle, to_wide_null(leaf).as_ptr(), self.view(), 0) })?;
        }
        Ok(true)
    }
}

fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Value {
    kind: u32,
    data: Vec<u8>,
}

impl Value {
    pub fn text(&self) -> Option<String> {
        if !matches!(self.kind, REG_SZ | REG_EXPAND_SZ) || self.data.len() % 2 != 0 {
            return None;
        }
        let mut words: Vec<_> = self
            .data
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        while words.last() == Some(&0) {
            words.pop();
        }
        if words.contains(&0) {
            return None;
        }
        String::from_utf16(&words).ok()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Info {
    written: u64,
    keys: u32,
    values: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Node {
    relative: String,
    info: Info,
}

pub(super) struct Key {
    handle: HKEY,
    scope: Scope,
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.handle) };
    }
}

impl Key {
    fn open(parent: HKEY, scope: Scope, name: &str, access: u32) -> io::Result<Option<Self>> {
        if name.is_empty() || name.contains(['\\', '\0']) {
            return Err(io::Error::other("Invalid registry key name."));
        }
        let mut handle = null_mut();
        // Open each component as a link, including parents. Never follow a
        // registry symbolic link while running with administrator rights.
        let code = unsafe {
            RegOpenKeyExW(
                parent,
                to_wide_null(name).as_ptr(),
                REG_OPTION_OPEN_LINK,
                access | scope.view(),
                &mut handle,
            )
        };
        if matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(None);
        }
        check(code)?;
        let key = Self { handle, scope };
        if key
            .value("SymbolicLinkValue")?
            .is_some_and(|v| v.kind == REG_LINK)
        {
            return Err(io::Error::other("Registry link skipped."));
        }
        Ok(Some(key))
    }

    pub fn child(&self, name: &str) -> io::Result<Option<Self>> {
        Self::open(self.handle, self.scope, name, KEY_READ)
    }

    pub fn descendant(&self, path: &str) -> io::Result<Option<Self>> {
        let mut key = None;
        for part in path.split('\\') {
            key = key.as_ref().unwrap_or(self).child(part)?;
            if key.is_none() {
                break;
            }
        }
        Ok(key)
    }

    pub fn value(&self, name: &str) -> io::Result<Option<Value>> {
        let name = to_wide_null(name);
        let mut kind = 0;
        let mut length = 0;
        let query = |data: *mut u8, size: &mut u32, ty: &mut u32| unsafe {
            RegQueryValueExW(self.handle, name.as_ptr(), null(), ty, data, size)
        };
        let code = query(null_mut(), &mut length, &mut kind);
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(code)?;
        if length > 1024 * 1024 {
            return Err(io::Error::other("Registry value is too large."));
        }
        let mut data = vec![0; length as usize];
        check(query(data.as_mut_ptr(), &mut length, &mut kind))?;
        data.truncate(length as usize);
        Ok(Some(Value { kind, data }))
    }

    pub fn text(&self, name: &str) -> String {
        self.value(name)
            .ok()
            .flatten()
            .and_then(|v| v.text())
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    pub fn number(&self, name: &str) -> Option<u32> {
        let value = self.value(name).ok()??;
        if value.kind != REG_DWORD {
            return None;
        }
        Some(u32::from_le_bytes(value.data.try_into().ok()?))
    }

    pub fn keys(&self) -> io::Result<Vec<String>> {
        self.names(false)
    }
    pub fn values(&self) -> io::Result<Vec<String>> {
        self.names(true)
    }

    fn names(&self, values: bool) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        let mut buf = vec![0; 256];
        loop {
            let mut length = buf.len() as u32;
            let index = names.len() as u32;
            let result = unsafe {
                if values {
                    RegEnumValueW(
                        self.handle,
                        index,
                        buf.as_mut_ptr(),
                        &mut length,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                } else {
                    RegEnumKeyExW(
                        self.handle,
                        index,
                        buf.as_mut_ptr(),
                        &mut length,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                }
            };
            match result {
                ERROR_NO_MORE_ITEMS => return Ok(names),
                ERROR_MORE_DATA if buf.len() < 32768 => buf.resize(buf.len() * 2, 0),
                _ => check(result)?,
            }
            if result == ERROR_SUCCESS {
                let name = String::from_utf16(&buf[..length as usize])
                    .map_err(|_| io::Error::other("Invalid registry name."))?;
                if name.contains('\0') {
                    return Err(io::Error::other("Invalid registry name."));
                }
                names.push(name);
            }
        }
    }

    fn info(&self) -> io::Result<Info> {
        let mut time: FILETIME = unsafe { std::mem::zeroed() };
        let mut keys = 0;
        let mut values = 0;
        check(unsafe {
            RegQueryInfoKeyW(
                self.handle,
                null_mut(),
                null_mut(),
                null(),
                &mut keys,
                null_mut(),
                null_mut(),
                &mut values,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut time,
            )
        })?;
        let written = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        Ok(Info {
            written,
            keys,
            values,
        })
    }

    pub fn snapshot(&self) -> io::Result<Vec<Node>> {
        fn visit(key: &Key, relative: String, depth: u32, nodes: &mut Vec<Node>) -> io::Result<()> {
            let info = key.info()?;
            if depth > 24 || nodes.len() >= 4096 || info.keys > 4096 {
                return Err(io::Error::other("Registry branch is too large to review."));
            }
            if crate::scanner::contains_auth_or_session_path(std::path::Path::new(&relative))
                || key.values()?.iter().any(|name| {
                    crate::scanner::contains_auth_or_session_path(std::path::Path::new(name))
                })
            {
                return Err(io::Error::other("Protected registry data."));
            }
            nodes.push(Node {
                relative: relative.clone(),
                info,
            });
            let mut children = key.keys()?;
            children.sort_unstable();
            for name in children {
                let child = key
                    .child(&name)?
                    .ok_or_else(|| io::Error::other("Registry changed."))?;
                let path = if relative.is_empty() {
                    name
                } else {
                    format!(r"{relative}\{name}")
                };
                visit(&child, path, depth + 1, nodes)?;
            }
            Ok(())
        }
        let mut nodes = Vec::new();
        visit(self, String::new(), 0, &mut nodes)?;
        Ok(nodes)
    }
}
