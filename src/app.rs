use crate::bar::StorageBarState;
use crate::icons::{
    draw_category_icon, draw_check_icon, draw_close_icon, draw_open_arrow_icon, draw_rescan_icon,
    draw_spinner,
};
use crate::model::{
    format_capacity, format_count, format_gb, Category, CategoryStats, CleanItem, CleanTarget,
    DiskSnapshot, WorkerEvent, CLEAR_CACHE_THRESHOLD,
};
use crate::scanner::{
    is_process_elevated, list_fixed_drives, relaunch_as_admin, spawn_clear_selected, spawn_scan,
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Stroke, pos2,
    vec2,
};
use std::collections::HashSet;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassLongPtrW, GetClientRect, SetClassLongPtrW, CS_DROPSHADOW, GCL_STYLE,
};

pub const CARD_W: f32 = 728.0;
pub const CARD_H: f32 = 412.0;
const CARD_RADIUS: f32 = 16.0;
const PAD_X: f32 = 28.0;
const DWMWCP_ROUND: u32 = 2;

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn reg_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn sub_bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("sub_bold".into()))
}

pub fn apply_native_rounded_frame(hwnd: HWND, radius_logical: f32, ppp: f32) -> (i32, i32) {
    if hwnd.is_null() {
        return (0, 0);
    }
    unsafe {
        let style = GetClassLongPtrW(hwnd, GCL_STYLE);
        if (style & CS_DROPSHADOW as usize) == 0 {
            SetClassLongPtrW(hwnd, GCL_STYLE, (style | CS_DROPSHADOW as usize) as isize);
        }

        let pref: u32 = DWMWCP_ROUND;
        let hr = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&pref as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        if hr == 0 {
            let margins = MARGINS {
                cxLeftWidth: 1,
                cxRightWidth: 1,
                cyTopHeight: 1,
                cyBottomHeight: 1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }

        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetClientRect(hwnd, &mut rc) != 0 && rc.right > 0 && rc.bottom > 0 {
            if hr != 0 {
                let diam = ((radius_logical * ppp).round() as i32 * 2).max(4);
                let rgn = CreateRoundRectRgn(0, 0, rc.right + 1, rc.bottom + 1, diam, diam);
                if !rgn.is_null() {
                    SetWindowRgn(hwnd, rgn, 1);
                }
            }
            return (rc.right, rc.bottom);
        }
    }
    (0, 0)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub deep_mode: bool,
    pub drive: Option<String>,
    pub auto_clear: Option<String>,
}

pub fn parse_launch_args(args: &[String]) -> LaunchOptions {
    let mut opts = LaunchOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--deep" => opts.deep_mode = true,
            "--drive" => {
                if let Some(val) = args.get(i + 1) {
                    let trimmed = val.trim();
                    if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
                        opts.drive = Some(format!("{}:\\", &trimmed[0..1].to_ascii_uppercase()));
                    }
                    i += 1;
                }
            }
            "--clear" => {
                if let Some(val) = args.get(i + 1) {
                    let lower = val.trim().to_ascii_lowercase();
                    if matches!(
                        lower.as_str(),
                        "all"
                            | "caches"
                            | "installers"
                            | "developer"
                            | "social"
                            | "media"
                            | "documents"
                            | "trash"
                    ) {
                        opts.auto_clear = Some(lower);
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    opts
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ClearScope {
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

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SubtitleKey {
    Scanning,
    Clearing(ClearScope),
    Category(Category),
    Freed,
    Idle,
}

pub struct DopamineApp {
    hwnd: HWND,
    last_client_px: (i32, i32),
    drives: Vec<String>,
    selected_drive: String,
    deep_mode: bool,
    is_elevated: bool,
    pending_auto_clear: Option<ClearScope>,
    close_requested: bool,
    snapshot: DiskSnapshot,
    live_categories: [CategoryStats; 9],
    scanned_total: u64,
    display_used_f: f64,
    display_free_f: f64,
    is_scanning: bool,
    clearing: Option<ClearScope>,
    clearing_active_cat: Option<Category>,
    clearing_initial_used: u64,
    clearing_initial_cats: [u64; 9],
    cleared_cats_this_scan: [bool; 9],
    last_freed_bytes: Option<u64>,
    last_cleared_registry: u64,
    last_dism_cleaned: bool,
    status_path: String,
    hovered_bar: Option<Category>,
    hovered_legend: Option<Category>,
    pinned_cat: Option<Category>,
    row_hover_t: [f32; 9],
    rescan_hover_t: f32,
    deep_hover_t: f32,
    rescan_spin_vel: f32,
    sub_key: SubtitleKey,
    sub_anim: f32,
    bar: StorageBarState,
    rx: Receiver<WorkerEvent>,
    tx: mpsc::Sender<WorkerEvent>,
    worker_cancel: Arc<AtomicBool>,
    last_frame: Instant,
    rescan_angle: f32,
}

impl DopamineApp {
    pub fn new(hwnd: HWND, launch: LaunchOptions) -> Self {
        let drives = list_fixed_drives();
        let selected_drive = launch
            .drive
            .as_deref()
            .and_then(|d| drives.iter().find(|x| x.eq_ignore_ascii_case(d)).cloned())
            .or_else(|| drives.first().cloned())
            .unwrap_or_else(|| "C:\\".to_string());
        let deep_mode = launch.deep_mode;
        let is_elevated = is_process_elevated();
        let pending_auto_clear = launch.auto_clear.as_deref().and_then(parse_clear_scope);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        spawn_scan(selected_drive.clone(), deep_mode, tx.clone(), cancel.clone());

        Self {
            hwnd,
            last_client_px: (0, 0),
            drives,
            selected_drive,
            deep_mode,
            is_elevated,
            pending_auto_clear,
            close_requested: false,
            snapshot: DiskSnapshot::default(),
            live_categories: std::array::from_fn(|_| CategoryStats::default()),
            scanned_total: 0,
            display_used_f: 0.0,
            display_free_f: 0.0,
            is_scanning: true,
            clearing: None,
            clearing_active_cat: None,
            clearing_initial_used: 0,
            clearing_initial_cats: [0; 9],
            cleared_cats_this_scan: [false; 9],
            last_freed_bytes: None,
            last_cleared_registry: 0,
            last_dism_cleaned: false,
            status_path: String::new(),
            hovered_bar: None,
            hovered_legend: None,
            pinned_cat: None,
            row_hover_t: [0.0; 9],
            rescan_hover_t: 0.0,
            deep_hover_t: 0.0,
            rescan_spin_vel: 5.8,
            sub_key: SubtitleKey::Scanning,
            sub_anim: 1.0,
            bar: StorageBarState::default(),
            rx,
            tx,
            worker_cancel: cancel,
            last_frame: Instant::now(),
            rescan_angle: 0.0,
        }
    }

    fn start_rescan(&mut self) {
        if self.clearing.is_some() {
            return;
        }
        self.worker_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.worker_cancel = cancel.clone();
        self.is_scanning = true;
        self.pinned_cat = None;
        self.pending_auto_clear = None;
        self.last_freed_bytes = None;
        self.last_cleared_registry = 0;
        self.last_dism_cleaned = false;
        self.cleared_cats_this_scan = [false; 9];
        self.status_path.clear();
        self.scanned_total = 0;
        self.rescan_spin_vel = 6.2;
        self.live_categories = std::array::from_fn(|_| CategoryStats::default());
        spawn_scan(
            self.selected_drive.clone(),
            self.deep_mode,
            self.tx.clone(),
            cancel,
        );
    }

    fn switch_drive(&mut self, drive: String) {
        if self.clearing.is_some() || drive.eq_ignore_ascii_case(&self.selected_drive) {
            return;
        }
        self.selected_drive = drive;
        self.start_rescan();
    }

    fn begin_clear(&mut self, scope: ClearScope, active_cat: Category, items: Vec<CleanItem>) {
        self.worker_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.worker_cancel = cancel.clone();
        self.clearing = Some(scope);
        self.clearing_active_cat = Some(active_cat);
        self.pinned_cat = None;
        self.clearing_initial_used = self.snapshot.used_bytes;
        for i in 0..9 {
            self.clearing_initial_cats[i] = self.snapshot.categories[i].bytes;
        }
        self.last_freed_bytes = None;
        self.last_cleared_registry = 0;
        self.last_dism_cleaned = false;
        self.status_path.clear();

        self.bar.trigger_clear_tail(active_cat);
        let drive = self.snapshot.drive_root.clone();
        let finished_cat = match scope {
            ClearScope::Single(c) => Some(c),
            ClearScope::All => None,
        };
        spawn_clear_selected(finished_cat, items, drive, self.tx.clone(), cancel);
    }

    fn start_clear(&mut self, category: Category) {
        if self.is_scanning || self.clearing.is_some() || category == Category::SystemData {
            return;
        }
        let mut items: Vec<CleanItem> = self
            .snapshot
            .clean_items
            .iter()
            .filter(|it| it.category == category)
            .cloned()
            .collect();

        if items.is_empty()
            && category == Category::Trash
            && self.snapshot.categories[Category::Trash.index()].bytes > 0
        {
            items.push(CleanItem {
                id: "trash:bin".to_string(),
                category: Category::Trash,
                bytes: self.snapshot.categories[Category::Trash.index()].bytes,
                requires_admin: false,
                target: CleanTarget::RecycleBin,
            });
        }
        if items.is_empty() {
            return;
        }
        let scope = ClearScope::Single(category);
        if self.deep_mode && !self.is_elevated && items.iter().any(|it| it.requires_admin) {
            if relaunch_as_admin(
                self.hwnd,
                &self.selected_drive,
                Some(clear_scope_arg(scope)),
            ) {
                self.close_requested = true;
            }
            return;
        }
        self.begin_clear(scope, category, items);
    }

    fn start_clear_all(&mut self) {
        if self.is_scanning || self.clearing.is_some() {
            return;
        }
        let mut items: Vec<CleanItem> = self
            .snapshot
            .clean_items
            .iter()
            .filter(|it| self.is_cat_clearable(it.category))
            .cloned()
            .collect();

        let has_recycle = items
            .iter()
            .any(|it| matches!(it.target, CleanTarget::RecycleBin));
        if !has_recycle && self.is_cat_clearable(Category::Trash) {
            items.push(CleanItem {
                id: "trash:bin".to_string(),
                category: Category::Trash,
                bytes: self.snapshot.categories[Category::Trash.index()].bytes,
                requires_admin: false,
                target: CleanTarget::RecycleBin,
            });
        }
        let Some(first_cat) = items.first().map(|it| it.category) else {
            return;
        };
        if self.deep_mode && !self.is_elevated && items.iter().any(|it| it.requires_admin) {
            if relaunch_as_admin(
                self.hwnd,
                &self.selected_drive,
                Some(clear_scope_arg(ClearScope::All)),
            ) {
                self.close_requested = true;
            }
            return;
        }
        self.begin_clear(ClearScope::All, first_cat, items);
    }

    fn drain_events(&mut self) {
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
                    categories,
                    scanned_total,
                } => {
                    self.status_path = current_path;
                    self.live_categories = categories;
                    self.scanned_total = scanned_total;
                }
                WorkerEvent::ScanFinished { snapshot } => {
                    self.live_categories = snapshot.categories.clone();
                    self.scanned_total = snapshot.used_bytes;
                    self.snapshot = snapshot;
                    self.is_scanning = false;
                    self.status_path.clear();
                    if let Some(scope) = self.pending_auto_clear.take() {
                        if self.is_elevated || !self.scope_needs_admin(scope) {
                            match scope {
                                ClearScope::All => self.start_clear_all(),
                                ClearScope::Single(cat) => self.start_clear(cat),
                            }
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
                    self.snapshot.used_bytes =
                        self.clearing_initial_used.saturating_sub(bytes_freed);
                    self.bar.trigger_clear_tail(active_cat);
                    for i in 0..9 {
                        self.snapshot.categories[i].bytes =
                            self.clearing_initial_cats[i].saturating_sub(freed_by_cat[i]);
                    }
                    self.live_categories = self.snapshot.categories.clone();
                }
                WorkerEvent::ClearFinished {
                    category,
                    bytes_freed,
                    freed_by_cat,
                    cleared_item_ids,
                    remaining_items,
                    registry_cleared,
                    dism_cleaned,
                    disk_used,
                    disk_free,
                } => {
                    self.clearing = None;
                    self.clearing_active_cat = None;
                    self.status_path.clear();
                    self.last_freed_bytes = Some(bytes_freed);
                    self.last_cleared_registry = registry_cleared;
                    self.last_dism_cleaned = dism_cleaned;
                    if let Some(cat) = category {
                        self.cleared_cats_this_scan[cat.index()] = true;
                    } else {
                        for c in Category::ALL {
                            if self.is_cat_clearable(c) {
                                self.cleared_cats_this_scan[c.index()] = true;
                            }
                        }
                    }

                    if disk_used > 0 {
                        self.snapshot.used_bytes = disk_used;
                        self.snapshot.free_bytes = disk_free;
                    } else {
                        self.snapshot.used_bytes =
                            self.clearing_initial_used.saturating_sub(bytes_freed);
                        self.snapshot.free_bytes =
                            self.snapshot.free_bytes.saturating_add(bytes_freed);
                    }
                    for i in 0..9 {
                        self.snapshot.categories[i].bytes =
                            self.clearing_initial_cats[i].saturating_sub(freed_by_cat[i]);
                        if freed_by_cat[i] > 0 {
                            self.bar.trigger_clear_tail(Category::ALL[i]);
                        }
                    }
                    self.snapshot.categories[Category::Trash.index()].file_count = remaining_items;

                    if !cleared_item_ids.is_empty() {
                        let removed: HashSet<String> = cleared_item_ids.into_iter().collect();
                        self.snapshot
                            .clean_items
                            .retain(|it| !removed.contains(&it.id));
                    }

                    for i in 0..9 {
                        let cat = Category::ALL[i];
                        let rem: u64 = self
                            .snapshot
                            .clean_items
                            .iter()
                            .filter(|it| it.category == cat)
                            .map(|it| it.bytes)
                            .sum();
                        self.snapshot.categories[i].clearable_bytes = rem;
                    }
                    self.snapshot.categories[Category::Caches.index()].registry_count = self
                        .snapshot
                        .clean_items
                        .iter()
                        .filter(|it| {
                            matches!(
                                it.target,
                                CleanTarget::RegistryValue { .. }
                                    | CleanTarget::RegistrySubkey { .. }
                            )
                        })
                        .count() as u64;
                    self.snapshot.has_dism_cleanup = self
                        .snapshot
                        .clean_items
                        .iter()
                        .any(|it| matches!(it.target, CleanTarget::DismComponentCleanup));
                    self.live_categories = self.snapshot.categories.clone();
                }
            }
        }
    }

    fn current_target_bytes(&self) -> [u64; 9] {
        let mut arr = [0u64; 9];
        for i in 0..9 {
            arr[i] = self.live_categories[i].bytes;
        }
        arr
    }

    fn active_focus(&self) -> Option<Category> {
        if self.is_scanning || self.clearing.is_some() {
            None
        } else {
            self.hovered_bar.or(self.hovered_legend).or(self.pinned_cat)
        }
    }

    fn is_cat_clearable(&self, cat: Category) -> bool {
        if self.cleared_cats_this_scan[cat.index()] || cat == Category::SystemData || cat == Category::Apps {
            return false;
        }
        let cb = self.snapshot.categories[cat.index()].clearable_bytes;
        if cat == Category::Trash {
            self.snapshot.categories[cat.index()].bytes > 0
        } else if cat == Category::Caches {
            cb >= CLEAR_CACHE_THRESHOLD || self.snapshot.categories[cat.index()].registry_count > 0
        } else if cat == Category::Installers {
            cb >= CLEAR_CACHE_THRESHOLD || (self.deep_mode && self.snapshot.has_dism_cleanup)
        } else {
            cb >= CLEAR_CACHE_THRESHOLD
        }
    }

    fn scope_needs_admin(&self, scope: ClearScope) -> bool {
        if !self.deep_mode || self.is_elevated {
            return false;
        }
        match scope {
            ClearScope::All => self
                .snapshot
                .clean_items
                .iter()
                .any(|it| it.requires_admin && self.is_cat_clearable(it.category)),
            ClearScope::Single(cat) => self
                .snapshot
                .clean_items
                .iter()
                .any(|it| it.category == cat && it.requires_admin),
        }
    }

    fn clearable_all_summary(&self) -> (u64, usize, u64) {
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

    fn clearing_bar_cat(&self) -> Option<Category> {
        match self.clearing {
            Some(ClearScope::Single(c)) => Some(c),
            Some(ClearScope::All) => self.clearing_active_cat,
            None => None,
        }
    }
}

impl eframe::App for DopamineApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0x20 as f32 / 255.0, 0x22 as f32 / 255.0, 0x24 as f32 / 255.0, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.hwnd.is_null() {
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let cur_px = unsafe {
                if GetClientRect(self.hwnd, &mut rc) != 0 {
                    (rc.right, rc.bottom)
                } else {
                    (0, 0)
                }
            };
            if cur_px != (0, 0) && cur_px != self.last_client_px {
                self.last_client_px =
                    apply_native_rounded_frame(self.hwnd, CARD_RADIUS, ctx.pixels_per_point());
            }
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.pinned_cat.is_some() {
                self.pinned_cat = None;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        }

        self.drain_events();

        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;

        let mut ui_animating = false;
        if self.is_scanning {
            self.rescan_spin_vel = 5.8;
            self.rescan_angle = (self.rescan_angle + dt * self.rescan_spin_vel) % std::f32::consts::TAU;
            ui_animating = true;
        } else if self.rescan_spin_vel > 0.05 {
            self.rescan_angle = (self.rescan_angle + dt * self.rescan_spin_vel) % std::f32::consts::TAU;
            self.rescan_spin_vel *= (-7.0 * dt).exp();
            ui_animating = true;
        }

        let target_used = if self.is_scanning {
            self.scanned_total as f64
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

        let target_bytes = self.current_target_bytes();
        let active_focus = self.active_focus();
        let bar_animating = self
            .bar
            .step_animations(&target_bytes, active_focus, self.is_scanning, dt);

        let next_sub_key = if self.is_scanning {
            SubtitleKey::Scanning
        } else if let Some(c) = self.clearing {
            SubtitleKey::Clearing(c)
        } else if let Some(c) = active_focus {
            SubtitleKey::Category(c)
        } else if self.last_freed_bytes.is_some() {
            SubtitleKey::Freed
        } else {
            SubtitleKey::Idle
        };
        if next_sub_key != self.sub_key {
            self.sub_key = next_sub_key;
            self.sub_anim = 0.0;
        }
        if self.sub_anim < 1.0 {
            self.sub_anim = (self.sub_anim + dt / 0.16).min(1.0);
            ui_animating = true;
        }
        let sub_ease = 1.0 - (1.0 - self.sub_anim).powi(3);
        let sub_y_offset = (1.0 - sub_ease) * 3.0;
        let time = ctx.input(|i| i.time);

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let card = ui.max_rect();
                let painter = ui.painter();

                painter.rect_filled(
                    card,
                    CornerRadius::same(16),
                    Color32::from_rgb(0x20, 0x22, 0x24),
                );
                painter.line_segment(
                    [
                        pos2(card.left() + 16.0, card.top() + 1.0),
                        pos2(card.right() - 16.0, card.top() + 1.0),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 14)),
                );

                let footer_h = 64.0;
                let footer_rect = Rect::from_min_max(
                    pos2(card.left(), card.bottom() - footer_h),
                    card.max,
                );
                painter.rect_filled(
                    footer_rect,
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 16,
                        se: 16,
                    },
                    Color32::from_rgb(0x1C, 0x1E, 0x20),
                );
                painter.line_segment(
                    [footer_rect.left_top(), footer_rect.right_top()],
                    Stroke::new(1.0_f32, Color32::from_rgb(0x2A, 0x2D, 0x31)),
                );
                painter.rect_stroke(
                    card,
                    CornerRadius::same(16),
                    Stroke::new(1.0_f32, Color32::from_rgb(0x31, 0x34, 0x38)),
                    egui::StrokeKind::Inside,
                );

                let bg_drag = ui.interact(card, ui.id().with("card_drag"), Sense::click_and_drag());
                if bg_drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                } else if bg_drag.clicked() && self.pinned_cat.is_some() {
                    self.pinned_cat = None;
                }

                // Hover-only close button
                let close_rect = Rect::from_center_size(
                    pos2(card.right() - 16.0, card.top() + 16.0),
                    vec2(20.0, 20.0),
                );
                let card_hovered = ui
                    .input(|i| i.pointer.hover_pos())
                    .map(|p| card.contains(p))
                    .unwrap_or(false);
                let close_resp = ui.interact(close_rect, ui.id().with("close_btn"), Sense::click());
                if card_hovered || close_resp.hovered() {
                    if close_resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        painter.circle_filled(
                            close_rect.center(),
                            9.5,
                            Color32::from_rgba_unmultiplied(255, 255, 255, 18),
                        );
                    }
                    let c = if close_resp.hovered() {
                        Color32::from_rgb(0xF3, 0xF4, 0xF6)
                    } else {
                        Color32::from_rgb(0x6E, 0x71, 0x76)
                    };
                    draw_close_icon(painter, close_rect.center(), 10.5, c);
                }
                if close_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }

                // --- HEADER LINE 1 ---
                let left_x = card.left() + PAD_X;
                let right_x = card.right() - PAD_X;
                let used_text = format_gb(self.display_used_f.round().max(0.0) as u64);
                let cap_text = format!(" of {} used", format_capacity(self.snapshot.total_bytes));

                let used_galley = ui.fonts(|f| {
                    f.layout_no_wrap(used_text, bold_font(24.0), Color32::from_rgb(0xF3, 0xF4, 0xF6))
                });
                let used_w = used_galley.size().x;
                painter.galley(pos2(left_x, card.top() + 20.0), used_galley, Color32::WHITE);

                let cap_galley = ui.fonts(|f| {
                    f.layout_no_wrap(cap_text, reg_font(13.0), Color32::from_rgb(0x8C, 0x8F, 0x94))
                });
                let cap_w = cap_galley.size().x;
                painter.galley(
                    pos2(left_x + used_w + 3.0, card.top() + 30.5),
                    cap_galley,
                    Color32::WHITE,
                );

                // Clean Rescan & Deep toggle pills (top-right)
                let rescan_rect = Rect::from_min_max(
                    pos2(right_x - 94.0, card.top() + 22.0),
                    pos2(right_x - 14.0, card.top() + 48.0),
                );
                let deep_rect = Rect::from_min_max(
                    pos2(rescan_rect.left() - 78.0, card.top() + 22.0),
                    pos2(rescan_rect.left() - 8.0, card.top() + 48.0),
                );

                // Compact inline fixed-drive switcher pills (only when >1 fixed drive exists)
                if self.drives.len() > 1 {
                    let mut pill_x = left_x + used_w + 3.0 + cap_w + 14.0;
                    let pill_y = card.top() + 25.0;
                    let max_x = deep_rect.left() - 12.0;
                    let can_switch = self.clearing.is_none();
                    let drives = self.drives.clone();
                    for drv in drives {
                        if pill_x + 28.0 > max_x {
                            break;
                        }
                        let label = drv.trim_end_matches('\\');
                        let r = Rect::from_min_size(pos2(pill_x, pill_y), vec2(28.0, 20.0));
                        let resp = ui.interact(
                            r,
                            ui.id().with(("drv_pill", label)),
                            if can_switch { Sense::click() } else { Sense::hover() },
                        );
                        let is_sel = drv.eq_ignore_ascii_case(&self.selected_drive);
                        if resp.hovered() && can_switch && !is_sel {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if is_sel {
                            painter.rect_filled(
                                r,
                                CornerRadius::same(6),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                            );
                            painter.rect_stroke(
                                r,
                                CornerRadius::same(6),
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 36)),
                                egui::StrokeKind::Inside,
                            );
                        } else if resp.hovered() && can_switch {
                            painter.rect_filled(
                                r,
                                CornerRadius::same(6),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 12),
                            );
                        }
                        let col = if is_sel {
                            Color32::from_rgb(0xF3, 0xF4, 0xF6)
                        } else if resp.hovered() && can_switch {
                            Color32::from_rgb(0xB8, 0xBC, 0xC2)
                        } else {
                            Color32::from_rgb(0x7C, 0x80, 0x87)
                        };
                        painter.text(r.center(), Align2::CENTER_CENTER, label, bold_font(11.0), col);
                        if resp.clicked() && can_switch && !is_sel {
                            self.switch_drive(drv);
                        }
                        pill_x += 32.0;
                    }
                }
                let deep_enabled = self.clearing.is_none();
                let deep_resp = ui.interact(
                    deep_rect,
                    ui.id().with("deep_mode_btn"),
                    if deep_enabled { Sense::click() } else { Sense::hover() },
                );
                let target_dh = if deep_enabled && deep_resp.hovered() { 1.0 } else { 0.0 };
                let d_diff = target_dh - self.deep_hover_t;
                if d_diff.abs() > 0.01 {
                    self.deep_hover_t += d_diff * (1.0 - (-16.0 * dt).exp());
                    ui_animating = true;
                } else {
                    self.deep_hover_t = target_dh;
                }
                if deep_resp.hovered() && deep_enabled {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if self.deep_mode {
                    painter.rect_filled(
                        deep_rect,
                        CornerRadius::same(8),
                        Color32::from_rgba_unmultiplied(0xF5, 0x9E, 0x0B, (34.0 + 10.0 * self.deep_hover_t) as u8),
                    );
                    painter.rect_stroke(
                        deep_rect,
                        CornerRadius::same(8),
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0xF5, 0x9E, 0x0B, 140)),
                        egui::StrokeKind::Inside,
                    );
                } else if self.deep_hover_t > 0.01 {
                    painter.rect_filled(
                        deep_rect,
                        CornerRadius::same(8),
                        Color32::from_rgba_unmultiplied(255, 255, 255, (14.0 * self.deep_hover_t) as u8),
                    );
                }
                let dot_col = if self.deep_mode {
                    if self.is_elevated {
                        Color32::from_rgb(0x4A, 0xDE, 0x80)
                    } else {
                        Color32::from_rgb(0xF5, 0x9E, 0x0B)
                    }
                } else if deep_resp.hovered() && deep_enabled {
                    Color32::from_rgb(0xB8, 0xBC, 0xC2)
                } else {
                    Color32::from_rgb(0x7C, 0x80, 0x87)
                };
                painter.circle_filled(pos2(deep_rect.left() + 13.0, deep_rect.center().y), 3.2, dot_col);
                let deep_text_col = if !deep_enabled {
                    Color32::from_rgb(0x52, 0x55, 0x5A)
                } else if self.deep_mode {
                    Color32::from_rgb(0xFE, 0xF3, 0xC7)
                } else if deep_resp.hovered() {
                    Color32::from_rgb(0xF3, 0xF4, 0xF6)
                } else {
                    Color32::from_rgb(0x9A, 0x9D, 0xA2)
                };
                painter.text(
                    pos2(deep_rect.right() - 10.0, deep_rect.center().y),
                    Align2::RIGHT_CENTER,
                    "Deep",
                    bold_font(12.2),
                    deep_text_col,
                );
                if deep_resp.clicked() && deep_enabled {
                    self.deep_mode = !self.deep_mode;
                    self.start_rescan();
                }

                let rescan_enabled = self.clearing.is_none();
                let rescan_resp = ui.interact(
                    rescan_rect,
                    ui.id().with("rescan_btn"),
                    if rescan_enabled { Sense::click() } else { Sense::hover() },
                );
                let target_rh = if rescan_enabled && rescan_resp.hovered() { 1.0 } else { 0.0 };
                let r_diff = target_rh - self.rescan_hover_t;
                if r_diff.abs() > 0.01 {
                    self.rescan_hover_t += r_diff * (1.0 - (-16.0 * dt).exp());
                    ui_animating = true;
                } else {
                    self.rescan_hover_t = target_rh;
                }
                if self.rescan_hover_t > 0.01 {
                    painter.rect_filled(
                        rescan_rect,
                        CornerRadius::same(8),
                        Color32::from_rgba_unmultiplied(255, 255, 255, (14.0 * self.rescan_hover_t) as u8),
                    );
                }
                let rescan_col = if !rescan_enabled {
                    Color32::from_rgb(0x52, 0x55, 0x5A)
                } else if rescan_resp.hovered() {
                    Color32::from_rgb(0xF3, 0xF4, 0xF6)
                } else {
                    Color32::from_rgb(0x9A, 0x9D, 0xA2)
                };
                if rescan_resp.hovered() && rescan_enabled {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                draw_rescan_icon(
                    painter,
                    pos2(rescan_rect.left() + 14.0, rescan_rect.center().y),
                    12.5,
                    rescan_col,
                    self.rescan_angle,
                );
                painter.text(
                    pos2(rescan_rect.right() - 10.0, rescan_rect.center().y),
                    Align2::RIGHT_CENTER,
                    "Rescan",
                    bold_font(12.2),
                    rescan_col,
                );
                if rescan_resp.clicked() && rescan_enabled {
                    self.start_rescan();
                }

                // --- HEADER LINE 2: Contextual Subtitle ---
                let sub_y = card.top() + 56.0 + sub_y_offset;
                let max_sub_x = right_x;
                if self.is_scanning {
                    self.paint_two_tone_subtitle(
                        ui,
                        pos2(left_x, sub_y),
                        max_sub_x,
                        if self.deep_mode { "Deep scanning" } else { "Calculating" },
                        &self.status_path,
                        sub_ease,
                    );
                } else if let Some(scope) = self.clearing {
                    let lead = match scope {
                        ClearScope::All if self.deep_mode => "Deep cleaning",
                        ClearScope::All => "Clearing all junk",
                        ClearScope::Single(Category::Caches) => "Clearing caches",
                        ClearScope::Single(Category::SocialBrowser) => "Clearing browser caches",
                        ClearScope::Single(Category::Installers) => "Clearing installers",
                        ClearScope::Single(Category::Developer) => "Clearing dev caches",
                        ClearScope::Single(Category::Media) => "Clearing media caches",
                        ClearScope::Single(Category::Documents) => "Clearing duplicates",
                        ClearScope::Single(Category::Trash) => "Emptying the Trash",
                        ClearScope::Single(_) => "Cleaning",
                    };
                    self.paint_two_tone_subtitle(
                        ui,
                        pos2(left_x, sub_y),
                        max_sub_x,
                        lead,
                        &self.status_path,
                        sub_ease,
                    );
                } else if let Some(cat) = active_focus {
                    let stats = &self.live_categories[cat.index()];
                    let sub_cy = sub_y + 7.5;
                    let icon_r = Rect::from_center_size(pos2(left_x + 7.5, sub_cy), vec2(15.0, 15.0));
                    draw_category_icon(painter, icon_r, cat, sub_ease);
                    let mut x = left_x + 22.0;

                    let name_g = ui.fonts(|f| {
                        f.layout_no_wrap(
                            cat.label().to_string(),
                            bold_font(12.5),
                            Color32::from_rgb(0xF3, 0xF4, 0xF6).gamma_multiply(sub_ease),
                        )
                    });
                    let nw = name_g.size().x;
                    painter.galley(pos2(x, sub_y), name_g, Color32::WHITE);
                    x += nw + 8.0;

                    let size_g = ui.fonts(|f| {
                        f.layout_no_wrap(
                            format_gb(stats.bytes),
                            reg_font(12.3),
                            Color32::from_rgb(0x9A, 0x9D, 0xA2).gamma_multiply(sub_ease),
                        )
                    });
                    let sw = size_g.size().x;
                    painter.galley(pos2(x, sub_y), size_g, Color32::WHITE);
                    x += sw + 9.0;

                    if cat == Category::SystemData {
                        let badge_w = paint_immutable_badge(
                            ui,
                            pos2(x, sub_cy),
                            sub_ease,
                            9.5,
                        );
                        x += badge_w + 9.0;
                    }

                    // Only Trash (single Recycle Bin) shows Open -> never show Open on multi-component groups
                    let show_open = self.pinned_cat == Some(Category::Trash);
                    let open_reserve = if show_open { 68.0 } else { 0.0 };
                    let detail = stats.detail_summary(cat);
                    let avail_w = (max_sub_x - open_reserve - x).max(20.0);
                    let clipped = fit_text_with_ellipsis(ui, &detail, reg_font(12.0), avail_w);
                    painter.text(
                        pos2(x, sub_y + 0.5),
                        Align2::LEFT_TOP,
                        clipped,
                        reg_font(12.0),
                        Color32::from_rgb(0x78, 0x7B, 0x81).gamma_multiply(sub_ease),
                    );

                    if show_open {
                        let open_rect = Rect::from_min_size(
                            pos2(right_x - 62.0, sub_cy - 10.5),
                            vec2(62.0, 21.0),
                        );
                        let open_resp = ui.interact(open_rect, ui.id().with("open_trash_btn"), Sense::click());
                        let bg_a = if open_resp.hovered() { 34 } else { 18 };
                        if open_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        painter.rect_filled(
                            open_rect,
                            CornerRadius::same(6),
                            Color32::from_rgba_unmultiplied(255, 255, 255, bg_a),
                        );
                        let open_col = if open_resp.hovered() {
                            Color32::from_rgb(0xF3, 0xF4, 0xF6)
                        } else {
                            Color32::from_rgb(0xB8, 0xBC, 0xC2)
                        };
                        painter.text(
                            pos2(open_rect.left() + 9.0, open_rect.center().y),
                            Align2::LEFT_CENTER,
                            "Open",
                            bold_font(11.0),
                            open_col,
                        );
                        draw_open_arrow_icon(
                            painter,
                            pos2(open_rect.right() - 11.5, open_rect.center().y),
                            9.5,
                            open_col,
                        );
                        if open_resp.clicked() {
                            let _ = Command::new("explorer.exe")
                                .arg("shell:RecycleBinFolder")
                                .spawn();
                        }
                    }
                } else if let Some(freed) = self.last_freed_bytes {
                    draw_check_icon(
                        painter,
                        pos2(left_x + 7.0, sub_y + 7.5),
                        13.0,
                        Color32::from_rgb(0x4A, 0xDE, 0x80).gamma_multiply(sub_ease),
                    );
                    let freed_text = match (freed > 0, self.last_cleared_registry > 0, self.last_dism_cleaned) {
                        (true, true, true) => format!(
                            "Freed {}, {} registry & WinSxS.",
                            format_gb(freed),
                            format_count(self.last_cleared_registry)
                        ),
                        (true, true, false) => format!(
                            "Freed {} & {} registry entries.",
                            format_gb(freed),
                            format_count(self.last_cleared_registry)
                        ),
                        (true, false, true) => format!("Freed {} & WinSxS.", format_gb(freed)),
                        (false, true, true) => format!(
                            "Cleaned {} registry & WinSxS.",
                            format_count(self.last_cleared_registry)
                        ),
                        (false, true, false) => format!(
                            "Cleaned {} registry entries.",
                            format_count(self.last_cleared_registry)
                        ),
                        (false, false, true) => "Cleaned WinSxS component store.".to_string(),
                        _ => format!("Freed {}.", format_gb(freed)),
                    };
                    let freed_g = ui.fonts(|f| {
                        f.layout_no_wrap(
                            freed_text,
                            bold_font(12.5),
                            Color32::from_rgb(0xD8, 0xDA, 0xDF).gamma_multiply(sub_ease),
                        )
                    });
                    let fw = freed_g.size().x;
                    painter.galley(pos2(left_x + 20.0, sub_y), freed_g, Color32::WHITE);
                    painter.text(
                        pos2(left_x + 20.0 + fw + 7.0, sub_y),
                        Align2::LEFT_TOP,
                        format!(
                            "{} available",
                            format_gb(self.display_free_f.round().max(0.0) as u64)
                        ),
                        reg_font(12.5),
                        Color32::from_rgb(0x8C, 0x8F, 0x94).gamma_multiply(sub_ease),
                    );
                } else {
                    painter.text(
                        pos2(left_x, sub_y),
                        Align2::LEFT_TOP,
                        format!(
                            "{} available",
                            format_gb(self.display_free_f.round().max(0.0) as u64)
                        ),
                        reg_font(12.5),
                        Color32::from_rgb(0x8E, 0x91, 0x97).gamma_multiply(sub_ease),
                    );
                }

                // --- LUMINOUS OLED DOT-MATRIX BAR ---
                let bar_rect = Rect::from_min_size(
                    pos2(left_x, card.top() + 84.0),
                    vec2(CARD_W - PAD_X * 2.0, 96.0),
                );
                let (hbar, cbar) = self.bar.paint(
                    ui,
                    bar_rect,
                    self.snapshot.total_bytes,
                    self.is_scanning,
                    self.clearing_bar_cat(),
                    self.pinned_cat,
                    time,
                );
                self.hovered_bar = hbar;
                if let Some(c) = cbar {
                    if !self.is_scanning && self.clearing.is_none() {
                        self.pinned_cat = if self.pinned_cat == Some(c) { None } else { Some(c) };
                    }
                }

                // --- 3x3 UNIFIED CATEGORY LEGEND GRID ---
                let grid_top = card.top() + 204.0;
                let col_gap = 24.0;
                let col_w = ((CARD_W - PAD_X * 2.0) - col_gap * 2.0) / 3.0;
                let row_h = 38.0;
                let mut new_hovered_legend = None;

                for (idx, &cat) in Category::ALL.iter().enumerate() {
                    let row = idx / 3;
                    let col = idx % 3;
                    let x = left_x + col as f32 * (col_w + col_gap);
                    let y = grid_top + row as f32 * row_h;
                    let pill_r =
                        Rect::from_min_size(pos2(x - 8.0, y + 3.0), vec2(col_w + 16.0, 30.0));

                    let resp = ui.interact(pill_r, ui.id().with(("legend", idx)), Sense::click());
                    let interactive = !self.is_scanning && self.clearing.is_none();
                    if resp.hovered() && interactive {
                        new_hovered_legend = Some(cat);
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() && interactive {
                        self.pinned_cat = if self.pinned_cat == Some(cat) {
                            None
                        } else {
                            Some(cat)
                        };
                    }

                    let is_pinned = self.pinned_cat == Some(cat) && interactive;
                    let is_highlighted = active_focus == Some(cat);
                    let target_row_t = if is_pinned || (interactive && is_highlighted) {
                        1.0
                    } else {
                        0.0
                    };
                    let t_diff = target_row_t - self.row_hover_t[idx];
                    if t_diff.abs() > 0.01 {
                        self.row_hover_t[idx] += t_diff * (1.0 - (-16.0 * dt).exp());
                        ui_animating = true;
                    } else {
                        self.row_hover_t[idx] = target_row_t;
                    }

                    if self.row_hover_t[idx] > 0.01 {
                        let fill_a = (15.0 * self.row_hover_t[idx]) as u8;
                        painter.rect_filled(
                            pill_r,
                            CornerRadius::same(8),
                            Color32::from_rgba_unmultiplied(255, 255, 255, fill_a),
                        );
                        if is_pinned {
                            painter.rect_stroke(
                                pill_r,
                                CornerRadius::same(8),
                                Stroke::new(1.0_f32, cat.color().gamma_multiply(0.55)),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }

                    let focus = self.bar.seg_focus[idx];
                    let icon_r =
                        Rect::from_min_size(pos2(x, pill_r.center().y - 7.5), vec2(15.0, 15.0));
                    draw_category_icon(painter, icon_r, cat, focus);

                    let name_col = if is_highlighted {
                        Color32::from_rgb(0xF3, 0xF4, 0xF6)
                    } else {
                        Color32::from_rgb(0xD0, 0xD2, 0xD6).gamma_multiply(focus)
                    };
                    let size_col = if is_highlighted {
                        Color32::from_rgb(0xE5, 0xE7, 0xEB)
                    } else {
                        Color32::from_rgb(0x8C, 0x8F, 0x94).gamma_multiply(focus)
                    };

                    let name_g = ui.fonts(|f| {
                        f.layout_no_wrap(cat.label().to_string(), bold_font(12.2), name_col)
                    });
                    let name_w = name_g.size().x;
                    painter.galley(
                        pos2(x + 22.0, pill_r.center().y - name_g.size().y * 0.5),
                        name_g,
                        Color32::WHITE,
                    );

                    let size_str = format_gb(self.bar.display_bytes[idx].round().max(0.0) as u64);
                    let size_font = if is_highlighted {
                        bold_font(12.0)
                    } else {
                        reg_font(12.0)
                    };
                    let size_g = ui.fonts(|f| f.layout_no_wrap(size_str, size_font, size_col));
                    let size_w = size_g.size().x;
                    painter.galley(
                        pos2(x + col_w - size_w, pill_r.center().y - size_g.size().y * 0.5),
                        size_g,
                        Color32::WHITE,
                    );

                    if cat == Category::SystemData {
                        let gap = (x + col_w - size_w) - (x + 22.0 + name_w);
                        if gap >= 56.0 {
                            paint_immutable_badge(
                                ui,
                                pos2(x + 22.0 + name_w + 6.0, pill_r.center().y),
                                focus,
                                8.8,
                            );
                        }
                    }
                }
                self.hovered_legend = new_hovered_legend;

                // --- CLEAN SINGLE-LINE FOOTER ACTION BAR ---
                let fy = footer_rect.center().y;
                if self.is_scanning {
                    draw_spinner(
                        painter,
                        pos2(left_x + 8.0, fy),
                        14.0,
                        time,
                        Color32::from_rgb(0x9A, 0x9D, 0xA2),
                    );
                    painter.text(
                        pos2(left_x + 24.0, fy),
                        Align2::LEFT_CENTER,
                        "Looking for things you can clear",
                        sub_bold_font(12.4),
                        Color32::from_rgb(0x8E, 0x91, 0x97),
                    );
                } else if let Some(scope) = self.clearing {
                    match scope {
                        ClearScope::All => {
                            let msg = if self.deep_mode {
                                "Deep cleaning caches, system & junk..."
                            } else {
                                "Clearing all safe caches, installers & junk..."
                            };
                            let btn_label = if self.deep_mode { "Deep clean" } else { "Clear all" };
                            let btn_w = self.measure_button_w(ui, btn_label);
                            let max_msg_w = (right_x - btn_w - 16.0 - left_x).max(60.0);
                            let clipped = fit_text_with_ellipsis(ui, msg, sub_bold_font(12.4), max_msg_w);
                            painter.text(
                                pos2(left_x, fy),
                                Align2::LEFT_CENTER,
                                clipped,
                                sub_bold_font(12.4),
                                Color32::from_rgb(0xC8, 0xCA, 0xCF),
                            );
                            self.paint_action_button(ui, ctx, right_x, fy, btn_label, false);
                        }
                        ClearScope::Single(cat) => {
                            let (msg, btn_label) = self.category_clear_copy(cat);
                            let icon_r =
                                Rect::from_center_size(pos2(left_x + 8.0, fy), vec2(15.0, 15.0));
                            draw_category_icon(painter, icon_r, cat, 1.0);
                            let btn_w = self.measure_button_w(ui, btn_label);
                            let max_msg_w = (right_x - btn_w - 16.0 - (left_x + 24.0)).max(60.0);
                            let clipped =
                                fit_text_with_ellipsis(ui, &msg, sub_bold_font(12.4), max_msg_w);
                            painter.text(
                                pos2(left_x + 24.0, fy),
                                Align2::LEFT_CENTER,
                                clipped,
                                sub_bold_font(12.4),
                                Color32::from_rgb(0xC8, 0xCA, 0xCF),
                            );
                            self.paint_action_button(ui, ctx, right_x, fy, btn_label, false);
                        }
                    }
                } else if let Some(cat) = self.pinned_cat {
                    if cat == Category::SystemData {
                        let icon_r =
                            Rect::from_center_size(pos2(left_x + 8.0, fy), vec2(15.0, 15.0));
                        draw_category_icon(painter, icon_r, Category::SystemData, 1.0);
                        painter.text(
                            pos2(left_x + 24.0, fy),
                            Align2::LEFT_CENTER,
                            "System data is immutable and protected by Windows.",
                            sub_bold_font(12.4),
                            Color32::from_rgb(0xFC, 0xA5, 0xA5),
                        );
                    } else if self.is_cat_clearable(cat) {
                        let (msg, base_label) = self.category_clear_copy(cat);
                        let btn_label = if self.scope_needs_admin(ClearScope::Single(cat)) {
                            format!("{base_label} (Admin)")
                        } else {
                            base_label.to_string()
                        };
                        let icon_r =
                            Rect::from_center_size(pos2(left_x + 8.0, fy), vec2(15.0, 15.0));
                        draw_category_icon(painter, icon_r, cat, 1.0);
                        let btn_w = self.measure_button_w(ui, &btn_label);
                        let max_msg_w = (right_x - btn_w - 16.0 - (left_x + 24.0)).max(60.0);
                        let clipped = fit_text_with_ellipsis(ui, &msg, sub_bold_font(12.4), max_msg_w);
                        painter.text(
                            pos2(left_x + 24.0, fy),
                            Align2::LEFT_CENTER,
                            clipped,
                            sub_bold_font(12.4),
                            Color32::from_rgb(0xC8, 0xCA, 0xCF),
                        );
                        if self.paint_action_button(ui, ctx, right_x, fy, &btn_label, true) {
                            self.start_clear(cat);
                        }
                    } else {
                        let icon_r =
                            Rect::from_center_size(pos2(left_x + 8.0, fy), vec2(15.0, 15.0));
                        draw_category_icon(painter, icon_r, cat, 1.0);
                        let empty_msg = match cat {
                            Category::Apps => {
                                "Installed applications cannot be bulk cleared.".to_string()
                            }
                            Category::Trash => "The Trash is already empty.".to_string(),
                            _ => format!("Nothing to clear in {} right now.", cat.label()),
                        };
                        painter.text(
                            pos2(left_x + 24.0, fy),
                            Align2::LEFT_CENTER,
                            empty_msg,
                            sub_bold_font(12.4),
                            Color32::from_rgb(0x8E, 0x91, 0x97),
                        );
                    }
                } else {
                    let (total_clearable, cat_count, reg_count) = self.clearable_all_summary();
                    let has_dism = self.deep_mode
                        && self.snapshot.has_dism_cleanup
                        && !self.cleared_cats_this_scan[Category::Installers.index()];
                    if (total_clearable > 0 && cat_count > 0) || reg_count > 0 || has_dism {
                        let (msg, btn_label) = if self.deep_mode {
                            let label = if self.scope_needs_admin(ClearScope::All) {
                                "Deep clean (Admin)"
                            } else {
                                "Deep clean"
                            };
                            let text = match (total_clearable > 0, reg_count > 0, has_dism) {
                                (true, true, true) => format!(
                                    "Deep: {}, {} registry & WinSxS ready. Logins safe.",
                                    format_gb(total_clearable),
                                    format_count(reg_count)
                                ),
                                (true, true, false) => format!(
                                    "Deep: {} & {} registry entries ready. Logins safe.",
                                    format_gb(total_clearable),
                                    format_count(reg_count)
                                ),
                                (true, false, true) => format!(
                                    "Deep: {} & WinSxS component store ready. Logins safe.",
                                    format_gb(total_clearable)
                                ),
                                (false, true, true) => format!(
                                    "Deep: {} registry & WinSxS component store ready.",
                                    format_count(reg_count)
                                ),
                                (false, false, true) => {
                                    "Deep: WinSxS component store can be cleaned safely.".to_string()
                                }
                                _ => format!(
                                    "Deep: {} across {} categories ready. Logins safe.",
                                    format_gb(total_clearable),
                                    cat_count
                                ),
                            };
                            (text, label)
                        } else if total_clearable > 0 && reg_count > 0 {
                            (
                                format!(
                                    "{} & {} registry entries can be cleared. Logins stay safe.",
                                    format_gb(total_clearable),
                                    format_count(reg_count)
                                ),
                                "Clear all",
                            )
                        } else if total_clearable == 0 && reg_count > 0 {
                            (
                                format!(
                                    "{} abandoned registry entries can be cleared safely.",
                                    format_count(reg_count)
                                ),
                                "Clean registry",
                            )
                        } else if cat_count == 1 {
                            (
                                format!(
                                    "{} can be cleared safely. Logins stay untouched.",
                                    format_gb(total_clearable)
                                ),
                                "Clear all",
                            )
                        } else {
                            (
                                format!(
                                    "{} across {} categories can be cleared. Logins stay safe.",
                                    format_gb(total_clearable),
                                    cat_count
                                ),
                                "Clear all",
                            )
                        };
                        let btn_w = self.measure_button_w(ui, btn_label);
                        let max_msg_w = (right_x - btn_w - 16.0 - left_x).max(60.0);
                        let clipped = fit_text_with_ellipsis(ui, &msg, sub_bold_font(12.4), max_msg_w);
                        painter.text(
                            pos2(left_x, fy),
                            Align2::LEFT_CENTER,
                            clipped,
                            sub_bold_font(12.4),
                            Color32::from_rgb(0xC8, 0xCA, 0xCF),
                        );
                        if self.paint_action_button(ui, ctx, right_x, fy, btn_label, true) {
                            self.start_clear_all();
                        }
                    } else {
                        painter.text(
                            pos2(left_x, fy),
                            Align2::LEFT_CENTER,
                            "Nothing else is worth clearing right now.",
                            sub_bold_font(12.4),
                            Color32::from_rgb(0x8E, 0x91, 0x97),
                        );
                    }
                }
            });

        if self.close_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if self.is_scanning
            || self.clearing.is_some()
            || bar_animating
            || ui_animating
            || self.bar.has_active_effects()
            || active_focus.is_some()
        {
            ctx.request_repaint();
        }
    }
}

impl DopamineApp {
    fn category_clear_copy(&self, cat: Category) -> (String, &'static str) {
        let cb = if cat == Category::Trash {
            self.snapshot.categories[cat.index()].bytes
        } else {
            self.snapshot.categories[cat.index()].clearable_bytes
        };
        let reg = self.snapshot.categories[cat.index()].registry_count;
        match cat {
            Category::Caches => {
                if cb >= CLEAR_CACHE_THRESHOLD && reg > 0 {
                    (
                        format!(
                            "Caches ({}) & {} abandoned registry entries can be cleared.",
                            format_gb(cb),
                            format_count(reg)
                        ),
                        "Clear caches",
                    )
                } else if reg > 0 {
                    (
                        format!(
                            "{} abandoned registry entries found. Safe to clean.",
                            format_count(reg)
                        ),
                        "Clean registry",
                    )
                } else {
                    (
                        format!("Caches are using {}. Apps rebuild them when needed.", format_gb(cb)),
                        "Clear caches",
                    )
                }
            }
            Category::SocialBrowser => (
                format!("Browser & social caches use {}. Logins stay untouched.", format_gb(cb)),
                "Clear browser caches",
            ),
            Category::Installers => {
                if self.deep_mode && self.snapshot.has_dism_cleanup {
                    if cb >= CLEAR_CACHE_THRESHOLD {
                        (
                            format!(
                                "Installers ({}) & WinSxS component store can be cleaned.",
                                format_gb(cb)
                            ),
                            "Clear installers",
                        )
                    } else {
                        (
                            "WinSxS component store can be cleaned safely.".to_string(),
                            "Clean WinSxS",
                        )
                    }
                } else {
                    (
                        format!("Installers & app updaters use {}. Safe to remove.", format_gb(cb)),
                        "Clear installers",
                    )
                }
            }
            Category::Developer => (
                format!("Dev caches & build artifacts use {}.", format_gb(cb)),
                "Clear dev caches",
            ),
            Category::Media => (
                format!("Media & app caches use {}. Apps rebuild them.", format_gb(cb)),
                "Clear media caches",
            ),
            Category::Documents => (
                format!("{} of duplicate files found. Originals stay safe.", format_gb(cb)),
                "Clear duplicates",
            ),
            Category::Trash => (
                format!("The Trash is holding {} of deleted items.", format_gb(cb)),
                "Empty Trash",
            ),
            _ => (String::new(), "Clean"),
        }
    }

    fn paint_two_tone_subtitle(
        &self,
        ui: &egui::Ui,
        pos: Pos2,
        max_x: f32,
        lead: &str,
        detail: &str,
        alpha: f32,
    ) {
        let painter = ui.painter();
        let lead_g = ui.fonts(|f| {
            f.layout_no_wrap(
                lead.to_string(),
                bold_font(12.5),
                Color32::from_rgb(0xC8, 0xCA, 0xCF).gamma_multiply(alpha),
            )
        });
        let lw = lead_g.size().x;
        painter.galley(pos, lead_g, Color32::WHITE);

        if !detail.is_empty() {
            let x = pos.x + lw + 9.0;
            let avail = (max_x - x).max(20.0);
            let clipped = fit_text_with_ellipsis(ui, detail, reg_font(12.2), avail);
            painter.text(
                pos2(x, pos.y + 0.3),
                Align2::LEFT_TOP,
                clipped,
                reg_font(12.2),
                Color32::from_rgb(0x6E, 0x71, 0x76).gamma_multiply(alpha),
            );
        }
    }

    fn measure_button_w(&self, ui: &egui::Ui, label: &str) -> f32 {
        let g = ui.fonts(|f| f.layout_no_wrap(label.to_string(), bold_font(12.2), Color32::WHITE));
        g.size().x + 30.0
    }

    fn paint_action_button(
        &self,
        ui: &egui::Ui,
        ctx: &egui::Context,
        right_x: f32,
        center_y: f32,
        label: &str,
        enabled: bool,
    ) -> bool {
        let btn_w = self.measure_button_w(ui, label);
        let btn_rect = Rect::from_min_size(
            pos2(right_x - btn_w, center_y - 16.0),
            vec2(btn_w, 32.0),
        );
        let resp = ui.interact(
            btn_rect,
            ui.id().with(("footer_btn", label)),
            if enabled { Sense::click() } else { Sense::hover() },
        );
        let alpha = if enabled { 1.0 } else { 0.45 };
        let pressed = enabled && resp.is_pointer_button_down_on();
        let bg = if pressed {
            Color32::from_rgb(0x24, 0x27, 0x2A)
        } else if enabled && resp.hovered() {
            Color32::from_rgb(0x36, 0x3A, 0x3E)
        } else {
            Color32::from_rgb(0x2B, 0x2E, 0x31)
        }
        .gamma_multiply(alpha);
        let border = if enabled && resp.hovered() {
            Color32::from_rgb(0x4D, 0x51, 0x57)
        } else {
            Color32::from_rgb(0x3D, 0x40, 0x45)
        }
        .gamma_multiply(alpha);
        let text_col = Color32::from_rgb(0xEA, 0xEC, 0xEE).gamma_multiply(alpha);

        if enabled && resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let painter = ui.painter();
        painter.rect_filled(btn_rect, CornerRadius::same(8), bg);
        if enabled && !pressed {
            painter.line_segment(
                [
                    pos2(btn_rect.left() + 8.0, btn_rect.top() + 1.0),
                    pos2(btn_rect.right() - 8.0, btn_rect.top() + 1.0),
                ],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 18)),
            );
        }
        painter.rect_stroke(
            btn_rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        painter.text(
            btn_rect.center() + vec2(0.0, if pressed { 0.5 } else { 0.0 }),
            Align2::CENTER_CENTER,
            label,
            bold_font(12.2),
            text_col,
        );
        enabled && resp.clicked()
    }
}

fn paint_immutable_badge(ui: &egui::Ui, left_center: Pos2, alpha: f32, font_size: f32) -> f32 {
    let text_col = Color32::from_rgb(0xFC, 0xA5, 0xA5).gamma_multiply(alpha);
    let g = ui.fonts(|f| f.layout_no_wrap("Immutable".to_string(), bold_font(font_size), text_col));
    let w = g.size().x + 8.0;
    let h = g.size().y + 3.0;
    let r = Rect::from_min_size(pos2(left_center.x, left_center.y - h * 0.5), vec2(w, h));
    let painter = ui.painter();
    painter.rect_filled(
        r,
        CornerRadius::same(4),
        Color32::from_rgba_unmultiplied(0xEF, 0x44, 0x44, (44.0 * alpha) as u8),
    );
    painter.rect_stroke(
        r,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0xEF, 0x44, 0x44, (130.0 * alpha) as u8)),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        pos2(r.left() + 4.0, r.center().y - g.size().y * 0.5),
        g,
        Color32::WHITE,
    );
    w
}

fn fit_text_with_ellipsis(ui: &egui::Ui, text: &str, font: FontId, max_width: f32) -> String {
    let full_w = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x);
    if full_w <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let candidate: String = chars[..mid].iter().collect::<String>() + "...";
        let w = ui.fonts(|f| f.layout_no_wrap(candidate, font.clone(), Color32::WHITE).size().x);
        if w <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        "...".to_string()
    } else {
        chars[..lo].iter().collect::<String>() + "..."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_launch_args_handles_deep_drive_and_clear() {
        let args: Vec<String> = vec![
            "--deep",
            "--drive",
            "d:",
            "--clear",
            "Installers",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let parsed = parse_launch_args(&args);
        assert!(parsed.deep_mode);
        assert_eq!(parsed.drive.as_deref(), Some("D:\\"));
        assert_eq!(parsed.auto_clear.as_deref(), Some("installers"));

        let bad: Vec<String> = vec!["--clear", "unknown", "--drive", "nope"]
            .into_iter()
            .map(String::from)
            .collect();
        let parsed_bad = parse_launch_args(&bad);
        assert!(!parsed_bad.deep_mode);
        assert_eq!(parsed_bad.drive, None);
        assert_eq!(parsed_bad.auto_clear, None);
    }
}
