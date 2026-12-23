use super::cache::is_browser_cache_in_use;
use super::deletion::{delete_path_checked, recycle_download, recycle_verified_duplicate};
use super::duplicates::DUP_BUFFER_BYTES;
use super::paths::{
    build_extended_dir_prefix, build_extended_file_path, contains_auth_or_session_path,
    drive_letter, empty_recycle_bin_api, entry_name, is_auth_or_session_segment_u16, is_dot_entry,
    is_process_elevated, is_reparse_or_cloud_only, last_written, list_fixed_drives,
    query_disk_space, query_recycle_bin, set_child_name, shorten_path_str, temp_cutoff,
    trim_working_set, FindHandle,
};
use super::prune::PrunePlan;
use super::queue::WorkQueue;
use super::{browser, queue};
use crate::model::{Category, CleanItem, CleanTarget, ClearSelection, DiskSnapshot, WorkerEvent};
use std::collections::{HashMap, HashSet};
use std::fs::{self};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};

mod worker;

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

/// Validate the selection again on the worker. DISM always operates on the
/// running Windows installation, even if a different drive is selected.
fn target_on_drive(target: &CleanTarget, letter: char) -> bool {
    let selected = Some(letter);
    match target {
        CleanTarget::CacheDir(path)
        | CleanTarget::BrowserCache(path)
        | CleanTarget::BuildDir(path)
        | CleanTarget::SingleFile(path)
        | CleanTarget::Download { path, .. } => drive_letter(path) == selected,
        CleanTarget::Duplicate { path, original, .. } => {
            drive_letter(path) == selected && drive_letter(original) == selected
        }
        CleanTarget::DismComponentCleanup => {
            drive_letter(&crate::tweaks::windows_dir()) == selected
        }
        CleanTarget::RecycleBin { .. }
        | CleanTarget::RegistryValue { .. }
        | CleanTarget::RegistrySubkey { .. } => true,
    }
}

pub fn run_clear_selected_sync<T: std::borrow::Borrow<CleanItem>>(
    items: impl IntoIterator<Item = T>,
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

    let selected = drive_letter(Path::new(&drive_root));
    for entry in items {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let item: &CleanItem = entry.borrow();
        if item.category == Category::SystemData
            || !selected.is_some_and(|letter| target_on_drive(&item.target, letter))
        {
            continue;
        }
        match &item.target {
            CleanTarget::SingleFile(p) => {
                let Some(path) = p.to_str() else { continue };
                if contains_auth_or_session_path(p) {
                    continue;
                }
                if let Ok(meta) = fs::symlink_metadata(p) {
                    let attrs = meta.file_attributes();
                    if !is_reparse_or_cloud_only(attrs) && meta.is_file() {
                        initial_tasks.push(ClearTask::SingleFile {
                            id: Box::from(item.id.as_str()),
                            path: Box::from(path),
                            cat: item.category,
                            bytes: meta.len(),
                            readonly: (attrs & FILE_ATTRIBUTE_READONLY) != 0,
                        });
                    }
                }
            }
            CleanTarget::Download { .. } | CleanTarget::Duplicate { .. } => {
                to_recycle.push(entry);
            }
            CleanTarget::BrowserCache(root)
                if !user_profile
                    .as_deref()
                    .is_some_and(|user| browser::available(root, user)) =>
            {
                continue;
            }
            CleanTarget::BrowserCache(root) | CleanTarget::CacheDir(root) => {
                let Some(path) = root.to_str() else { continue };
                if contains_auth_or_session_path(root) || is_browser_cache_in_use(root) {
                    continue;
                }
                if let Ok(meta) = fs::symlink_metadata(root) {
                    if !is_reparse_or_cloud_only(meta.file_attributes()) && meta.is_dir() {
                        let root_index = directories.len();
                        directories.push((item.id.clone(), item.bytes));
                        initial_tasks.push(ClearTask::Dir {
                            path: Box::from(path),
                            cat: item.category,
                            root_index,
                            depth: 0,
                            keep_after: temp_cutoff(root),
                        });
                    }
                }
            }
            CleanTarget::BuildDir(root) => {
                if contains_auth_or_session_path(root) {
                    continue;
                }
                if let Ok(meta) = fs::symlink_metadata(root) {
                    if !is_reparse_or_cloud_only(meta.file_attributes()) && meta.is_dir() {
                        let Some(root_str) = root.to_str() else {
                            continue;
                        };
                        let mut root_wide = Vec::new();
                        build_extended_file_path(root_str, &mut root_wide);
                        prune.add(1, root_wide.into_boxed_slice());
                        let root_index = directories.len();
                        directories.push((item.id.clone(), item.bytes));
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
                recycle_item = Some((item.id.clone(), item.bytes, *count));
            }
            CleanTarget::RegistryValue { .. } | CleanTarget::RegistrySubkey { .. } => {
                registry_ids.insert(item.id.clone());
            }
            CleanTarget::DismComponentCleanup => {
                dism_item = Some(item.id.clone());
            }
        }
    }

    let queue_done = initial_tasks.is_empty();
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

    let reg_cleared = worker::clear_files(
        &shared,
        queue_done,
        registry_ids,
        recycle_item,
        &drive_root,
        prune,
        &cancel,
        &on_progress,
    );
    let bytes_recycled = worker::recycle(&shared, to_recycle, &cancel, &on_progress);
    let dism_cleaned =
        worker::clean_components(&shared, dism_item, &drive_root, &cancel, &on_progress);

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
        registry_cleared: reg_cleared,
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
        snapshot.retain_targets(|index, item| {
            if matches!(item.target, CleanTarget::RecycleBin { .. }) {
                partial |= selection.includes(index, item) && !removed.contains(item.id.as_str());
                let Some((remaining, count)) = self.remaining_trash else {
                    return false;
                };
                item.target = CleanTarget::RecycleBin { count };
                item.bytes = remaining;
                return remaining > 0;
            }
            if !selection.includes(index, item) {
                return true;
            }
            if removed.contains(item.id.as_str()) {
                return false;
            }
            if let Some(&remaining) = self.partial_dirs.get(&item.id) {
                item.bytes = remaining;
            }
            partial = true;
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
        // Borrow the selected entries through verification. Large duplicate
        // selections can share both paths with the snapshot until compaction.
        let items = snapshot
            .clean_items
            .iter()
            .enumerate()
            .filter(|(index, item)| selection.includes(*index, item))
            .map(|(_, item)| item);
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
