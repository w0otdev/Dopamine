use super::roots::Roots;
use super::*;

pub(super) fn prepare(
    drive_root: String,
    deep_mode: bool,
    cancel: &AtomicBool,
    on_start: impl FnOnce(&str, u64, u64, u64),
    on_progress: &impl Fn(String, [u64; 9], u64),
) -> Option<ScanPlan> {
    let user_profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    let windows = crate::tweaks::windows_dir();
    let profile_letter = drive_letter(&user_profile);
    let os_letter = drive_letter(&windows);
    let selected = drive_root.trim().as_bytes();
    let letter = match selected {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => letter.to_ascii_uppercase() as char,
        _ => profile_letter.or(os_letter).unwrap_or('C'),
    };
    let drive_root = format!("{letter}:\\");
    let is_os_drive = os_letter == Some(letter);
    let is_profile_drive = profile_letter == Some(letter) && user_profile.file_name().is_some();
    let profile_folder = |name: &str, fallback: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| drive_letter(path) == Some(letter))
            .unwrap_or_else(|| user_profile.join(fallback))
    };
    let local_appdata = profile_folder("LOCALAPPDATA", r"AppData\Local");
    let appdata = profile_folder("APPDATA", r"AppData\Roaming");

    let (total_bytes, used_bytes, free_bytes) = query_disk_space(&drive_root).unwrap_or((1, 0, 0));
    on_start(&drive_root, total_bytes, used_bytes, free_bytes);
    let (trash_bytes, trash_items) = query_recycle_bin(&drive_root).unwrap_or_default();
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let exclusions: HashSet<String> = [
        format!("{drive_root}$recycle.bin").to_ascii_lowercase(),
        format!("{drive_root}system volume information").to_ascii_lowercase(),
        format!("{drive_root}windows\\winsxs").to_ascii_lowercase(),
    ]
    .into_iter()
    .collect();
    let mut roots = Roots {
        exclusions,
        key_buf: String::with_capacity(256),
        ..Default::default()
    };
    let mut clean_buckets: Vec<CleanBucket> = Vec::new();
    let mut claimed_files: HashSet<String> = HashSet::new();
    let mut listings = HashMap::new();
    let mut squirrel_items: Vec<CleanItem> = Vec::new();
    let mut squirrel_tops: HashMap<String, u64> = HashMap::new();
    let mut deep_items: Vec<CleanItem> = Vec::new();
    let mut deep_cache_tops: Vec<(&'static str, u64)> = Vec::new();
    if is_profile_drive || is_os_drive {
        on_progress("Checking app and browser caches…".into(), [0; 9], 0);
        let mut cache_roots = if is_profile_drive {
            let discovery = discover_safe_cache_roots(
                &user_profile,
                &local_appdata,
                &appdata,
                deep_mode,
                cancel,
            );
            listings = discovery.listings;
            discovery.roots
        } else {
            Vec::new()
        };
        if is_os_drive && !cancel.load(Ordering::Relaxed) {
            cache_roots.extend(system_cache_roots(&windows, &drive_root, deep_mode, cancel));
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        for r in &cache_roots {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let cat = classify_cache_category(r, false);
            let label = cache_display_label(r, &local_appdata, &appdata);
            let cb_idx = clean_buckets.len();
            clean_buckets.push(CleanBucket {
                category: cat,
                path: r.clone(),
                keep_after: temp_cutoff(r),
                remove_root: false,
            });
            roots.add(
                r.clone(),
                Some(cat),
                Some(cat),
                false,
                false,
                false,
                Some(cat),
                Some(label),
                Some(cb_idx),
            );
        }

        if deep_mode && is_os_drive {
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
                        keep_after: None,
                        remove_root: true,
                    });
                    roots.add(
                        p,
                        Some(Category::Installers),
                        Some(Category::Installers),
                        false,
                        false,
                        false,
                        Some(Category::Installers),
                        Some("Windows Upgrade".to_string()),
                        Some(cb_idx),
                    );
                }
            }

            // Kernel MEMORY.DMP
            let mem_dmp = windows.join("MEMORY.DMP");
            if let Ok(meta) = fs::symlink_metadata(&mem_dmp) {
                if !is_reparse_or_cloud_only(meta.file_attributes())
                    && meta.is_file()
                    && meta.len() > 0
                {
                    let len = meta.len();
                    let key = normalize_key(&mem_dmp);
                    claimed_files.insert(key.clone());
                    let idx = Category::Caches.index();
                    roots.direct_bytes[idx] = roots.direct_bytes[idx].saturating_add(len);
                    roots.direct_counts[idx] = roots.direct_counts[idx].saturating_add(1);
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
        }
    }

    if is_profile_drive {
        if deep_mode {
            // Windows Thumbnail & Icon cache DBs
            let mut shell_total = 0u64;
            for (fp, len) in discover_windows_shell_caches(&local_appdata) {
                let key = normalize_key(&fp);
                claimed_files.insert(key.clone());
                let idx = Category::Caches.index();
                roots.direct_bytes[idx] = roots.direct_bytes[idx].saturating_add(len);
                roots.direct_counts[idx] = roots.direct_counts[idx].saturating_add(1);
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
        for (app_name, pkg_path, pkg_bytes) in
            discover_squirrel_nupkg_files(&local_appdata, &listings, cancel)
        {
            let key = normalize_key(&pkg_path);
            claimed_files.insert(key.clone());
            let idx = Category::Installers.index();
            roots.direct_bytes[idx] = roots.direct_bytes[idx].saturating_add(pkg_bytes);
            roots.direct_counts[idx] = roots.direct_counts[idx].saturating_add(1);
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
        let dev_cache_roots = discover_clearable_dev_cache_roots(
            &user_profile,
            &local_appdata,
            &appdata,
            deep_mode,
            cancel,
        );
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        for r in &dev_cache_roots {
            let label = r
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "dev-cache".to_string());
            let nice_label = if r
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".cargo"))
            {
                format!("cargo-{label}")
            } else if r
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".gradle"))
            {
                format!("gradle-{label}")
            } else {
                label
            };
            let cb_idx = clean_buckets.len();
            clean_buckets.push(CleanBucket {
                category: Category::Developer,
                path: r.clone(),
                keep_after: temp_cutoff(r),
                remove_root: false,
            });
            roots.add(
                r.clone(),
                Some(Category::Developer),
                Some(Category::Developer),
                false,
                false,
                false,
                Some(Category::Developer),
                Some(nice_label),
                Some(cb_idx),
            );
        }

        roots.profile_folders(&user_profile, &local_appdata, &appdata, cancel)?;
    }
    if is_os_drive {
        roots.system_folders(&drive_root);
    }
    let other_volume = !is_os_drive && !is_profile_drive;
    if other_volume {
        roots.other_volume(&drive_root, cancel)?;
    }

    let Roots {
        exclusions,
        top_buckets,
        mut initial_tasks,
        mut key_buf,
        mut direct_bytes,
        mut direct_counts,
    } = roots;
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    // Only the immediate parent of a claimed file needs to decode file
    // names. Earlier ancestors just route the search to the right child.
    let mut claim_ancestors = HashMap::<String, u8>::new();
    for (keys, initial) in [
        (&exclusions, DIR_FLAG_CHECK_CLAIMS),
        (&claimed_files, DIR_FLAG_CHECK_FILES),
    ] {
        for key in keys {
            let mut path = key.as_str();
            let mut flag = initial;
            while let Some((parent, _)) = path.rsplit_once('\\') {
                if let Some(existing) = claim_ancestors.get_mut(parent) {
                    *existing |= flag;
                    break;
                }
                claim_ancestors.insert(parent.to_owned(), flag);
                flag = DIR_FLAG_CHECK_CLAIMS;
                path = parent;
            }
        }
    }
    for task in &mut initial_tasks {
        if other_volume && task.fixed_cat.is_none() {
            task.flags |= DIR_FLAG_PROBE_APP;
        }
        // Only immutable app trees can reuse discovery. Avoid hashing every
        // path in Windows, Program Files and development trees on a miss.
        if !listings.is_empty()
            && task.fixed_cat.is_some()
            && task.clearable_cat.is_none()
            && !task.collect_dups()
            && !task.detect_build_dirs()
        {
            let path = Path::new(&*task.path);
            if path.starts_with(&local_appdata) || path.starts_with(&appdata) {
                task.flags |= DIR_FLAG_APPDATA;
            }
        }
        normalize_str_key_into(&task.path, &mut key_buf);
        task.flags |= claim_ancestors.get(&key_buf).copied().unwrap_or_default();
    }

    direct_bytes[Category::Trash.index()] = trash_bytes;
    direct_counts[Category::Trash.index()] = trash_items;
    let shared = ScanShared {
        cat_bytes: direct_bytes.map(AtomicU64::new),
        clean_buckets,
        claimed_files,
        dir_exclusions: exclusions,
        claim_ancestors,
        listings,
        queue: WorkQueue::new(initial_tasks),
        latest_dir: Mutex::new(String::new()),
        request_path: AtomicBool::new(true),
        user_profile,
    };
    Some(ScanPlan {
        shared,
        drive_root,
        total_bytes,
        used_bytes,
        free_bytes,
        is_profile_drive,
        is_os_drive,
        direct_counts,
        top_buckets,
        squirrel_tops,
        deep_cache_tops,
        squirrel_items,
        deep_items,
    })
}
