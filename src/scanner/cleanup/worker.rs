use super::*;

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
                let written = last_written(&find_data);
                scratch.wide_path.truncate(prefix_len);
                scratch.wide_path.extend_from_slice(name_u16);
                scratch.wide_path.push(0);

                if keep_after.is_none_or(|cutoff| written < cutoff)
                    && delete_path_checked(
                        &scratch.wide_path,
                        (attrs & FILE_ATTRIBUTE_READONLY) != 0,
                    )
                {
                    let len =
                        ((find_data.nFileSizeHigh as u64) << 32) | (find_data.nFileSizeLow as u64);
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

#[allow(clippy::too_many_arguments)]
pub(super) fn clear_files(
    shared: &ClearShared,
    queue_done: bool,
    mut registry_ids: HashSet<String>,
    recycle_item: Option<(String, u64, u64)>,
    drive_root: &str,
    mut prune: PrunePlan,
    cancel: &AtomicBool,
    on_progress: &impl Fn(Category, String, u64, [u64; 9]),
) -> u64 {
    let reg_cleared = AtomicU64::new(0);
    let worker_count = queue::worker_count();

    std::thread::scope(|s| {
        if !registry_ids.is_empty() {
            let reg_cleared = &reg_cleared;
            s.spawn(move || {
                // Re-read current paths and startup commands. An application
                // may have been installed or repaired since the user scanned.
                let current =
                    crate::registry::scan_abandoned_registry(&list_fixed_drives(), true, cancel);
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
            let drive = drive_root;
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
                    shared.freed_by_cat[Category::Trash.index()]
                        .fetch_add(freed, Ordering::Relaxed);
                    shared.total_freed.fetch_add(freed, Ordering::Relaxed);
                    shared
                        .active_cat_idx
                        .store(Category::Trash.index(), Ordering::Relaxed);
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
                    shared.queue.work(cancel, |task, children| match task {
                        ClearTask::Dir {
                            path,
                            cat,
                            root_index,
                            depth,
                            keep_after,
                        } => {
                            delete_single_dir(
                                &path,
                                cat,
                                root_index,
                                depth,
                                keep_after,
                                shared,
                                cancel,
                                &mut scratch,
                                children,
                            );
                        }
                        ClearTask::SingleFile {
                            id,
                            path,
                            cat,
                            bytes,
                            readonly,
                        } => {
                            build_extended_file_path(&path, &mut scratch.wide_path);
                            if delete_path_checked(&scratch.wide_path, readonly) {
                                shared.freed_by_cat[cat.index()]
                                    .fetch_add(bytes, Ordering::Relaxed);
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

            shared.queue.report_progress(cancel, || {
                let by_cat =
                    std::array::from_fn(|i| shared.freed_by_cat[i].load(Ordering::Relaxed));
                let tot = shared.total_freed.load(Ordering::Relaxed);
                let cat = Category::ALL[shared.active_cat_idx.load(Ordering::Relaxed).min(8)];
                let path = shared
                    .latest_path
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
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
        prune.remove_empty(worker_count, cancel);
    }

    reg_cleared.load(Ordering::Relaxed)
}

// All moves run after any explicit empty-bin operation. Recycled files
// change categories but don't release disk space.
pub(super) fn recycle<T: std::borrow::Borrow<CleanItem>>(
    shared: &ClearShared,
    to_recycle: Vec<T>,
    cancel: &AtomicBool,
    on_progress: &impl Fn(Category, String, u64, [u64; 9]),
) -> u64 {
    let mut bytes_recycled = 0u64;
    if !to_recycle.is_empty() && !cancel.load(Ordering::Relaxed) {
        let mut buf = Vec::new();
        let mut last_report: Option<(Instant, Category)> = None;
        for entry in to_recycle {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let item: &CleanItem = entry.borrow();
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
                CleanTarget::Download { written, .. } => shared
                    .user_profile
                    .as_deref()
                    .is_some_and(|user| recycle_download(path, item.bytes, *written, user)),
                CleanTarget::Duplicate {
                    original, written, ..
                } => {
                    buf.resize(DUP_BUFFER_BYTES, 0);
                    recycle_verified_duplicate(
                        path, original, item.bytes, *written, &mut buf, cancel,
                    )
                }
                _ => false,
            };
            if moved {
                shared.freed_by_cat[cat.index()].fetch_add(item.bytes, Ordering::Relaxed);
                shared.removed_files[cat.index()].fetch_add(1, Ordering::Relaxed);
                bytes_recycled = bytes_recycled.saturating_add(item.bytes);
                if let Ok(mut ids) = shared.cleared_ids.lock() {
                    ids.push(item.id.clone());
                }
            }
        }
    }

    bytes_recycled
}

pub(super) fn clean_components(
    shared: &ClearShared,
    dism_item: Option<String>,
    drive_root: &str,
    cancel: &AtomicBool,
    on_progress: &impl Fn(Category, String, u64, [u64; 9]),
) -> bool {
    let mut dism_cleaned = false;
    if !cancel.load(Ordering::Relaxed) {
        if let Some(dism_id) = dism_item {
            if is_process_elevated() {
                let used_before = query_disk_space(drive_root).map(|(_, u, _)| u).unwrap_or(0);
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
                if let Ok(mut child) = crate::tweaks::system_command("dism.exe")
                    .args(["/Online", "/Cleanup-Image", "/StartComponentCleanup"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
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
                                    if let Some((_, used_after, _)) = query_disk_space(drive_root) {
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

    dism_cleaned
}
