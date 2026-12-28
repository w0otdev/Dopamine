use super::{explorer, LaunchOptions};
use crate::bar::StorageBarState;
use crate::model::{
    format_count, format_gb, Category, CleanGroup, ClearSelection, DiskSnapshot, WorkerEvent,
    CLEAR_CACHE_THRESHOLD,
};
use crate::scanner::{
    is_process_elevated, list_fixed_drives, normalize_key, relaunch_as_admin, spawn_clear_selected,
    spawn_scan,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use windows_sys::Win32::Foundation::HWND;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum ClearScope {
    Single(Category),
    All,
}

fn parse_clear_scope(arg: &str) -> Option<ClearScope> {
    match arg {
        "all" => Some(ClearScope::All),
        "caches" => Some(ClearScope::Single(Category::Caches)),
        "installers" => Some(ClearScope::Single(Category::Installers)),
        "developer" => Some(ClearScope::Single(Category::Developer)),
        "social" => Some(ClearScope::Single(Category::SocialBrowser)),
        "media" => Some(ClearScope::Single(Category::Media)),
        "documents" => Some(ClearScope::Single(Category::Documents)),
        "trash" => Some(ClearScope::Single(Category::Trash)),
        _ => None,
    }
}

fn clear_scope_arg(scope: ClearScope) -> &'static str {
    match scope {
        ClearScope::All => "all",
        ClearScope::Single(Category::Caches) => "caches",
        ClearScope::Single(Category::Installers) => "installers",
        ClearScope::Single(Category::Developer) => "developer",
        ClearScope::Single(Category::SocialBrowser) => "social",
        ClearScope::Single(Category::Media) => "media",
        ClearScope::Single(Category::Documents) => "documents",
        ClearScope::Single(Category::Trash) => "trash",
        ClearScope::Single(_) => "all",
    }
}

pub(super) struct CleanupResult {
    pub message: String,
    pub complete: bool,
}

impl CleanupResult {
    fn new(freed: u64, recycled: u64, registry: u64, windows: bool, partial: bool) -> Self {
        let mut parts = Vec::with_capacity(5);
        if freed > 0 {
            parts.push(format!("{} freed", format_gb(freed)));
        }
        if recycled > 0 {
            parts.push(format!("{} moved to Trash", format_gb(recycled)));
        }
        if registry > 0 {
            parts.push(format!(
                "{} registry entries removed",
                format_count(registry)
            ));
        }
        if windows {
            parts.push("WinSxS cleaned".into());
        }
        let complete = !parts.is_empty() && !partial;
        if parts.is_empty() {
            parts.push("Nothing cleared. Close open apps or rescan.".into());
        } else if partial {
            parts.push("Some items skipped".into());
        }
        Self {
            message: parts.join("  ·  "),
            complete,
        }
    }
}

pub(super) struct Storage {
    pub drives: Vec<String>,
    pub selected_drive: String,
    pub deep_mode: bool,
    is_elevated: bool,
    pub pending_auto_clear: Option<ClearScope>,
    pub close_requested: bool,
    pub snapshot: DiskSnapshot,
    scanning_bytes: [u64; 9],
    scanned_total: u64,
    pub display_used_f: f64,
    pub display_free_f: f64,
    pub is_scanning: bool,
    pub clearing: Option<&'static str>,
    clearing_active_cat: Option<Category>,
    clearing_initial_used: u64,
    clearing_initial_cats: [u64; 9],
    pub trash_protected: bool,
    reported_freed: u64,
    pub last_cleanup: Option<CleanupResult>,
    pub status_path: String,
    pub hovered_bar: Option<Category>,
    pub hovered_legend: Option<Category>,
    pub pinned_cat: Option<Category>,
    rescan_spin_vel: f32,
    pub bar: StorageBarState,
    rx: Receiver<WorkerEvent>,
    tx: mpsc::Sender<WorkerEvent>,
    worker_cancel: Arc<AtomicBool>,
    pub rescan_angle: f32,
}

impl Storage {
    pub fn new(launch: &LaunchOptions) -> Self {
        let drives = list_fixed_drives();
        let selected_drive = launch
            .drive
            .as_deref()
            .and_then(|d| drives.iter().find(|x| x.eq_ignore_ascii_case(d)).cloned())
            .or_else(|| drives.first().cloned())
            .unwrap_or_else(|| "C:\\".to_string());
        let deep_mode = launch.deep_mode;
        let is_elevated = is_process_elevated();
        let pending_auto_clear = launch
            .auto_clear
            .as_deref()
            .filter(|_| match &launch.drive {
                Some(drive) => drive.eq_ignore_ascii_case(&selected_drive),
                None => true,
            })
            .and_then(parse_clear_scope);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        spawn_scan(
            selected_drive.clone(),
            deep_mode,
            tx.clone(),
            cancel.clone(),
            Vec::new(),
        );

        Self {
            drives,
            selected_drive,
            deep_mode,
            is_elevated,
            pending_auto_clear,
            close_requested: false,
            snapshot: DiskSnapshot::default(),
            scanning_bytes: [0; 9],
            scanned_total: 0,
            display_used_f: 0.0,
            display_free_f: 0.0,
            is_scanning: true,
            clearing: None,
            clearing_active_cat: None,
            clearing_initial_used: 0,
            clearing_initial_cats: [0; 9],
            trash_protected: false,
            reported_freed: 0,
            last_cleanup: None,
            status_path: String::new(),
            hovered_bar: None,
            hovered_legend: None,
            pinned_cat: None,
            rescan_spin_vel: 5.8,
            bar: StorageBarState::default(),
            rx,
            tx,
            worker_cancel: cancel,
            rescan_angle: 0.0,
        }
    }

    pub fn cancel_scan(&self) {
        if self.is_scanning {
            self.worker_cancel.store(true, Ordering::Relaxed);
        }
    }

    pub fn start_rescan(&mut self) {
        if self.clearing.is_some() {
            return;
        }
        self.worker_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.worker_cancel = cancel.clone();
        // Ignore queued events from a cancelled scan when switching drives or modes.
        (self.tx, self.rx) = mpsc::channel();
        self.bar.reset_cleanup();
        self.hovered_bar = None;
        self.hovered_legend = None;
        self.is_scanning = true;
        self.pinned_cat = None;
        self.pending_auto_clear = None;
        self.last_cleanup = None;
        self.reported_freed = 0;
        self.trash_protected = false;
        self.status_path.clear();
        self.scanned_total = 0;
        self.rescan_spin_vel = 6.2;
        self.scanning_bytes = [0; 9];
        spawn_scan(
            self.selected_drive.clone(),
            self.deep_mode,
            self.tx.clone(),
            cancel,
            std::mem::take(&mut self.snapshot.clean_items),
        );
    }

    pub fn switch_drive(&mut self, drive: String) {
        if self.clearing.is_some() || drive.eq_ignore_ascii_case(&self.selected_drive) {
            return;
        }
        self.selected_drive = drive;
        self.start_rescan();
        self.snapshot = DiskSnapshot::default();
        self.bar.display_bytes = [0.0; 9];
        self.display_free_f = 0.0;
        self.display_used_f = 0.0;
    }

    pub fn start_clear(&mut self, hwnd: HWND, selection: ClearSelection) {
        if self.is_scanning || self.clearing.is_some() {
            return;
        }
        let (label, active_cat) = match &selection {
            ClearSelection::BrowserCaches => {
                if self.snapshot.browser_cache_bytes < CLEAR_CACHE_THRESHOLD
                    || !self.is_cat_clearable(Category::SocialBrowser)
                {
                    return;
                }
                ("Clearing browser cache", Category::SocialBrowser)
            }
            ClearSelection::Reviewed { groups, .. } => {
                let Some(first) = groups.first().map(|group| group.category()) else {
                    return;
                };
                let mut scope = ClearScope::Single(first);
                let mut needs_admin = false;
                for &group in groups {
                    let cat = group.category();
                    let Some(summary) = self.snapshot.groups.get(&group) else {
                        return;
                    };
                    if !self.is_cat_clearable(cat) {
                        return;
                    }
                    if first != cat {
                        scope = ClearScope::All;
                    }
                    needs_admin |= self.deep_mode && !self.is_elevated && summary.requires_admin;
                }
                if needs_admin {
                    if relaunch_as_admin(hwnd, &self.selected_drive, Some(clear_scope_arg(scope))) {
                        self.close_requested = true;
                    }
                    return;
                }
                let label = match groups.as_slice() {
                    [CleanGroup::Trash] => "Emptying the Recycle Bin",
                    [CleanGroup::Registry] => "Cleaning registry entries",
                    [CleanGroup::Windows] => "Cleaning Windows components",
                    _ if groups.iter().all(|group| group.recycles()) => "Moving files to Trash",
                    _ => "Clearing selected items",
                };
                (label, first)
            }
        };

        // Move the potentially large path list to the worker. Only the small
        // per-category display snapshot is needed while the animation runs.
        let clean_items = std::mem::take(&mut self.snapshot.clean_items);
        let snapshot = DiskSnapshot {
            clean_items,
            ..self.snapshot.clone()
        };
        self.worker_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.worker_cancel = cancel.clone();
        self.clearing = Some(label);
        self.clearing_active_cat = Some(active_cat);
        self.pinned_cat = None;
        self.clearing_initial_used = self.snapshot.used_bytes;
        for i in 0..9 {
            self.clearing_initial_cats[i] = self.snapshot.categories[i].bytes;
        }
        self.reported_freed = 0;
        self.last_cleanup = None;
        self.status_path.clear();

        self.bar.begin_cleanup(self.clearing_initial_cats);
        spawn_clear_selected(selection, snapshot, self.tx.clone(), cancel);
    }

    pub fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::ScanStarted {
                    drive_root,
                    total_bytes,
                    used_bytes,
                    free_bytes,
                } => {
                    self.snapshot.drive_root = drive_root;
                    self.snapshot.total_bytes = total_bytes;
                    self.snapshot.used_bytes = used_bytes;
                    self.snapshot.free_bytes = free_bytes;
                }
                WorkerEvent::ScanProgress {
                    current_path,
                    bytes_by_cat,
                    scanned_total,
                } => {
                    self.status_path = current_path;
                    self.scanning_bytes = bytes_by_cat;
                    self.scanned_total = scanned_total;
                }
                WorkerEvent::ScanFinished { snapshot } => {
                    self.scanned_total = snapshot.used_bytes;
                    self.snapshot = *snapshot;
                    self.is_scanning = false;
                    self.status_path.clear();
                    // `--clear` only preselects the category; deleting still needs the user's confirm.
                    if let Some(ClearScope::Single(cat)) = self.pending_auto_clear.take() {
                        if self.is_cat_clearable(cat) {
                            self.pinned_cat = Some(cat);
                        }
                    }
                }
                WorkerEvent::ClearProgress {
                    active_cat,
                    current_path,
                    bytes_freed,
                    freed_by_cat,
                } => {
                    self.status_path = current_path;
                    self.clearing_active_cat = Some(active_cat);
                    self.reported_freed = bytes_freed;
                    self.snapshot.used_bytes =
                        self.clearing_initial_used.saturating_sub(bytes_freed);
                    for i in 0..9 {
                        self.snapshot.categories[i].bytes =
                            self.clearing_initial_cats[i].saturating_sub(freed_by_cat[i]);
                    }
                }
                WorkerEvent::ClearFinished {
                    bytes_freed,
                    bytes_recycled,
                    partial,
                    snapshot,
                    registry_cleared,
                    dism_cleaned,
                } => {
                    // Keep the cleaning controls active until the last LEDs have detached.
                    self.status_path.clear();
                    self.reported_freed = bytes_freed;
                    self.last_cleanup = Some(CleanupResult::new(
                        bytes_freed,
                        bytes_recycled,
                        registry_cleared,
                        dism_cleaned,
                        partial,
                    ));
                    self.trash_protected |= bytes_recycled > 0;
                    self.snapshot = *snapshot;
                }
            }
        }
    }

    fn current_target_bytes(&self) -> [u64; 9] {
        if self.is_scanning {
            self.scanning_bytes
        } else {
            std::array::from_fn(|i| self.snapshot.categories[i].bytes)
        }
    }

    pub fn hovered_category(&self) -> Option<Category> {
        if self.is_scanning || self.clearing.is_some() {
            None
        } else {
            self.hovered_bar.or(self.hovered_legend)
        }
    }

    pub fn active_focus(&self) -> Option<Category> {
        self.hovered_category().or(self.pinned_cat)
    }

    pub fn is_cat_clearable(&self, cat: Category) -> bool {
        let stats = &self.snapshot.categories[cat.index()];
        match cat {
            Category::SystemData | Category::Apps => false,
            Category::Trash => {
                !self.trash_protected && self.snapshot.groups.contains_key(&CleanGroup::Trash)
            }
            Category::Caches if stats.registry_count > 0 => true,
            Category::Installers if self.snapshot.groups.contains_key(&CleanGroup::Windows) => true,
            _ => stats.clearable_bytes >= CLEAR_CACHE_THRESHOLD,
        }
    }

    pub fn category_needs_admin(&self, category: Category) -> bool {
        self.deep_mode
            && !self.is_elevated
            && self
                .snapshot
                .groups
                .iter()
                .any(|(group, stats)| group.category() == category && stats.requires_admin)
    }

    pub fn clearable_all_summary(&self) -> (u64, usize, u64) {
        let mut total = 0u64;
        let mut cats = 0usize;
        let mut reg_count = 0u64;
        for cat in Category::ALL {
            if self.is_cat_clearable(cat) {
                let b = if cat == Category::Trash {
                    self.snapshot.categories[cat.index()].bytes
                } else {
                    self.snapshot.categories[cat.index()].clearable_bytes
                };
                total = total.saturating_add(b);
                if cat == Category::Caches {
                    reg_count = self.snapshot.categories[cat.index()].registry_count;
                }
                cats += 1;
            }
        }
        (total, cats, reg_count)
    }

    pub fn clearing_bar_cat(&self) -> Option<Category> {
        self.bar.dissolving_category().or(self.clearing_active_cat)
    }

    /// Sync a manual deletion performed inside Storage Explorer onto the main
    /// snapshot and prime the LED matrix dissolve animation for return.
    pub fn apply_explorer_cleanup(&mut self, cleanup: explorer::ExplorerCleanup) {
        let removed_total = cleanup.bytes_freed.saturating_add(cleanup.bytes_recycled);
        if removed_total == 0 {
            return;
        }
        let cat = cleanup.category.unwrap_or(Category::Documents);
        if self.clearing.is_none() {
            let initial: [u64; 9] = std::array::from_fn(|i| self.snapshot.categories[i].bytes);
            self.clearing_initial_cats = initial;
            self.clearing_initial_used = self.snapshot.used_bytes;
            self.reported_freed = 0;
            self.bar.begin_cleanup(initial);
        }
        let cat_stats = &mut self.snapshot.categories[cat.index()];
        cat_stats.bytes = cat_stats.bytes.saturating_sub(removed_total);
        if cleanup.bytes_freed > 0 {
            self.snapshot.used_bytes = self.snapshot.used_bytes.saturating_sub(cleanup.bytes_freed);
            self.snapshot.free_bytes = self.snapshot.free_bytes.saturating_add(cleanup.bytes_freed);
            self.reported_freed = self.reported_freed.saturating_add(cleanup.bytes_freed);
        }
        if cleanup.bytes_recycled > 0 {
            let trash = &mut self.snapshot.categories[Category::Trash.index()];
            trash.bytes = trash.bytes.saturating_add(cleanup.bytes_recycled);
            self.trash_protected = true;
        }

        let deleted_keys: Vec<String> = cleanup
            .deleted_paths
            .iter()
            .map(|p| normalize_key(p))
            .collect();
        let is_covered = |key: &str| {
            deleted_keys.iter().any(|del| {
                key == del
                    || (key.len() > del.len()
                        && key.as_bytes()[del.len()] == b'\\'
                        && key.starts_with(del.as_str()))
            })
        };
        for roots in &mut self.snapshot.category_roots {
            roots.retain_mut(|root| {
                let rk = normalize_key(&root.path);
                if is_covered(&rk) {
                    return false;
                }
                let contains_deleted = deleted_keys.iter().any(|del| {
                    del.len() > rk.len()
                        && del.as_bytes()[rk.len()] == b'\\'
                        && del.starts_with(rk.as_str())
                });
                if contains_deleted {
                    root.bytes = root.bytes.saturating_sub(removed_total);
                }
                root.bytes > 0
            });
        }
        self.snapshot.retain_targets(|_, item| {
            !item
                .target
                .path()
                .is_some_and(|p| is_covered(&normalize_key(p)))
        });

        self.clearing = Some("Clearing selected items");
        self.clearing_active_cat = Some(cat);
        self.last_cleanup = Some(CleanupResult::new(
            self.reported_freed,
            cleanup.bytes_recycled,
            0,
            false,
            false,
        ));
    }
}

impl Storage {
    pub fn animate(
        &mut self,
        dt: f32,
        tabs: super::motion::CategoryFrame,
        pause_cleanup: bool,
    ) -> (f64, bool) {
        let mut ui_animating = false;
        if self.is_scanning {
            self.rescan_spin_vel = 5.8;
            self.rescan_angle =
                (self.rescan_angle + dt * self.rescan_spin_vel) % std::f32::consts::TAU;
            ui_animating = true;
        } else if self.rescan_spin_vel > 0.05 {
            self.rescan_angle =
                (self.rescan_angle + dt * self.rescan_spin_vel) % std::f32::consts::TAU;
            self.rescan_spin_vel *= (-7.0 * dt).exp();
            ui_animating = true;
        }

        let target_bytes = self.current_target_bytes();
        if self.clearing.is_some() && !pause_cleanup {
            self.bar
                .animate_cleanup(&target_bytes, self.snapshot.total_bytes, dt);
            if self.last_cleanup.is_some() && self.bar.dissolving_category().is_none() {
                self.clearing = None;
                self.clearing_active_cat = None;
            }
        }
        let freed = if self.clearing.is_some() {
            // Moving files to Trash releases LEDs in their source category
            // but cannot increase the disk-space counter.
            self.bar
                .released_bytes(&self.clearing_initial_cats)
                .min(self.reported_freed as f64)
        } else {
            0.0
        };
        let target_used = if self.is_scanning {
            self.scanned_total as f64
        } else if self.clearing.is_some() {
            (self.clearing_initial_used as f64 - freed).max(0.0)
        } else {
            self.snapshot.used_bytes as f64
        };
        let target_free = self.snapshot.free_bytes as f64;
        let num_rate = 1.0 - (-11.0 * dt).exp() as f64;
        if (target_used - self.display_used_f).abs() > 500_000.0 {
            self.display_used_f += (target_used - self.display_used_f) * num_rate;
            ui_animating = true;
        } else {
            self.display_used_f = target_used;
        }
        if (target_free - self.display_free_f).abs() > 500_000.0 {
            self.display_free_f += (target_free - self.display_free_f) * num_rate;
            ui_animating = true;
        } else {
            self.display_free_f = target_free;
        }
        let bar_target = if self.clearing.is_some() && pause_cleanup {
            self.clearing_initial_cats
        } else {
            target_bytes
        };
        let bar_animating = self.bar.step_animations(
            &bar_target,
            tabs.highlight,
            tabs.zoom,
            self.is_scanning,
            dt,
        );
        (freed, ui_animating || bar_animating)
    }

    pub fn category_clear_copy(&self, cat: Category) -> (String, &'static str) {
        let stats = &self.snapshot.categories[cat.index()];
        let size = format_gb(stats.clearable_bytes);
        let groups = &self.snapshot.groups;
        match cat {
            Category::Caches if stats.registry_count > 0 => {
                let entries = format_count(stats.registry_count);
                if stats.clearable_bytes > 0 {
                    (
                        format!("{size} of caches and {entries} registry entries to review."),
                        "Review caches",
                    )
                } else {
                    (
                        format!("{entries} registry entries to review."),
                        "Review registry",
                    )
                }
            }
            Category::Caches => (
                format!("Caches and temporary files use {size}."),
                "Review caches",
            ),
            Category::SocialBrowser => (
                format!("Browser and social app caches use {size}."),
                "Review caches",
            ),
            Category::Installers if groups.contains_key(&CleanGroup::Downloads) => (
                format!("{size} to review, including installers in Downloads."),
                "Review installers",
            ),
            Category::Installers if groups.contains_key(&CleanGroup::Windows) => {
                if stats.clearable_bytes > 0 {
                    (
                        format!("{size} of updates and old Windows components to review."),
                        "Review updates",
                    )
                } else {
                    (
                        "Old Windows components can be cleaned with DISM.".into(),
                        "Review WinSxS",
                    )
                }
            }
            Category::Installers => (format!("Update packages use {size}."), "Review updates"),
            Category::Developer => (
                format!("Developer caches and build folders use {size}."),
                "Review folders",
            ),
            Category::Media | Category::Documents
                if groups.contains_key(&CleanGroup::Duplicates(cat)) =>
            {
                if groups.contains_key(&CleanGroup::Files(cat)) {
                    (
                        format!("{size} of media caches and duplicates to review."),
                        "Review media",
                    )
                } else {
                    (
                        format!("{size} of duplicate files can move to Trash."),
                        "Review duplicates",
                    )
                }
            }
            Category::Media => (format!("Media app caches use {size}."), "Review media"),
            Category::Trash => (format!("The Recycle Bin holds {size}."), "Review Trash"),
            _ => (format!("{size} to review."), "Review"),
        }
    }
}
