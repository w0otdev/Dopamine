//! AppData discovery already visits the first six levels of Local and Roaming.
//! Keep compact directory listings for the counting pass of this scan only.

use super::{
    build_extended_search_pattern, contains_auth_or_session_path, entry_name, file_size,
    is_auth_or_session_segment_bytes, is_dot_entry, is_reparse_or_cloud_only,
    is_universal_cache_dirname, queue, visit_entries, WorkQueue,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

const MAX_DEPTH: u8 = 6;
const LISTING_BUDGET: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Listing {
    pub bytes: u64,
    pub files: u64,
    // Store only child directory names, including children skipped by discovery.
    // The counting pass still applies its own exclusions and bucket assignments.
    names: Box<[u16]>,
}

impl Listing {
    pub fn children(&self) -> impl Iterator<Item = &[u16]> {
        self.names
            .split(|&unit| unit == 0)
            .filter(|name| !name.is_empty())
    }
}

#[derive(Default)]
pub(super) struct Discovery {
    pub roots: Vec<PathBuf>,
    pub listings: HashMap<String, Listing>,
}

#[derive(Default)]
struct Worker {
    roots: Vec<PathBuf>,
    listings: Vec<(String, Listing)>,
    remaining: usize,
    pattern: Vec<u16>,
    name: String,
    lower: String,
}

impl Worker {
    fn visit(
        &mut self,
        dir: String,
        depth: u8,
        known: &HashSet<&Path>,
        cancel: &AtomicBool,
        children: &mut Vec<(String, u8)>,
    ) {
        let parent = Path::new(&dir);
        let parent_name = parent.file_name().unwrap_or_default();
        build_extended_search_pattern(&dir, &mut self.pattern);
        let mut listing = Listing::default();
        let mut names = Vec::new();
        // Allow for the hash table and the temporary worker-side entry.
        let overhead = dir.capacity() + 2 * std::mem::size_of::<(String, Listing)>();
        let mut record = depth > 1 && overhead <= self.remaining;
        let complete = visit_entries(&self.pattern, cancel, |entry| {
            if entry.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
                listing.bytes = listing.bytes.saturating_add(file_size(entry));
                listing.files += 1;
                return;
            }
            let raw = entry_name(entry);
            if is_dot_entry(raw) {
                return;
            }
            if record {
                let cost = overhead + (names.len() + raw.len() + 1) * std::mem::size_of::<u16>();
                if cost <= self.remaining {
                    names.extend_from_slice(raw);
                    names.push(0);
                } else {
                    record = false;
                }
            }
            if !super::set_child_name(&mut self.name, 0, raw) {
                return;
            }
            self.lower.clone_from(&self.name);
            self.lower.make_ascii_lowercase();
            let name = self.lower.as_str();
            if is_auth_or_session_segment_bytes(name.as_bytes())
                || name == "sccache"
                || (depth == 2
                    && name == "windows"
                    && parent_name.eq_ignore_ascii_case("microsoft"))
            {
                return;
            }
            if is_universal_cache_dirname(name)
                || (depth == 1 && name.ends_with("-updater"))
                || (name == "reports" && parent_name.eq_ignore_ascii_case("crashpad"))
            {
                self.roots.push(parent.join(&self.name));
            } else if depth < MAX_DEPTH {
                let child = parent.join(&self.name);
                if !known.contains(child.as_path()) {
                    if let Ok(path) = child.into_os_string().into_string() {
                        children.push((path, depth + 1));
                    }
                }
            }
        });

        // Errors, cancellation and budget overflow fall back to a fresh listing.
        if complete && record {
            self.remaining -= overhead + names.len() * std::mem::size_of::<u16>();
            listing.names = names.into_boxed_slice();
            self.listings.push((dir, listing));
        }
    }
}

pub(super) fn discover_dynamic_caches_under(
    parents: &[&Path],
    known: &[PathBuf],
    cancel: &AtomicBool,
) -> Discovery {
    let mut seeds = Vec::new();
    for &parent in parents {
        if !contains_auth_or_session_path(parent)
            && fs::symlink_metadata(parent).is_ok_and(|meta| {
                meta.is_dir() && !is_reparse_or_cloud_only(meta.file_attributes())
            })
        {
            if let Some(path) = parent.to_str() {
                seeds.push((path.to_owned(), 1u8));
            }
        }
    }
    if seeds.is_empty() || cancel.load(Ordering::Relaxed) {
        return Discovery::default();
    }

    let known: HashSet<&Path> = known.iter().map(PathBuf::as_path).collect();
    let queue = WorkQueue::new(seeds);
    let count = queue::worker_count();
    std::thread::scope(|scope| {
        let mut workers = Vec::with_capacity(count);
        for _ in 0..count {
            workers.push(scope.spawn(|| {
                let mut worker = Worker {
                    remaining: LISTING_BUDGET / count,
                    ..Default::default()
                };
                queue.work(cancel, |(dir, depth), children| {
                    worker.visit(dir, depth, &known, cancel, children);
                });
                worker
            }));
        }
        let mut found = Discovery::default();
        for worker in workers {
            let mut worker = worker.join().unwrap();
            found.roots.append(&mut worker.roots);
            found.listings.extend(worker.listings);
        }
        found
    })
}
