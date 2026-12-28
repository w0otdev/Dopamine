use crate::model::{Category, CategoryRoot, CleanTarget, DiskSnapshot};
use crate::registry::to_wide_null;
use crate::scanner::{
    build_extended_file_path, build_extended_search_pattern, contains_auth_or_session_path,
    delete_path_checked, delete_reviewed_file_readonly, entry_name, file_size, is_dot_entry,
    is_reparse_or_cloud_only, normalize_key, recycle_path, set_child_name,
};
use std::collections::HashMap;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    GetDriveTypeW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FIND_FIRST_EX_LARGE_FETCH,
    WIN32_FIND_DATAW,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Safety {
    Cleanable,
    Normal,
    Caution,
    Protected(&'static str),
}

impl Safety {
    pub(super) fn is_protected(self) -> bool {
        matches!(self, Self::Protected(_))
    }

    pub(super) fn reason(self) -> Option<&'static str> {
        match self {
            Self::Protected(reason) => Some(reason),
            Self::Caution => Some(
                "Non-cache app, project, or executable data. Review carefully before deleting.",
            ),
            Self::Cleanable => Some("Safe-to-clean cache, temporary, or duplicate item."),
            Self::Normal => None,
        }
    }
}

#[derive(Clone)]
pub(super) struct CleanIndex {
    pub(super) drive_root: String,
    pub(super) clean_dirs: Vec<(String, PathBuf, Category, u64)>,
    pub(super) clean_files: HashMap<String, (PathBuf, Category, u64)>,
    pub(super) category_roots: [Vec<CategoryRoot>; 9],
    pub(super) category_totals: [(u64, u64); 9],
    pub(super) user_profile: Option<String>,
    pub(super) local_appdata: Option<String>,
    pub(super) appdata: Option<String>,
    pub(super) windows_dir: String,
    pub(super) self_exe: Option<String>,
}

impl CleanIndex {
    pub(super) fn from_snapshot(snapshot: &DiskSnapshot) -> Self {
        let mut clean_dirs = Vec::new();
        let mut clean_files = HashMap::new();
        for item in &snapshot.clean_items {
            match &item.target {
                CleanTarget::CacheDir(p)
                | CleanTarget::BrowserCache(p)
                | CleanTarget::BuildDir(p) => {
                    clean_dirs.push((normalize_key(p), p.clone(), item.category, item.bytes));
                }
                CleanTarget::SingleFile(p)
                | CleanTarget::Download { path: p, .. }
                | CleanTarget::Duplicate { path: p, .. } => {
                    clean_files.insert(normalize_key(p), (p.clone(), item.category, item.bytes));
                }
                _ => {}
            }
        }
        let user_profile = std::env::var_os("USERPROFILE").map(|p| normalize_key(Path::new(&p)));
        let local_appdata = std::env::var_os("LOCALAPPDATA")
            .map(|p| normalize_key(Path::new(&p)))
            .or_else(|| user_profile.as_ref().map(|u| format!("{u}\\appdata\\local")));
        let appdata = std::env::var_os("APPDATA")
            .map(|p| normalize_key(Path::new(&p)))
            .or_else(|| {
                user_profile
                    .as_ref()
                    .map(|u| format!("{u}\\appdata\\roaming"))
            });
        let windows_dir = normalize_key(&crate::tweaks::windows_dir());
        let self_exe = std::env::current_exe().ok().map(|p| normalize_key(&p));
        let category_totals = std::array::from_fn(|i| {
            (
                snapshot.categories[i].bytes,
                snapshot.categories[i].clearable_bytes,
            )
        });
        Self {
            drive_root: snapshot.drive_root.clone(),
            clean_dirs,
            clean_files,
            category_roots: snapshot.category_roots.clone(),
            category_totals,
            user_profile,
            local_appdata,
            appdata,
            windows_dir,
            self_exe,
        }
    }

    /// Returns `(cleanable_bytes, directly_cleanable)` for `path`.
    pub(super) fn cleanable_for(
        &self,
        path: &Path,
        is_dir: bool,
        known_size: Option<u64>,
    ) -> (u64, bool) {
        if contains_auth_or_session_path(path) {
            return (0, false);
        }
        let key = normalize_key(path);
        for (dir_key, _, _, dir_bytes) in &self.clean_dirs {
            if key == *dir_key {
                return (known_size.unwrap_or(*dir_bytes), true);
            }
            if is_strict_descendant(&key, dir_key) {
                return (known_size.unwrap_or(0), true);
            }
        }
        if !is_dir {
            if let Some((_, _, bytes)) = self.clean_files.get(&key) {
                return (known_size.unwrap_or(*bytes), true);
            }
            return (0, false);
        }
        let mut sum = 0u64;
        for (dir_key, _, _, dir_bytes) in &self.clean_dirs {
            if is_strict_descendant(dir_key, &key) {
                sum = sum.saturating_add(*dir_bytes);
            }
        }
        for (file_key, (_, _, file_bytes)) in &self.clean_files {
            if is_strict_descendant(file_key, &key) {
                sum = sum.saturating_add(*file_bytes);
            }
        }
        (sum, false)
    }

    pub(super) fn cleanable_targets_under(&self, dir: &Path) -> Vec<(PathBuf, bool, Category, u64)> {
        let key = normalize_key(dir);
        let mut out = Vec::new();
        for (dir_key, path, cat, bytes) in &self.clean_dirs {
            if is_strict_descendant(dir_key, &key) {
                out.push((path.clone(), true, *cat, *bytes));
            }
        }
        for (file_key, (path, cat, bytes)) in &self.clean_files {
            if is_strict_descendant(file_key, &key) {
                out.push((path.clone(), false, *cat, *bytes));
            }
        }
        out.sort_unstable_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
        out
    }

    pub(super) fn cleanable_targets_for_category(
        &self,
        category: Category,
    ) -> Vec<(PathBuf, bool, Category, u64)> {
        let mut out = Vec::new();
        for (_, path, cat, bytes) in &self.clean_dirs {
            if *cat == category {
                out.push((path.clone(), true, *cat, *bytes));
            }
        }
        for (path, cat, bytes) in self.clean_files.values() {
            if *cat == category {
                out.push((path.clone(), false, *cat, *bytes));
            }
        }
        out.sort_unstable_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
        out
    }

    pub(super) fn known_dir_bytes(&self, path: &Path) -> Option<u64> {
        let key = normalize_key(path);
        let bin_key = format!("{}$recycle.bin", self.drive_root.to_ascii_lowercase());
        if key == bin_key {
            if let Some((bytes, _)) = crate::scanner::query_recycle_bin(&self.drive_root) {
                return Some(bytes);
            }
        }
        for roots in &self.category_roots {
            for root in roots {
                if root.is_dir && root.bytes > 0 && normalize_key(&root.path) == key {
                    return Some(root.bytes);
                }
            }
        }
        for (dir_key, _, _, bytes) in &self.clean_dirs {
            if *dir_key == key && *bytes > 0 {
                return Some(*bytes);
            }
        }
        None
    }
}

#[inline]
pub(super) fn is_strict_descendant(child_key: &str, parent_key: &str) -> bool {
    child_key.len() > parent_key.len()
        && child_key.as_bytes()[parent_key.len()] == b'\\'
        && child_key.starts_with(parent_key)
}

#[inline]
fn is_same_or_descendant(key: &str, root: &str) -> bool {
    key == root || is_strict_descendant(key, root)
}

pub(super) fn regular_local_entry(path: &Path, expect_dir: bool) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    let mut comps = path.components();
    let Some(Component::Prefix(prefix)) = comps.next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !path.has_root() || raw.starts_with(r"\\") {
        return false;
    }
    let root = format!("{}:\\", (letter as char).to_ascii_uppercase());
    if unsafe { GetDriveTypeW(to_wide_null(&root).as_ptr()) } != 3 {
        return false;
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if !current.is_absolute() {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return false;
        };
        let attrs = meta.file_attributes();
        if is_reparse_or_cloud_only(attrs) || attrs & FILE_ATTRIBUTE_OFFLINE != 0 {
            return false;
        }
        if meta.is_dir() != (current != path || expect_dir) {
            return false;
        }
    }
    true
}

fn is_sensitive_segment_or_ext(path: &Path) -> bool {
    for comp in path.components() {
        let s = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        if matches!(s.as_str(), ".ssh" | ".gnupg" | "gnupg")
            || s.starts_with("ntuser.dat")
            || s.starts_with("usrclass.dat")
        {
            return true;
        }
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "kdbx" | "pfx" | "pem" | "key"))
}

fn is_browser_profile_container(key: &str, clean: &CleanIndex) -> bool {
    let bases = [clean.local_appdata.as_deref(), clean.appdata.as_deref()];
    for base in bases.into_iter().flatten() {
        if !is_strict_descendant(key, base) {
            continue;
        }
        let rel = &key[base.len() + 1..];
        let mut parts = rel.split('\\');
        let Some(p0) = parts.next() else { continue };
        let p1 = parts.next();
        let p2 = parts.next();
        let p3 = parts.next();
        let p4 = parts.next();
        match (p0, p1, p2, p3, p4) {
            // Vendor\Product browser roots and their Application / User Data / Profile roots
            (
                "google" | "microsoft" | "bravesoftware" | "opera software" | "imput",
                Some(
                    "chrome"
                    | "edge"
                    | "brave-browser"
                    | "opera stable"
                    | "opera gx stable"
                    | "helium",
                ),
                None,
                _,
                _,
            ) => return true,
            (
                "google" | "microsoft" | "bravesoftware" | "opera software" | "imput",
                Some(
                    "chrome"
                    | "edge"
                    | "brave-browser"
                    | "opera stable"
                    | "opera gx stable"
                    | "helium",
                ),
                Some("application"),
                _,
                _,
            ) => return true,
            (
                "google" | "microsoft" | "bravesoftware" | "opera software" | "imput",
                Some(
                    "chrome"
                    | "edge"
                    | "brave-browser"
                    | "opera stable"
                    | "opera gx stable"
                    | "helium",
                ),
                Some("user data"),
                None,
                _,
            ) => return true,
            (
                "google" | "microsoft" | "bravesoftware" | "opera software" | "imput",
                Some(
                    "chrome"
                    | "edge"
                    | "brave-browser"
                    | "opera stable"
                    | "opera gx stable"
                    | "helium",
                ),
                Some("user data"),
                Some(prof),
                None,
            ) if prof == "default" || prof.starts_with("profile ") => return true,
            // Firefox & forks
            ("mozilla", Some("firefox"), None, _, _)
            | ("mozilla", Some("firefox"), Some("profiles"), None, _)
            | ("mozilla", Some("firefox"), Some("profiles"), Some(_), None) => return true,
            // Single-level browsers & social apps
            (
                "vivaldi"
                | "arc"
                | "zen"
                | "waterfox"
                | "floorp"
                | "discord"
                | "discordphoenix"
                | "telegram desktop"
                | "ayugram"
                | "zalopc"
                | "zalodata"
                | "whatsapp"
                | "slack",
                None,
                _,
                _,
                _,
            ) => return true,
            (
                "vivaldi" | "arc" | "zen" | "waterfox" | "floorp",
                Some("user data" | "profiles" | "application"),
                None,
                _,
                _,
            ) => return true,
            (
                "vivaldi" | "arc" | "zen" | "waterfox" | "floorp",
                Some("user data"),
                Some(prof),
                None,
                _,
            ) if prof == "default" || prof.starts_with("profile ") => return true,
            _ => {}
        }
    }
    false
}

pub(super) fn classify_safety(
    path: &Path,
    is_dir: bool,
    is_reparse_or_cloud: bool,
    clean: &CleanIndex,
) -> Safety {
    if is_reparse_or_cloud {
        return Safety::Protected(
            "Symbolic link, junction, or cloud placeholder — protected from traversal and deletion.",
        );
    }
    if path.parent().is_none() {
        return Safety::Protected("Drive root cannot be deleted.");
    }
    let key = normalize_key(path);
    if clean.self_exe.as_deref() == Some(key.as_str()) {
        return Safety::Protected("Running Dopamine application file.");
    }
    if contains_auth_or_session_path(path) || is_sensitive_segment_or_ext(path) {
        return Safety::Protected(
            "Protected sign-in session, password database, or security key.",
        );
    }

    let (_, directly_cleanable) = clean.cleanable_for(path, is_dir, None);

    if is_same_or_descendant(&key, &clean.windows_dir) {
        return if directly_cleanable {
            Safety::Cleanable
        } else {
            Safety::Protected("Protected Windows operating system files.")
        };
    }

    if let Some(after_drive) = key.get(3..) {
        if matches!(
            after_drive,
            "pagefile.sys"
                | "hiberfil.sys"
                | "swapfile.sys"
                | "bootmgr"
                | "bootnxt"
                | "ntldr"
        ) {
            return Safety::Protected("Protected Windows system file.");
        }
        for sys_root in [
            "program files",
            "program files (x86)",
            "recovery",
            "boot",
            "efi",
            "system volume information",
            "$recycle.bin",
            "config.msi",
            "programdata\\microsoft",
        ] {
            if is_same_or_descendant(after_drive, sys_root) {
                return if directly_cleanable {
                    Safety::Cleanable
                } else {
                    Safety::Protected("Protected Windows or installed application files.")
                };
            }
        }
        if after_drive == "programdata" {
            return Safety::Protected("Protected Windows application data root.");
        }
    }

    if let Some(up) = &clean.user_profile {
        if key == *up {
            return Safety::Protected("Protected Windows user profile folder.");
        }
        for shell_dir in [
            "appdata",
            "appdata\\local",
            "appdata\\roaming",
            "appdata\\locallow",
            "desktop",
            "documents",
            "downloads",
            "pictures",
            "music",
            "videos",
        ] {
            if key == format!("{up}\\{shell_dir}") {
                return Safety::Protected("Protected Windows user profile folder.");
            }
        }
    }

    if let Some(local) = &clean.local_appdata {
        let local_win = format!("{local}\\microsoft\\windows");
        if is_same_or_descendant(&key, &local_win) && !directly_cleanable {
            return Safety::Protected("Protected Windows shell and user state.");
        }
        let local_programs = format!("{local}\\programs");
        if is_same_or_descendant(&key, &local_programs) && !directly_cleanable {
            return Safety::Protected(
                "Protected installed application files — use Apps to uninstall safely.",
            );
        }
    }

    if !directly_cleanable && is_browser_profile_container(&key, clean) {
        return Safety::Protected(
            "Browser or app profile container — open this folder to clean Cache without losing passwords or sessions.",
        );
    }

    if directly_cleanable {
        return Safety::Cleanable;
    }

    // Caution: non-cache app data, dot-configs, repos, saves, executables, databases, backups.
    let in_appdata_or_programdata = key.contains("\\appdata\\") || key.contains("\\programdata\\");
    let in_user_dotdir = clean.user_profile.as_deref().is_some_and(|up| {
        is_strict_descendant(&key, up) && key[up.len() + 1..].starts_with('.')
    });
    let name_lower = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let caution_name = matches!(
        name_lower.as_str(),
        ".git" | ".venv" | "venv" | "saves" | "saved games" | "savegames" | "backups"
    );
    let caution_ext = path.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "exe" | "dll" | "sys" | "msi" | "db" | "sqlite" | "sqlite3" | "bak" | "pst"
        )
    });
    if in_appdata_or_programdata || in_user_dotdir || caution_name || caution_ext {
        return Safety::Caution;
    }

    Safety::Normal
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeleteMode {
    RecycleBin,
    Permanent,
}

#[derive(Clone, Debug)]
pub(super) struct DeleteTarget {
    pub(super) path: PathBuf,
    pub(super) is_dir: bool,
    pub(super) size: u64,
    pub(super) written: u64,
    pub(super) safety: Safety,
    pub(super) in_trash: bool,
    pub(super) companion_meta: Option<PathBuf>,
}

pub(super) fn is_verified_recycle_payload(path: &Path) -> bool {
    let key = normalize_key(path);
    let parts: Vec<&str> = key.split('\\').collect();
    if parts.len() < 3 {
        return false;
    }
    for win in parts.windows(3) {
        if win[0] == "$recycle.bin"
            && win[1].starts_with("s-")
            && (win[2].starts_with("$r") || win[2].starts_with("$i"))
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DeleteReport {
    pub(super) removed_items: usize,
    pub(super) bytes_freed: u64,
    pub(super) bytes_recycled: u64,
    pub(super) skipped_protected: usize,
    pub(super) skipped_failed: usize,
}

const MAX_DIR_DELETE_NODES: usize = 200_000;

struct TreeNode {
    path: PathBuf,
    is_dir: bool,
    size: u64,
}

enum ScanTree {
    Clean { nodes: Vec<TreeNode>, bytes: u64 },
    HasProtected {
        nodes: Vec<TreeNode>,
        protected_count: usize,
    },
    Aborted,
}

fn collect_deletable_tree(
    root: &Path,
    clean: &CleanIndex,
    in_trash: bool,
    cancel: &AtomicBool,
) -> ScanTree {
    let mut stack = vec![root.to_path_buf()];
    let mut nodes = Vec::new();
    let mut total_bytes = 0u64;
    let mut protected_count = 0usize;
    let mut pattern = Vec::with_capacity(512);
    let mut child_path = String::with_capacity(512);

    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return ScanTree::Aborted;
        }
        let Some(dir_str) = dir.to_str() else {
            protected_count += 1;
            continue;
        };
        let dir_trimmed = dir_str.trim_end_matches(['\\', '/']);
        build_extended_search_pattern(dir_trimmed, &mut pattern);
        child_path.clear();
        child_path.push_str(dir_trimmed);
        child_path.push('\\');
        let prefix_len = child_path.len();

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
            continue;
        }
        loop {
            if cancel.load(Ordering::Relaxed) {
                unsafe { FindClose(handle) };
                return ScanTree::Aborted;
            }
            let name = entry_name(&data);
            if !is_dot_entry(name) && set_child_name(&mut child_path, prefix_len, name) {
                let p = PathBuf::from(&child_path);
                let is_dir = (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                let reparse = is_reparse_or_cloud_only(data.dwFileAttributes);
                let blocked = reparse
                    || (!in_trash && classify_safety(&p, is_dir, reparse, clean).is_protected());
                if blocked {
                    protected_count += 1;
                } else {
                    let bytes = if is_dir { 0 } else { file_size(&data) };
                    total_bytes = total_bytes.saturating_add(bytes);
                    if nodes.len() >= MAX_DIR_DELETE_NODES {
                        unsafe { FindClose(handle) };
                        return ScanTree::Aborted;
                    }
                    nodes.push(TreeNode {
                        path: p.clone(),
                        is_dir,
                        size: bytes,
                    });
                    if is_dir {
                        stack.push(p);
                    }
                }
            }
            if unsafe { FindNextFileW(handle, &mut data) } == 0 {
                break;
            }
        }
        unsafe { FindClose(handle) };
    }

    if protected_count > 0 {
        ScanTree::HasProtected {
            nodes,
            protected_count,
        }
    } else {
        ScanTree::Clean {
            nodes,
            bytes: total_bytes,
        }
    }
}

pub(super) fn delete_targets(
    targets: &[DeleteTarget],
    mode: DeleteMode,
    clean: &CleanIndex,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(String),
) -> DeleteReport {
    let mut report = DeleteReport::default();
    let mut wide = Vec::with_capacity(512);

    for target in targets {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let allowed = if target.in_trash {
            regular_local_entry(&target.path, target.is_dir)
                && is_verified_recycle_payload(&target.path)
        } else {
            regular_local_entry(&target.path, target.is_dir)
                && !classify_safety(&target.path, target.is_dir, false, clean).is_protected()
        };
        if !allowed {
            report.skipped_protected += 1;
            continue;
        }
        on_progress(target.path.display().to_string());
        let effective_mode = if target.in_trash {
            DeleteMode::Permanent
        } else {
            mode
        };

        if !target.is_dir {
            let Ok(meta) = fs::symlink_metadata(&target.path) else {
                report.skipped_failed += 1;
                continue;
            };
            if is_reparse_or_cloud_only(meta.file_attributes()) || meta.is_dir() {
                report.skipped_protected += 1;
                continue;
            }
            let size = meta.len();
            let matches_reviewed = |m: &fs::Metadata| {
                !is_reparse_or_cloud_only(m.file_attributes())
                    && !m.is_dir()
                    && (target.in_trash
                        || target.written == 0
                        || (m.last_write_time() == target.written && m.file_size() == target.size))
            };
            let removed = match effective_mode {
                DeleteMode::RecycleBin => {
                    if matches_reviewed(&meta) && recycle_path(&target.path) {
                        report.removed_items += 1;
                        report.bytes_recycled = report.bytes_recycled.saturating_add(size);
                        true
                    } else {
                        report.skipped_failed += 1;
                        false
                    }
                }
                DeleteMode::Permanent => {
                    if delete_reviewed_file_readonly(&target.path, matches_reviewed) {
                        report.removed_items += 1;
                        report.bytes_freed = report.bytes_freed.saturating_add(size);
                        true
                    } else {
                        report.skipped_failed += 1;
                        false
                    }
                }
            };
            if removed {
                remove_companion_meta(&target.companion_meta, &mut wide);
            }
            continue;
        }

        // Directory target: never touch protected descendants even inside a selected folder.
        match collect_deletable_tree(&target.path, clean, target.in_trash, cancel) {
            ScanTree::Aborted => {
                report.skipped_failed += 1;
            }
            ScanTree::Clean { nodes, bytes } => {
                if effective_mode == DeleteMode::RecycleBin {
                    if recycle_path(&target.path) {
                        report.removed_items += 1;
                        report.bytes_recycled = report.bytes_recycled.saturating_add(bytes);
                    } else {
                        report.skipped_failed += 1;
                    }
                } else {
                    let before = report.removed_items;
                    delete_nodes_permanent(
                        &target.path,
                        &nodes,
                        true,
                        &mut wide,
                        &mut report,
                        cancel,
                    );
                    if target.in_trash && (report.removed_items > before || !target.path.exists()) {
                        remove_companion_meta(&target.companion_meta, &mut wide);
                    }
                }
            }
            ScanTree::HasProtected {
                nodes,
                protected_count,
            } => {
                report.skipped_protected += protected_count;
                if effective_mode == DeleteMode::RecycleBin {
                    for node in nodes.iter().filter(|n| !n.is_dir) {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        if recycle_path(&node.path) {
                            report.removed_items += 1;
                            report.bytes_recycled = report.bytes_recycled.saturating_add(node.size);
                        } else {
                            report.skipped_failed += 1;
                        }
                    }
                } else {
                    delete_nodes_permanent(
                        &target.path,
                        &nodes,
                        false,
                        &mut wide,
                        &mut report,
                        cancel,
                    );
                }
            }
        }
    }

    report
}

fn remove_companion_meta(companion: &Option<PathBuf>, wide: &mut Vec<u16>) {
    if let Some(meta_path) = companion {
        if regular_local_entry(meta_path, false) && is_verified_recycle_payload(meta_path) {
            if let Some(s) = meta_path.to_str() {
                build_extended_file_path(s, wide);
                let _ = delete_path_checked(wide, true);
            }
        }
    }
}

fn delete_nodes_permanent(
    root: &Path,
    nodes: &[TreeNode],
    remove_root: bool,
    wide: &mut Vec<u16>,
    report: &mut DeleteReport,
    cancel: &AtomicBool,
) {
    let mut all_removed = true;
    for node in nodes.iter().filter(|n| !n.is_dir) {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Some(p) = node.path.to_str() else {
            all_removed = false;
            report.skipped_failed += 1;
            continue;
        };
        build_extended_file_path(p, wide);
        if delete_path_checked(wide, true) {
            report.removed_items += 1;
            report.bytes_freed = report.bytes_freed.saturating_add(node.size);
        } else {
            all_removed = false;
            report.skipped_failed += 1;
        }
    }
    let mut dirs: Vec<&Path> = nodes
        .iter()
        .filter(|n| n.is_dir)
        .map(|n| n.path.as_path())
        .collect();
    // Deepest subdirectories first so each parent becomes empty before deletion.
    dirs.sort_unstable_by(|a, b| {
        b.components()
            .count()
            .cmp(&a.components().count())
            .then_with(|| b.cmp(a))
    });
    for dir in dirs {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        if let Some(p) = dir.to_str() {
            build_extended_file_path(p, wide);
            let _ = delete_path_checked(wide, false);
        }
    }
    if remove_root && all_removed {
        if let Some(p) = root.to_str() {
            build_extended_file_path(p, wide);
            if delete_path_checked(wide, false) && nodes.is_empty() {
                report.removed_items += 1;
            }
        }
    }
}
