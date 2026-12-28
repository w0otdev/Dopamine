use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_NO_MORE_FILES, HANDLE, HWND, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, FILE_ATTRIBUTE_REPARSE_POINT,
    FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapCompact, SetProcessWorkingSetSizeEx};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::UI::Shell::{
    IsUserAnAdmin, SHEmptyRecycleBinW, SHQueryRecycleBinW, ShellExecuteW, SHERB_NOCONFIRMATION,
    SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHQUERYRBINFO,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SW_SHOWNORMAL,
};

/// Keep the renderer's pages resident during the foreground completion animation.
/// A background scan can still return the working set to Windows.
pub fn trim_working_set() {
    unsafe {
        let foreground = GetForegroundWindow();
        let mut owner = 0;
        if !foreground.is_null() {
            GetWindowThreadProcessId(foreground, &mut owner);
        }
        if owner == std::process::id() {
            return;
        }
        let heap = GetProcessHeap();
        if !heap.is_null() {
            HeapCompact(heap, 0);
        }
        SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, 0);
    }
}

pub(super) const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
pub(super) const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;

pub(super) struct FindHandle(pub(super) HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
            unsafe {
                FindClose(self.0);
            }
        }
    }
}

pub fn is_reparse_or_cloud_only(attrs: u32) -> bool {
    (attrs
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN))
        != 0
}

/// True only for name-surrogate reparse points (NTFS junctions, symlinks, mount
/// points). Cloud-sync (OneDrive) and WOF/Dedup compressed entries clear bit 29.
pub(crate) fn is_directory_link(attrs: u32, reparse_tag: u32) -> bool {
    const IO_REPARSE_TAG_NAME_SURROGATE: u32 = 0x2000_0000;
    (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        && (reparse_tag & IO_REPARSE_TAG_NAME_SURROGATE) != 0
}

#[inline]
pub(super) fn is_auth_or_session_segment_bytes(seg_lower: &[u8]) -> bool {
    matches!(
        seg_lower,
        b"cookies"
            | b"cookies-journal"
            | b"login data"
            | b"login data for account"
            | b"web data"
            | b"local storage"
            | b"session storage"
            | b"indexeddb"
            | b"sessions"
            | b"session"
            | b"preferences"
            | b"secure preferences"
            | b"local state"
            | b"bookmarks"
            | b"history"
            | b"extension state"
            | b"extensions"
            | b"extension rules"
            | b"extension scripts"
            | b"dnr extension rules"
            | b"local extension settings"
            | b"sync extension settings"
            | b"managed extension settings"
            | b"service worker"
            | b"shared dictionary"
            | b"webstorage"
            | b"web applications"
            | b"component_crx_cache"
            | b"extensions_crx_cache"
            | b"scriptcache"
            | b"cachestorage"
            | b"sync data"
            | b"accounts"
            | b"key4.db"
            | b"key3.db"
            | b"logins.json"
            | b"cookies.sqlite"
            | b"places.sqlite"
            | b"cert9.db"
            | b"webappsstore.sqlite"
            | b"zalo.db"
            | b"tdata"
            | b"auth"
            | b"token"
            | b"tokens"
            | b"credentials"
            | b"vault"
            | b"wallet"
            | b"keystore"
    ) || seg_lower.starts_with(b"cookies.sqlite")
        || seg_lower.starts_with(b"places.sqlite")
        || seg_lower.starts_with(b"webappsstore.sqlite")
        || seg_lower.starts_with(b"login data")
        || seg_lower.starts_with(b"zalo.db")
}

#[inline]
pub(super) fn is_auth_or_session_segment_u16(name: &[u16]) -> bool {
    // Exact names and protected prefixes are all short ASCII strings. A
    // non-ASCII suffix must not hide a prefix such as "Login Data".
    let mut lower = [0u8; 64];
    let len = name.len().min(lower.len());
    for (dst, &unit) in lower.iter_mut().zip(name) {
        *dst = u8::try_from(unit).unwrap_or(0xff).to_ascii_lowercase();
    }
    is_auth_or_session_segment_bytes(&lower[..len])
}

pub fn contains_auth_or_session_path(path: &Path) -> bool {
    let mut lower = [0u8; 64];
    path.components().any(|component| {
        let bytes = component.as_os_str().as_encoded_bytes();
        let len = bytes.len().min(lower.len());
        lower[..len].copy_from_slice(&bytes[..len]);
        lower[..len].make_ascii_lowercase();
        is_auth_or_session_segment_bytes(&lower[..len])
    })
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn query_disk_space(root: &str) -> Option<(u64, u64, u64)> {
    let wide = to_wide_null(root);
    let mut free_avail: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    let ok =
        unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_avail, &mut total, &mut total_free) };
    if ok != 0 && total > 0 {
        Some((total, total.saturating_sub(total_free), free_avail))
    } else {
        None
    }
}

pub(super) fn drive_letter(path: &Path) -> Option<char> {
    let std::path::Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    match prefix.kind() {
        std::path::Prefix::Disk(letter) if path.has_root() => {
            Some((letter as char).to_ascii_uppercase())
        }
        _ => None,
    }
}

pub fn list_fixed_drives() -> Vec<String> {
    const DRIVE_FIXED: u32 = 3;
    let profile_letter = std::env::var_os("USERPROFILE").and_then(|p| drive_letter(Path::new(&p)));

    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for idx in 0..26u32 {
        if (mask & (1 << idx)) == 0 {
            continue;
        }
        let letter = (b'A' + idx as u8) as char;
        let root = format!("{letter}:\\");
        let wide = to_wide_null(&root);
        let dtype = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if dtype == DRIVE_FIXED && query_disk_space(&root).is_some() {
            drives.push((letter, root));
        }
    }

    if let Some(profile) = profile_letter {
        drives.sort_by_key(|(letter, _)| (*letter != profile, *letter));
    }
    drives.into_iter().map(|(_, r)| r).collect()
}

pub(crate) fn query_recycle_bin(root: &str) -> Option<(u64, u64)> {
    let wide = to_wide_null(root);
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    let hr = unsafe { SHQueryRecycleBinW(wide.as_ptr(), &mut info) };
    (hr == 0).then(|| (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64))
}

pub(super) fn empty_recycle_bin_api(root: &str) -> bool {
    let wide = to_wide_null(root);
    unsafe {
        SHEmptyRecycleBinW(
            std::ptr::null_mut(),
            wide.as_ptr(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        ) == 0
    }
}

pub fn is_process_elevated() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Current time as a Windows FILETIME (100 ns ticks since 1601).
pub(super) fn filetime_now() -> u64 {
    const UNIX_TO_FILETIME: u64 = 116_444_736_000_000_000;
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| (d.as_nanos() / 100) as u64 + UNIX_TO_FILETIME)
}

/// Temp files written in the last day may belong to an installer that is still running.
const TEMP_KEEP_TICKS: u64 = 24 * 3600 * 10_000_000;

pub(super) fn temp_cutoff(root: &Path) -> Option<u64> {
    let name = root.file_name()?.to_string_lossy();
    name.to_ascii_lowercase()
        .contains("temp")
        .then(|| filetime_now().saturating_sub(TEMP_KEEP_TICKS))
}

pub(crate) fn last_written(data: &WIN32_FIND_DATAW) -> u64 {
    ((data.ftLastWriteTime.dwHighDateTime as u64) << 32) | data.ftLastWriteTime.dwLowDateTime as u64
}

pub fn relaunch_as_admin(hwnd: HWND, drive_root: &str, clear_arg: Option<&str>) -> bool {
    let trimmed = drive_root.trim();
    let Some(letter) = trimmed
        .as_bytes()
        .first()
        .filter(|b| b.is_ascii_alphabetic())
    else {
        return false;
    };
    // A trailing backslash inside quotes would escape the closing quote on Windows.
    let mut params = format!("--deep --drive {}:", letter.to_ascii_uppercase() as char);
    if let Some(arg) = clear_arg {
        params.push_str(" --clear ");
        params.push_str(arg);
    }
    launch_elevated(hwnd, &params)
}

pub fn launch_elevated(hwnd: HWND, params: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let op_w = to_wide_null("runas");
    let exe_w: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let params_w = to_wide_null(params);
    let ret = unsafe {
        ShellExecuteW(
            hwnd,
            op_w.as_ptr(),
            exe_w.as_ptr(),
            params_w.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    (ret as isize) > 32
}

pub fn is_path_admin_protected(path: &Path) -> bool {
    let lower = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    lower.contains("\\windows\\")
        || lower.contains("\\programdata\\")
        || lower.contains("\\program files\\")
        || lower.contains("\\program files (x86)\\")
        || lower.contains("\\$windows.~bt")
        || lower.contains("\\$windows.~ws")
        || lower.ends_with("\\memory.dmp")
}

pub(crate) fn parse_recycle_metadata(data: &[u8]) -> Option<(String, u64, u64)> {
    if data.len() < 28 {
        return None;
    }
    let version = u64::from_le_bytes(data[0..8].try_into().ok()?);
    let orig_size = u64::from_le_bytes(data[8..16].try_into().ok()?);
    let deleted_ft = u64::from_le_bytes(data[16..24].try_into().ok()?);
    let path_offset = match version {
        1 => 24,
        2 => {
            if data.len() < 32 {
                return None;
            }
            28
        }
        _ => return None,
    };
    let u16_slice: Vec<u16> = data[path_offset..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&w| w != 0)
        .collect();
    if u16_slice.is_empty() {
        return None;
    }
    Some((String::from_utf16_lossy(&u16_slice), orig_size, deleted_ft))
}

#[cfg(test)]
pub fn parse_recycle_i_file(data: &[u8]) -> Option<String> {
    let (full, _, _) = parse_recycle_metadata(data)?;
    full.rsplit(['\\', '/'])
        .find(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or(Some(full))
}

pub(crate) fn normalize_key(path: &Path) -> String {
    let mut out = String::new();
    normalize_str_key_into(&path.to_string_lossy(), &mut out);
    out
}

pub(super) fn normalize_str_key_into(s: &str, out: &mut String) {
    out.clear();
    let s = s.trim_end_matches(['\\', '/']);
    if s.as_bytes().contains(&b'/') {
        out.reserve(s.len());
        out.extend(s.chars().map(|c| if c == '/' { '\\' } else { c }));
    } else {
        out.push_str(s);
    }
    out.make_ascii_lowercase();
}

pub fn shorten_path_str(s: &str, user_profile: Option<&Path>) -> String {
    if let Some(up) = user_profile {
        let up_s = up.to_string_lossy();
        let up_norm = up_s.trim_end_matches(['\\', '/']);
        if s.as_bytes()
            .get(..up_norm.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(up_norm.as_bytes()))
            && (s.len() == up_norm.len() || matches!(s.as_bytes()[up_norm.len()], b'\\' | b'/'))
        {
            let rest = &s[up_norm.len()..];
            if rest.is_empty() {
                return "~".to_string();
            }
            return format!("~{rest}");
        }
    }
    s.to_owned()
}

pub(super) fn has_claimed_or_excluded(key: &str, claimed: &HashSet<String>) -> bool {
    if claimed.contains(key) {
        return true;
    }
    let mut cur = key;
    while let Some(pos) = cur.rfind('\\') {
        cur = &cur[..pos];
        if claimed.contains(cur) {
            return true;
        }
    }
    false
}

fn build_extended_path(path: &str, buf: &mut Vec<u16>) {
    buf.clear();
    let trimmed = path.trim_end_matches(['\\', '/']);
    // UTF-8 byte length bounds the UTF-16 unit count. Leave room for \\?\ and \* plus NUL.
    buf.reserve(trimmed.len() + 7);
    if !trimmed.starts_with(r"\\") {
        buf.extend(br"\\?\".iter().map(|&b| u16::from(b)));
    }
    if trimmed.is_ascii() && !trimmed.as_bytes().contains(&b'/') {
        buf.extend(trimmed.as_bytes().iter().map(|&b| u16::from(b)));
    } else {
        buf.extend(
            trimmed
                .encode_utf16()
                .map(|w| if w == b'/' as u16 { b'\\' as u16 } else { w }),
        );
    }
}

pub(super) fn build_extended_dir_prefix(dir: &str, buf: &mut Vec<u16>) -> usize {
    build_extended_path(dir, buf);
    buf.push(b'\\' as u16);
    buf.len()
}

pub(crate) fn build_extended_file_path(path: &str, buf: &mut Vec<u16>) {
    build_extended_path(path, buf);
    buf.push(0);
}

/// Builds a `\\?\<dir>\*\0` UTF-16 pattern for `FindFirstFileExW` without `MAX_PATH` limits.
pub fn build_extended_search_pattern(dir: &str, buf: &mut Vec<u16>) {
    build_extended_dir_prefix(dir, buf);
    buf.extend_from_slice(&[b'*' as u16, 0]);
}

pub(crate) fn entry_name(data: &WIN32_FIND_DATAW) -> &[u16] {
    let name = &data.cFileName;
    &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())]
}

pub(crate) fn is_dot_entry(name: &[u16]) -> bool {
    const DOT: u16 = b'.' as u16;
    matches!(name, [DOT] | [DOT, DOT])
}

// A lossy conversion could redirect an operation to a different sibling
// whose name actually contains the replacement character.
pub(crate) fn set_child_name(path: &mut String, prefix_len: usize, name: &[u16]) -> bool {
    path.truncate(prefix_len);
    for decoded in char::decode_utf16(name.iter().copied()) {
        let Ok(ch) = decoded else {
            return false;
        };
        path.push(ch);
    }
    true
}

pub(crate) fn file_size(data: &WIN32_FIND_DATAW) -> u64 {
    ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64
}

/// Both discovery and accounting use the same Win32 metadata and path rules.
/// A partial directory can contribute to the current scan, but is never cached.
pub(crate) fn visit_entries(
    pattern: &[u16],
    cancel: &AtomicBool,
    mut visit: impl FnMut(&WIN32_FIND_DATAW),
) -> bool {
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return false;
    }
    let _guard = FindHandle(handle);
    while !cancel.load(Ordering::Relaxed) {
        if !is_reparse_or_cloud_only(data.dwFileAttributes) {
            visit(&data);
        }
        if unsafe { FindNextFileW(handle, &mut data) } == 0 {
            return unsafe { GetLastError() } == ERROR_NO_MORE_FILES;
        }
    }
    false
}
