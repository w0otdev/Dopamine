use super::duplicates::same_file_contents;
use super::paths::{
    build_extended_file_path, contains_auth_or_session_path, is_reparse_or_cloud_only,
    normalize_key,
};
use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FileBasicInfo, FileDispositionInfo, GetFinalPathNameByHandleW,
    SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO,
    FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_WRITE_ATTRIBUTES, OPEN_EXISTING,
};
use windows_sys::Win32::UI::Shell::{
    SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
    FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW,
};

/// True when an open handle still resolves to `expected` (a `\\?\` path without NUL).
/// A folder swapped for a junction after it was listed resolves somewhere else.
fn handle_resolves_to(handle: HANDLE, expected: &[u16]) -> bool {
    thread_local! {
        static FINAL_PATH: RefCell<Vec<u16>> = RefCell::new(vec![0; 1024]);
    }
    FINAL_PATH.with_borrow_mut(|buf| loop {
        let n = unsafe { GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, 0) }
            as usize;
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
            String::from_utf16_lossy(path)
                .trim_start_matches(r"\\?\")
                .to_lowercase()
        };
        return plain(resolved) == plain(expected);
    })
}

/// Deletes a file or an empty folder through a handle that does not follow reparse
/// points, and only if the path was not redirected since it was listed. This keeps an
/// elevated clean inside user-writable folders (Temp, caches) from being steered into
/// system folders by a junction swap. `wide` is a NUL-terminated `\\?\` path.
pub(crate) fn delete_path_checked(wide: &[u16], clear_readonly: bool) -> bool {
    delete_verified(wide, clear_readonly, |_| true)
}

/// Check the reviewed metadata against the same handle used for deletion.
pub(crate) fn delete_reviewed_path(
    path: &Path,
    matches: impl FnOnce(&fs::Metadata) -> bool,
) -> bool {
    delete_reviewed_with_readonly(path, false, matches)
}

pub(crate) fn delete_reviewed_file_readonly(
    path: &Path,
    matches: impl FnOnce(&fs::Metadata) -> bool,
) -> bool {
    delete_reviewed_with_readonly(path, true, matches)
}

fn delete_reviewed_with_readonly(
    path: &Path,
    clear_readonly: bool,
    matches: impl FnOnce(&fs::Metadata) -> bool,
) -> bool {
    let Some(path) = path.to_str() else {
        return false;
    };
    let mut wide = Vec::new();
    build_extended_file_path(path, &mut wide);
    delete_verified(&wide, clear_readonly, |file| {
        file.metadata().is_ok_and(|meta| matches(&meta))
    })
}

fn delete_verified(wide: &[u16], clear_readonly: bool, verify: impl FnOnce(&File) -> bool) -> bool {
    let path = wide.strip_suffix(&[0]).unwrap_or(wide);
    let access = DELETE
        | FILE_READ_ATTRIBUTES
        | if clear_readonly {
            FILE_WRITE_ATTRIBUTES
        } else {
            0
        };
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
    let file = unsafe { File::from_raw_handle(handle) };
    if !handle_resolves_to(handle, path) || !verify(&file) {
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

pub(super) fn recycle_verified_duplicate(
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
    let Some((mut copy, meta)) = open_personal_file(path, FILE_SHARE_READ | FILE_SHARE_DELETE)
    else {
        return false;
    };
    meta.len() == bytes
        && original_meta.len() == bytes
        && meta.last_write_time() == written
        && same_file_contents(&mut copy, &mut kept, bytes, buf, cancel).unwrap_or(false)
        && recycle_file(path)
}

pub(super) fn recycle_download(path: &Path, bytes: u64, written: u64, user: &Path) -> bool {
    if path.parent() != Some(user.join("Downloads").as_path()) {
        return false;
    }
    let Some((_file, meta)) = open_personal_file(path, FILE_SHARE_READ | FILE_SHARE_DELETE) else {
        return false;
    };
    meta.len() == bytes && meta.last_write_time() == written && recycle_file(path)
}

pub(crate) fn recycle_path(path: &Path) -> bool {
    recycle_file(path)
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
        fFlags: (FOF_ALLOWUNDO
            | FOF_NOCONFIRMATION
            | FOF_SILENT
            | FOF_NOERRORUI
            | FOF_WANTNUKEWARNING) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    rc == 0 && op.fAnyOperationsAborted == 0 && !path.exists()
}
