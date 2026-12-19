mod browser;
mod prune;
mod queue;

use self::prune::PrunePlan;
use self::queue::WorkQueue;
use crate::model::{
    Category, CategoryStats, CleanItem, CleanTarget, ClearSelection, DiskSnapshot, WorkerEvent,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::num::{NonZeroU16, NonZeroU32};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FileBasicInfo, FileDispositionInfo, FindClose, FindExInfoBasic,
    FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetFinalPathNameByHandleW, GetLogicalDrives, SetFileInformationByHandle, DELETE,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FILE_DISPOSITION_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES,
    FIND_FIRST_EX_LARGE_FETCH, OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Memory::{
    GetProcessHeap, HeapCompact, SetProcessWorkingSetSizeEx,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::{
    IsUserAnAdmin, SHEmptyRecycleBinW, SHFileOperationW, SHQueryRecycleBinW, ShellExecuteW,
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FO_DELETE,
    SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHFILEOPSTRUCTW, SHQUERYRBINFO,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetShellWindow, GetWindowThreadProcessId, SW_SHOWNORMAL,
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

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
const MIN_DUP_BYTES: u64 = 1_048_576; // 1 MB
const MIN_INSTALLER_BYTES: u64 = 1_048_576; // 1 MB

struct FindHandle(HANDLE);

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
    (attrs & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN))
        != 0
}

#[inline]
fn is_auth_or_session_segment_bytes(seg_lower: &[u8]) -> bool {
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
fn is_auth_or_session_segment_u16(name: &[u16]) -> bool {
    if name.len() > 64 {
        let s = String::from_utf16_lossy(name).to_ascii_lowercase();
        return is_auth_or_session_segment_bytes(s.as_bytes());
    }
    let mut lower = [0u8; 64];
    for (i, &w) in name.iter().enumerate() {
        if w > 0x7F {
            return false;
        }
        lower[i] = (w as u8).to_ascii_lowercase();
    }
    is_auth_or_session_segment_bytes(&lower[..name.len()])
}

/// Hard denylist ensuring browser/social logins, cookies, tokens, and session DBs are NEVER deleted.
pub fn contains_auth_or_session_path(path: &Path) -> bool {
    for comp in path.components() {
        let s = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        if is_auth_or_session_segment_bytes(s.as_bytes()) {
            return true;
        }
    }
    false
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn query_disk_space(root: &str) -> Option<(u64, u64, u64)> {
    let wide = to_wide_null(root);
    let mut free_avail: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_avail,
            &mut total,
            &mut total_free,
        )
    };
    if ok != 0 && total > 0 {
        Some((total, total.saturating_sub(total_free), free_avail))
    } else {
        None
    }
}

pub fn list_fixed_drives() -> Vec<String> {
    const DRIVE_FIXED: u32 = 3;
    let profile_letter = std::env::var_os("USERPROFILE").and_then(|p| {
        let s = p.to_string_lossy();
        let bytes = s.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' {
            Some((bytes[0] as char).to_ascii_uppercase())
        } else {
            None
        }
    });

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

    if let Some(os_l) = profile_letter {
        drives.sort_by_key(|(l, _)| if *l == os_l { (0u8, *l) } else { (1u8, *l) });
    }
    drives.into_iter().map(|(_, r)| r).collect()
}

fn query_recycle_bin(root: &str) -> Option<(u64, u64)> {
    let wide = to_wide_null(root);
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    let hr = unsafe { SHQueryRecycleBinW(wide.as_ptr(), &mut info) };
    (hr == 0).then(|| (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64))
}

fn empty_recycle_bin_api(root: &str) -> bool {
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

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Returns the TOKEN_USER buffer of a process (u64 storage keeps it pointer-aligned).
fn token_user(process: HANDLE) -> Option<Vec<u64>> {
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let _token = OwnedHandle(token);
    let mut buf = vec![0u64; 64];
    let mut len = 0u32;
    let ok = unsafe {
        GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut len)
    };
    (ok != 0).then_some(buf)
}

/// True when UAC was approved with another account's credentials. HKCU and
/// %LOCALAPPDATA% would then belong to that admin, not the signed-in user.
pub fn elevated_as_different_user() -> bool {
    let shell = unsafe { GetShellWindow() };
    if shell.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(shell, &mut pid) };
    if pid == 0 {
        return false;
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    let _process = OwnedHandle(process);
    let (Some(shell_user), Some(own_user)) = (token_user(process), token_user(unsafe { GetCurrentProcess() })) else {
        return false;
    };
    unsafe {
        EqualSid(
            (*shell_user.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*own_user.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        ) == 0
    }
}

/// True when an open handle still resolves to `expected` (a `\\?\` path without NUL).
/// A folder swapped for a junction after it was listed resolves somewhere else.
fn handle_resolves_to(handle: HANDLE, expected: &[u16]) -> bool {
    thread_local! {
        static FINAL_PATH: RefCell<Vec<u16>> = RefCell::new(vec![0; 1024]);
    }
    FINAL_PATH.with_borrow_mut(|buf| loop {
        let n = unsafe {
            GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, 0)
        } as usize;
        if n == 0 {
            return false;
        }
        if n >= buf.len() {
            buf.resize(n + 1, 0);
            continue;
        }
        let resolved = &buf[..n];
        if resolved == expected {
            return true;
        }
        let plain = |path: &[u16]| {
            String::from_utf16_lossy(path).trim_start_matches(r"\\?\").to_lowercase()
        };
        return plain(resolved) == plain(expected);
    })
}

/// Deletes a file or an empty folder through a handle that does not follow reparse
/// points, and only if the path was not redirected since it was listed. This keeps an
/// elevated clean inside user-writable folders (Temp, caches) from being steered into
/// system folders by a junction swap. `wide` is a NUL-terminated `\\?\` path.
fn delete_path_checked(wide: &[u16], clear_readonly: bool) -> bool {
    let path = wide.strip_suffix(&[0]).unwrap_or(wide);
    let access = DELETE | FILE_READ_ATTRIBUTES | if clear_readonly { FILE_WRITE_ATTRIBUTES } else { 0 };
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return false;
    }
    let _guard = OwnedHandle(handle);
    if !handle_resolves_to(handle, path) {
        return false;
    }
    unsafe {
        if clear_readonly {
            let mut basic: FILE_BASIC_INFO = std::mem::zeroed();
            basic.FileAttributes = FILE_ATTRIBUTE_NORMAL;
            SetFileInformationByHandle(
                handle,
                FileBasicInfo,
                (&basic as *const FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            );
        }
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        SetFileInformationByHandle(
            handle,
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        ) != 0
    }
}

/// Pin the original against changes while the shell recycles its copy. Read
/// through the verified handle, never reopen a path after validating it.
fn open_personal_file(path: &Path, share: u32) -> Option<(File, fs::Metadata)> {
    if !path.is_absolute() || contains_auth_or_session_path(path) {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode(share)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    let mut wide = Vec::new();
    build_extended_file_path(path.to_str()?, &mut wide);
    if !meta.is_file()
        || is_reparse_or_cloud_only(meta.file_attributes())
        || !handle_resolves_to(file.as_raw_handle(), &wide[..wide.len() - 1])
    {
        return None;
    }
    Some((file, meta))
}

fn recycle_verified_duplicate(
    path: &Path,
    original: &Path,
    bytes: u64,
    written: u64,
    buf: &mut [u8],
    cancel: &AtomicBool,
) -> bool {
    if normalize_key(path) == normalize_key(original) {
        return false;
    }
    let Some((mut kept, original_meta)) = open_personal_file(original, FILE_SHARE_READ) else {
        return false;
    };
    let Some((mut copy, meta)) = open_personal_file(path, FILE_SHARE_READ | FILE_SHARE_DELETE) else {
        return false;
    };
    meta.len() == bytes
        && original_meta.len() == bytes
        && meta.last_write_time() == written
        && same_file_contents(&mut copy, &mut kept, bytes, buf, cancel).unwrap_or(false)
        && recycle_file(path)
}

fn recycle_download(path: &Path, bytes: u64, written: u64, user: &Path) -> bool {
    if path.parent() != Some(user.join("Downloads").as_path()) {
        return false;
    }
    let Some((_file, meta)) = open_personal_file(path, FILE_SHARE_READ | FILE_SHARE_DELETE) else {
        return false;
    };
    meta.len() == bytes && meta.last_write_time() == written && recycle_file(path)
}

fn recycle_file(path: &Path) -> bool {
    // The shell accepts paths, not file handles. Ask Windows to warn if
    // recycling is impossible. Never retry a failed move as a direct delete.
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    rc == 0 && op.fAnyOperationsAborted == 0 && !path.exists()
}

/// Current time as a Windows FILETIME (100 ns ticks since 1601).
fn filetime_now() -> u64 {
    const UNIX_TO_FILETIME: u64 = 116_444_736_000_000_000;
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| (d.as_nanos() / 100) as u64 + UNIX_TO_FILETIME)
}

/// Temp files written in the last day may belong to an installer that is still running.
const TEMP_KEEP_TICKS: u64 = 24 * 3600 * 10_000_000;

pub fn relaunch_as_admin(hwnd: HWND, drive_root: &str, clear_arg: Option<&str>) -> bool {
    let trimmed = drive_root.trim();
    let Some(letter) = trimmed.as_bytes().first().filter(|b| b.is_ascii_alphabetic()) else {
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
    let lower = path.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    lower.contains("\\windows\\")
        || lower.contains("\\programdata\\")
        || lower.contains("\\program files\\")
        || lower.contains("\\program files (x86)\\")
        || lower.contains("\\$windows.~bt")
        || lower.contains("\\$windows.~ws")
        || lower.ends_with("\\memory.dmp")
}

#[cfg(test)]
pub fn parse_recycle_i_file(data: &[u8]) -> Option<String> {
    if data.len() < 28 {
        return None;
    }
    let version = u64::from_le_bytes(data[0..8].try_into().ok()?);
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
    let full = String::from_utf16_lossy(&u16_slice);
    full.rsplit(['\\', '/'])
        .find(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or(Some(full))
}

fn normalize_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('/', "\\");
    s.trim_end_matches('\\').to_ascii_lowercase()
}

fn normalize_str_key_into(s: &str, out: &mut String) {
    out.clear();
    out.reserve(s.len());
    // Per-char (not per-byte) so non-ASCII paths match normalize_key.
    for c in s.chars() {
        out.push(if c == '/' { '\\' } else { c.to_ascii_lowercase() });
    }
    while out.ends_with('\\') {
        out.pop();
    }
}

pub fn shorten_path_str(s: &str, user_profile: Option<&Path>) -> String {
    if let Some(up) = user_profile {
        let up_s = up.to_string_lossy();
        let up_norm = up_s.trim_end_matches(['\\', '/']);
        if s.as_bytes()
            .get(..up_norm.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(up_norm.as_bytes()))
            && (s.len() == up_norm.len()
                || matches!(s.as_bytes()[up_norm.len()], b'\\' | b'/'))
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

fn is_universal_cache_dirname(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "cache"
            | "cache_data"
            | "code cache"
            | "gpucache"
            | "dawncache"
            | "dawngraphitecache"
            | "dawnwebgpucache"
            | "grshadercache"
            | "shadercache"
            | "cacheddata"
            | "cachedextensionvsixs"
            | "cache2"
            | "startupcache"
            | "jumplistcache"
            | "shader-cache"
            | "htmlcache"
            | "media cache"
            | "browsermetrics"
            | "imagecache"
            | "stickercache"
            | "mediacache"
            | "squirreltemp"
    )
}

fn discover_dynamic_caches_under(parent: &Path, cancel: &AtomicBool) -> Vec<PathBuf> {
    fn visit(dir: &Path, depth: u8, out: &mut Vec<PathBuf>, cancel: &AtomicBool) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let parent_name = dir.file_name().unwrap_or_default();
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            // Windows returns the attributes with the directory listing. Filter
            // files, cloud entries and junctions before constructing a path.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_dir() || is_reparse_or_cloud_only(meta.file_attributes()) {
                continue;
            }
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            let name = name.to_ascii_lowercase();
            // Each ancestor has already passed this check before descent.
            if is_auth_or_session_segment_bytes(name.as_bytes())
                || name == "sccache"
                || (depth == 2 && name == "windows" && parent_name.eq_ignore_ascii_case("microsoft"))
            {
                continue;
            }
            if is_universal_cache_dirname(&name)
                || (depth == 1 && name.ends_with("-updater"))
                || (name == "reports" && parent_name.eq_ignore_ascii_case("crashpad"))
            {
                out.push(entry.path());
            } else if depth < 6 {
                visit(&entry.path(), depth + 1, out, cancel);
            }
        }
    }

    let mut out = Vec::new();
    if !contains_auth_or_session_path(parent)
        && fs::symlink_metadata(parent)
            .is_ok_and(|meta| meta.is_dir() && !is_reparse_or_cloud_only(meta.file_attributes()))
    {
        visit(parent, 1, &mut out, cancel);
    }
    out
}

fn is_file_in_use(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !is_reparse_or_cloud_only(meta.file_attributes()) => {
            // An exclusive read detects an existing writer. An inaccessible
            // lock also means we cannot establish that the profile is idle.
            OpenOptions::new().read(true).share_mode(0).open(path).is_err()
        }
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

pub fn is_browser_cache_in_use(cache_dir: &Path) -> bool {
    let leaf = cache_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        leaf.as_str(),
        "reports" | "browsermetrics" | "crashes" | "logs" | "log" | "temp"
    ) {
        return false;
    }

    let cache_data = cache_dir.join("Cache_Data");
    for base in [cache_dir, cache_data.as_path()] {
        for fname in ["data_0", "index", "the-real-index", "LOCK"] {
            if is_file_in_use(&base.join(fname)) {
                return true;
            }
        }
    }

    for anc in cache_dir.ancestors().skip(1).take(4) {
        if is_file_in_use(&anc.join("lockfile")) || is_file_in_use(&anc.join("parent.lock")) {
            return true;
        }
    }
    false
}

fn finalize_non_nested_roots(mut candidates: Vec<PathBuf>) -> Vec<PathBuf> {
    candidates.sort_by_key(|p| p.as_os_str().len());
    let mut claimed = HashSet::new();
    let mut out = Vec::new();
    for path in candidates {
        let key = normalize_key(&path);
        if has_claimed_or_excluded(&key, &claimed) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir()
            && !is_reparse_or_cloud_only(meta.file_attributes())
            && !contains_auth_or_session_path(&path)
            && !is_browser_cache_in_use(&path)
        {
            claimed.insert(key);
            out.push(path);
        }
    }
    out
}

fn discover_safe_cache_roots(
    user_profile: &Path,
    local_appdata: &Path,
    appdata: &Path,
    drive_root: &str,
    deep_mode: bool,
    cancel: &AtomicBool,
) -> Vec<PathBuf> {
    let mut candidates = vec![
        local_appdata.join("Temp"),
        local_appdata.join("CrashDumps"),
        local_appdata.join("SquirrelTemp"),
        local_appdata.join("cache"),
        local_appdata.join("D3DSCache"),
        local_appdata.join("NVIDIA").join("DXCache"),
        local_appdata.join("NVIDIA").join("GLCache"),
        local_appdata.join("NVIDIA Corporation").join("NV_Cache"),
        local_appdata.join("AMD").join("DxCache"),
        local_appdata.join("AMD").join("GLCache"),
        local_appdata.join("Intel").join("ShaderCache"),
        local_appdata.join("Spotify").join("Data"),
        local_appdata.join("Spotify").join("Browser"),
        local_appdata.join("Steam").join("htmlcache"),
        local_appdata.join("Steam").join("appcache").join("httpcache"),
        local_appdata.join("DiscordPhoenix").join("crashes"),
        local_appdata.join("DiscordPhoenix").join("logs"),
        local_appdata.join("Microsoft").join("Windows").join("INetCache"),
        local_appdata
            .join("Microsoft")
            .join("Windows")
            .join("WER")
            .join("ReportArchive"),
        local_appdata
            .join("Microsoft")
            .join("Windows")
            .join("WER")
            .join("ReportQueue"),
        user_profile.join(".thumbnails"),
        PathBuf::from(format!("{drive_root}Windows\\Temp")),
        PathBuf::from(format!("{drive_root}Windows\\Logs")),
        PathBuf::from(format!("{drive_root}Windows\\Panther")),
        PathBuf::from(format!("{drive_root}Windows\\Minidump")),
        PathBuf::from(format!("{drive_root}Windows\\LiveKernelReports")),
        PathBuf::from(format!("{drive_root}ProgramData\\Microsoft\\Windows\\WER\\ReportArchive")),
        PathBuf::from(format!("{drive_root}ProgramData\\Microsoft\\Windows\\WER\\ReportQueue")),
        PathBuf::from(format!("{drive_root}ProgramData\\Microsoft\\Windows\\WER\\Temp")),
        PathBuf::from(format!("{drive_root}ProgramData\\Microsoft\\Windows\\DeliveryOptimization\\Cache")),
        PathBuf::from(format!("{drive_root}Windows\\ServiceProfiles\\NetworkService\\AppData\\Local\\Microsoft\\Windows\\DeliveryOptimization\\Cache")),
        PathBuf::from(format!("{drive_root}Program Files (x86)\\Google\\GoogleUpdater\\crx_cache")),
        PathBuf::from(format!("{drive_root}Program Files\\Google\\GoogleUpdater\\crx_cache")),
        local_appdata.join("Google").join("GoogleUpdater").join("crx_cache"),
        PathBuf::from(format!("{drive_root}Program Files (x86)\\Google\\Update\\Download")),
        PathBuf::from(format!("{drive_root}Program Files\\Google\\Update\\Download")),
        local_appdata.join("Google").join("Update").join("Download"),
        PathBuf::from(format!("{drive_root}Program Files (x86)\\Microsoft\\EdgeUpdate\\Download")),
        PathBuf::from(format!("{drive_root}Program Files\\Microsoft\\EdgeUpdate\\Download")),
        local_appdata.join("Microsoft").join("EdgeUpdate").join("Download"),
    ];

    for zalo_base in [
        local_appdata.join("ZaloPC"),
        appdata.join("ZaloData"),
        local_appdata.join("Zalo"),
    ] {
        for leaf in [
            "Cache",
            "GPUCache",
            "Code Cache",
            "DawnCache",
            "ImageCache",
            "StickerCache",
            "MediaCache",
            "Temp",
            "Log",
            "Logs",
        ] {
            candidates.push(zalo_base.join(leaf));
        }
    }

    std::thread::scope(|scope| {
        let roaming = scope.spawn(|| discover_dynamic_caches_under(appdata, cancel));
        candidates.extend(discover_dynamic_caches_under(local_appdata, cancel));
        candidates.extend(roaming.join().unwrap());
    });
    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    if deep_mode {
        candidates.extend(deep_cache_candidates(local_appdata, appdata, drive_root));
    }
    let mut roots = Vec::new();
    for root in finalize_non_nested_roots(candidates) {
        let stores = browser::stores(&root, user_profile);
        if stores.is_empty() {
            roots.push(root);
            continue;
        }
        for name in stores {
            let store = root.join(name);
            if browser::available(&store, user_profile) && !is_browser_cache_in_use(&store) {
                roots.push(store);
            }
        }
    }
    roots
}

pub fn discover_uwp_package_caches(local_appdata: &Path) -> Vec<PathBuf> {
    let packages = local_appdata.join("Packages");
    if !fs::symlink_metadata(&packages)
        .is_ok_and(|m| m.is_dir() && !is_reparse_or_cloud_only(m.file_attributes()))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(&packages) else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if is_reparse_or_cloud_only(meta.file_attributes()) || !meta.is_dir() {
            continue;
        }
        let pkg = entry.path();
        for sub in [
            pkg.join("TempState"),
            pkg.join("AC").join("Temp"),
            pkg.join("AC").join("INetCache"),
        ] {
            if sub.is_dir() && !contains_auth_or_session_path(&sub) {
                out.push(sub);
            }
        }
    }
    out
}

pub fn discover_windows_shell_caches(local_appdata: &Path) -> Vec<(PathBuf, u64)> {
    let explorer = local_appdata.join("Microsoft").join("Windows").join("Explorer");
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(&explorer) else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if is_reparse_or_cloud_only(meta.file_attributes()) || !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !lower.ends_with(".db")
            || !(lower.starts_with("thumbcache_") || lower.starts_with("iconcache_"))
        {
            continue;
        }
        let fp = entry.path();
        if !contains_auth_or_session_path(&fp) {
            out.push((fp, meta.len()));
        }
    }
    out
}

fn deep_cache_candidates(
    local_appdata: &Path,
    appdata: &Path,
    drive_root: &str,
) -> Vec<PathBuf> {
    let mut candidates = vec![
        PathBuf::from(format!(
            "{drive_root}Windows\\ServiceProfiles\\LocalService\\AppData\\Local\\FontCache"
        )),
        PathBuf::from(format!("{drive_root}ProgramData\\NVIDIA Corporation\\Downloader")),
        PathBuf::from(format!("{drive_root}ProgramData\\NVIDIA Corporation\\NV_Cache")),
        local_appdata.join("AMD").join("DxcCache"),
        local_appdata.join("AMD").join("VkCache"),
        appdata.join("Adobe").join("Common").join("Media Cache Files"),
        appdata.join("Adobe").join("Common").join("Media Cache"),
        appdata.join("Adobe").join("Common").join("Peak Files"),
        local_appdata.join("Adobe").join("Common").join("Media Cache Files"),
        local_appdata.join("Adobe").join("Common").join("Media Cache"),
        local_appdata.join("Adobe").join("Common").join("Peak Files"),
        local_appdata.join("Riot Games").join("Riot Client").join("Logs"),
    ];

    let epic_saved = local_appdata.join("EpicGamesLauncher").join("Saved");
    if epic_saved.is_dir() {
        candidates.push(epic_saved.join("Logs"));
        if let Ok(entries) = fs::read_dir(&epic_saved) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir()
                    && entry
                        .file_name()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .starts_with("webcache")
                {
                    candidates.push(p);
                }
            }
        }
    }

    candidates.extend(discover_uwp_package_caches(local_appdata));
    candidates
}

fn deep_dev_cache_candidates(user_profile: &Path, local_appdata: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![
        local_appdata.join("Android").join("Sdk").join(".temp"),
        user_profile.join(".android").join("cache"),
        user_profile.join(".android").join("build-cache"),
        local_appdata.join("Docker").join("log"),
        user_profile.join(".docker").join("buildx"),
        local_appdata.join("pip").join("http"),
        local_appdata.join("pip").join("wheels"),
    ];

    let jetbrains = local_appdata.join("JetBrains");
    if let Ok(entries) = fs::read_dir(&jetbrains) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                candidates.push(p.join("caches"));
                candidates.push(p.join("log"));
            }
        }
    }

    let vs_root = local_appdata.join("Microsoft").join("VisualStudio");
    if let Ok(entries) = fs::read_dir(&vs_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                candidates.push(p.join("ComponentModelCache"));
            }
        }
    }

    candidates
}

pub fn discover_squirrel_nupkg_files(local_appdata: &Path) -> Vec<(String, PathBuf, u64)> {
    let mut out = Vec::new();
    let Ok(app_dirs) = fs::read_dir(local_appdata) else {
        return out;
    };
    for entry in app_dirs.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() || is_reparse_or_cloud_only(meta.file_attributes()) {
            continue;
        }
        let packages_dir = entry.path().join("packages");
        if !fs::symlink_metadata(&packages_dir)
            .is_ok_and(|m| m.is_dir() && !is_reparse_or_cloud_only(m.file_attributes()))
        {
            continue;
        }
        let app_name = entry.file_name().to_string_lossy().into_owned();
        let Ok(pkg_entries) = fs::read_dir(&packages_dir) else {
            continue;
        };
        for f in pkg_entries.flatten() {
            let Ok(meta) = f.metadata() else {
                continue;
            };
            if is_reparse_or_cloud_only(meta.file_attributes()) || !meta.is_file() || meta.len() == 0 {
                continue;
            }
            let fp = f.path();
            let is_nupkg = fp
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("nupkg"))
                .unwrap_or(false);
            if is_nupkg && !contains_auth_or_session_path(&fp) {
                out.push((app_name.clone(), fp, meta.len()));
            }
        }
    }
    out
}

fn discover_clearable_dev_cache_roots(
    user_profile: &Path,
    local_appdata: &Path,
    appdata: &Path,
    deep_mode: bool,
) -> Vec<PathBuf> {
    let mut candidates = vec![
        local_appdata.join("Mozilla").join("sccache"),
        user_profile.join(".cargo").join("registry").join("cache"),
        user_profile.join(".cargo").join("registry").join("src"),
        user_profile.join(".cargo").join("git").join("checkouts"),
        user_profile.join(".rustup").join("downloads"),
        user_profile.join(".rustup").join("tmp"),
        user_profile.join(".gradle").join("caches"),
        user_profile.join(".gradle").join("wrapper").join("dists"),
        user_profile.join(".gradle").join("daemon"),
        user_profile.join(".nuget").join("packages"),
        user_profile.join(".npm").join("_cacache"),
        user_profile.join(".conda").join("pkgs"),
        user_profile.join("go").join("pkg").join("mod").join("cache"),
        local_appdata.join("pip").join("Cache"),
        local_appdata.join("uv").join("cache"),
        local_appdata.join("npm-cache"),
        appdata.join("npm-cache"),
        local_appdata.join("Yarn").join("Cache"),
        local_appdata.join("pnpm").join("store"),
        local_appdata.join("pnpm-cache"),
        local_appdata.join("NuGet").join("v3-cache"),
        local_appdata.join("go-build"),
        local_appdata.join("bun").join("install").join("cache"),
        user_profile.join(".bun").join("install").join("cache"),
        local_appdata.join("ms-playwright"),
        local_appdata.join("electron").join("Cache"),
        local_appdata.join("electron-builder").join("Cache"),
        local_appdata.join("node-gyp").join("Cache"),
        local_appdata.join("pypoetry").join("Cache"),
        local_appdata.join("ruff").join("cache"),
        local_appdata.join("deno").join("deps"),
        local_appdata.join("deno").join("gen"),
        // Safe AI & model caches (never chats, brain artifacts, auth, or user models)
        user_profile.join(".cache").join("huggingface"),
        user_profile.join(".cache").join("torch"),
        user_profile.join(".cache").join("whisper"),
        user_profile.join(".cache").join("ms-playwright"),
        local_appdata.join("huggingface").join("hub"),
        local_appdata.join("torch"),
        local_appdata.join("Ollama").join("updates"),
        user_profile.join(".gemini").join("cache"),
        user_profile.join(".gemini").join("logs"),
        user_profile.join(".codex").join("cache"),
        user_profile.join(".codex").join(".tmp"),
        user_profile.join(".codex").join("tmp"),
        user_profile.join(".claude").join("debug"),
        user_profile.join(".claude").join("cache"),
    ];
    if deep_mode {
        candidates.extend(deep_dev_cache_candidates(user_profile, local_appdata));
    }
    finalize_non_nested_roots(candidates)
}

pub fn classify_cache_category(path: &Path, is_dev_cache: bool) -> Category {
    if is_dev_cache {
        return Category::Developer;
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("-updater")
        || lower.contains("googleupdater")
        || lower.contains("\\google\\update\\download")
        || lower.contains("edgeupdate")
        || lower.contains("squirreltemp")
        || lower.contains("softwaredistribution")
        || lower.contains("deliveryoptimization")
        || lower.contains("\\nvidia corporation\\downloader")
        || lower.contains("\\$windows.~bt")
        || lower.contains("\\$windows.~ws")
    {
        return Category::Installers;
    }
    if lower.contains("\\code\\")
        || lower.contains("\\cursor\\")
        || lower.contains("\\antigravity")
        || lower.contains("\\codex")
        || lower.ends_with("\\.cache")
        || lower.ends_with("\\appdata\\local\\cache")
    {
        return Category::Developer;
    }
    if [
        "\\google\\chrome",
        "\\microsoft\\edge",
        "\\bravesoftware",
        "\\opera",
        "\\vivaldi",
        "\\helium",
        "\\imput\\",
        "\\mozilla\\firefox",
        "\\zen\\",
        "\\floorp",
        "\\waterfox",
        "\\coccoc",
        "\\arc\\",
        "\\zalo",
        "\\discord",
        "\\telegram",
        "\\ayugram",
        "\\messenger",
        "\\slack",
        "\\whatsapp",
        "\\teams",
        "\\steam\\htmlcache",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Category::SocialBrowser;
    }
    if [
        "\\spotify\\",
        "\\.thumbnails",
        "\\adobe",
        "\\capcut",
        "\\obs",
        "\\davinci",
        "\\blender",
        "\\steam\\appcache\\httpcache",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Category::Media;
    }
    Category::Caches
}

fn is_social_or_browser_app_dirname(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "google"
            | "imput"
            | "mozilla"
            | "bravesoftware"
            | "opera software"
            | "vivaldi"
            | "zalopc"
            | "zalodata"
            | "zalo"
            | "discord"
            | "discordphoenix"
            | "telegram desktop"
            | "ayugram"
            | "whatsapp"
            | "slack"
            | "coccoc"
            | "arc"
            | "zen"
            | "edge"
    )
}

fn cache_display_label(path: &Path, local_appdata: &Path, appdata: &Path) -> String {
    let lower_full = path.to_string_lossy().to_ascii_lowercase();
    if lower_full.contains("googleupdater") || lower_full.contains("\\google\\update\\") {
        return "GoogleUpdater".to_string();
    }
    if lower_full.contains("edgeupdate") {
        return "EdgeUpdate".to_string();
    }
    if lower_full.contains("deliveryoptimization") || lower_full.contains("softwaredistribution") {
        return "Windows Update".to_string();
    }
    if lower_full.contains("\\windows\\logs") {
        return "Windows Logs".to_string();
    }
    if lower_full.contains("\\windows\\prefetch") {
        return "Prefetch".to_string();
    }
    if lower_full.contains("\\windows\\panther") {
        return "Setup Logs".to_string();
    }
    if lower_full.contains("\\windows\\minidump")
        || lower_full.contains("livekernelreports")
        || lower_full.contains("\\wer\\")
        || lower_full.ends_with("\\crashdumps")
    {
        return "Crash Dumps".to_string();
    }
    if lower_full.contains("\\nvidia corporation\\downloader") {
        return "NVIDIA Drivers".to_string();
    }
    if lower_full.contains("\\$windows.~bt") || lower_full.contains("\\$windows.~ws") {
        return "Windows Upgrade".to_string();
    }
    if lower_full.contains("\\fontcache") {
        return "Font Cache".to_string();
    }
    if lower_full.contains("\\packages\\") {
        return "Store Apps".to_string();
    }
    if lower_full.contains("\\adobe\\common\\") {
        return "Adobe Media Cache".to_string();
    }
    if lower_full.contains("\\epicgameslauncher\\") {
        return "Epic Games".to_string();
    }
    if lower_full.contains("\\riot games\\") {
        return "Riot Client".to_string();
    }

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    if is_universal_cache_dirname(&lower)
        || matches!(
            lower.as_str(),
            "data" | "browser" | "reports" | "crashes" | "logs" | "log" | "download"
        )
    {
        for base in [local_appdata, appdata] {
            if let Ok(rel) = path.strip_prefix(base) {
                if let Some(first) = rel.components().next() {
                    let app_name = first.as_os_str().to_string_lossy().into_owned();
                    if !app_name.is_empty() {
                        return if app_name.eq_ignore_ascii_case("imput") {
                            "Helium".to_string()
                        } else {
                            app_name
                        };
                    }
                }
            }
        }
        if lower == "download" {
            return "Windows Update".to_string();
        }
        if let Some(parent) = path.parent().and_then(|p| p.file_name()) {
            return parent.to_string_lossy().into_owned();
        }
    }
    name
}

#[cfg(test)]
pub fn is_within_whitelisted_roots(path: &Path, roots: &[PathBuf]) -> bool {
    let p_key = normalize_key(path);
    roots.iter().any(|root| {
        let r_key = normalize_key(root);
        p_key == r_key || p_key.starts_with(&format!("{r_key}\\"))
    })
}

#[inline]
fn is_installer_ext_bytes(ext_lower: &[u8]) -> bool {
    matches!(
        ext_lower,
        b"exe" | b"msi" | b"msix" | b"msp" | b"iso" | b"appx" | b"appxbundle" | b"cab" | b"nupkg"
    )
}

#[inline]
fn classify_extension_bytes(ext_lower: &[u8]) -> Category {
    match ext_lower {
        b"jpg" | b"jpeg" | b"png" | b"gif" | b"webp" | b"heic" | b"heif" | b"bmp"
        | b"tiff" | b"tif" | b"raw" | b"cr2" | b"nef" | b"arw" | b"dng" | b"svg"
        | b"avif" | b"ico" | b"mp4" | b"mov" | b"mkv" | b"avi" | b"wmv" | b"webm"
        | b"m4v" | b"flv" | b"mpg" | b"mpeg" | b"ts" | b"mp3" | b"wav" | b"flac"
        | b"aac" | b"m4a" | b"ogg" | b"opus" | b"wma" | b"aiff" | b"mid" | b"midi" => {
            Category::Media
        }
        b"exe" | b"msi" | b"msix" | b"appx" | b"dll" | b"sys" | b"pak" | b"asar"
        | b"bin" | b"dat" | b"db" | b"sqlite" | b"sqlite3" | b"ldb" | b"vdf"
        | b"nupkg" | b"vhdx" => Category::Apps,
        b"rs" | b"py" | b"js" | b"tsbuildinfo" | b"tsx" | b"jsx" | b"c" | b"cpp"
        | b"h" | b"hpp" | b"go" | b"java" | b"cs" | b"rlib" | b"rmeta" | b"pdb"
        | b"obj" | b"lib" | b"wasm" => Category::Developer,
        _ => Category::Documents,
    }
}

#[cfg(test)]
pub fn classify_extension(ext: &str) -> Category {
    let bytes = ext.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 {
        return Category::Documents;
    }
    let mut lower = [0u8; 16];
    for (i, &b) in bytes.iter().enumerate() {
        lower[i] = b.to_ascii_lowercase();
    }
    classify_extension_bytes(&lower[..bytes.len()])
}

#[inline]
fn classify_file_u16(name: &[u16], len: u64, in_downloads: bool) -> (Category, bool) {
    let Some(dot) = name.iter().rposition(|&c| c == b'.' as u16) else {
        return (Category::Documents, false);
    };
    let ext = &name[dot + 1..];
    if ext.is_empty() || ext.len() > 16 {
        return (Category::Documents, false);
    }
    let mut lower = [0u8; 16];
    for (i, &w) in ext.iter().enumerate() {
        if w > 0x7F {
            return (Category::Documents, false);
        }
        lower[i] = (w as u8).to_ascii_lowercase();
    }
    let ext_slice = &lower[..ext.len()];
    if in_downloads && len >= MIN_INSTALLER_BYTES && is_installer_ext_bytes(ext_slice) {
        return (Category::Installers, true);
    }
    (classify_extension_bytes(ext_slice), false)
}

#[inline]
fn is_dev_dir_name_u16(name: &[u16]) -> bool {
    if name.len() < 4 || name.len() > 12 {
        return false;
    }
    let mut lower = [0u8; 12];
    for (i, &w) in name.iter().enumerate() {
        if w > 0x7F {
            return false;
        }
        lower[i] = (w as u8).to_ascii_lowercase();
    }
    matches!(
        &lower[..name.len()],
        b"node_modules"
            | b"target"
            | b".git"
            | b".venv"
            | b"venv"
            | b"__pycache__"
            | b".next"
            | b".gradle"
    )
}

/// Builds a `\\?\<dir>\*\0` UTF-16 pattern for `FindFirstFileExW` without `MAX_PATH` limits.
pub fn build_extended_search_pattern(dir: &str, buf: &mut Vec<u16>) {
    buf.clear();
    let trimmed = dir.trim_end_matches(['\\', '/']);
    if !trimmed.starts_with(r"\\?\") && !trimmed.starts_with(r"\\") {
        for b in br"\\?\" {
            buf.push(*b as u16);
        }
    }
    for w in trimmed.encode_utf16() {
        buf.push(if w == b'/' as u16 { b'\\' as u16 } else { w });
    }
    buf.push(b'\\' as u16);
    buf.push(b'*' as u16);
    buf.push(0);
}

const MARKER_CARGO_OR_POM: u8 = 1 << 0;
const MARKER_PACKAGE_JSON: u8 = 1 << 1;
const MARKER_GRADLE_OR_CMAKE: u8 = 1 << 2;
const MARKER_PYTHON: u8 = 1 << 3;
const MARKER_DOTNET: u8 = 1 << 4;
const MARKER_ASAR: u8 = 1 << 5;

#[inline]
fn ends_with_ignore_ascii_case_u16(name: &[u16], suffix_lower: &[u8]) -> bool {
    if name.len() < suffix_lower.len() {
        return false;
    }
    let tail = &name[name.len() - suffix_lower.len()..];
    for (&w, &sb) in tail.iter().zip(suffix_lower.iter()) {
        if w > 0x7F || (w as u8).to_ascii_lowercase() != sb {
            return false;
        }
    }
    true
}

#[inline]
fn update_dir_markers_u16(name: &[u16], markers: &mut u8) {
    if ends_with_ignore_ascii_case_u16(name, b".asar") {
        *markers |= MARKER_ASAR;
    }
    if ends_with_ignore_ascii_case_u16(name, b".csproj")
        || ends_with_ignore_ascii_case_u16(name, b".fsproj")
        || ends_with_ignore_ascii_case_u16(name, b".sln")
    {
        *markers |= MARKER_DOTNET;
    }
    if name.len() < 6 || name.len() > 17 {
        return;
    }
    let mut lower = [0u8; 17];
    for (i, &w) in name.iter().enumerate() {
        if w > 0x7F {
            return;
        }
        lower[i] = (w as u8).to_ascii_lowercase();
    }
    match &lower[..name.len()] {
        b"cargo.toml" | b"pom.xml" => *markers |= MARKER_CARGO_OR_POM,
        b"package.json" => *markers |= MARKER_PACKAGE_JSON,
        b"build.gradle" | b"build.gradle.kts" | b"settings.gradle" | b"settings.gradle.kts"
        | b"cmakelists.txt" => *markers |= MARKER_GRADLE_OR_CMAKE,
        b"pyproject.toml" | b"requirements.txt" | b"setup.py" => *markers |= MARKER_PYTHON,
        _ => {}
    }
}

pub fn is_app_bundle_path(dir_path: &str) -> bool {
    let lower = dir_path.to_ascii_lowercase();
    lower.contains("\\resources\\app")
        || lower.contains(".asar.unpacked")
        || lower.contains("\\program files")
        || lower.contains("\\appdata\\")
        || lower.contains("\\.gemini\\")
        || lower.contains("\\.vscode")
        || lower.contains("\\.cursor\\")
        || lower.contains("\\.antigravity")
}

pub fn is_verified_build_subdir(name_lower: &str, markers: u8) -> bool {
    if (markers & MARKER_ASAR) != 0 {
        return false;
    }
    match name_lower {
        "target" => (markers & MARKER_CARGO_OR_POM) != 0,
        "node_modules" | ".next" | ".nuxt" | ".svelte-kit" | ".turbo" | ".vite"
        | ".parcel-cache" | "dist" => (markers & MARKER_PACKAGE_JSON) != 0,
        ".gradle" | "build" => (markers & MARKER_GRADLE_OR_CMAKE) != 0,
        // Virtual environments are kept: they can hold packages that are hard to reinstall.
        "__pycache__" => true,
        "obj" => (markers & MARKER_DOTNET) != 0,
        _ => false,
    }
}

const DIR_FLAG_COLLECT_DUPS: u8 = 1 << 0;
const DIR_FLAG_IN_DOWNLOADS: u8 = 1 << 1;
const DIR_FLAG_DETECT_BUILD_DIRS: u8 = 1 << 2;
const DIR_FLAG_CHECK_CLAIMS: u8 = 1 << 3;

#[inline]
fn pack_dir_flags(collect_dups: bool, in_downloads: bool, detect_build_dirs: bool) -> u8 {
    let mut f = 0u8;
    if collect_dups {
        f |= DIR_FLAG_COLLECT_DUPS;
    }
    if in_downloads {
        f |= DIR_FLAG_IN_DOWNLOADS;
    }
    if detect_build_dirs {
        f |= DIR_FLAG_DETECT_BUILD_DIRS;
    }
    f
}

#[inline]
fn pack_nz_u32(idx: Option<usize>) -> Option<NonZeroU32> {
    idx.and_then(|i| u32::try_from(i + 1).ok().and_then(NonZeroU32::new))
}

#[inline]
fn pack_nz_u16(idx: Option<usize>) -> Option<NonZeroU16> {
    idx.and_then(|i| u16::try_from(i + 1).ok().and_then(NonZeroU16::new))
}

#[derive(Clone)]
struct DirTask {
    path: Box<str>,
    dynamic_clean_bytes: Option<Arc<AtomicU64>>,
    top_bucket: Option<NonZeroU32>,
    clean_bucket: Option<NonZeroU16>,
    fixed_cat: Option<Category>,
    clearable_cat: Option<Category>,
    bucket_cat: Option<Category>,
    flags: u8,
}

impl DirTask {
    #[inline]
    fn collect_dups(&self) -> bool {
        (self.flags & DIR_FLAG_COLLECT_DUPS) != 0
    }

    #[inline]
    fn in_downloads(&self) -> bool {
        (self.flags & DIR_FLAG_IN_DOWNLOADS) != 0
    }

    #[inline]
    fn detect_build_dirs(&self) -> bool {
        (self.flags & DIR_FLAG_DETECT_BUILD_DIRS) != 0
    }

    fn child(
        &self,
        name: &[u16],
        path: &str,
        shared: &ScanShared,
        key: &mut String,
    ) -> Option<Self> {
        // Only the Downloads root can offer installers.
        let mut flags = self.flags & !DIR_FLAG_IN_DOWNLOADS;
        if flags & DIR_FLAG_CHECK_CLAIMS != 0 {
            normalize_str_key_into(path, key);
            if shared.dir_exclusions.contains(key) {
                return None;
            }
            if !shared.claim_ancestors.contains(key) {
                flags &= !DIR_FLAG_CHECK_CLAIMS;
            }
        }
        let mut fixed_cat = self.fixed_cat;
        if fixed_cat.is_none() && is_dev_dir_name_u16(name) {
            fixed_cat = Some(Category::Developer);
            flags &= !(DIR_FLAG_DETECT_BUILD_DIRS | DIR_FLAG_COLLECT_DUPS);
        }
        Some(Self {
            path: Box::from(path),
            dynamic_clean_bytes: self.dynamic_clean_bytes.clone(),
            top_bucket: self.top_bucket,
            clean_bucket: self.clean_bucket,
            fixed_cat,
            clearable_cat: self.clearable_cat,
            bucket_cat: self.bucket_cat,
            flags,
        })
    }

    #[inline]
    fn top_bucket_idx(&self) -> Option<usize> {
        self.top_bucket.map(|n| (n.get() - 1) as usize)
    }

    #[inline]
    fn clean_bucket_idx(&self) -> Option<usize> {
        self.clean_bucket.map(|n| (n.get() - 1) as usize)
    }
}

struct TopBucket {
    cat: Category,
    label: String,
    bytes: AtomicU64,
}

struct CleanBucket {
    category: Category,
    path: PathBuf,
    bytes: AtomicU64,
    remove_root: bool,
}

struct DynamicCleanBucket {
    category: Category,
    path: PathBuf,
    label: String,
    bytes: Arc<AtomicU64>,
}

struct ScanShared {
    cat_bytes: [AtomicU64; 9],
    cat_counts: [AtomicU64; 9],
    top_buckets: Vec<TopBucket>,
    clean_buckets: Vec<CleanBucket>,
    dynamic_clean_buckets: Mutex<Vec<DynamicCleanBucket>>,
    claimed_files: HashSet<String>,
    dup_candidates: Mutex<Vec<(u64, String, Category)>>,
    installer_files: Mutex<Vec<(u64, u64, String)>>,
    dir_exclusions: HashSet<String>,
    claim_ancestors: HashSet<String>,
    queue: WorkQueue<DirTask>,
    latest_dir: Mutex<String>,
    last_path_ms: AtomicU64,
    start: Instant,
    user_profile: PathBuf,
}

struct Scratch {
    pattern: Vec<u16>,
    child_path: String,
    key: String,
    local_dups: Vec<(u64, String, Category)>,
    local_installers: Vec<(u64, u64, String)>,
}

impl Scratch {
    fn new() -> Self {
        Self {
            pattern: Vec::with_capacity(512),
            child_path: String::with_capacity(512),
            key: String::with_capacity(512),
            local_dups: Vec::with_capacity(32),
            local_installers: Vec::with_capacity(16),
        }
    }

    fn bound_after_dir(&mut self) {
        if self.pattern.capacity() > 2048 {
            self.pattern.clear();
            self.pattern.shrink_to(512);
        }
        if self.child_path.capacity() > 2048 {
            self.child_path.clear();
            self.child_path.shrink_to(512);
        }
        if self.key.capacity() > 2048 {
            self.key.clear();
            self.key.shrink_to(512);
        }
        if self.local_dups.capacity() > 128 {
            self.local_dups.clear();
            self.local_dups.shrink_to(32);
        }
        if self.local_installers.capacity() > 64 {
            self.local_installers.clear();
            self.local_installers.shrink_to(16);
        }
    }
}

fn entry_name(data: &WIN32_FIND_DATAW) -> &[u16] {
    let name = &data.cFileName;
    &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())]
}

fn is_dot_entry(name: &[u16]) -> bool {
    const DOT: u16 = b'.' as u16;
    matches!(name, [DOT] | [DOT, DOT])
}

// A lossy conversion could redirect an operation to a different sibling
// whose name actually contains the replacement character.
fn set_child_name(path: &mut String, prefix_len: usize, name: &[u16]) -> bool {
    path.truncate(prefix_len);
    for decoded in char::decode_utf16(name.iter().copied()) {
        let Ok(ch) = decoded else {
            return false;
        };
        path.push(ch);
    }
    true
}

fn promote_build_dirs(
    dir: &str,
    markers: u8,
    children: &mut [DirTask],
    name: &mut String,
    shared: &ScanShared,
) {
    if children.is_empty() || markers & MARKER_ASAR != 0 {
        return;
    }
    let parent = Path::new(dir)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let mut promoted = Vec::new();
    for child in children {
        // Each child path starts with the same directory and one separator.
        name.clear();
        name.push_str(&child.path[dir.len() + 1..]);
        name.make_ascii_lowercase();
        if !is_verified_build_subdir(name, markers) {
            continue;
        }
        if promoted.is_empty() && is_app_bundle_path(dir) {
            return;
        }
        let bytes = Arc::new(AtomicU64::new(0));
        let label = if parent.is_empty() {
            name.clone()
        } else {
            format!("{parent}\\{name}")
        };
        promoted.push(DynamicCleanBucket {
            category: Category::Developer,
            path: PathBuf::from(&*child.path),
            label,
            bytes: bytes.clone(),
        });
        child.fixed_cat = Some(Category::Developer);
        child.clearable_cat = Some(Category::Developer);
        child.flags &= !(DIR_FLAG_DETECT_BUILD_DIRS | DIR_FLAG_COLLECT_DUPS | DIR_FLAG_IN_DOWNLOADS);
        child.top_bucket = None;
        child.bucket_cat = None;
        child.dynamic_clean_bytes = Some(bytes);
    }
    if !promoted.is_empty() {
        if let Ok(mut guard) = shared.dynamic_clean_buckets.lock() {
            guard.extend(promoted);
        }
    }
}

fn scan_single_dir(
    task: &DirTask,
    shared: &ScanShared,
    cancel: &AtomicBool,
    scratch: &mut Scratch,
    sub_tasks: &mut Vec<DirTask>,
) {
    let dir_trimmed = task.path.trim_end_matches(['\\', '/']);
    build_extended_search_pattern(dir_trimmed, &mut scratch.pattern);

    let mut find_data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe {
        FindFirstFileExW(
            scratch.pattern.as_ptr(),
            FindExInfoBasic,
            (&mut find_data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return;
    }
    let _guard = FindHandle(handle);

    let mut local_bytes = [0u64; 9];
    let mut local_counts = [0u64; 9];
    let mut dir_markers = 0;
    let track_markers = task.detect_build_dirs();
    let collect_dups = task.collect_dups();
    let in_downloads = task.in_downloads();
    let check_files = task.flags & DIR_FLAG_CHECK_CLAIMS != 0 && !shared.claimed_files.is_empty();
    let need_file_name = track_markers || check_files || task.fixed_cat.is_none();
    scratch.child_path.clear();
    scratch.child_path.push_str(dir_trimmed);
    scratch.child_path.push('\\');
    let prefix_len = scratch.child_path.len();
    scratch.local_dups.clear();
    scratch.local_installers.clear();

    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let attrs = find_data.dwFileAttributes;
        if !is_reparse_or_cloud_only(attrs) {
            if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                let name = entry_name(&find_data);
                if !is_dot_entry(name) && set_child_name(&mut scratch.child_path, prefix_len, name) {
                    if let Some(child) =
                        task.child(name, &scratch.child_path, shared, &mut scratch.key)
                    {
                        sub_tasks.push(child);
                    }
                }
            } else {
                let len = ((find_data.nFileSizeHigh as u64) << 32) | find_data.nFileSizeLow as u64;
                let candidate = collect_dups && len >= MIN_DUP_BYTES;
                // Most AppData, system and toolchain files need only the size from Win32.
                let name = if need_file_name || candidate {
                    entry_name(&find_data)
                } else {
                    &[]
                };
                if track_markers {
                    update_dir_markers_u16(name, &mut dir_markers);
                }

                let claimed = check_files
                    && (ends_with_ignore_ascii_case_u16(name, b".nupkg")
                        || ends_with_ignore_ascii_case_u16(name, b".db")
                        || ends_with_ignore_ascii_case_u16(name, b".dmp"))
                    && set_child_name(&mut scratch.child_path, prefix_len, name)
                    && {
                        normalize_str_key_into(&scratch.child_path, &mut scratch.key);
                        shared.claimed_files.contains(&scratch.key)
                    };

                if !claimed {
                    let (cat, installer) = match task.fixed_cat {
                        Some(cat) => (cat, false),
                        None => classify_file_u16(name, len, in_downloads),
                    };
                    let idx = cat.index();
                    local_bytes[idx] = local_bytes[idx].saturating_add(len);
                    local_counts[idx] = local_counts[idx].saturating_add(1);

                    // Vendored apps and source files are never duplicate candidates.
                    let duplicate = candidate
                        && !matches!(cat, Category::Apps | Category::Developer | Category::SystemData);
                    if (installer || duplicate) && set_child_name(&mut scratch.child_path, prefix_len, name) {
                        if installer {
                            let written = ((find_data.ftLastWriteTime.dwHighDateTime as u64) << 32)
                                | find_data.ftLastWriteTime.dwLowDateTime as u64;
                            scratch.local_installers.push((len, written, scratch.child_path.clone()));
                        } else {
                            scratch.local_dups.push((len, scratch.child_path.clone(), cat));
                        }
                    }
                }
            }
        }

        if unsafe { FindNextFileW(handle, &mut find_data) } == 0 {
            break;
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return;
    }
    if track_markers {
        promote_build_dirs(dir_trimmed, dir_markers, sub_tasks, &mut scratch.key, shared);
    }

    for i in 0..9 {
        if local_bytes[i] > 0 {
            shared.cat_bytes[i].fetch_add(local_bytes[i], Ordering::Relaxed);
        }
        if local_counts[i] > 0 {
            shared.cat_counts[i].fetch_add(local_counts[i], Ordering::Relaxed);
        }
    }
    if let (Some(bucket_idx), Some(cat)) = (task.top_bucket_idx(), task.bucket_cat) {
        let bytes = local_bytes[cat.index()];
        if bytes > 0 {
            shared.top_buckets[bucket_idx].bytes.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    // Cache and build targets own all bytes below their root. The UI totals
    // come from the finalized targets, so there is no second shared counter.
    if task.clearable_cat.is_some() {
        let bytes = local_bytes.into_iter().fold(0u64, u64::saturating_add);
        if bytes > 0 {
            if let Some(idx) = task.clean_bucket_idx() {
                shared.clean_buckets[idx].bytes.fetch_add(bytes, Ordering::Relaxed);
            }
            if let Some(dynamic) = &task.dynamic_clean_bytes {
                dynamic.fetch_add(bytes, Ordering::Relaxed);
            }
        }
    }
    if !scratch.local_dups.is_empty() {
        if let Ok(mut guard) = shared.dup_candidates.lock() {
            guard.append(&mut scratch.local_dups);
        }
    }
    if !scratch.local_installers.is_empty() {
        if let Ok(mut guard) = shared.installer_files.lock() {
            guard.append(&mut scratch.local_installers);
        }
    }

    scratch.bound_after_dir();

    let elapsed_ms = shared.start.elapsed().as_millis() as u64;
    let prev_ms = shared.last_path_ms.load(Ordering::Relaxed);
    if elapsed_ms.saturating_sub(prev_ms) >= 22
        && shared
            .last_path_ms
            .compare_exchange(prev_ms, elapsed_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        if let Ok(mut guard) = shared.latest_dir.try_lock() {
            *guard = shorten_path_str(dir_trimmed, Some(&shared.user_profile));
        }
    }
}

#[inline]
fn fnv1a_128_step(mut hash: u128, data: &[u8]) -> u128 {
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013B;
    let (chunks, rem) = data.as_chunks::<8>();
    for &chunk in chunks {
        let word = u64::from_le_bytes(chunk);
        hash ^= word as u128;
        hash = hash.wrapping_mul(PRIME);
        hash ^= hash >> 61;
    }
    if !rem.is_empty() {
        let mut tail = [0u8; 8];
        tail[..rem.len()].copy_from_slice(rem);
        let word = u64::from_le_bytes(tail);
        hash ^= (word as u128) | ((rem.len() as u128) << 64);
        hash = hash.wrapping_mul(PRIME);
        hash ^= hash >> 61;
    }
    hash
}

const DUP_BUFFER_BYTES: usize = 256 * 1024;
const SAMPLE_BYTES: usize = 4096;

fn quick_head_tail_hash(path: &str, len: u64, buf: &mut [u8]) -> Option<u128> {
    let (mut file, _) = open_duplicate_candidate(path, len)?;
    let sample = &mut buf[..SAMPLE_BYTES.min(len as usize)];
    let mut hash = 0x6C62_272E_07BB_0142_62B8_2175_6295_C58D ^ u128::from(len);
    file.read_exact(sample).ok()?;
    hash = fnv1a_128_step(hash, sample);
    if len > sample.len() as u64 {
        file.seek(SeekFrom::Start(len - sample.len() as u64)).ok()?;
        file.read_exact(sample).ok()?;
        hash = fnv1a_128_step(hash, sample);
    }
    Some(hash)
}

/// Compare the entire pair, stopping on the first mismatch. Both streams must
/// end at the expected length, including when a file changes during the read.
fn same_file_contents(
    a: &mut File,
    b: &mut File,
    len: u64,
    buf: &mut [u8],
    cancel: &AtomicBool,
) -> std::io::Result<bool> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }
    let (left, right) = buf.split_at_mut(buf.len() / 2);
    let mut remaining = len;
    // Same-sized pairs are common. Compare their first page directly and only
    // seek to the tail if it matches. A matching pair reads each byte once.
    let sampled = left.len() >= SAMPLE_BYTES && len > (2 * left.len()) as u64;
    if sampled {
        a.read_exact(&mut left[..SAMPLE_BYTES])?;
        b.read_exact(&mut right[..SAMPLE_BYTES])?;
        if left[..SAMPLE_BYTES] != right[..SAMPLE_BYTES] {
            return Ok(false);
        }
        let tail = SeekFrom::Start(len - SAMPLE_BYTES as u64);
        a.seek(tail)?;
        b.seek(tail)?;
        a.read_exact(&mut left[..SAMPLE_BYTES])?;
        b.read_exact(&mut right[..SAMPLE_BYTES])?;
        if left[..SAMPLE_BYTES] != right[..SAMPLE_BYTES]
            || a.read(&mut left[..1])? != 0
            || b.read(&mut right[..1])? != 0
        {
            return Ok(false);
        }
        a.seek(SeekFrom::Start(SAMPLE_BYTES as u64))?;
        b.seek(SeekFrom::Start(SAMPLE_BYTES as u64))?;
        remaining -= (2 * SAMPLE_BYTES) as u64;
    }
    while remaining > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let n = remaining.min(left.len() as u64) as usize;
        a.read_exact(&mut left[..n])?;
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok((sampled || (a.read(&mut left[..1])? == 0 && b.read(&mut right[..1])? == 0))
        && !cancel.load(Ordering::Relaxed))
}

fn full_file_hash(file: &mut File, buf: &mut [u8], cancel: &AtomicBool) -> Option<u128> {
    let mut h: u128 = 0x6C62_272E_07BB_0142_62B8_2175_6295_C58D;
    while !cancel.load(Ordering::Relaxed) {
        let n = file.read(buf).ok()?;
        if n == 0 {
            return Some(h);
        }
        h = fnv1a_128_step(h, &buf[..n]);
    }
    None
}

fn open_duplicate_candidate(path: &str, len: u64) -> Option<(File, u64)> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() == len && !is_reparse_or_cloud_only(meta.file_attributes()))
        .then(|| (file, meta.last_write_time()))
}

/// Group by size and sampled ends. Compare pairs directly, and hash larger
/// groups once per file to avoid pairwise reads. Keep the oldest original.
fn find_duplicate_files(
    mut candidates: Vec<(u64, String, Category)>,
    cancel: &AtomicBool,
) -> Vec<CleanItem> {
    if candidates.len() < 2 || cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    candidates.sort_unstable_by_key(|c| c.0);

    let mut buf = vec![0u8; DUP_BUFFER_BYTES];
    let mut quick_stage = Vec::new();
    let mut full_stage = Vec::new();
    let mut items = Vec::new();

    for group in candidates.chunk_by_mut(|a, b| a.0 == b.0) {
        if cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        if group.len() < 2 {
            continue;
        }
        let len = group[0].0;
        quick_stage.clear();
        if group.len() == 2 {
            // No hash table or second pair of opens for a two-file size bucket.
            quick_stage.extend([(0, 0), (0, 1)]);
        } else {
            for (idx, candidate) in group.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                if let Some(hash) = quick_head_tail_hash(&candidate.1, len, &mut buf) {
                    quick_stage.push((hash, idx));
                }
            }
            quick_stage.sort_unstable_by_key(|entry| entry.0);
        }
        for matching in quick_stage.chunk_by(|a, b| a.0 == b.0) {
            if matching.len() < 2 {
                continue;
            }
            if cancel.load(Ordering::Relaxed) {
                return Vec::new();
            }
            full_stage.clear();
            if let &[(_, first), (_, second)] = matching {
                let Some((mut a, time_a)) = open_duplicate_candidate(&group[first].1, len) else {
                    continue;
                };
                let Some((mut b, time_b)) = open_duplicate_candidate(&group[second].1, len) else {
                    continue;
                };
                if !same_file_contents(&mut a, &mut b, len, &mut buf, cancel).unwrap_or(false) {
                    continue;
                }
                full_stage.push((0, time_a, first));
                full_stage.push((0, time_b, second));
            } else {
                for &(_, idx) in matching {
                    if cancel.load(Ordering::Relaxed) {
                        return Vec::new();
                    }
                    let Some((mut file, time)) = open_duplicate_candidate(&group[idx].1, len) else {
                        continue;
                    };
                    if let Some(hash) = full_file_hash(&mut file, &mut buf, cancel) {
                        full_stage.push((hash, time, idx));
                    }
                }
            }

            // Equal timestamps are common for copies. Use a stable path tie-breaker
            // so parallel discovery cannot change which file the next scan keeps.
            full_stage.sort_unstable_by(|a, b| {
                (a.0, a.1).cmp(&(b.0, b.1)).then_with(|| group[a.2].1.cmp(&group[b.2].1))
            });
            for copies in full_stage.chunk_by(|a, b| a.0 == b.0) {
                if copies.len() < 2 {
                    continue;
                }
                let original = PathBuf::from(&group[copies[0].2].1);
                for &(_, written, idx) in &copies[1..] {
                    let path = PathBuf::from(std::mem::take(&mut group[idx].1));
                    if contains_auth_or_session_path(&path) {
                        continue;
                    }
                    items.push(CleanItem {
                        id: format!("dup:{}", normalize_key(&path)),
                        category: group[idx].2,
                        bytes: len,
                        requires_admin: false,
                        target: CleanTarget::Duplicate {
                            path,
                            original: original.clone(),
                            written,
                        },
                    });
                }
            }
        }
    }
    items
}

fn has_claimed_or_excluded(key: &str, claimed: &HashSet<String>) -> bool {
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

fn snapshot_categories(shared: &ScanShared) -> [CategoryStats; 9] {
    std::array::from_fn(|i| CategoryStats {
        bytes: shared.cat_bytes[i].load(Ordering::Relaxed),
        file_count: shared.cat_counts[i].load(Ordering::Relaxed),
        ..Default::default()
    })
}

#[allow(clippy::too_many_arguments)]
fn add_root_task(
    path: PathBuf,
    fixed_cat: Option<Category>,
    clearable_cat: Option<Category>,
    collect_dups: bool,
    in_downloads: bool,
    detect_build_dirs: bool,
    bucket_cat: Option<Category>,
    bucket_label: Option<String>,
    clean_bucket: Option<usize>,
    exclusions: &mut HashSet<String>,
    top_buckets: &mut Vec<TopBucket>,
    initial_tasks: &mut Vec<DirTask>,
    key_buf: &mut String,
) {
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return;
    };
    if !meta.is_dir() || is_reparse_or_cloud_only(meta.file_attributes()) {
        return;
    }
    let s = path.to_string_lossy().into_owned();
    normalize_str_key_into(&s, key_buf);
    if has_claimed_or_excluded(key_buf, exclusions) {
        return;
    }
    exclusions.insert(key_buf.clone());

    let bucket_idx = if let Some(cat) = bucket_cat {
        let label = bucket_label.unwrap_or_else(|| {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| s.clone())
        });
        let idx = top_buckets.len();
        top_buckets.push(TopBucket {
            cat,
            label,
            bytes: AtomicU64::new(0),
        });
        Some(idx)
    } else {
        None
    };

    initial_tasks.push(DirTask {
        path: s.into_boxed_str(),
        dynamic_clean_bytes: None,
        top_bucket: pack_nz_u32(bucket_idx),
        clean_bucket: pack_nz_u16(clean_bucket),
        fixed_cat,
        clearable_cat,
        bucket_cat,
        flags: pack_dir_flags(collect_dups, in_downloads, detect_build_dirs),
    });
}

#[allow(clippy::too_many_arguments)]
fn fan_out_subdirs(
    parent: &Path,
    detect_social_apps: bool,
    exclusions: &mut HashSet<String>,
    top_buckets: &mut Vec<TopBucket>,
    initial_tasks: &mut Vec<DirTask>,
    key_buf: &mut String,
    direct_bytes: &mut [u64; 9],
    direct_counts: &mut [u64; 9],
) {
    if !parent.is_dir() {
        return;
    }
    let parent_s = parent.to_string_lossy().into_owned();
    normalize_str_key_into(&parent_s, key_buf);
    if exclusions.contains(key_buf) {
        return;
    }
    exclusions.insert(key_buf.clone());

    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if is_reparse_or_cloud_only(meta.file_attributes()) {
                continue;
            }
            if meta.is_dir() {
                let sub_s = p.to_string_lossy().into_owned();
                normalize_str_key_into(&sub_s, key_buf);
                if !exclusions.contains(key_buf) {
                    exclusions.insert(key_buf.clone());
                    let raw_name = entry.file_name().to_string_lossy().into_owned();
                    let lower = raw_name.to_ascii_lowercase();
                    let cat = if detect_social_apps && is_social_or_browser_app_dirname(&lower) {
                        Category::SocialBrowser
                    } else if detect_social_apps && lower == "spotify" {
                        Category::Media
                    } else {
                        Category::Apps
                    };
                    let label = if raw_name.eq_ignore_ascii_case("imput") {
                        "Helium".to_string()
                    } else {
                        raw_name
                    };
                    let idx = top_buckets.len();
                    top_buckets.push(TopBucket {
                        cat,
                        label,
                        bytes: AtomicU64::new(0),
                    });
                    initial_tasks.push(DirTask {
                        path: sub_s.into_boxed_str(),
                        dynamic_clean_bytes: None,
                        top_bucket: pack_nz_u32(Some(idx)),
                        clean_bucket: None,
                        fixed_cat: Some(cat),
                        clearable_cat: None,
                        bucket_cat: Some(cat),
                        flags: 0,
                    });
                }
            } else {
                let idx = Category::Apps.index();
                direct_bytes[idx] = direct_bytes[idx].saturating_add(meta.len());
                direct_counts[idx] = direct_counts[idx].saturating_add(1);
            }
        }
    }
}

fn dir_has_app_bundle_markers(dir: &Path) -> bool {
    if dir.join("resources").join("app.asar").is_file() || dir.join("resources").join("app").is_dir() {
        return true;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten().take(48) {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".asar") {
                return true;
            }
        }
    }
    false
}

pub fn run_scan_sync(
    drive_root: String,
    deep_mode: bool,
    cancel: Arc<AtomicBool>,
    on_start: impl FnOnce(&str, u64, u64, u64),
    on_progress: impl Fn(String, [u64; 9], u64),
) -> Option<DiskSnapshot> {
    let user_profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users"));
    let local_appdata = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_profile.join("AppData").join("Local"));
    let appdata = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_profile.join("AppData").join("Roaming"));

    let profile_drive = {
        let s = user_profile.to_string_lossy();
        if s.len() >= 2 && s.as_bytes()[1] == b':' {
            format!("{}:\\", &s[0..1].to_ascii_uppercase())
        } else {
            "C:\\".to_string()
        }
    };
    let drive_root = {
        let trimmed = drive_root.trim();
        if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
            format!("{}:\\", trimmed[0..1].to_ascii_uppercase())
        } else {
            profile_drive.clone()
        }
    };
    let is_os_drive = drive_root.eq_ignore_ascii_case(&profile_drive);

    let (total_bytes, used_bytes, free_bytes) = query_disk_space(&drive_root).unwrap_or((1, 0, 0));
    let (trash_bytes, trash_items) = query_recycle_bin(&drive_root).unwrap_or_default();

    on_start(&drive_root, total_bytes, used_bytes, free_bytes);

    let mut exclusions: HashSet<String> = [
        format!("{drive_root}$recycle.bin").to_ascii_lowercase(),
        format!("{drive_root}system volume information").to_ascii_lowercase(),
        format!("{drive_root}windows\\winsxs").to_ascii_lowercase(),
    ]
    .into_iter()
    .collect();

    let mut initial_tasks: Vec<DirTask> = Vec::new();
    let mut top_buckets: Vec<TopBucket> = Vec::new();
    let mut clean_buckets: Vec<CleanBucket> = Vec::new();
    let mut claimed_files: HashSet<String> = HashSet::new();
    let mut squirrel_items: Vec<CleanItem> = Vec::new();
    let mut squirrel_tops: HashMap<String, u64> = HashMap::new();
    let mut deep_items: Vec<CleanItem> = Vec::new();
    let mut deep_cache_tops: Vec<(&'static str, u64)> = Vec::new();
    let mut key_buf = String::with_capacity(256);
    let mut direct_bytes = [0u64; 9];
    let mut direct_counts = [0u64; 9];

    if is_os_drive {
        // Priority 1: Safe rebuildable Caches & Orphaned Updaters routed straight into their owning Category
        let cache_roots = discover_safe_cache_roots(
            &user_profile, &local_appdata, &appdata, &drive_root, deep_mode, &cancel,
        );
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        for r in &cache_roots {
            let cat = classify_cache_category(r, false);
            let label = cache_display_label(r, &local_appdata, &appdata);
            let cb_idx = clean_buckets.len();
            clean_buckets.push(CleanBucket {
                category: cat,
                path: r.clone(),
                bytes: AtomicU64::new(0),
                remove_root: false,
            });
            add_root_task(
                r.clone(),
                Some(cat),
                Some(cat),
                false,
                false,
                false,
                Some(cat),
                Some(label),
                Some(cb_idx),
                &mut exclusions,
                &mut top_buckets,
                &mut initial_tasks,
                &mut key_buf,
            );
        }

        if deep_mode {
            // Windows upgrade leftover directories ($WINDOWS.~BT / $WINDOWS.~WS)
            for upgrade_dir in ["$WINDOWS.~BT", "$WINDOWS.~WS"] {
                let p = PathBuf::from(format!("{drive_root}{upgrade_dir}"));
                let is_valid_dir = p.is_dir()
                    && fs::symlink_metadata(&p)
                        .map(|m| !is_reparse_or_cloud_only(m.file_attributes()))
                        .unwrap_or(false)
                    // A recently touched folder may still hold a staged upgrade.
                    && fs::metadata(&p)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(30 * 24 * 3600));
                if is_valid_dir {
                    let cb_idx = clean_buckets.len();
                    clean_buckets.push(CleanBucket {
                        category: Category::Installers,
                        path: p.clone(),
                        bytes: AtomicU64::new(0),
                        remove_root: true,
                    });
                    add_root_task(
                        p,
                        Some(Category::Installers),
                        Some(Category::Installers),
                        false,
                        false,
                        false,
                        Some(Category::Installers),
                        Some("Windows Upgrade".to_string()),
                        Some(cb_idx),
                        &mut exclusions,
                        &mut top_buckets,
                        &mut initial_tasks,
                        &mut key_buf,
                    );
                }
            }

            // Kernel MEMORY.DMP
            let mem_dmp = PathBuf::from(format!("{drive_root}Windows\\MEMORY.DMP"));
            if let Ok(meta) = fs::symlink_metadata(&mem_dmp) {
                if !is_reparse_or_cloud_only(meta.file_attributes())
                    && meta.is_file()
                    && meta.len() > 0
                {
                    let len = meta.len();
                    let key = normalize_key(&mem_dmp);
                    claimed_files.insert(key.clone());
                    let idx = Category::Caches.index();
                    direct_bytes[idx] = direct_bytes[idx].saturating_add(len);
                    direct_counts[idx] = direct_counts[idx].saturating_add(1);
                    deep_cache_tops.push(("Crash Dumps", len));
                    deep_items.push(CleanItem {
                        id: format!("dmp:{key}"),
                        category: Category::Caches,
                        bytes: len,
                        requires_admin: true,
                        target: CleanTarget::SingleFile(mem_dmp),
                    });
                }
            }

            // Windows Thumbnail & Icon cache DBs
            let mut shell_total = 0u64;
            for (fp, len) in discover_windows_shell_caches(&local_appdata) {
                let key = normalize_key(&fp);
                claimed_files.insert(key.clone());
                let idx = Category::Caches.index();
                direct_bytes[idx] = direct_bytes[idx].saturating_add(len);
                direct_counts[idx] = direct_counts[idx].saturating_add(1);
                shell_total = shell_total.saturating_add(len);
                deep_items.push(CleanItem {
                    id: format!("shellcache:{key}"),
                    category: Category::Caches,
                    bytes: len,
                    requires_admin: false,
                    target: CleanTarget::SingleFile(fp),
                });
            }
            if shell_total > 0 {
                deep_cache_tops.push(("Thumbnail Cache", shell_total));
            }
        }

        // Priority 1b: Squirrel / Electron leftover .nupkg packages in %LOCALAPPDATA%\<App>\packages
        for (app_name, pkg_path, pkg_bytes) in discover_squirrel_nupkg_files(&local_appdata) {
            let key = normalize_key(&pkg_path);
            claimed_files.insert(key.clone());
            let idx = Category::Installers.index();
            direct_bytes[idx] = direct_bytes[idx].saturating_add(pkg_bytes);
            direct_counts[idx] = direct_counts[idx].saturating_add(1);
            *squirrel_tops.entry(app_name).or_insert(0) += pkg_bytes;
            squirrel_items.push(CleanItem {
                id: format!("nupkg:{key}"),
                category: Category::Installers,
                bytes: pkg_bytes,
                requires_admin: false,
                target: CleanTarget::SingleFile(pkg_path),
            });
        }

        // Priority 2a: Clearable Developer & safe AI caches
        let dev_cache_roots =
            discover_clearable_dev_cache_roots(&user_profile, &local_appdata, &appdata, deep_mode);
        for r in &dev_cache_roots {
            let label = r
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "dev-cache".to_string());
            let nice_label = if r.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".cargo"))
            {
                format!("cargo-{label}")
            } else if r.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".gradle")) {
                format!("gradle-{label}")
            } else {
                label
            };
            let cb_idx = clean_buckets.len();
            clean_buckets.push(CleanBucket {
                category: Category::Developer,
                path: r.clone(),
                bytes: AtomicU64::new(0),
                remove_root: false,
            });
            add_root_task(
                r.clone(),
                Some(Category::Developer),
                Some(Category::Developer),
                false,
                false,
                false,
                Some(Category::Developer),
                Some(nice_label),
                Some(cb_idx),
                &mut exclusions,
                &mut top_buckets,
                &mut initial_tasks,
                &mut key_buf,
            );
        }

        // Claim .codex\worktrees before .codex non-clearable root so worktree build dirs are clearable
        add_root_task(
            user_profile.join(".codex").join("worktrees"),
            None,
            None,
            false,
            false,
            true,
            Some(Category::Developer),
            Some(".codex-worktrees".to_string()),
            None,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
        );

        // Priority 2b: Developer tools, AI coding agents, SDKs, and toolchains
        let dev_roots = [
            user_profile.join(".gemini"),
            user_profile.join(".codex"),
            user_profile.join(".claude"),
            user_profile.join(".copilot"),
            user_profile.join(".agents"),
            user_profile.join(".antigravity-ide"),
            user_profile.join(".xwin"),
            user_profile.join(".cargo"),
            user_profile.join(".rustup"),
            user_profile.join(".gradle"),
            user_profile.join(".m2"),
            user_profile.join(".nuget"),
            user_profile.join(".dotnet"),
            user_profile.join(".bun"),
            user_profile.join(".android"),
            user_profile.join(".vscode"),
            user_profile.join(".vscode-shared"),
            user_profile.join(".cursor"),
            user_profile.join(".docker"),
            user_profile.join(".lmstudio"),
            user_profile.join(".supabase"),
            user_profile.join(".commandcode"),
            user_profile.join(".ch-relay"),
            user_profile.join("go"),
            local_appdata.join("Android"),
            local_appdata.join("Docker"),
            local_appdata.join("JetBrains"),
            local_appdata.join("ms-playwright"),
            appdata.join("Code"),
            appdata.join("Cursor"),
            appdata.join("Codex"),
            appdata.join("npm"),
            appdata.join("antigravity"),
            appdata.join("Antigravity IDE"),
        ];
        for r in dev_roots {
            add_root_task(
                r,
                Some(Category::Developer),
                None,
                false,
                false,
                false,
                Some(Category::Developer),
                None,
                None,
                &mut exclusions,
                &mut top_buckets,
                &mut initial_tasks,
                &mut key_buf,
            );
        }

        // Priority 3: Apps, Social & Browser non-cache app data, and AppData Windows SystemData
        let app_roots = [
            PathBuf::from(format!("{drive_root}Program Files")),
            PathBuf::from(format!("{drive_root}Program Files (x86)")),
            local_appdata.join("Programs"),
        ];
        for root in &app_roots {
            fan_out_subdirs(
                root,
                false,
                &mut exclusions,
                &mut top_buckets,
                &mut initial_tasks,
                &mut key_buf,
                &mut direct_bytes,
                &mut direct_counts,
            );
        }

        add_root_task(
            local_appdata.join("Microsoft").join("Windows"),
            Some(Category::SystemData),
            None,
            false,
            false,
            false,
            Some(Category::SystemData),
            Some("AppData\\Windows".to_string()),
            None,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
        );
        // Fan out Local\Microsoft so Edge goes to SocialBrowser while remaining goes to Apps
        fan_out_subdirs(
            &local_appdata.join("Microsoft"),
            true,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
            &mut direct_bytes,
            &mut direct_counts,
        );

        let locallow = user_profile.join("AppData").join("LocalLow");
        for ad_root in [&local_appdata, &appdata, &locallow] {
            fan_out_subdirs(
                ad_root,
                true,
                &mut exclusions,
                &mut top_buckets,
                &mut initial_tasks,
                &mut key_buf,
                &mut direct_bytes,
                &mut direct_counts,
            );
        }
        let appdata_base = user_profile.join("AppData");
        normalize_str_key_into(&appdata_base.to_string_lossy(), &mut key_buf);
        exclusions.insert(key_buf.clone());

        // Priority 4: Media, Documents (with BuildDir detection), and Downloads (installers + duplicate detection)
        add_root_task(
            user_profile.join("Pictures"),
            Some(Category::Media),
            None,
            true,
            false,
            false,
            Some(Category::Media),
            Some("Pictures".to_string()),
            None,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
        );
        add_root_task(
            user_profile.join("ansel"),
            Some(Category::Media),
            None,
            true,
            false,
            false,
            Some(Category::Media),
            Some("Ansel".to_string()),
            None,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
        );
        add_root_task(
            user_profile.join("Videos"),
            Some(Category::Media),
            None,
            true,
            false,
            false,
            Some(Category::Media),
            Some("Videos".to_string()),
            None,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
        );
        add_root_task(
            user_profile.join("Music"),
            Some(Category::Media),
            None,
            true,
            false,
            false,
            Some(Category::Media),
            Some("Music".to_string()),
            None,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
        );
        for folder in ["Documents", "Desktop"] {
            add_root_task(
                user_profile.join(folder),
                None,
                None,
                true,
                false,
                true,
                Some(Category::Documents),
                Some(folder.to_string()),
                None,
                &mut exclusions,
                &mut top_buckets,
                &mut initial_tasks,
                &mut key_buf,
            );
        }
        add_root_task(
            user_profile.join("Downloads"),
            None,
            None,
            true,
            true,
            true,
            Some(Category::Documents),
            Some("Downloads".to_string()),
            None,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
        );

        // Priority 5: Remaining %USERPROFILE% entries
        if let Ok(entries) = fs::read_dir(&user_profile) {
            for entry in entries.flatten() {
                let p = entry.path();
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if is_reparse_or_cloud_only(meta.file_attributes()) {
                    continue;
                }
                if meta.is_dir() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') {
                        add_root_task(
                            p,
                            Some(Category::Apps),
                            None,
                            false,
                            false,
                            false,
                            Some(Category::Apps),
                            Some(name),
                            None,
                            &mut exclusions,
                            &mut top_buckets,
                            &mut initial_tasks,
                            &mut key_buf,
                        );
                    } else {
                        add_root_task(
                            p,
                            None,
                            None,
                            false,
                            false,
                            true,
                            Some(Category::Documents),
                            Some(name),
                            None,
                            &mut exclusions,
                            &mut top_buckets,
                            &mut initial_tasks,
                            &mut key_buf,
                        );
                    }
                } else {
                    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                    let bytes = ext.as_bytes();
                    let cat = if bytes.is_empty() || bytes.len() > 16 {
                        Category::Documents
                    } else {
                        let mut lower = [0u8; 16];
                        for (i, &b) in bytes.iter().enumerate() {
                            lower[i] = b.to_ascii_lowercase();
                        }
                        classify_extension_bytes(&lower[..bytes.len()])
                    };
                    let idx = cat.index();
                    direct_bytes[idx] = direct_bytes[idx].saturating_add(meta.len());
                    direct_counts[idx] = direct_counts[idx].saturating_add(1);
                }
            }
        }
        normalize_str_key_into(&user_profile.to_string_lossy(), &mut key_buf);
        exclusions.insert(key_buf.clone());

        // Priority 6: ProgramData & Windows OS files (Immutable SystemData; Windows\Logs already claimed as Caches)
        add_root_task(
            PathBuf::from(format!("{drive_root}ProgramData")),
            Some(Category::SystemData),
            None,
            false,
            false,
            false,
            Some(Category::SystemData),
            Some("ProgramData".to_string()),
            None,
            &mut exclusions,
            &mut top_buckets,
            &mut initial_tasks,
            &mut key_buf,
        );

        for sys_file in ["pagefile.sys", "hiberfil.sys", "swapfile.sys"] {
            let p = PathBuf::from(format!("{drive_root}{sys_file}"));
            if let Ok(meta) = fs::symlink_metadata(&p) {
                let idx = Category::SystemData.index();
                direct_bytes[idx] = direct_bytes[idx].saturating_add(meta.len());
                direct_counts[idx] = direct_counts[idx].saturating_add(1);
            }
        }
    } else if let Ok(entries) = fs::read_dir(&drive_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if is_reparse_or_cloud_only(meta.file_attributes()) {
                continue;
            }
            if meta.is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let lower = name.to_ascii_lowercase();
                let is_app_root = matches!(
                    lower.as_str(),
                    "program files"
                        | "program files (x86)"
                        | "steamlibrary"
                        | "games"
                        | "xboxgames"
                        | "riot games"
                ) || dir_has_app_bundle_markers(&p);
                if is_app_root {
                    add_root_task(
                        p,
                        Some(Category::Apps),
                        None,
                        false,
                        false,
                        false,
                        Some(Category::Apps),
                        Some(name),
                        None,
                        &mut exclusions,
                        &mut top_buckets,
                        &mut initial_tasks,
                        &mut key_buf,
                    );
                } else {
                    add_root_task(
                        p,
                        None,
                        None,
                        false,
                        false,
                        true,
                        Some(Category::Documents),
                        Some(name),
                        None,
                        &mut exclusions,
                        &mut top_buckets,
                        &mut initial_tasks,
                        &mut key_buf,
                    );
                }
            } else {
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                let bytes = ext.as_bytes();
                let cat = if bytes.is_empty() || bytes.len() > 16 {
                    Category::Documents
                } else {
                    let mut lower = [0u8; 16];
                    for (i, &b) in bytes.iter().enumerate() {
                        lower[i] = b.to_ascii_lowercase();
                    }
                    classify_extension_bytes(&lower[..bytes.len()])
                };
                let idx = cat.index();
                direct_bytes[idx] = direct_bytes[idx].saturating_add(meta.len());
                direct_counts[idx] = direct_counts[idx].saturating_add(1);
            }
        }
    }

    // A subtree with no claimed descendants cannot contain an excluded root or
    // a separately counted file. Stop normalizing paths once we leave this set.
    let mut claim_ancestors = HashSet::new();
    for key in exclusions.iter().chain(&claimed_files) {
        let mut path = key.as_str();
        while let Some((parent, _)) = path.rsplit_once('\\') {
            if !claim_ancestors.insert(parent.to_owned()) {
                break;
            }
            path = parent;
        }
    }
    for task in &mut initial_tasks {
        normalize_str_key_into(&task.path, &mut key_buf);
        if claim_ancestors.contains(&key_buf) {
            task.flags |= DIR_FLAG_CHECK_CLAIMS;
        }
    }

    let shared = ScanShared {
        cat_bytes: std::array::from_fn(|_| AtomicU64::new(0)),
        cat_counts: std::array::from_fn(|_| AtomicU64::new(0)),
        top_buckets,
        clean_buckets,
        dynamic_clean_buckets: Mutex::new(Vec::with_capacity(64)),
        claimed_files,
        dup_candidates: Mutex::new(Vec::with_capacity(512)),
        installer_files: Mutex::new(Vec::with_capacity(32)),
        dir_exclusions: exclusions,
        claim_ancestors,
        queue: WorkQueue::new(initial_tasks),
        latest_dir: Mutex::new(String::new()),
        last_path_ms: AtomicU64::new(0),
        start: Instant::now(),
        user_profile,
    };

    for i in 0..9 {
        if direct_bytes[i] > 0 {
            shared.cat_bytes[i].store(direct_bytes[i], Ordering::Relaxed);
        }
        if direct_counts[i] > 0 {
            shared.cat_counts[i].store(direct_counts[i], Ordering::Relaxed);
        }
    }
    shared.cat_bytes[Category::Trash.index()].store(trash_bytes, Ordering::Relaxed);
    shared.cat_counts[Category::Trash.index()].store(trash_items, Ordering::Relaxed);

    let mut clean_items = std::thread::scope(|scope| {
        // Registry discovery is independent of the disk tree. Overlap the
        // two reads instead of stalling the last frame of the disk scan.
        let registry = is_os_drive.then(|| {
            scope.spawn(|| crate::registry::scan_abandoned_registry(&list_fixed_drives(), deep_mode, &cancel))
        });
        for _ in 0..queue::worker_count() {
            scope.spawn(|| {
                let mut scratch = Scratch::new();
                shared.queue.work(&cancel, |task, children| {
                    scan_single_dir(&task, &shared, &cancel, &mut scratch, children);
                });
            });
        }

        shared.queue.report_progress(&cancel, || {
            let bytes = std::array::from_fn(|i| shared.cat_bytes[i].load(Ordering::Relaxed));
            let scanned_total = bytes.into_iter().fold(0u64, u64::saturating_add);
            let path = shared.latest_dir.lock().map(|g| g.clone()).unwrap_or_default();
            on_progress(path, bytes, scanned_total);
        });
        registry.map(|job| job.join().unwrap()).unwrap_or_default()
    });

    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let mut categories = snapshot_categories(&shared);

    for bucket in &shared.top_buckets {
        let b = bucket.bytes.load(Ordering::Relaxed);
        if b > 0 {
            categories[bucket.cat.index()].record_top_folder(bucket.label.clone(), b);
        }
    }
    for (app_name, b) in squirrel_tops {
        if b > 0 {
            categories[Category::Installers.index()].record_top_folder(app_name, b);
        }
    }
    for (label, b) in deep_cache_tops {
        if b > 0 {
            categories[Category::Caches.index()].record_top_folder(label, b);
        }
    }

    // Reconcile against real OS volume stats so sum(9 categories) == used_bytes
    let (final_total, final_used, final_free) =
        query_disk_space(&drive_root).unwrap_or((total_bytes, used_bytes, free_bytes));
    let (final_trash, final_trash_items) = query_recycle_bin(&drive_root).unwrap_or_default();
    categories[Category::Trash.index()].bytes = final_trash;
    categories[Category::Trash.index()].file_count = final_trash_items;

    let non_sys_sum: u64 = Category::ALL
        .iter()
        .filter(|&&c| c != Category::SystemData)
        .map(|c| categories[c.index()].bytes)
        .sum();

    if non_sys_sum <= final_used {
        categories[Category::SystemData.index()].bytes = final_used.saturating_sub(non_sys_sum);
    } else {
        categories[Category::SystemData.index()].bytes = 0;
        let scale = final_used as f64 / non_sys_sum.max(1) as f64;
        for c in Category::ALL {
            if c != Category::SystemData && c != Category::Trash && c != Category::Caches {
                categories[c.index()].bytes =
                    ((categories[c.index()].bytes as f64) * scale) as u64;
            }
        }
    }

    clean_items.extend(squirrel_items);
    clean_items.extend(deep_items);
    for cb in &shared.clean_buckets {
        let b = cb.bytes.load(Ordering::Relaxed);
        if b > 0 {
            let requires_admin = is_path_admin_protected(&cb.path);
            let target = if cb.remove_root {
                CleanTarget::BuildDir(cb.path.clone())
            } else if cb.category == Category::SocialBrowser
                && !requires_admin
                && browser::recognized_cache(&cb.path, &shared.user_profile)
            {
                CleanTarget::BrowserCache(cb.path.clone())
            } else {
                CleanTarget::CacheDir(cb.path.clone())
            };
            clean_items.push(CleanItem {
                id: format!("dir:{}", normalize_key(&cb.path)),
                category: cb.category,
                bytes: b,
                requires_admin,
                target,
            });
        }
    }

    if let Ok(mut dyn_buckets) = shared.dynamic_clean_buckets.lock() {
        for db in dyn_buckets.drain(..) {
            let b = db.bytes.load(Ordering::Relaxed);
            if b > 0 && !contains_auth_or_session_path(&db.path) {
                categories[db.category.index()].record_top_folder(db.label, b);
                clean_items.push(CleanItem {
                    id: format!("build:{}", normalize_key(&db.path)),
                    category: db.category,
                    bytes: b,
                    requires_admin: false,
                    target: CleanTarget::BuildDir(db.path),
                });
            }
        }
    }

    let inst_raw = shared
        .installer_files
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();
    let mut inst_total = 0u64;
    for (len, written, path_str) in inst_raw {
        let p = PathBuf::from(path_str);
        if contains_auth_or_session_path(&p) {
            continue;
        }
        inst_total = inst_total.saturating_add(len);
        clean_items.push(CleanItem {
            id: format!("inst:{}", normalize_key(&p)),
            category: Category::Installers,
            bytes: len,
            requires_admin: false,
            target: CleanTarget::Download { path: p, written },
        });
    }
    if inst_total > 0 {
        categories[Category::Installers.index()].record_top_folder("Downloads", inst_total);
    }

    let dup_raw = shared
        .dup_candidates
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();
    drop(shared);
    if dup_raw.len() > 1 && !cancel.load(Ordering::Relaxed) {
        let bytes = std::array::from_fn(|i| categories[i].bytes);
        on_progress("Comparing duplicate files…".into(), bytes, final_used);
    }
    let dup_items = find_duplicate_files(dup_raw, &cancel);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    clean_items.extend(dup_items);

    if final_trash > 0 {
        clean_items.push(CleanItem {
            id: "trash:bin".to_string(),
            category: Category::Trash,
            bytes: final_trash,
            requires_admin: false,
            target: CleanTarget::RecycleBin { count: final_trash_items },
        });
    }

    if deep_mode && is_os_drive {
        clean_items.push(CleanItem {
            id: "sys:dism_winsxs".to_string(),
            category: Category::Installers,
            bytes: 0,
            requires_admin: true,
            target: CleanTarget::DismComponentCleanup,
        });
    }

    clean_items.shrink_to_fit();
    let mut snapshot = DiskSnapshot {
        drive_root,
        total_bytes: final_total,
        used_bytes: final_used,
        free_bytes: final_free,
        categories,
        clean_items,
        ..Default::default()
    };
    snapshot.retain_targets(|_| true);
    trim_working_set();
    Some(snapshot)
}

pub fn spawn_scan(
    drive_root: String,
    deep_mode: bool,
    tx: Sender<WorkerEvent>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let result = run_scan_sync(
            drive_root,
            deep_mode,
            cancel,
            |drive_root, total_bytes, used_bytes, free_bytes| {
                let _ = tx.send(WorkerEvent::ScanStarted {
                    drive_root: drive_root.to_string(),
                    total_bytes,
                    used_bytes,
                    free_bytes,
                });
            },
            |current_path, bytes_by_cat, scanned_total| {
                let _ = tx.send(WorkerEvent::ScanProgress {
                    current_path,
                    bytes_by_cat,
                    scanned_total,
                });
            },
        );
        if let Some(snapshot) = result {
            let _ = tx.send(WorkerEvent::ScanFinished { snapshot: Box::new(snapshot) });
        }
    });
}

fn build_extended_dir_prefix(dir: &str, buf: &mut Vec<u16>) -> usize {
    buf.clear();
    let trimmed = dir.trim_end_matches(['\\', '/']);
    if !trimmed.starts_with(r"\\?\") && !trimmed.starts_with(r"\\") {
        for b in br"\\?\" {
            buf.push(*b as u16);
        }
    }
    for w in trimmed.encode_utf16() {
        buf.push(if w == b'/' as u16 { b'\\' as u16 } else { w });
    }
    buf.push(b'\\' as u16);
    buf.len()
}

fn build_extended_file_path(path: &str, buf: &mut Vec<u16>) {
    buf.clear();
    let trimmed = path.trim_end_matches(['\\', '/']);
    if !trimmed.starts_with(r"\\?\") && !trimmed.starts_with(r"\\") {
        for b in br"\\?\" {
            buf.push(*b as u16);
        }
    }
    for w in trimmed.encode_utf16() {
        buf.push(if w == b'/' as u16 { b'\\' as u16 } else { w });
    }
    buf.push(0);
}

#[derive(Clone)]
enum ClearTask {
    Dir {
        path: Box<str>,
        cat: Category,
        root_index: usize,
        depth: u16,
        /// Files written after this FILETIME are left alone (fresh temp files).
        keep_after: Option<u64>,
    },
    SingleFile {
        id: Box<str>,
        path: Box<str>,
        cat: Category,
        bytes: u64,
        readonly: bool,
    },
}

struct ClearShared {
    freed_by_cat: [AtomicU64; 9],
    removed_files: [AtomicU64; 9],
    freed_by_root: Vec<AtomicU64>,
    total_freed: AtomicU64,
    active_cat_idx: AtomicUsize,
    latest_path: Mutex<String>,
    last_path_ms: AtomicU64,
    cleared_ids: Mutex<Vec<String>>,
    queue: WorkQueue<ClearTask>,
    start: Instant,
    user_profile: Option<PathBuf>,
}

struct ClearScratch {
    wide_path: Vec<u16>,
    child_path: String,
    prune: PrunePlan,
}

impl ClearScratch {
    fn new() -> Self {
        Self {
            wide_path: Vec::with_capacity(512),
            child_path: String::with_capacity(512),
            prune: PrunePlan::default(),
        }
    }

    fn bound_after_dir(&mut self) {
        if self.wide_path.capacity() > 2048 {
            self.wide_path.clear();
            self.wide_path.shrink_to(512);
        }
        if self.child_path.capacity() > 2048 {
            self.child_path.clear();
            self.child_path.shrink_to(512);
        }
    }
}

fn delete_single_dir(
    dir_path: &str,
    cat: Category,
    root_index: usize,
    depth: u16,
    keep_after: Option<u64>,
    shared: &ClearShared,
    cancel: &AtomicBool,
    scratch: &mut ClearScratch,
    sub_tasks: &mut Vec<ClearTask>,
) {
    let dir_trimmed = dir_path.trim_end_matches(['\\', '/']);
    let prefix_len = build_extended_dir_prefix(dir_trimmed, &mut scratch.wide_path);
    scratch.wide_path.push(b'*' as u16);
    scratch.wide_path.push(0);

    let mut find_data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe {
        FindFirstFileExW(
            scratch.wide_path.as_ptr(),
            FindExInfoBasic,
            (&mut find_data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return;
    }
    let _guard = FindHandle(handle);

    scratch.child_path.clear();
    scratch.child_path.push_str(dir_trimmed);
    scratch.child_path.push('\\');
    let child_prefix = scratch.child_path.len();
    let mut local_freed: u64 = 0;
    let mut local_count = 0;

    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let attrs = find_data.dwFileAttributes;
        let name_u16 = entry_name(&find_data);

        if !is_dot_entry(name_u16)
            && !is_reparse_or_cloud_only(attrs)
            && !is_auth_or_session_segment_u16(name_u16)
        {
            if (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 {
                let written = ((find_data.ftLastWriteTime.dwHighDateTime as u64) << 32)
                    | find_data.ftLastWriteTime.dwLowDateTime as u64;
                scratch.wide_path.truncate(prefix_len);
                scratch.wide_path.extend_from_slice(name_u16);
                scratch.wide_path.push(0);

                if keep_after.is_none_or(|cutoff| written < cutoff)
                    && delete_path_checked(
                        &scratch.wide_path,
                        (attrs & FILE_ATTRIBUTE_READONLY) != 0,
                    )
                {
                    let len = ((find_data.nFileSizeHigh as u64) << 32)
                        | (find_data.nFileSizeLow as u64);
                    local_freed = local_freed.saturating_add(len);
                    local_count += 1;
                }
            } else if set_child_name(&mut scratch.child_path, child_prefix, name_u16) {
                let child_depth = depth.saturating_add(1);
                sub_tasks.push(ClearTask::Dir {
                    path: Box::from(scratch.child_path.as_str()),
                    cat,
                    root_index,
                    depth: child_depth,
                    keep_after,
                });

                scratch.wide_path.truncate(prefix_len);
                scratch.wide_path.extend_from_slice(name_u16);
                scratch.wide_path.push(0);
                scratch
                    .prune
                    .add(child_depth, Box::from(scratch.wide_path.as_slice()));
            }
        }

        if unsafe { FindNextFileW(handle, &mut find_data) } == 0 {
            break;
        }
    }

    if local_count > 0 {
        shared.removed_files[cat.index()].fetch_add(local_count, Ordering::Relaxed);
    }
    if local_freed > 0 {
        shared.freed_by_root[root_index].fetch_add(local_freed, Ordering::Relaxed);
        shared.freed_by_cat[cat.index()].fetch_add(local_freed, Ordering::Relaxed);
        shared.total_freed.fetch_add(local_freed, Ordering::Relaxed);
        shared.active_cat_idx.store(cat.index(), Ordering::Relaxed);
    }

    scratch.bound_after_dir();

    let elapsed_ms = shared.start.elapsed().as_millis() as u64;
    let prev_ms = shared.last_path_ms.load(Ordering::Relaxed);
    if elapsed_ms.saturating_sub(prev_ms) >= 22
        && shared
            .last_path_ms
            .compare_exchange(prev_ms, elapsed_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        if let Ok(mut guard) = shared.latest_path.try_lock() {
            *guard = shorten_path_str(dir_trimmed, shared.user_profile.as_deref());
        }
    }
}

pub struct ClearSummary {
    pub bytes_freed: u64,
    pub freed_by_cat: [u64; 9],
    pub cleared_item_ids: Vec<String>,
    partial_dirs: HashMap<String, u64>,
    remaining_trash: Option<(u64, u64)>,
    removed_files: [u64; 9],
    pub bytes_recycled: u64,
    pub registry_cleared: u64,
    pub dism_cleaned: bool,
    pub disk_used: u64,
    pub disk_free: u64,
}

pub fn run_clear_selected_sync(
    items: impl IntoIterator<Item = CleanItem>,
    drive_root: String,
    cancel: Arc<AtomicBool>,
    on_progress: impl Fn(Category, String, u64, [u64; 9]),
) -> ClearSummary {
    let user_profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let items = items.into_iter();
    let mut initial_tasks = Vec::with_capacity(items.size_hint().0);
    let mut directories = Vec::new();
    let mut prune = PrunePlan::default();
    let mut recycle_item = None;
    let mut registry_ids = HashSet::new();
    let mut dism_item: Option<String> = None;
    let mut to_recycle = Vec::new();

    for item in items {
        if item.category == Category::SystemData {
            continue;
        }
        match item.target {
            CleanTarget::SingleFile(p) => {
                let Some(path) = p.to_str() else { continue };
                if contains_auth_or_session_path(&p) {
                    continue;
                }
                if let Ok(meta) = fs::symlink_metadata(&p) {
                    let attrs = meta.file_attributes();
                    if !is_reparse_or_cloud_only(attrs) && meta.is_file() {
                        initial_tasks.push(ClearTask::SingleFile {
                            id: item.id.into_boxed_str(),
                            path: Box::from(path),
                            cat: item.category,
                            bytes: meta.len(),
                            readonly: (attrs & FILE_ATTRIBUTE_READONLY) != 0,
                        });
                    }
                }
            }
            CleanTarget::Download { .. } | CleanTarget::Duplicate { .. } => {
                to_recycle.push(item);
            }
            CleanTarget::BrowserCache(ref root)
                if !user_profile
                    .as_deref()
                    .is_some_and(|user| browser::available(root, user)) =>
            {
                continue;
            }
            CleanTarget::BrowserCache(root) | CleanTarget::CacheDir(root) => {
                let Some(path) = root.to_str() else { continue };
                if contains_auth_or_session_path(&root) || is_browser_cache_in_use(&root) {
                    continue;
                }
                if let Ok(meta) = fs::symlink_metadata(&root) {
                    if !is_reparse_or_cloud_only(meta.file_attributes()) && meta.is_dir() {
                        let is_temp = root
                            .file_name()
                            .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("temp"));
                        let root_index = directories.len();
                        directories.push((item.id, item.bytes));
                        initial_tasks.push(ClearTask::Dir {
                            path: Box::from(path),
                            cat: item.category,
                            root_index,
                            depth: 0,
                            keep_after: is_temp.then(|| filetime_now().saturating_sub(TEMP_KEEP_TICKS)),
                        });
                    }
                }
            }
            CleanTarget::BuildDir(root) => {
                if contains_auth_or_session_path(&root) {
                    continue;
                }
                if let Ok(meta) = fs::symlink_metadata(&root) {
                    if !is_reparse_or_cloud_only(meta.file_attributes()) && meta.is_dir() {
                        let Some(root_str) = root.to_str() else { continue };
                        let mut root_wide = Vec::new();
                        build_extended_file_path(root_str, &mut root_wide);
                        prune.add(1, root_wide.into_boxed_slice());
                        let root_index = directories.len();
                        directories.push((item.id, item.bytes));
                        initial_tasks.push(ClearTask::Dir {
                            path: Box::from(root_str),
                            cat: item.category,
                            root_index,
                            depth: 1,
                            keep_after: None,
                        });
                    }
                }
            }
            CleanTarget::RecycleBin { count } => {
                recycle_item = Some((item.id, item.bytes, count));
            }
            CleanTarget::RegistryValue { .. } | CleanTarget::RegistrySubkey { .. } => {
                registry_ids.insert(item.id);
            }
            CleanTarget::DismComponentCleanup => {
                dism_item = Some(item.id);
            }
        }
    }

    let queue_done = initial_tasks.is_empty();
    let reg_cleared = AtomicU64::new(0);
    let shared = ClearShared {
        freed_by_cat: std::array::from_fn(|_| AtomicU64::new(0)),
        removed_files: std::array::from_fn(|_| AtomicU64::new(0)),
        freed_by_root: (0..directories.len()).map(|_| AtomicU64::new(0)).collect(),
        total_freed: AtomicU64::new(0),
        active_cat_idx: AtomicUsize::new(Category::Caches.index()),
        latest_path: Mutex::new(String::new()),
        last_path_ms: AtomicU64::new(0),
        cleared_ids: Mutex::new(Vec::new()),
        queue: WorkQueue::new(initial_tasks),
        start: Instant::now(),
        user_profile,
    };

    let worker_count = queue::worker_count();

    std::thread::scope(|s| {
        if !registry_ids.is_empty() {
            let shared = &shared;
            let reg_cleared = &reg_cleared;
            let cancel = &cancel;
            s.spawn(move || {
                // Re-read current paths and startup commands. An application
                // may have been installed or repaired since the user scanned.
                let current = crate::registry::scan_abandoned_registry(&list_fixed_drives(), true, cancel);
                let mut ok_ids = Vec::new();
                for item in current {
                    if cancel.load(Ordering::Relaxed) || registry_ids.is_empty() {
                        break;
                    }
                    if !registry_ids.remove(&item.id) {
                        continue;
                    }
                    let (ok, display) = match &item.target {
                        CleanTarget::RegistryValue { subkey, value_name } => (
                            crate::registry::delete_registry_value_hkcu(subkey, value_name),
                            format!("HKCU\\{subkey}"),
                        ),
                        CleanTarget::RegistrySubkey {
                            parent_subkey,
                            subkey_name,
                        } => (
                            crate::registry::delete_registry_subkey_hkcu(
                                parent_subkey,
                                subkey_name,
                            ),
                            format!("HKCU\\{parent_subkey}\\{subkey_name}"),
                        ),
                        _ => (false, String::new()),
                    };
                    if ok {
                        reg_cleared.fetch_add(1, Ordering::Relaxed);
                        shared
                            .active_cat_idx
                            .store(Category::Caches.index(), Ordering::Relaxed);
                        ok_ids.push(item.id);
                        if let Ok(mut g) = shared.latest_path.try_lock() {
                            *g = display;
                        }
                    }
                }
                if !ok_ids.is_empty() {
                    if let Ok(mut g) = shared.cleared_ids.lock() {
                        g.extend(ok_ids);
                    }
                }
            });
        }
        if let Some((trash_id, bytes, count)) = recycle_item {
            let shared = &shared;
            let drive = &drive_root;
            let cancel = &cancel;
            s.spawn(move || {
                // Skip a bin whose size or item count changed during review.
                if cancel.load(Ordering::Relaxed)
                    || bytes == 0
                    || query_recycle_bin(drive) != Some((bytes, count))
                {
                    return;
                }
                if let Ok(mut g) = shared.latest_path.try_lock() {
                    *g = "~\\Recycle Bin".to_string();
                }
                if !empty_recycle_bin_api(drive) {
                    return;
                }
                let Some((remaining, remaining_count)) = query_recycle_bin(drive) else {
                    return;
                };
                let freed = bytes.saturating_sub(remaining);
                if freed > 0 {
                    shared.freed_by_cat[Category::Trash.index()].fetch_add(freed, Ordering::Relaxed);
                    shared.total_freed.fetch_add(freed, Ordering::Relaxed);
                    shared.active_cat_idx.store(Category::Trash.index(), Ordering::Relaxed);
                }
                if remaining == 0 && remaining_count == 0 {
                    if let Ok(mut g) = shared.cleared_ids.lock() {
                        g.push(trash_id);
                    }
                }
            });
        }

        if !queue_done {
            let mut workers = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                workers.push(s.spawn(|| {
                    let mut scratch = ClearScratch::new();
                    shared.queue.work(&cancel, |task, children| match task {
                        ClearTask::Dir { path, cat, root_index, depth, keep_after } => {
                            delete_single_dir(
                                &path, cat, root_index, depth, keep_after, &shared, &cancel,
                                &mut scratch, children,
                            );
                        }
                        ClearTask::SingleFile { id, path, cat, bytes, readonly } => {
                            build_extended_file_path(&path, &mut scratch.wide_path);
                            if delete_path_checked(&scratch.wide_path, readonly) {
                                shared.freed_by_cat[cat.index()].fetch_add(bytes, Ordering::Relaxed);
                                shared.removed_files[cat.index()].fetch_add(1, Ordering::Relaxed);
                                shared.total_freed.fetch_add(bytes, Ordering::Relaxed);
                                shared.active_cat_idx.store(cat.index(), Ordering::Relaxed);
                                if let Ok(mut g) = shared.cleared_ids.lock() {
                                    g.push(id.into());
                                }
                                if let Ok(mut g) = shared.latest_path.try_lock() {
                                    *g = shorten_path_str(&path, shared.user_profile.as_deref());
                                }
                            }
                        }
                    });
                    scratch.prune
                }));
            }

            shared.queue.report_progress(&cancel, || {
                let by_cat = std::array::from_fn(|i| shared.freed_by_cat[i].load(Ordering::Relaxed));
                let tot = shared.total_freed.load(Ordering::Relaxed);
                let cat = Category::ALL[shared.active_cat_idx.load(Ordering::Relaxed).min(8)];
                let path = shared.latest_path.lock().map(|g| g.clone()).unwrap_or_default();
                on_progress(cat, path, tot, by_cat);
            });
            for worker in workers {
                let plan = worker.join().unwrap();
                if !cancel.load(Ordering::Relaxed) {
                    prune.merge(plan);
                }
            }
        }
    });

    if !cancel.load(Ordering::Relaxed) {
        prune.remove_empty(worker_count, &cancel);
    }

    // All moves run after any explicit empty-bin operation. Recycled files
    // change categories but don't release disk space.
    let mut bytes_recycled = 0u64;
    if !to_recycle.is_empty() && !cancel.load(Ordering::Relaxed) {
        let mut buf = vec![0u8; DUP_BUFFER_BYTES];
        let mut last_report: Option<(Instant, Category)> = None;
        for item in to_recycle {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let cat = item.category;
            let path = match &item.target {
                CleanTarget::Download { path, .. } | CleanTarget::Duplicate { path, .. } => path,
                _ => continue,
            };
            let now = Instant::now();
            if last_report.is_none_or(|(last, previous)| {
                previous != cat || now.duration_since(last) >= Duration::from_millis(60)
            }) {
                on_progress(
                    cat,
                    shorten_path_str(&path.to_string_lossy(), shared.user_profile.as_deref()),
                    shared.total_freed.load(Ordering::Relaxed),
                    std::array::from_fn(|i| shared.freed_by_cat[i].load(Ordering::Relaxed)),
                );
                last_report = Some((now, cat));
            }
            let moved = match &item.target {
                CleanTarget::Download { written, .. } => shared.user_profile.as_deref()
                    .is_some_and(|user| recycle_download(path, item.bytes, *written, user)),
                CleanTarget::Duplicate { original, written, .. } => {
                    recycle_verified_duplicate(path, original, item.bytes, *written, &mut buf, &cancel)
                }
                _ => false,
            };
            if moved {
                shared.freed_by_cat[cat.index()].fetch_add(item.bytes, Ordering::Relaxed);
                shared.removed_files[cat.index()].fetch_add(1, Ordering::Relaxed);
                bytes_recycled = bytes_recycled.saturating_add(item.bytes);
                if let Ok(mut ids) = shared.cleared_ids.lock() {
                    ids.push(item.id);
                }
            }
        }
    }

    let mut dism_cleaned = false;
    if !cancel.load(Ordering::Relaxed) {
        if let Some(dism_id) = dism_item {
            if is_process_elevated() {
                let used_before = query_disk_space(&drive_root).map(|(_, u, _)| u).unwrap_or(0);
                let mut by_cat = [0u64; 9];
                for i in 0..9 {
                    by_cat[i] = shared.freed_by_cat[i].load(Ordering::Relaxed);
                }
                on_progress(
                    Category::Installers,
                    "Windows\\WinSxS (DISM component cleanup...)".to_string(),
                    shared.total_freed.load(Ordering::Relaxed),
                    by_cat,
                );
                if let Ok(mut child) = Command::new("dism.exe")
                    .args(["/Online", "/Cleanup-Image", "/StartComponentCleanup"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                {
                    loop {
                        // Killing DISM mid-servicing can damage the component store; let it finish.
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        match child.try_wait() {
                            Ok(Some(status)) => {
                                if status.success() {
                                    dism_cleaned = true;
                                    if let Ok(mut g) = shared.cleared_ids.lock() {
                                        g.push(dism_id);
                                    }
                                    if let Some((_, used_after, _)) = query_disk_space(&drive_root) {
                                        let delta = used_before.saturating_sub(used_after);
                                        if delta > 0 {
                                            shared.freed_by_cat[Category::Installers.index()]
                                                .fetch_add(delta, Ordering::Relaxed);
                                            shared.total_freed.fetch_add(delta, Ordering::Relaxed);
                                        }
                                    }
                                }
                                break;
                            }
                            Ok(None) => {
                                for i in 0..9 {
                                    by_cat[i] = shared.freed_by_cat[i].load(Ordering::Relaxed);
                                }
                                on_progress(
                                    Category::Installers,
                                    "Windows\\WinSxS (DISM component cleanup...)".to_string(),
                                    shared.total_freed.load(Ordering::Relaxed),
                                    by_cat,
                                );
                                std::thread::sleep(Duration::from_millis(150));
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        }
    }

    let mut freed_by_cat = [0u64; 9];
    for i in 0..9 {
        freed_by_cat[i] = shared.freed_by_cat[i].load(Ordering::Relaxed);
    }
    let bytes_freed = shared.total_freed.load(Ordering::Relaxed);
    let mut cleared_item_ids = shared
        .cleared_ids
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();
    // A busy browser can leave one cache locked while another is cleared.
    // Account once per root after the workers join, never once per file.
    let mut partial_dirs = HashMap::new();
    for ((id, bytes), counter) in directories.into_iter().zip(&shared.freed_by_root) {
        let freed = counter.load(Ordering::Relaxed);
        if freed > 0 && freed >= bytes {
            cleared_item_ids.push(id);
        } else if freed > 0 {
            partial_dirs.insert(id, bytes - freed);
        }
    }
    let remaining_trash = query_recycle_bin(&drive_root);
    let removed_files = std::array::from_fn(|i| shared.removed_files[i].load(Ordering::Relaxed));
    let (_, disk_used, disk_free) = query_disk_space(&drive_root).unwrap_or((0, 0, 0));
    drop(shared);
    if !cancel.load(Ordering::Relaxed) {
        trim_working_set();
    }

    ClearSummary {
        bytes_freed,
        freed_by_cat,
        cleared_item_ids,
        partial_dirs,
        remaining_trash,
        removed_files,
        bytes_recycled,
        registry_cleared: reg_cleared.load(Ordering::Relaxed),
        dism_cleaned,
        disk_used,
        disk_free,
    }
}

impl ClearSummary {
    fn update_snapshot(&self, snapshot: &mut DiskSnapshot, selection: &ClearSelection) -> bool {
        if self.disk_used > 0 {
            snapshot.used_bytes = self.disk_used;
            snapshot.free_bytes = self.disk_free;
        } else {
            snapshot.used_bytes = snapshot.used_bytes.saturating_sub(self.bytes_freed);
            snapshot.free_bytes = snapshot.free_bytes.saturating_add(self.bytes_freed);
        }
        for (index, stats) in snapshot.categories.iter_mut().enumerate() {
            let freed = self.freed_by_cat[index];
            stats.bytes = stats.bytes.saturating_sub(freed);
            stats.file_count = stats.file_count.saturating_sub(self.removed_files[index]);
            if freed > 0 {
                // Folder rankings belong to the previous scan.
                stats.top_folders.clear();
            }
        }
        let trash = &mut snapshot.categories[Category::Trash.index()];
        if let Some((bytes, count)) = self.remaining_trash {
            trash.file_count = count;
            trash.bytes = bytes;
        } else {
            trash.bytes = trash.bytes.saturating_add(self.bytes_recycled);
        }

        let removed: HashSet<&str> = self.cleared_item_ids.iter().map(String::as_str).collect();
        let mut partial = false;
        snapshot.retain_targets(|item| {
            if let CleanTarget::RecycleBin { count } = &mut item.target {
                let Some((remaining, items)) = self.remaining_trash else {
                    partial |= selection.includes(item) && !removed.contains(item.id.as_str());
                    return false;
                };
                *count = items;
                item.bytes = remaining;
                partial |= selection.includes(item) && !removed.contains(item.id.as_str());
                return item.bytes > 0;
            }
            if removed.contains(item.id.as_str()) {
                return false;
            }
            if let Some(&remaining) = self.partial_dirs.get(&item.id) {
                item.bytes = remaining;
            }
            partial |= selection.includes(item);
            true
        });
        partial
    }
}

pub fn spawn_clear_selected(
    selection: ClearSelection,
    mut snapshot: DiskSnapshot,
    tx: Sender<WorkerEvent>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {

        // Feed the task queue directly, keeping the originals for a partial
        // cleanup or retry without materializing a second full list.
        let items = snapshot
            .clean_items
            .iter()
            .filter(|item| selection.includes(item))
            .cloned();
        let summary = run_clear_selected_sync(
            items,
            snapshot.drive_root.clone(),
            cancel,
            |active_cat, current_path, bytes_freed, freed_by_cat| {
                let _ = tx.send(WorkerEvent::ClearProgress {
                    active_cat,
                    current_path,
                    bytes_freed,
                    freed_by_cat,
                });
            },
        );
        let partial = summary.update_snapshot(&mut snapshot, &selection);
        let _ = tx.send(WorkerEvent::ClearFinished {
            bytes_freed: summary.bytes_freed,
            bytes_recycled: summary.bytes_recycled,
            partial,
            snapshot: Box::new(snapshot),
            registry_cleared: summary.registry_cleared,
            dism_cleaned: summary.dism_cleaned,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_ascii_paths_do_not_panic_and_keys_match() {
        let profile = Path::new(r"C:\Users\Việt");
        assert_eq!(shorten_path_str(r"C:\Users\Việt\a", Some(profile)), r"~\a");
        assert_eq!(shorten_path_str(r"D:\Phim Việt\x", Some(profile)), r"D:\Phim Việt\x");
        let p = Path::new(r"C:\Users\Việt\App/Data\");
        let mut key = String::new();
        normalize_str_key_into(&p.to_string_lossy(), &mut key);
        assert_eq!(key, normalize_key(p));
    }

    #[test]
    fn reparse_and_cloud_attributes_detected() {
        assert!(!is_reparse_or_cloud_only(0x20));
        assert!(is_reparse_or_cloud_only(FILE_ATTRIBUTE_REPARSE_POINT));
        assert!(is_reparse_or_cloud_only(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS));
        assert!(is_reparse_or_cloud_only(FILE_ATTRIBUTE_RECALL_ON_OPEN));
    }

    #[test]
    fn zero_logout_denylist_protects_all_sessions_and_allows_caches() {
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\Cookies")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\Login Data")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\Local Storage\leveldb")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\IndexedDB")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Roaming\Mozilla\Firefox\Profiles\abc\cookies.sqlite")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Roaming\Mozilla\Firefox\Profiles\abc\logins.json")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\DiscordPhoenix\accounts\token.json")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\ZaloPC\zalo.db")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Service Worker\ScriptCache")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Service Worker\CacheStorage")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Shared Dictionary\cache")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\WebStorage\104\CacheStorage")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Extensions\abc\cache")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\DNR Extension Rules")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Local Extension Settings\abc")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\component_crx_cache")));
        assert!(contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\extensions_crx_cache")));

        assert!(!contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\GPUCache")));
        assert!(!contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\Cache\Cache_Data")));
        assert!(!contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Code Cache")));
        assert!(!contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\ZaloPC\ImageCache")));
        assert!(!contains_auth_or_session_path(Path::new(r"C:\Users\w\AppData\Local\Mozilla\Firefox\Profiles\abc\cache2")));
    }

    #[test]
    fn locked_browser_profile_cache_is_skipped_on_scan_and_delete() {
        let base = std::env::temp_dir().join(format!("dopamine_lock_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let user_data = base.join("User Data");
        let cache_dir = user_data.join("Default").join("Cache");
        let cache_data = cache_dir.join("Cache_Data");
        fs::create_dir_all(&cache_data).unwrap();
        let cached_entry = cache_data.join("f_000001");
        fs::write(&cached_entry, b"cached_http_payload").unwrap();

        let lockfile = user_data.join("lockfile");
        let lock_handle = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&lockfile)
            .unwrap();

        assert!(is_browser_cache_in_use(&cache_dir));

        let items = vec![CleanItem {
            id: "dir:locked".to_string(),
            category: Category::SocialBrowser,
            bytes: 19,
            requires_admin: false,
            target: CleanTarget::CacheDir(cache_dir.clone()),
        }];
        let cancel = Arc::new(AtomicBool::new(false));
        let summary = run_clear_selected_sync(items.clone(), "C:\\".to_string(), cancel.clone(), |_, _, _, _| {});
        assert_eq!(summary.bytes_freed, 0);
        assert!(cached_entry.is_file(), "locked live browser cache must stay untouched");

        drop(lock_handle);
        assert!(!is_browser_cache_in_use(&cache_dir));

        let summary2 = run_clear_selected_sync(items, "C:\\".to_string(), cancel, |_, _, _, _| {});
        assert!(summary2.bytes_freed >= 19);
        assert!(!cached_entry.exists(), "closed browser cache should be cleaned cleanly");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn duplicate_detector_keeps_oldest_and_flags_only_extra_copies() {
        let base = std::env::temp_dir().join(format!("dopamine_dup_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let f1 = base.join("orig.bin");
        let f2 = base.join("copy.bin");
        let f3 = base.join("diff.bin");

        let mut payload = vec![0xABu8; 1_100_000];
        fs::write(&f1, &payload).unwrap();
        std::thread::sleep(Duration::from_millis(25));
        fs::write(&f2, &payload).unwrap();
        payload[500_000] = 0xCD;
        fs::write(&f3, &payload).unwrap();

        let candidates = vec![
            (1_100_000, f1.to_string_lossy().into_owned(), Category::Documents),
            (1_100_000, f2.to_string_lossy().into_owned(), Category::Documents),
            (1_100_000, f3.to_string_lossy().into_owned(), Category::Documents),
        ];
        let dups = find_duplicate_files(candidates, &AtomicBool::new(false));
        assert_eq!(dups.len(), 1);
        assert_eq!(dups[0].category, Category::Documents);
        assert!(matches!(&dups[0].target, CleanTarget::Duplicate { path, original, .. } if path.ends_with("copy.bin") && original.ends_with("orig.bin")));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn whitelist_prefix_check_is_strict() {
        let roots = vec![PathBuf::from(r"C:\Users\w00t\AppData\Local\Temp")];
        assert!(is_within_whitelisted_roots(
            Path::new(r"C:\Users\w00t\AppData\Local\Temp\foo.tmp"),
            &roots
        ));
        assert!(!is_within_whitelisted_roots(
            Path::new(r"C:\Users\w00t\AppData\Local\Temp2\foo.tmp"),
            &roots
        ));
        assert!(!is_within_whitelisted_roots(
            Path::new(r"C:\Users\w00t\Documents\secret.docx"),
            &roots
        ));
    }

    #[test]
    fn parse_recycle_i_v2_extracts_filename() {
        let mut buf = vec![0u8; 28];
        buf[0..8].copy_from_slice(&2u64.to_le_bytes());
        let name: Vec<u16> = r"C:\Users\w00t\Videos\Screen recording.mp4"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        for w in name {
            buf.extend_from_slice(&w.to_le_bytes());
        }
        assert_eq!(
            parse_recycle_i_file(&buf).as_deref(),
            Some("Screen recording.mp4")
        );
    }

    #[test]
    fn extension_classification_maps_expected_categories() {
        assert_eq!(classify_extension("png"), Category::Media);
        assert_eq!(classify_extension("MKV"), Category::Media);
        assert_eq!(classify_extension("flac"), Category::Media);
        assert_eq!(classify_extension("rs"), Category::Developer);
        assert_eq!(classify_extension("pdf"), Category::Documents);
        assert_eq!(classify_extension("pak"), Category::Apps);
        assert_eq!(classify_extension("asar"), Category::Apps);
        assert_eq!(classify_extension("sqlite"), Category::Apps);
        assert_eq!(classify_extension("ldb"), Category::Apps);
    }

    #[test]
    fn dynamic_cache_discovery_finds_nested_app_caches() {
        let base = std::env::temp_dir().join(format!("dopamine_cache_test_{}", std::process::id()));
        let gpu = base.join("Helium").join("User Data").join("Default").join("GPUCache");
        let cdata = base.join("SomeApp").join("Cache").join("Cache_Data");
        let ff = base.join("Fox").join("Profiles").join("abc").join("cache2");
        fs::create_dir_all(&gpu).unwrap();
        fs::create_dir_all(&cdata).unwrap();
        fs::create_dir_all(&ff).unwrap();

        let found = discover_dynamic_caches_under(&base, &AtomicBool::new(false));
        let norm: Vec<PathBuf> = finalize_non_nested_roots(found);
        assert!(norm.contains(&gpu));
        assert!(norm.contains(&ff));
        assert!(norm.contains(&base.join("SomeApp").join("Cache")));
        assert!(!norm.contains(&cdata));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn utf16_classifiers_match_zero_alloc() {
        let img: Vec<u16> = "vacation.JPEG".encode_utf16().collect();
        let dev_dir: Vec<u16> = "node_modules".encode_utf16().collect();
        let normal_dir: Vec<u16> = "Projects".encode_utf16().collect();
        assert_eq!(classify_file_u16(&img, 1024, false).0, Category::Media);
        assert_eq!(
            classify_file_u16(&"setup.exe".encode_utf16().collect::<Vec<u16>>(), 2_000_000, true),
            (Category::Installers, true)
        );
        assert!(is_dev_dir_name_u16(&dev_dir));
        assert!(!is_dev_dir_name_u16(&normal_dir));
    }

    #[test]
    fn extended_search_pattern_formats_cleanly() {
        let mut buf = Vec::new();
        build_extended_search_pattern(r"C:\Program Files\", &mut buf);
        assert_eq!(String::from_utf16_lossy(&buf[..buf.len() - 1]), r"\\?\C:\Program Files\*");
        build_extended_search_pattern(r"C:\", &mut buf);
        assert_eq!(String::from_utf16_lossy(&buf[..buf.len() - 1]), r"\\?\C:\*");
    }

    #[test]
    fn parallel_delete_respects_zero_logout_and_cleans_fast() {
        let base = std::env::temp_dir().join(format!("dopamine_pdel_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        for d in 0..40 {
            let sub = base.join(format!("sub_{d:02}"));
            fs::create_dir_all(&sub).unwrap();
            for f in 0..50 {
                fs::write(sub.join(format!("f_{f:02}.tmp")), b"cache_bytes_1234").unwrap();
            }
        }

        let ro_file = base.join("readonly_cache.tmp");
        fs::write(&ro_file, b"readonly").unwrap();
        let mut perms = fs::metadata(&ro_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro_file, perms).unwrap();

        let decoy_cookies = base.join("Cookies");
        let decoy_login = base.join("Login Data");
        fs::write(&decoy_cookies, b"session_cookie").unwrap();
        fs::write(&decoy_login, b"saved_password").unwrap();

        let items = vec![CleanItem {
            id: "test:cache".to_string(),
            category: Category::SocialBrowser,
            bytes: 2001 * 16,
            requires_admin: false,
            target: CleanTarget::CacheDir(base.clone()),
        }];

        let cancel = Arc::new(AtomicBool::new(false));
        let summary = run_clear_selected_sync(items, "C:\\".to_string(), cancel, |_, _, _, _| {});

        assert!(base.is_dir(), "root cache dir must remain");
        assert!(decoy_cookies.is_file(), "Cookies must NOT be deleted");
        assert!(decoy_login.is_file(), "Login Data must NOT be deleted");
        assert!(!ro_file.exists(), "read-only cache file must be deleted");
        for d in 0..40 {
            assert!(
                !base.join(format!("sub_{d:02}")).exists(),
                "empty subdir sub_{d:02} must be pruned"
            );
        }
        assert!(summary.bytes_freed >= 2000 * 16);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn cache_category_routes_updaters_and_windows_logs_correctly() {
        assert_eq!(
            classify_cache_category(
                Path::new(r"C:\Program Files (x86)\Google\GoogleUpdater\crx_cache"),
                false
            ),
            Category::Installers
        );
        assert_eq!(
            classify_cache_category(
                Path::new(r"C:\Program Files (x86)\Microsoft\EdgeUpdate\Download"),
                false
            ),
            Category::Installers
        );
        assert_eq!(
            classify_cache_category(
                Path::new(r"C:\ProgramData\Microsoft\Windows\DeliveryOptimization\Cache"),
                false
            ),
            Category::Installers
        );
        assert_eq!(
            classify_cache_category(Path::new(r"C:\Windows\Logs"), false),
            Category::Caches
        );
        assert_eq!(
            classify_cache_category(Path::new(r"C:\Windows\Prefetch"), false),
            Category::Caches
        );
        assert_eq!(
            classify_cache_category(Path::new(r"C:\Windows\Minidump"), false),
            Category::Caches
        );
        assert_eq!(
            classify_cache_category(
                Path::new(r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive"),
                false
            ),
            Category::Caches
        );
    }

    #[test]
    fn build_subdir_verification_requires_manifests_and_blocks_app_bundles() {
        assert!(is_verified_build_subdir("target", MARKER_CARGO_OR_POM));
        assert!(!is_verified_build_subdir("target", MARKER_PACKAGE_JSON));
        assert!(is_verified_build_subdir("node_modules", MARKER_PACKAGE_JSON));
        assert!(is_verified_build_subdir(".next", MARKER_PACKAGE_JSON));
        assert!(!is_verified_build_subdir("node_modules", 0));
        assert!(!is_verified_build_subdir("node_modules", MARKER_PACKAGE_JSON | MARKER_ASAR));
        assert!(is_verified_build_subdir(".gradle", MARKER_GRADLE_OR_CMAKE));
        assert!(!is_verified_build_subdir(".venv", MARKER_PYTHON));
        assert!(is_verified_build_subdir("obj", MARKER_DOTNET));
        assert!(is_app_bundle_path(r"D:\Antigravity IDE\resources\app"));
        assert!(is_app_bundle_path(r"D:\CrosshairX\resources\app.asar.unpacked"));
        assert!(!is_app_bundle_path(r"D:\CodeShii\Dopamine"));
    }

    #[test]
    fn squirrel_discovery_finds_only_nupkg_files() {
        let base = std::env::temp_dir().join(format!("dopamine_squir_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let pkgs = base.join("GitHubDesktop").join("packages");
        fs::create_dir_all(&pkgs).unwrap();
        let nupkg = pkgs.join("GitHubDesktop-4.0.0-full.nupkg");
        let releases = pkgs.join("RELEASES");
        fs::write(&nupkg, b"zip_payload_nupkg").unwrap();
        fs::write(&releases, b"SHA1 GitHubDesktop-4.0.0-full.nupkg 17").unwrap();

        let found = discover_squirrel_nupkg_files(&base);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "GitHubDesktop");
        assert_eq!(found[0].1, nupkg);
        assert!(releases.is_file());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn build_dir_clear_removes_root_directory_and_respects_zero_logout() {
        let base = std::env::temp_dir().join(format!("dopamine_builddir_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let build = base.join("target");
        let sub = build.join("debug");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("app.rlib"), b"compiled_artifact").unwrap();

        let items = vec![CleanItem {
            id: "build:test".to_string(),
            category: Category::Developer,
            bytes: 17,
            requires_admin: false,
            target: CleanTarget::BuildDir(build.clone()),
        }];

        let cancel = Arc::new(AtomicBool::new(false));
        let summary = run_clear_selected_sync(items, "C:\\".to_string(), cancel, |_, _, _, _| {});
        assert!(!build.exists(), "BuildDir root must be removed once emptied");
        assert_eq!(summary.bytes_freed, 17);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn admin_protected_path_classification() {
        assert!(is_path_admin_protected(Path::new(r"C:\Windows\Temp")));
        assert!(is_path_admin_protected(Path::new(
            r"C:\ProgramData\NVIDIA Corporation\Downloader"
        )));
        assert!(is_path_admin_protected(Path::new(r"C:\$WINDOWS.~BT")));
        assert!(is_path_admin_protected(Path::new(r"C:\Windows\MEMORY.DMP")));
        assert!(!is_path_admin_protected(Path::new(
            r"C:\Users\w00t\AppData\Local\Temp"
        )));
        assert!(!is_path_admin_protected(Path::new(r"D:\Code\target")));
    }

    #[test]
    fn uwp_and_shell_cache_discovery_respects_safety() {
        let base = std::env::temp_dir().join(format!("dopamine_uwp_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let pkg = base.join("Packages").join("Contoso.App_123");
        let temp_state = pkg.join("TempState");
        let ac_inet = pkg.join("AC").join("INetCache");
        let ac_cookies = pkg.join("AC").join("INetCookies");
        let local_cache = pkg.join("LocalCache");
        fs::create_dir_all(&temp_state).unwrap();
        fs::create_dir_all(&ac_inet).unwrap();
        fs::create_dir_all(&ac_cookies).unwrap();
        fs::create_dir_all(&local_cache).unwrap();

        let uwp = discover_uwp_package_caches(&base);
        assert!(uwp.contains(&temp_state));
        assert!(uwp.contains(&ac_inet));
        assert!(!uwp.contains(&ac_cookies));
        assert!(!uwp.contains(&local_cache));

        let explorer = base.join("Microsoft").join("Windows").join("Explorer");
        fs::create_dir_all(&explorer).unwrap();
        let thumb = explorer.join("thumbcache_256.db");
        let icon = explorer.join("iconcache_32.db");
        let other = explorer.join("other.dat");
        fs::write(&thumb, b"thumb_bytes").unwrap();
        fs::write(&icon, b"icon_bytes").unwrap();
        fs::write(&other, b"keep_bytes").unwrap();

        let shell = discover_windows_shell_caches(&base);
        let paths: Vec<PathBuf> = shell.into_iter().map(|(p, _)| p).collect();
        assert!(paths.contains(&thumb));
        assert!(paths.contains(&icon));
        assert!(!paths.contains(&other));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn deep_cache_classification_routes_drivers_upgrade_and_adobe() {
        let local = Path::new(r"C:\Users\w\AppData\Local");
        let roaming = Path::new(r"C:\Users\w\AppData\Roaming");

        let nv_dl = Path::new(r"C:\ProgramData\NVIDIA Corporation\Downloader");
        assert_eq!(classify_cache_category(nv_dl, false), Category::Installers);
        assert_eq!(cache_display_label(nv_dl, local, roaming), "NVIDIA Drivers");

        let win_bt = Path::new(r"C:\$WINDOWS.~BT");
        assert_eq!(classify_cache_category(win_bt, false), Category::Installers);
        assert_eq!(cache_display_label(win_bt, local, roaming), "Windows Upgrade");

        let adobe = Path::new(r"C:\Users\w\AppData\Roaming\Adobe\Common\Media Cache Files");
        assert_eq!(classify_cache_category(adobe, false), Category::Media);
        assert_eq!(cache_display_label(adobe, local, roaming), "Adobe Media Cache");

        let font_cache = Path::new(
            r"C:\Windows\ServiceProfiles\LocalService\AppData\Local\FontCache",
        );
        assert_eq!(classify_cache_category(font_cache, false), Category::Caches);
        assert_eq!(cache_display_label(font_cache, local, roaming), "Font Cache");

        let uwp_tmp = Path::new(r"C:\Users\w\AppData\Local\Packages\App_1\TempState");
        assert_eq!(classify_cache_category(uwp_tmp, false), Category::Caches);
        assert_eq!(cache_display_label(uwp_tmp, local, roaming), "Store Apps");
    }

    #[test]
    #[ignore]
    fn bench_real_scan_speed() {
        let t0 = Instant::now();
        let cancel = Arc::new(AtomicBool::new(false));
        let snap = run_scan_sync("C:\\".to_string(), false, cancel, |_, _, _, _| {}, |_, _, _| {})
            .expect("scan should complete");
        let elapsed = t0.elapsed();
        let total_files: u64 = snap.categories.iter().map(|c| c.file_count).sum();
        let total_gb = snap.used_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        println!(
            "Parallel FindFirstFileExW scan finished in {:.2}ms | {} files | {:.2} GB used",
            elapsed.as_secs_f64() * 1000.0,
            total_files,
            total_gb
        );
        for cat in Category::ALL {
            let st = &snap.categories[cat.index()];
            let top: Vec<String> = st
                .top_folders
                .iter()
                .take(3)
                .map(|(n, b)| format!("{n}={:.2}G", *b as f64 / (1024.0 * 1024.0 * 1024.0)))
                .collect();
            println!(
                "  {:<16} {:>7.2} GB  clear={:>6.2} GB  ({:>6} files)  top: [{}]",
                cat.label(),
                st.bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                st.clearable_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                st.file_count,
                top.join(", ")
            );
        }
        assert!(snap.total_bytes > 0);
    }

    #[test]
    fn fnv1a_128_word_mixer_detects_bit_flips_and_tail_lengths() {
        let seed = 0x6C62_272E_07BB_0142_62B8_2175_6295_C58Du128;
        let a = vec![0xAAu8; 64];
        let mut b = a.clone();
        b[0] ^= 1;
        let mut c = a.clone();
        c[63] ^= 1;
        assert_ne!(fnv1a_128_step(seed, &a), fnv1a_128_step(seed, &b));
        assert_ne!(fnv1a_128_step(seed, &a), fnv1a_128_step(seed, &c));
        assert_ne!(fnv1a_128_step(seed, &b), fnv1a_128_step(seed, &c));
        assert_ne!(fnv1a_128_step(seed, &[0u8; 4]), fnv1a_128_step(seed, &[0u8; 8]));
    }

    #[test]
    fn checked_delete_refuses_paths_redirected_through_a_junction() {
        let base = std::env::temp_dir().join(format!("dopamine_junction_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let real = base.join("real");
        fs::create_dir_all(&real).unwrap();
        let victim = real.join("victim.txt");
        fs::write(&victim, b"keep").unwrap();
        let link = base.join("link");
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());

        let mut wide = Vec::new();
        build_extended_file_path(&link.join("victim.txt").to_string_lossy(), &mut wide);
        assert!(!delete_path_checked(&wide, false), "delete through a junction must be refused");
        assert!(victim.is_file());

        build_extended_file_path(&victim.to_string_lossy(), &mut wide);
        assert!(delete_path_checked(&wide, false));
        assert!(!victim.exists());

        let _ = fs::remove_dir(&link);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn duplicate_is_kept_when_original_is_gone_or_changed() {
        let base = std::env::temp_dir().join(format!("dopamine_dupverify_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let original = base.join("orig.bin");
        let copy = base.join("copy.bin");
        fs::write(&copy, b"same bytes").unwrap();

        let mut buf = vec![0; DUP_BUFFER_BYTES];
        let cancel = AtomicBool::new(false);
        let meta = copy.metadata().unwrap();
        let mut recycle = |kept: &Path| {
            recycle_verified_duplicate(&copy, kept, meta.len(), meta.last_write_time(), &mut buf, &cancel)
        };
        assert!(!recycle(&original), "missing original");
        fs::write(&original, b"diff bytes").unwrap();
        assert!(!recycle(&original), "changed original");
        assert!(!recycle(&copy), "same path");
        assert!(copy.is_file());

        let _ = fs::remove_dir_all(&base);
    }
}
