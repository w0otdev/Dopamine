use eframe::egui::Color32;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const GB: f64 = 1024.0 * 1024.0 * 1024.0;
pub const MB: f64 = 1024.0 * 1024.0;
pub const CLEAR_CACHE_THRESHOLD: u64 = 10 * 1024 * 1024; // 10 MB

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

    #[allow(dead_code)]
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

    fn write_top_folders(&self, out: &mut String) -> bool {
        let mut wrote = false;
        for (name, bytes) in self.top_folders.iter().filter(|(_, b)| *b > 0).take(2) {
            if wrote {
                out.push_str(", ");
            }
            out.push_str(name);
            out.push(' ');
            write_gb(*bytes, out);
            wrote = true;
        }
        wrote
    }

    pub fn detail_summary(&self, cat: Category) -> String {
        let mut count_buf = [0u8; 26];
        if self.bytes == 0 {
            return match cat {
                Category::Trash => "Recycle Bin is empty.".to_string(),
                Category::Caches => {
                    if self.registry_count > 0 {
                        format!(
                            "{} registry entries to review.",
                            format_count_buf(self.registry_count, &mut count_buf)
                        )
                    } else {
                        "No clearable caches found.".to_string()
                    }
                }
                Category::Installers => "No setup installers or update caches found.".to_string(),
                _ => "No items detected.".to_string(),
            };
        }

        let has_top = self.top_folders.iter().any(|(_, b)| *b > 0);
        let mut out = String::with_capacity(80);

        match cat {
            Category::Apps => {
                if !has_top {
                    out.push_str(format_count_buf(self.file_count, &mut count_buf));
                    out.push_str(" files across installed applications.");
                } else {
                    out.push_str("Largest: ");
                    self.write_top_folders(&mut out);
                    out.push('.');
                }
            }
            Category::Developer => {
                if !has_top {
                    out.push_str("Toolchains, SDKs, and package registries.");
                } else {
                    out.push_str("Largest: ");
                    self.write_top_folders(&mut out);
                    if self.clearable_bytes >= CLEAR_CACHE_THRESHOLD {
                        out.push_str(" (");
                        write_gb(self.clearable_bytes, &mut out);
                        out.push_str(" clearable).");
                    } else {
                        out.push('.');
                    }
                }
            }
            Category::SocialBrowser => {
                if !has_top {
                    out.push_str("Browsers, Zalo, Discord & social apps");
                } else {
                    self.write_top_folders(&mut out);
                }
                if self.clearable_bytes >= CLEAR_CACHE_THRESHOLD {
                    out.push_str(" (");
                    write_gb(self.clearable_bytes, &mut out);
                    out.push_str(" of cache to review).");
                } else {
                    out.push('.');
                }
            }
            Category::Media => {
                if !has_top {
                    out.push_str(format_count_buf(self.file_count, &mut count_buf));
                    out.push_str(" photos, videos & audio files.");
                } else if self.clearable_bytes >= CLEAR_CACHE_THRESHOLD {
                    self.write_top_folders(&mut out);
                    out.push_str(" (");
                    write_gb(self.clearable_bytes, &mut out);
                    out.push_str(" to review).");
                } else {
                    out.push_str(format_count_buf(self.file_count, &mut count_buf));
                    out.push_str(" items across ");
                    self.write_top_folders(&mut out);
                    out.push('.');
                }
            }
            Category::Documents => {
                if self.clearable_bytes >= CLEAR_CACHE_THRESHOLD {
                    write_gb(self.clearable_bytes, &mut out);
                    out.push_str(" of duplicate files");
                    if has_top {
                        out.push_str(" in ");
                        self.write_top_folders(&mut out);
                    }
                    out.push('.');
                } else if self.file_count > 0 && has_top {
                    out.push_str(format_count_buf(self.file_count, &mut count_buf));
                    out.push_str(" files across ");
                    self.write_top_folders(&mut out);
                    out.push('.');
                } else {
                    out.push_str(format_count_buf(self.file_count, &mut count_buf));
                    out.push_str(" local documents and archives.");
                }
            }
            Category::Installers => {
                if !has_top {
                    out.push_str(
                        "Setup packages, app updaters and Windows Update cache.",
                    );
                } else {
                    self.write_top_folders(&mut out);
                    out.push_str(" · Review before clearing.");
                }
            }
            Category::SystemData => {
                if !has_top {
                    out.push_str("Windows OS files, WinSxS, and protected system state.");
                } else {
                    out.push_str("Windows OS, ");
                    self.write_top_folders(&mut out);
                    out.push_str(" · Protected system state.");
                }
            }
            Category::Caches => {
                if self.registry_count > 0 {
                    if !has_top {
                        out.push_str(format_count_buf(self.registry_count, &mut count_buf));
                        out.push_str(
                            " abandoned registry entries · Apps rebuild caches when needed.",
                        );
                    } else {
                        self.write_top_folders(&mut out);
                        out.push_str(" · ");
                        out.push_str(format_count_buf(self.registry_count, &mut count_buf));
                        out.push_str(" abandoned registry entries.");
                    }
                } else if !has_top {
                    out.push_str("Apps rebuild them when they need them.");
                } else {
                    self.write_top_folders(&mut out);
                    out.push_str(" · Apps rebuild them when needed.");
                }
            }
            Category::Trash => {
                if self.file_count == 1 {
                    out.push_str("1 item waiting to be permanently deleted.");
                } else if self.file_count > 1 {
                    out.push_str(format_count_buf(self.file_count, &mut count_buf));
                    out.push_str(" items in the Recycle Bin.");
                } else {
                    out.push_str("Deleted items waiting to be permanently removed.");
                }
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryRoot {
    pub label: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub cleanable_bytes: u64,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
pub enum CleanTarget {
    CacheDir(PathBuf),
    /// A recognized browser's HTTP or compiled script cache in this user's profile.
    BrowserCache(PathBuf),
    BuildDir(PathBuf),
    SingleFile(PathBuf),
    Download {
        path: PathBuf,
        written: u64,
    },
    /// An extra copy; `original` is the kept copy, re-verified before the duplicate is recycled.
    Duplicate {
        path: PathBuf,
        original: PathBuf,
        written: u64,
    },
    RecycleBin { count: u64 },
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

impl CleanTarget {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::CacheDir(p)
            | Self::BrowserCache(p)
            | Self::BuildDir(p)
            | Self::SingleFile(p)
            | Self::Download { path: p, .. }
            | Self::Duplicate { path: p, .. } => Some(p.as_path()),
            Self::RecycleBin { .. }
            | Self::RegistryValue { .. }
            | Self::RegistrySubkey { .. }
            | Self::DismComponentCleanup => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct CleanItem {
    pub id: String,
    pub category: Category,
    pub bytes: u64,
    pub requires_admin: bool,
    pub target: CleanTarget,
}

/// The legend groups files by type. Review separates operations with different
/// consequences even when they share a single color on the storage bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CleanGroup {
    Files(Category),
    Duplicates(Category),
    Downloads,
    Registry,
    Windows,
    Trash,
}

impl CleanGroup {
    pub fn category(self) -> Category {
        match self {
            Self::Files(cat) | Self::Duplicates(cat) => cat,
            Self::Downloads | Self::Windows => Category::Installers,
            Self::Registry => Category::Caches,
            Self::Trash => Category::Trash,
        }
    }

    pub fn recycles(self) -> bool {
        matches!(self, Self::Duplicates(_) | Self::Downloads)
    }
}

impl CleanItem {
    pub fn group(&self) -> CleanGroup {
        match &self.target {
            CleanTarget::Duplicate { .. } => CleanGroup::Duplicates(self.category),
            CleanTarget::Download { .. } => CleanGroup::Downloads,
            CleanTarget::RegistryValue { .. } | CleanTarget::RegistrySubkey { .. } => CleanGroup::Registry,
            CleanTarget::DismComponentCleanup => CleanGroup::Windows,
            CleanTarget::RecycleBin { .. } => CleanGroup::Trash,
            CleanTarget::CacheDir(_) | CleanTarget::BrowserCache(_)
            | CleanTarget::BuildDir(_) | CleanTarget::SingleFile(_) => CleanGroup::Files(self.category),
        }
    }

    fn quick_cache(&self) -> bool {
        self.category == Category::SocialBrowser
            && !self.requires_admin
            && matches!(self.target, CleanTarget::BrowserCache(_))
    }
}

/// A whole group is either on or off. Only individual changes need storage,
/// keyed by the immutable scan index even when the view sorts by file size.
#[derive(Clone, Debug, Default)]
pub struct FileSelection {
    default_checked: bool,
    exceptions: HashSet<usize>,
}

impl FileSelection {
    pub fn new(default_checked: bool) -> Self {
        Self { default_checked, exceptions: HashSet::new() }
    }

    pub fn includes(&self, index: usize) -> bool {
        self.default_checked != self.exceptions.contains(&index)
    }

    pub fn set(&mut self, index: usize, checked: bool) {
        if checked == self.default_checked {
            self.exceptions.remove(&index);
        } else {
            self.exceptions.insert(index);
        }
    }
}

#[derive(Clone, Debug)]
pub enum ClearSelection {
    BrowserCaches,
    Reviewed {
        groups: Vec<CleanGroup>,
        selected_files: BTreeMap<CleanGroup, FileSelection>,
    },
}

impl ClearSelection {
    pub fn includes(&self, index: usize, item: &CleanItem) -> bool {
        match self {
            Self::BrowserCaches => item.quick_cache(),
            Self::Reviewed { groups, selected_files } => {
                let group = item.group();
                groups.contains(&group)
                    && selected_files.get(&group).is_none_or(|files| files.includes(index))
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct GroupStats {
    pub bytes: u64,
    pub count: u64,
    pub requires_admin: bool,
    /// Largest first, only for groups with a per-file review.
    pub file_indices: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct DiskSnapshot {
    pub drive_root: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub categories: [CategoryStats; 9],
    pub category_roots: [Vec<CategoryRoot>; 9],
    pub clean_items: Vec<CleanItem>,
    pub browser_cache_bytes: u64,
    pub groups: Arc<BTreeMap<CleanGroup, GroupStats>>,
}

impl Default for DiskSnapshot {
    fn default() -> Self {
        Self {
            drive_root: "C:\\".to_string(),
            total_bytes: 0,
            used_bytes: 0,
            free_bytes: 0,
            categories: std::array::from_fn(|_| CategoryStats::default()),
            category_roots: std::array::from_fn(|_| Vec::new()),
            clean_items: Vec::new(),
            browser_cache_bytes: 0,
            groups: Arc::default(),
        }
    }
}

impl DiskSnapshot {
    /// Use the same concrete targets for the review, the one-click estimate
    /// and the worker. Rebuild totals during compaction after a partial clean.
    pub fn retain_targets(&mut self, mut keep: impl FnMut(usize, &mut CleanItem) -> bool) {
        self.browser_cache_bytes = 0;
        let mut groups = BTreeMap::<CleanGroup, GroupStats>::new();
        for stats in &mut self.categories {
            stats.clearable_bytes = 0;
            stats.registry_count = 0;
        }
        let mut next_index = 0;
        let mut retained_index = 0;
        self.clean_items.retain_mut(|item| {
            // retain_mut visits every item, in original order, before compaction.
            let index = next_index;
            next_index += 1;
            if !keep(index, item) {
                return false;
            }
            let stats = &mut self.categories[item.category.index()];
            stats.clearable_bytes = stats.clearable_bytes.saturating_add(item.bytes);
            let group = item.group();
            let summary = groups.entry(group).or_default();
            if group.recycles() {
                summary.file_indices.push(retained_index);
            }
            retained_index += 1;
            summary.bytes = summary.bytes.saturating_add(item.bytes);
            summary.count += 1;
            summary.requires_admin |= item.requires_admin;
            if group == CleanGroup::Registry {
                stats.registry_count += 1;
            }
            if item.quick_cache() {
                self.browser_cache_bytes = self.browser_cache_bytes.saturating_add(item.bytes);
            }
            true
        });

        // Build the next view on the worker. The scan indices used by the
        // previous selection have served their purpose by this point.
        for summary in groups.values_mut() {
            summary.file_indices.sort_unstable_by_key(|&i| {
                (std::cmp::Reverse(self.clean_items[i].bytes), i)
            });
        }
        self.groups = Arc::new(groups);
        let clean_paths: Vec<(String, u64)> = self
            .clean_items
            .iter()
            .filter_map(|item| Some((normalize_path_key(item.target.path()?), item.bytes)))
            .collect();
        for roots in &mut self.category_roots {
            for root in roots {
                let key = normalize_path_key(&root.path);
                let prefix = format!("{key}\\");
                root.cleanable_bytes = clean_paths
                    .iter()
                    .filter(|(p, _)| *p == key || p.starts_with(&prefix))
                    .fold(0u64, |acc, (_, b)| acc.saturating_add(*b));
            }
        }
    }
}

fn normalize_path_key(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_ascii_lowercase()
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
        bytes_by_cat: [u64; 9],
        scanned_total: u64,
    },
    ScanFinished {
        snapshot: Box<DiskSnapshot>,
    },
    ClearProgress {
        active_cat: Category,
        current_path: String,
        bytes_freed: u64,
        freed_by_cat: [u64; 9],
    },
    ClearFinished {
        bytes_freed: u64,
        bytes_recycled: u64,
        partial: bool,
        snapshot: Box<DiskSnapshot>,
        registry_cleared: u64,
        dism_cleaned: bool,
    },
}

fn write_gb(bytes: u64, out: &mut String) {
    use std::fmt::Write;
    if bytes == 0 {
        out.push_str("0.0 GB");
        return;
    }
    let gb = bytes as f64 / GB;
    if gb < 0.1 {
        let mb = (bytes as f64 / MB).round().max(1.0);
        let _ = write!(out, "{mb:.0} MB");
    } else if gb >= 1024.0 {
        let _ = write!(out, "{:.2} TB", gb / 1024.0);
    } else {
        let _ = write!(out, "{gb:.1} GB");
    }
}

pub fn format_gb(bytes: u64) -> String {
    let mut out = String::with_capacity(12);
    write_gb(bytes, &mut out);
    out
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

fn format_count_buf(mut n: u64, buf: &mut [u8; 26]) -> &str {
    let mut i = buf.len();
    let mut digits = 0u8;
    loop {
        if digits > 0 && digits % 3 == 0 {
            i -= 1;
            buf[i] = b',';
        }
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        digits += 1;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap()
}

pub fn format_count(n: u64) -> String {
    let mut buf = [0u8; 26];
    format_count_buf(n, &mut buf).to_owned()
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

    #[test]
    fn format_count_handles_boundaries() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1_000), "1,000");
        assert_eq!(format_count(1_420), "1,420");
        assert_eq!(format_count(1_000_000), "1,000,000");
        assert_eq!(format_count(u64::MAX), "18,446,744,073,709,551,615");
    }
}
