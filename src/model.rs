use eframe::egui::Color32;
use std::path::PathBuf;

pub const GB: f64 = 1024.0 * 1024.0 * 1024.0;
pub const MB: f64 = 1024.0 * 1024.0;
pub const CLEAR_CACHE_THRESHOLD: u64 = 10 * 1024 * 1024; // 10 MB

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Apps = 0,
    Developer = 1,
    SocialBrowser = 2,
    Media = 3,
    Documents = 4,
    Installers = 5,
    SystemData = 6,
    Caches = 7,
    Trash = 8,
}

impl Category {
    pub const ALL: [Category; 9] = [
        Category::Apps,
        Category::Developer,
        Category::SocialBrowser,
        Category::Media,
        Category::Documents,
        Category::Installers,
        Category::SystemData,
        Category::Caches,
        Category::Trash,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn label(self) -> &'static str {
        match self {
            Category::Apps => "Apps",
            Category::Developer => "Developer",
            Category::SocialBrowser => "Social & Browser",
            Category::Media => "Media",
            Category::Documents => "Documents",
            Category::Installers => "Installers",
            Category::SystemData => "System data",
            Category::Caches => "Caches",
            Category::Trash => "Trash",
        }
    }

    pub const fn color(self) -> Color32 {
        match self {
            Category::Apps => Color32::from_rgb(0x3B, 0x82, 0xF6),
            Category::Developer => Color32::from_rgb(0x22, 0xC5, 0x5E),
            Category::SocialBrowser => Color32::from_rgb(0x22, 0xD3, 0xEE),
            Category::Media => Color32::from_rgb(0xD9, 0x46, 0x8F),
            Category::Documents => Color32::from_rgb(0x8B, 0x5C, 0xF6),
            Category::Installers => Color32::from_rgb(0xEA, 0xB3, 0x08),
            Category::SystemData => Color32::from_rgb(0xEF, 0x44, 0x44),
            Category::Caches => Color32::from_rgb(0xEA, 0x84, 0x34),
            Category::Trash => Color32::from_rgb(0x94, 0xA3, 0xB8),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CategoryStats {
    pub bytes: u64,
    pub file_count: u64,
    pub top_folders: Vec<(String, u64)>,
    pub clearable_bytes: u64,
    pub registry_count: u64,
}

impl CategoryStats {
    pub fn record_top_folder(&mut self, name: impl Into<String>, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let name = name.into();
        if let Some(entry) = self.top_folders.iter_mut().find(|(n, _)| *n == name) {
            entry.1 = entry.1.saturating_add(bytes);
        } else {
            self.top_folders.push((name, bytes));
        }
        self.top_folders.sort_by(|a, b| b.1.cmp(&a.1));
        if self.top_folders.len() > 5 {
            self.top_folders.truncate(5);
        }
    }

    pub fn detail_summary(&self, cat: Category) -> String {
        if self.bytes == 0 {
            return match cat {
                Category::Trash => "Recycle Bin is empty.".to_string(),
                Category::Caches => {
                    if self.registry_count > 0 {
                        format!(
                            "{} abandoned registry entries · Safe to clean.",
                            format_count(self.registry_count)
                        )
                    } else {
                        "No clearable caches found.".to_string()
                    }
                }
                Category::Installers => "No setup installers or update caches found.".to_string(),
                _ => "No items detected.".to_string(),
            };
        }

        let top_list = || -> String {
            let parts: Vec<String> = self
                .top_folders
                .iter()
                .take(2)
                .filter(|(_, b)| *b > 0)
                .map(|(n, b)| format!("{n} {}", format_gb(*b)))
                .collect();
            parts.join(", ")
        };

        match cat {
            Category::Apps => {
                let top = top_list();
                if top.is_empty() {
                    format!("{} files across installed applications.", format_count(self.file_count))
                } else {
                    format!("Largest: {top}.")
                }
            }
            Category::Developer => {
                let top = top_list();
                if top.is_empty() {
                    "Toolchains, SDKs, and package registries.".to_string()
                } else if self.clearable_bytes >= CLEAR_CACHE_THRESHOLD {
                    format!("Largest: {top} ({} clearable).", format_gb(self.clearable_bytes))
                } else {
                    format!("Largest: {top}.")
                }
            }
            Category::SocialBrowser => {
                let top = top_list();
                let clear_note = if self.clearable_bytes >= CLEAR_CACHE_THRESHOLD {
                    format!(" ({} clearable · logins safe)", format_gb(self.clearable_bytes))
                } else {
                    " · logins safe".to_string()
                };
                if top.is_empty() {
                    format!("Browsers, Zalo, Discord & social apps{clear_note}.")
                } else {
                    format!("{top}{clear_note}.")
                }
            }
            Category::Media => {
                let top = top_list();
                if top.is_empty() {
                    format!("{} photos, videos & audio files.", format_count(self.file_count))
                } else if self.clearable_bytes >= CLEAR_CACHE_THRESHOLD {
                    format!("{top} ({} cache clearable).", format_gb(self.clearable_bytes))
                } else {
                    format!("{} items across {top}.", format_count(self.file_count))
                }
            }
            Category::Documents => {
                let top = top_list();
                if self.clearable_bytes >= CLEAR_CACHE_THRESHOLD {
                    format!("{} duplicates found ({top}).", format_gb(self.clearable_bytes))
                } else if self.file_count > 0 && !top.is_empty() {
                    format!("{} files across {top}.", format_count(self.file_count))
                } else {
                    format!("{} local documents and archives.", format_count(self.file_count))
                }
            }
            Category::Installers => {
                let top = top_list();
                if top.is_empty() {
                    "Setup packages, app updaters & Windows Update cache · Safe to remove.".to_string()
                } else {
                    format!("{top} · Safe to remove.")
                }
            }
            Category::SystemData => {
                let top = top_list();
                if top.is_empty() {
                    "Windows OS files, WinSxS, and protected system state.".to_string()
                } else {
                    format!("Windows OS, {top} · Protected system state.")
                }
            }
            Category::Caches => {
                let top = top_list();
                if self.registry_count > 0 {
                    if top.is_empty() {
                        format!(
                            "{} abandoned registry entries · Apps rebuild caches when needed.",
                            format_count(self.registry_count)
                        )
                    } else {
                        format!(
                            "{top} · {} abandoned registry entries.",
                            format_count(self.registry_count)
                        )
                    }
                } else if top.is_empty() {
                    "Apps rebuild them when they need them.".to_string()
                } else {
                    format!("{top} · Apps rebuild them when needed.")
                }
            }
            Category::Trash => {
                if self.file_count == 1 {
                    "1 item waiting to be permanently deleted.".to_string()
                } else if self.file_count > 1 {
                    format!("{} items in the Recycle Bin.", format_count(self.file_count))
                } else {
                    "Deleted items waiting to be permanently removed.".to_string()
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum CleanTarget {
    CacheDir(PathBuf),
    BuildDir(PathBuf),
    SingleFile(PathBuf),
    RecycleBin,
    RegistryValue {
        subkey: String,
        value_name: String,
    },
    RegistrySubkey {
        parent_subkey: String,
        subkey_name: String,
    },
    DismComponentCleanup,
}

#[derive(Clone, Debug)]
pub struct CleanItem {
    pub id: String,
    pub category: Category,
    pub bytes: u64,
    pub requires_admin: bool,
    pub target: CleanTarget,
}

#[derive(Clone, Debug)]
pub struct DiskSnapshot {
    pub drive_root: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub categories: [CategoryStats; 9],
    pub clean_items: Vec<CleanItem>,
    pub has_dism_cleanup: bool,
}

impl Default for DiskSnapshot {
    fn default() -> Self {
        Self {
            drive_root: "C:\\".to_string(),
            total_bytes: 0,
            used_bytes: 0,
            free_bytes: 0,
            categories: std::array::from_fn(|_| CategoryStats::default()),
            clean_items: Vec::new(),
            has_dism_cleanup: false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum WorkerEvent {
    ScanStarted {
        drive_root: String,
        total_bytes: u64,
        used_bytes: u64,
        free_bytes: u64,
    },
    ScanProgress {
        current_path: String,
        categories: [CategoryStats; 9],
        scanned_total: u64,
    },
    ScanFinished {
        snapshot: DiskSnapshot,
    },
    ClearProgress {
        active_cat: Category,
        current_path: String,
        bytes_freed: u64,
        freed_by_cat: [u64; 9],
    },
    ClearFinished {
        category: Option<Category>,
        bytes_freed: u64,
        freed_by_cat: [u64; 9],
        cleared_item_ids: Vec<String>,
        remaining_items: u64,
        registry_cleared: u64,
        dism_cleaned: bool,
        disk_used: u64,
        disk_free: u64,
    },
}

pub fn format_gb(bytes: u64) -> String {
    if bytes == 0 {
        return "0.0 GB".to_string();
    }
    let gb = bytes as f64 / GB;
    if gb < 0.1 {
        let mb = (bytes as f64 / MB).round().max(1.0);
        format!("{mb:.0} MB")
    } else if gb >= 1024.0 {
        format!("{:.2} TB", gb / 1024.0)
    } else {
        format!("{gb:.1} GB")
    }
}

pub fn format_capacity(bytes: u64) -> String {
    let gb = bytes as f64 / GB;
    if gb >= 1024.0 {
        let tb = gb / 1024.0;
        if (tb - tb.round()).abs() < 0.05 {
            format!("{:.0} TB", tb.round())
        } else {
            format!("{tb:.1} TB")
        }
    } else {
        format!("{:.0} GB", gb.round())
    }
}

pub fn format_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_gb_scales_cleanly() {
        assert_eq!(format_gb(0), "0.0 GB");
        assert_eq!(format_gb(512 * 1024), "1 MB");
        assert_eq!(format_gb(42 * 1024 * 1024), "42 MB");
        let g = 1024_u64 * 1024 * 1024;
        assert_eq!(format_gb(46 * g + 800 * 1024 * 1024), "46.8 GB");
        assert_eq!(format_gb(1536 * g), "1.50 TB");
    }

    #[test]
    fn format_capacity_rounds_drive_sizes() {
        let g = 1024_u64 * 1024 * 1024;
        assert_eq!(format_capacity(512 * g), "512 GB");
        assert_eq!(format_capacity(2048 * g), "2 TB");
        assert_eq!(format_capacity(1536 * g), "1.5 TB");
    }

    #[test]
    fn detail_summary_reflects_real_counts() {
        let mut stats = CategoryStats {
            bytes: 12 * 1024 * 1024 * 1024,
            file_count: 1420,
            top_folders: Vec::new(),
            clearable_bytes: 0,
            registry_count: 0,
        };
        stats.record_top_folder("Pictures", 4 * 1024 * 1024 * 1024);
        let msg = stats.detail_summary(Category::Media);
        assert!(msg.contains("1,420 items"));
        assert!(msg.contains("Pictures 4.0 GB"));
    }
}
