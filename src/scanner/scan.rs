use super::cache::{
    cache_display_label, classify_cache_category, discover_clearable_dev_cache_roots,
    discover_safe_cache_roots, discover_squirrel_nupkg_files, discover_windows_shell_caches,
    is_social_or_browser_app_dirname, system_cache_roots,
};
use super::classify::{
    classify_extension_bytes, classify_file_u16, ends_with_ignore_ascii_case_u16,
    is_app_bundle_path, is_dev_dir_name_u16, is_verified_build_subdir, update_dir_markers_u16,
    MARKER_ASAR,
};
use super::discovery::Listing;
use super::duplicates::{find_duplicate_files, Candidate};
use super::paths::{
    build_extended_search_pattern, contains_auth_or_session_path, drive_letter, entry_name,
    file_size, has_claimed_or_excluded, is_dot_entry, is_path_admin_protected,
    is_reparse_or_cloud_only, last_written, list_fixed_drives, normalize_key,
    normalize_str_key_into, query_disk_space, query_recycle_bin, set_child_name, shorten_path_str,
    temp_cutoff, trim_working_set, visit_entries,
};
use super::queue::WorkQueue;
use super::{browser, queue};
use crate::model::{
    Category, CategoryRoot, CategoryStats, CleanItem, CleanTarget, DiskSnapshot, WorkerEvent,
};
use std::collections::{HashMap, HashSet};
use std::fs::{self};
use std::num::{NonZeroU16, NonZeroU32};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

mod plan;
mod roots;
mod snapshot;

struct ScanPlan {
    shared: ScanShared,
    drive_root: String,
    total_bytes: u64,
    used_bytes: u64,
    free_bytes: u64,
    is_profile_drive: bool,
    is_os_drive: bool,
    direct_counts: [u64; 9],
    top_buckets: Vec<TopBucket>,
    squirrel_tops: HashMap<String, u64>,
    deep_cache_tops: Vec<(&'static str, u64)>,
    squirrel_items: Vec<CleanItem>,
    deep_items: Vec<CleanItem>,
}

const MIN_DUP_BYTES: u64 = 1_048_576; // 1 MB
const DIR_FLAG_COLLECT_DUPS: u8 = 1 << 0;
const DIR_FLAG_IN_DOWNLOADS: u8 = 1 << 1;
const DIR_FLAG_DETECT_BUILD_DIRS: u8 = 1 << 2;
const DIR_FLAG_CHECK_CLAIMS: u8 = 1 << 3;
const DIR_FLAG_CHECK_FILES: u8 = 1 << 4;
const DIR_FLAG_PROBE_APP: u8 = 1 << 5;
const DIR_FLAG_APPDATA: u8 = 1 << 6;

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
        let mut flags = self.flags & !(DIR_FLAG_IN_DOWNLOADS | DIR_FLAG_CHECK_FILES);
        if flags & DIR_FLAG_CHECK_CLAIMS != 0 {
            normalize_str_key_into(path, key);
            if shared.dir_exclusions.contains(key) {
                return None;
            }
            flags &= !DIR_FLAG_CHECK_CLAIMS;
            flags |= shared.claim_ancestors.get(key).copied().unwrap_or_default();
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
    path: PathBuf,
}

struct CleanBucket {
    category: Category,
    path: PathBuf,
    keep_after: Option<u64>,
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
    clean_buckets: Vec<CleanBucket>,
    claimed_files: HashSet<String>,
    dir_exclusions: HashSet<String>,
    claim_ancestors: HashMap<String, u8>,
    listings: HashMap<String, Listing>,
    queue: WorkQueue<DirTask>,
    latest_dir: Mutex<String>,
    request_path: AtomicBool,
    user_profile: PathBuf,
}

// Only byte totals feed live progress. Keep file counts and paths local until
// all workers finish, including the bucket handles shared by nested folders.
#[derive(Default)]
struct ScanOutput {
    file_counts: [u64; 9],
    top_bytes: Vec<[u64; 9]>,
    clean_bytes: Vec<u64>,
    app_buckets: Vec<usize>,
    duplicates: Vec<Candidate>,
    installers: Vec<(u64, u64, String)>,
    builds: Vec<DynamicCleanBucket>,
}

struct Scratch {
    pattern: Vec<u16>,
    child_path: String,
    key: String,
    output: ScanOutput,
}

impl Scratch {
    fn new(top_count: usize, clean_count: usize) -> Self {
        Self {
            pattern: Vec::with_capacity(512),
            child_path: String::with_capacity(512),
            key: String::with_capacity(512),
            output: ScanOutput {
                top_bytes: vec![[0; 9]; top_count],
                clean_bytes: vec![0; clean_count],
                ..Default::default()
            },
        }
    }
}
fn promote_build_dirs(
    dir: &str,
    markers: u8,
    children: &mut [DirTask],
    name: &mut String,
    promoted: &mut Vec<DynamicCleanBucket>,
) {
    if children.is_empty() || markers & MARKER_ASAR != 0 {
        return;
    }
    let parent = Path::new(dir)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let first = promoted.len();
    for child in children {
        // Each child path starts with the same directory and one separator.
        name.clear();
        name.push_str(&child.path[dir.len() + 1..]);
        name.make_ascii_lowercase();
        if !is_verified_build_subdir(name, markers) {
            continue;
        }
        if promoted.len() == first && is_app_bundle_path(dir) {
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
        child.flags &=
            !(DIR_FLAG_DETECT_BUILD_DIRS | DIR_FLAG_COLLECT_DUPS | DIR_FLAG_IN_DOWNLOADS);
        child.top_bucket = None;
        child.bucket_cat = None;
        child.dynamic_clean_bytes = Some(bytes);
    }
}

fn scan_single_dir(
    mut task: DirTask,
    shared: &ScanShared,
    cancel: &AtomicBool,
    scratch: &mut Scratch,
    sub_tasks: &mut Vec<DirTask>,
) {
    // Probe each unknown volume root once, in the pool. A bundled app and
    // all its descendants must be classified before any build detection.
    if task.flags & DIR_FLAG_PROBE_APP != 0 {
        task.flags &= !DIR_FLAG_PROBE_APP;
        if dir_has_app_bundle_markers(Path::new(&*task.path)) {
            task.fixed_cat = Some(Category::Apps);
            task.bucket_cat = Some(Category::Apps);
            task.flags &= !DIR_FLAG_DETECT_BUILD_DIRS;
            if let Some(index) = task.top_bucket_idx() {
                scratch.output.app_buckets.push(index);
            }
        }
    }
    let dir_trimmed = task.path.trim_end_matches(['\\', '/']);
    let mut local_bytes = [0u64; 9];
    let keep_after = task
        .clean_bucket_idx()
        .and_then(|i| shared.clean_buckets[i].keep_after);
    let mut retained = 0u64;
    let mut dir_markers = 0;
    let track_markers = task.detect_build_dirs();
    let collect_dups = task.collect_dups();
    let in_downloads = task.in_downloads();
    let check_files = task.flags & DIR_FLAG_CHECK_FILES != 0;
    let need_file_name = track_markers || check_files || task.fixed_cat.is_none();
    scratch.child_path.clear();
    scratch.child_path.push_str(dir_trimmed);
    scratch.child_path.push('\\');
    let prefix_len = scratch.child_path.len();

    let mut push_child = |name: &[u16], path: &mut String, key: &mut String| {
        if !is_dot_entry(name) && set_child_name(path, prefix_len, name) {
            if let Some(child) = task.child(name, path, shared, key) {
                sub_tasks.push(child);
            }
        }
    };

    // Replay only ordinary, fixed-category directories. Per-file selection,
    // build detection, individual claims and cleanup estimates use live entries.
    let listed = task
        .fixed_cat
        .filter(|_| task.flags & DIR_FLAG_APPDATA != 0 && !check_files)
        .and_then(|cat| {
            shared
                .listings
                .get(dir_trimmed)
                .map(|listing| (cat, listing))
        });
    if let Some((cat, listing)) = listed {
        local_bytes[cat.index()] = listing.bytes;
        let count = &mut scratch.output.file_counts[cat.index()];
        *count = count.saturating_add(listing.files);
        for name in listing.children() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            push_child(name, &mut scratch.child_path, &mut scratch.key);
        }
    } else {
        build_extended_search_pattern(dir_trimmed, &mut scratch.pattern);
        visit_entries(&scratch.pattern, cancel, |find_data| {
            if find_data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                push_child(
                    entry_name(find_data),
                    &mut scratch.child_path,
                    &mut scratch.key,
                );
                return;
            }
            let len = file_size(find_data);
            let candidate = collect_dups && len >= MIN_DUP_BYTES;
            let name = if need_file_name || candidate {
                entry_name(find_data)
            } else {
                &[]
            };
            if track_markers {
                update_dir_markers_u16(name, &mut dir_markers);
            }

            if check_files
                && (ends_with_ignore_ascii_case_u16(name, b".nupkg")
                    || ends_with_ignore_ascii_case_u16(name, b".db")
                    || ends_with_ignore_ascii_case_u16(name, b".dmp"))
                && set_child_name(&mut scratch.child_path, prefix_len, name)
            {
                normalize_str_key_into(&scratch.child_path, &mut scratch.key);
                if shared.claimed_files.contains(&scratch.key) {
                    return;
                }
            }

            let (cat, installer) = match task.fixed_cat {
                Some(cat) => (cat, false),
                None => classify_file_u16(name, len, in_downloads),
            };
            let idx = cat.index();
            local_bytes[idx] = local_bytes[idx].saturating_add(len);
            let count = &mut scratch.output.file_counts[idx];
            *count = count.saturating_add(1);
            // Fresh temp files occupy disk space but are never offered for cleanup.
            if keep_after.is_some_and(|cutoff| last_written(find_data) >= cutoff) {
                retained = retained.saturating_add(len);
            }

            let duplicate = candidate
                && !matches!(
                    cat,
                    Category::Apps | Category::Developer | Category::SystemData
                );
            if (installer || duplicate) && set_child_name(&mut scratch.child_path, prefix_len, name)
            {
                if installer {
                    let written = last_written(find_data);
                    scratch
                        .output
                        .installers
                        .push((len, written, scratch.child_path.clone()));
                } else {
                    scratch
                        .output
                        .duplicates
                        .push((len, scratch.child_path.clone(), cat));
                }
            }
        });
    }

    if cancel.load(Ordering::Relaxed) {
        return;
    }
    if track_markers {
        promote_build_dirs(
            dir_trimmed,
            dir_markers,
            sub_tasks,
            &mut scratch.key,
            &mut scratch.output.builds,
        );
    }

    for i in 0..9 {
        if local_bytes[i] > 0 {
            shared.cat_bytes[i].fetch_add(local_bytes[i], Ordering::Relaxed);
        }
    }
    if let Some(bucket_idx) = task.top_bucket_idx() {
        let totals = &mut scratch.output.top_bytes[bucket_idx];
        for i in 0..9 {
            totals[i] = totals[i].saturating_add(local_bytes[i]);
        }
    }

    // Cache and build targets own all bytes below their root. The UI totals
    // come from the finalized targets, so there is no second shared counter.
    if task.clearable_cat.is_some() {
        let bytes = local_bytes
            .into_iter()
            .fold(0u64, u64::saturating_add)
            .saturating_sub(retained);
        if bytes > 0 {
            if let Some(idx) = task.clean_bucket_idx() {
                let total = &mut scratch.output.clean_bytes[idx];
                *total = total.saturating_add(bytes);
            }
            if let Some(dynamic) = &task.dynamic_clean_bytes {
                dynamic.fetch_add(bytes, Ordering::Relaxed);
            }
        }
    }
    // The progress timer requests one path per report. Workers can skip
    // reading the performance counter for every directory they finish.
    if shared.request_path.load(Ordering::Relaxed)
        && shared.request_path.swap(false, Ordering::Relaxed)
    {
        if let Ok(mut guard) = shared.latest_dir.lock() {
            *guard = shorten_path_str(dir_trimmed, Some(&shared.user_profile));
        }
    }
}

fn dir_has_app_bundle_markers(dir: &Path) -> bool {
    let resources = dir.join("resources");
    if resources.join("app.asar").is_file() || resources.join("app").is_dir() {
        return true;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten().take(48) {
            let name = entry.file_name();
            if name
                .as_encoded_bytes()
                .last_chunk::<5>()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(b".asar"))
            {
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
    let plan = plan::prepare(drive_root, deep_mode, &cancel, on_start, &on_progress)?;
    let shared = &plan.shared;
    let (clean_items, outputs) = std::thread::scope(|scope| {
        // The registry scan can run alongside the disk walk.
        let registry = plan.is_profile_drive.then(|| {
            scope.spawn(|| {
                crate::registry::scan_abandoned_registry(&list_fixed_drives(), deep_mode, &cancel)
            })
        });
        let mut workers = Vec::new();
        for _ in 0..queue::worker_count() {
            workers.push(scope.spawn(|| {
                let mut scratch = Scratch::new(plan.top_buckets.len(), shared.clean_buckets.len());
                shared.queue.work(&cancel, |task, children| {
                    scan_single_dir(task, shared, &cancel, &mut scratch, children);
                });
                scratch.output
            }));
        }

        shared.queue.report_progress(&cancel, || {
            let bytes = std::array::from_fn(|i| shared.cat_bytes[i].load(Ordering::Relaxed));
            let scanned_total = bytes.into_iter().fold(0u64, u64::saturating_add);
            let path = shared
                .latest_dir
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            shared.request_path.store(true, Ordering::Relaxed);
            on_progress(path, bytes, scanned_total);
        });
        let outputs: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        (
            registry.map(|job| job.join().unwrap()).unwrap_or_default(),
            outputs,
        )
    });

    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    snapshot::finish(plan, outputs, clean_items, deep_mode, &cancel, &on_progress)
}

pub fn spawn_scan(
    drive_root: String,
    deep_mode: bool,
    tx: Sender<WorkerEvent>,
    cancel: Arc<AtomicBool>,
    previous_items: Vec<CleanItem>,
) {
    std::thread::spawn(move || {
        // A large previous scan can own thousands of path allocations. Release
        // them here so switching drives never stalls the first animation frame.
        drop(previous_items);
        if cancel.load(Ordering::Relaxed) {
            return;
        }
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
            let _ = tx.send(WorkerEvent::ScanFinished {
                snapshot: Box::new(snapshot),
            });
        }
    });
}
