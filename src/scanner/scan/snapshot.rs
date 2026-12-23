use super::*;

pub(super) fn finish(
    plan: ScanPlan,
    outputs: Vec<ScanOutput>,
    mut clean_items: Vec<CleanItem>,
    deep_mode: bool,
    cancel: &AtomicBool,
    on_progress: &impl Fn(String, [u64; 9], u64),
) -> Option<DiskSnapshot> {
    let ScanPlan {
        shared,
        drive_root,
        total_bytes,
        used_bytes,
        free_bytes,
        is_os_drive,
        direct_counts,
        mut top_buckets,
        squirrel_tops,
        deep_cache_tops,
        squirrel_items,
        deep_items,
        ..
    } = plan;
    let mut categories: [CategoryStats; 9] = std::array::from_fn(|i| CategoryStats {
        bytes: shared.cat_bytes[i].load(Ordering::Relaxed),
        file_count: outputs.iter().fold(direct_counts[i], |n, worker| {
            n.saturating_add(worker.file_counts[i])
        }),
        ..Default::default()
    });

    for worker in &outputs {
        for &idx in &worker.app_buckets {
            top_buckets[idx].cat = Category::Apps;
        }
    }
    for (i, bucket) in top_buckets.into_iter().enumerate() {
        let bytes = outputs
            .iter()
            .map(|worker| worker.top_bytes[i])
            .fold(0, u64::saturating_add);
        categories[bucket.cat.index()].record_top_folder(bucket.label, bytes);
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
                categories[c.index()].bytes = ((categories[c.index()].bytes as f64) * scale) as u64;
            }
        }
    }

    clean_items.extend(squirrel_items);
    clean_items.extend(deep_items);
    for (i, cb) in shared.clean_buckets.iter().enumerate() {
        let b = outputs
            .iter()
            .map(|worker| worker.clean_bytes[i])
            .fold(0, u64::saturating_add);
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

    drop(shared);

    let capacity = outputs.iter().map(|worker| worker.duplicates.len()).sum();
    let mut dup_raw = Vec::with_capacity(capacity);
    let mut inst_total = 0u64;
    for worker in outputs {
        dup_raw.extend(worker.duplicates);
        for db in worker.builds {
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
        for (len, written, path_str) in worker.installers {
            let path = PathBuf::from(path_str);
            if contains_auth_or_session_path(&path) {
                continue;
            }
            inst_total = inst_total.saturating_add(len);
            clean_items.push(CleanItem {
                id: format!("inst:{}", normalize_key(&path)),
                category: Category::Installers,
                bytes: len,
                requires_admin: false,
                target: CleanTarget::Download { path, written },
            });
        }
    }
    if inst_total > 0 {
        categories[Category::Installers.index()].record_top_folder("Downloads", inst_total);
    }

    if dup_raw.len() > 1 && !cancel.load(Ordering::Relaxed) {
        let bytes = std::array::from_fn(|i| categories[i].bytes);
        on_progress("Comparing duplicate files…".into(), bytes, final_used);
    }
    let dup_items = find_duplicate_files(dup_raw, cancel);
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
            target: CleanTarget::RecycleBin {
                count: final_trash_items,
            },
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
    snapshot.retain_targets(|_, _| true);
    trim_working_set();
    Some(snapshot)
}
