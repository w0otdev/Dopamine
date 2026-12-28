use super::*;

#[derive(Default)]
pub(super) struct Roots {
    pub(super) initial_tasks: Vec<DirTask>,
    pub(super) top_buckets: Vec<TopBucket>,
    pub(super) exclusions: HashSet<String>,
    pub(super) key_buf: String,
    pub(super) direct_bytes: [u64; 9],
    pub(super) direct_counts: [u64; 9],
}

impl Roots {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn add(
        &mut self,
        path: PathBuf,
        fixed_cat: Option<Category>,
        clearable_cat: Option<Category>,
        collect_dups: bool,
        in_downloads: bool,
        detect_build_dirs: bool,
        bucket_cat: Option<Category>,
        bucket_label: Option<String>,
        clean_bucket: Option<usize>,
    ) {
        let Self {
            exclusions,
            top_buckets,
            initial_tasks,
            key_buf,
            ..
        } = self;
        let Some(s) = path.to_str() else {
            return;
        };
        normalize_str_key_into(s, key_buf);
        if has_claimed_or_excluded(key_buf, exclusions) {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return;
        };
        if !meta.is_dir() || is_reparse_or_cloud_only(meta.file_attributes()) {
            return;
        }
        exclusions.insert(key_buf.clone());

        let bucket_idx = if let Some(cat) = bucket_cat {
            let label = bucket_label.unwrap_or_else(|| {
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| s.to_owned())
            });
            let idx = top_buckets.len();
            top_buckets.push(TopBucket {
                cat,
                label,
                path: path.clone(),
            });
            Some(idx)
        } else {
            None
        };

        initial_tasks.push(DirTask {
            path: Box::from(s),
            dynamic_clean_bytes: None,
            top_bucket: pack_nz_u32(bucket_idx),
            clean_bucket: pack_nz_u16(clean_bucket),
            fixed_cat,
            clearable_cat,
            bucket_cat,
            flags: pack_dir_flags(collect_dups, in_downloads, detect_build_dirs),
        });
    }

    fn fan_out_subdirs(&mut self, parent: &Path, detect_social_apps: bool) {
        let Self {
            exclusions,
            top_buckets,
            initial_tasks,
            key_buf,
            direct_bytes,
            direct_counts,
        } = self;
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
                        let cat = if detect_social_apps && is_social_or_browser_app_dirname(&lower)
                        {
                            Category::SocialBrowser
                        } else if detect_social_apps && lower == "spotify" {
                            Category::Media
                        } else {
                            Category::Apps
                        };
                        let label = if raw_name.eq_ignore_ascii_case("imput") {
                            "Helium".to_string()
                        } else if raw_name.eq_ignore_ascii_case("brave-browser") {
                            "Brave".to_string()
                        } else {
                            raw_name
                        };
                        let idx = top_buckets.len();
                        top_buckets.push(TopBucket {
                            cat,
                            label,
                            path: p,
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

    pub(super) fn profile_folders(
        &mut self,
        user_profile: &Path,
        local_appdata: &Path,
        appdata: &Path,
        cancel: &AtomicBool,
    ) -> Option<()> {
        // Claim .codex\worktrees before .codex non-clearable root so worktree build dirs are clearable
        self.add(
            user_profile.join(".codex").join("worktrees"),
            None,
            None,
            false,
            false,
            true,
            Some(Category::Developer),
            Some(".codex-worktrees".to_string()),
            None,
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
            self.add(
                r,
                Some(Category::Developer),
                None,
                false,
                false,
                false,
                Some(Category::Developer),
                None,
                None,
            );
        }

        // Priority 3: Apps, Social & Browser non-cache app data, and AppData Windows SystemData
        self.fan_out_subdirs(&local_appdata.join("Programs"), false);

        self.add(
            local_appdata.join("Microsoft").join("Windows"),
            Some(Category::SystemData),
            None,
            false,
            false,
            false,
            Some(Category::SystemData),
            Some("AppData\\Windows".to_string()),
            None,
        );
        // Fan out vendor wrapper directories so Chrome, Edge, Firefox, Brave, and Helium
        // appear as their own folders and unrelated siblings stay in Apps.
        self.fan_out_subdirs(&local_appdata.join("Microsoft"), true);
        for base in [local_appdata, appdata] {
            for vendor in ["Google", "Mozilla", "BraveSoftware", "imput"] {
                self.fan_out_subdirs(&base.join(vendor), true);
            }
        }

        let locallow = user_profile.join("AppData").join("LocalLow");
        for ad_root in [local_appdata, appdata, locallow.as_path()] {
            self.fan_out_subdirs(ad_root, true);
        }
        let appdata_base = user_profile.join("AppData");
        normalize_str_key_into(&appdata_base.to_string_lossy(), &mut self.key_buf);
        self.exclusions.insert(self.key_buf.clone());

        // Priority 4: Media, Documents (with BuildDir detection), and Downloads (installers + duplicate detection)
        for (folder, label) in [
            ("Pictures", "Pictures"),
            ("ansel", "Ansel"),
            ("Videos", "Videos"),
            ("Music", "Music"),
        ] {
            self.add(
                user_profile.join(folder),
                Some(Category::Media),
                None,
                true,
                false,
                false,
                Some(Category::Media),
                Some(label.to_string()),
                None,
            );
        }
        for folder in ["Documents", "Desktop"] {
            self.add(
                user_profile.join(folder),
                None,
                None,
                true,
                false,
                true,
                Some(Category::Documents),
                Some(folder.to_string()),
                None,
            );
        }
        self.add(
            user_profile.join("Downloads"),
            None,
            None,
            true,
            true,
            true,
            Some(Category::Documents),
            Some("Downloads".to_string()),
            None,
        );

        // Priority 5: Remaining %USERPROFILE% entries
        if let Ok(entries) = fs::read_dir(user_profile) {
            for entry in entries.flatten() {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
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
                        self.add(
                            p,
                            Some(Category::Apps),
                            None,
                            false,
                            false,
                            false,
                            Some(Category::Apps),
                            Some(name),
                            None,
                        );
                    } else {
                        self.add(
                            p,
                            None,
                            None,
                            false,
                            false,
                            true,
                            Some(Category::Documents),
                            Some(name),
                            None,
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
                    self.direct_bytes[idx] = self.direct_bytes[idx].saturating_add(meta.len());
                    self.direct_counts[idx] = self.direct_counts[idx].saturating_add(1);
                }
            }
        }
        normalize_str_key_into(&user_profile.to_string_lossy(), &mut self.key_buf);
        self.exclusions.insert(self.key_buf.clone());
        Some(())
    }

    pub(super) fn system_folders(&mut self, drive_root: &str) {
        for folder in ["Program Files", "Program Files (x86)"] {
            self.fan_out_subdirs(&Path::new(drive_root).join(folder), false);
        }
        // Priority 6: ProgramData & Windows OS files (Immutable SystemData; Windows\Logs already claimed as Caches)
        self.add(
            PathBuf::from(format!("{drive_root}ProgramData")),
            Some(Category::SystemData),
            None,
            false,
            false,
            false,
            Some(Category::SystemData),
            Some("ProgramData".to_string()),
            None,
        );

        for sys_file in ["pagefile.sys", "hiberfil.sys", "swapfile.sys"] {
            let p = PathBuf::from(format!("{drive_root}{sys_file}"));
            if let Ok(meta) = fs::symlink_metadata(&p) {
                let idx = Category::SystemData.index();
                self.direct_bytes[idx] = self.direct_bytes[idx].saturating_add(meta.len());
                self.direct_counts[idx] = self.direct_counts[idx].saturating_add(1);
            }
        }
    }

    pub(super) fn other_volume(&mut self, drive_root: &str, cancel: &AtomicBool) -> Option<()> {
        if let Ok(entries) = fs::read_dir(drive_root) {
            for entry in entries.flatten() {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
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
                    );
                    self.add(
                        p,
                        is_app_root.then_some(Category::Apps),
                        None,
                        false,
                        false,
                        !is_app_root,
                        Some(if is_app_root {
                            Category::Apps
                        } else {
                            Category::Documents
                        }),
                        Some(name),
                        None,
                    );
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
                    self.direct_bytes[idx] = self.direct_bytes[idx].saturating_add(meta.len());
                    self.direct_counts[idx] = self.direct_counts[idx].saturating_add(1);
                }
            }
        }
        Some(())
    }
}
