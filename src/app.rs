mod clean_button;
mod footer;
mod motion;
mod tweak_pc;

use crate::bar::StorageBarState;
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::{
    category_color, draw_category_icon, draw_category_icon_tinted, draw_check_icon,
    draw_close_icon, draw_open_arrow_icon, draw_rescan_icon,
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
use std::sync::{Arc, LazyLock};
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
const BAR_HEIGHT: f32 = 144.0;
pub const CARD_H: f32 = 316.0 + BAR_HEIGHT;
const CARD_RADIUS: f32 = 16.0;
const PAD_X: f32 = 28.0;
const SELECTED_INK: Color32 = Color32::from_rgb(0x0A, 0x0D, 0x11);
const CARD_BG: Color32 = Color32::from_rgb(0x16, 0x16, 0x18);
const FOOTER_BG: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x1E);
const SEPARATOR: Color32 = Color32::from_rgba_premultiplied(50, 50, 53, 153);
const SECONDARY_LABEL: Color32 = Color32::from_rgba_premultiplied(141, 141, 147, 153);
const TERTIARY_LABEL: Color32 = Color32::from_rgba_premultiplied(71, 71, 74, 77);
const SYSTEM_BLUE: Color32 = Color32::from_rgb(0x0A, 0x84, 0xFF);
const SYSTEM_GREEN: Color32 = Color32::from_rgb(0x30, 0xD1, 0x58);
const SYSTEM_RED: Color32 = Color32::from_rgb(0xFF, 0x45, 0x3A);

const DWMWCP_ROUND: u32 = 2;

fn matrix_rect(card: Rect) -> Rect {
    Rect::from_min_size(
        card.min + vec2(PAD_X, 84.0),
        vec2(card.width() - PAD_X * 2.0, BAR_HEIGHT),
    )
}

fn category_rect(bar: Rect, index: usize) -> Rect {
    let gap = 24.0;
    let width = (bar.width() - gap * 2.0) / 3.0;
    let x = bar.left() + (index % 3) as f32 * (width + gap);
    let y = bar.bottom() + 24.0 + (index / 3) as f32 * 38.0;
    Rect::from_min_size(pos2(x - 8.0, y + 3.0), vec2(width + 16.0, 30.0))
}

fn paint_category(
    painter: &egui::Painter,
    rect: Rect,
    slot: Category,
    tabs: &motion::CategoryFrame,
    draw: impl Fn(&egui::Painter, bool),
) {
    let amount = tabs.fill[slot.index()];
    let edge = rect.left() + rect.width() * amount;
    let pill_r = CornerRadius::same(10);
    if amount < 1.0 {
        let hover_wash = tabs.highlight[slot.index()] * (1.0 - amount);
        if hover_wash > 0.01 {
            painter.rect_filled(
                rect,
                pill_r,
                Color32::from_white_alpha((15.0 * hover_wash) as u8),
            );
        }
        draw(&painter.with_clip_rect(rect.with_min_x(edge)), false);
    }
    if amount > 0.0 {
        let tint = 0.18 * (1.0 - tabs.pinned[slot.index()]);
        let revealed = rect.with_max_x(edge);
        painter.rect_filled(
            revealed,
            pill_r,
            category_color(slot).lerp_to_gamma(Color32::WHITE, tint),
        );
        if revealed.width() > 20.0 {
            let spec = painter.with_clip_rect(revealed);
            spec.line_segment(
                [
                    pos2(rect.left() + 10.0, rect.top() + 1.0),
                    pos2(rect.right() - 10.0, rect.top() + 1.0),
                ],
                Stroke::new(1.0_f32, Color32::WHITE.gamma_multiply(0.22 * amount)),
            );
            spec.rect_stroke(
                rect,
                pill_r,
                Stroke::new(1.0_f32, Color32::WHITE.gamma_multiply(0.16 * amount)),
                egui::StrokeKind::Inside,
            );
        }
        draw(&painter.with_clip_rect(revealed), true);
    }
}

fn refresh_action(ui: &egui::Ui, rect: Rect, label: &str, enabled: bool, angle: f32) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.id().with(("refresh", label)), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let hover = motion::control(
        ui.ctx(),
        response.id.with("hover"),
        enabled && (response.hovered() || response.has_focus()),
    );
    let alpha = if enabled { 1.0 } else { 0.45 };
    let color = if enabled {
        Color32::from_rgb(0xD1, 0xD1, 0xD6).lerp_to_gamma(Color32::WHITE, hover)
    } else {
        TERTIARY_LABEL
    };
    let focus = if enabled && response.has_focus() {
        SYSTEM_BLUE
    } else {
        Color32::TRANSPARENT
    };
    let tint = Color32::from_rgb(0x23, 0x23, 0x26)
        .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover);
    clean_button::paint_glass_pill(
        ui,
        rect,
        tint,
        0.78,
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        if enabled && response.is_pointer_button_down_on() { 1.0 } else { 0.0 },
        focus,
        CARD_BG,
        alpha,
    );
    let painter = ui.painter();
    draw_rescan_icon(painter, rect.left_center() + vec2(14.0, 0.0), 12.5, color, angle);
    painter.text(
        rect.right_center() - vec2(10.0, 0.0),
        Align2::RIGHT_CENTER,
        label,
        bold_font(12.2),
        color,
    );
    enabled && response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

static BOLD_FAMILY: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("bold".into()));
static SUB_BOLD_FAMILY: LazyLock<FontFamily> =
    LazyLock::new(|| FontFamily::Name("sub_bold".into()));

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, BOLD_FAMILY.clone())
}

pub fn reg_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn sub_bold_font(size: f32) -> FontId {
    FontId::new(size, SUB_BOLD_FAMILY.clone())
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
    pub tweaks: Option<String>,
}

impl LaunchOptions {
    pub fn elevation_args(&self) -> String {
        // Rebuild only recognized options. Drive roots are passed as C: without a trailing slash.
        let mut params = String::from("--elevation-requested");
        if self.deep_mode {
            params.push_str(" --deep");
        }
        if let Some(drive) = &self.drive {
            params.push_str(" --drive ");
            params.push_str(drive.trim_end_matches('\\'));
        }
        if let Some(scope) = &self.auto_clear {
            params.push_str(" --clear ");
            params.push_str(scope);
        }
        if let Some(choices) = &self.tweaks {
            params.push_str(" --tweaks=");
            params.push_str(choices);
        }
        params
    }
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
                    if trimmed.as_bytes().get(1) == Some(&b':') && trimmed.as_bytes()[0].is_ascii_alphabetic() {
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
            arg if arg.starts_with("--tweaks=") => {
                let choices = &arg["--tweaks=".len()..];
                if choices.bytes().all(|b| b.is_ascii_hexdigit() || matches!(b, b'u' | b'-' | b',')) {
                    opts.tweaks = Some(choices.to_owned());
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
    rescan_spin_vel: f32,
    sub_key: SubtitleKey,
    subtitle: motion::Transition,
    category_tabs: motion::Categories,
    drive_tabs: motion::Slide,
    page_slide: motion::Slide,
    footer: footer::Footer,
    tweak_page: Option<tweak_pc::Page>,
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
        let drive_index = drives.iter().position(|d| d == &selected_drive).unwrap_or(0);
        let is_elevated = is_process_elevated();
        let tweaks = launch.tweaks;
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
            rescan_spin_vel: 5.8,
            sub_key: SubtitleKey::Scanning,
            subtitle: motion::Transition::default(),
            category_tabs: motion::Categories::default(),
            drive_tabs: motion::Slide::snappy(drive_index),
            page_slide: motion::Slide::new(usize::from(tweaks.is_some())),
            footer: footer::Footer::default(),
            tweak_page: tweaks.map(tweak_pc::Page::new),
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
        // Ignore queued events from a cancelled scan when switching drives or modes.
        (self.tx, self.rx) = mpsc::channel();
        self.bar.reset_cleanup();
        self.hovered_bar = None;
        self.hovered_legend = None;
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
        self.snapshot = DiskSnapshot::default();
        self.bar.display_bytes = [0.0; 9];
        self.display_free_f = 0.0;
        self.display_used_f = 0.0;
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

        self.bar.begin_cleanup(self.clearing_initial_cats);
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
                    // Keep the cleaning controls active until the last LEDs have detached.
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

    fn hovered_category(&self) -> Option<Category> {
        if self.is_scanning || self.clearing.is_some() {
            None
        } else {
            self.hovered_bar.or(self.hovered_legend)
        }
    }

    fn active_focus(&self) -> Option<Category> {
        self.hovered_category().or(self.pinned_cat)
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
        self.bar.dissolving_category().or(self.clearing_active_cat)
    }
}

impl eframe::App for DopamineApp {
    fn on_exit(&mut self) {}

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [
            CARD_BG.r() as f32 / 255.0,
            CARD_BG.g() as f32 / 255.0,
            CARD_BG.b() as f32 / 255.0,
            1.0,
        ]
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

        let time = ctx.input(|i| i.time);
        if self.tweak_page.as_ref().is_some_and(tweak_pc::Page::writing)
            && ctx.input(|input| input.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if ctx.memory(|m| m.any_popup_open()) {
                ctx.memory_mut(|m| m.close_popup());
            } else if let Some(page) = &mut self.tweak_page {
                if !page.back(time) {
                    self.page_slide.position(ctx, time, 0);
                }
            } else if self.pinned_cat.is_some() {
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

        let target_bytes = self.current_target_bytes();
        if self.clearing.is_some() {
            self.bar
                .animate_cleanup(&target_bytes, self.snapshot.total_bytes, dt);
            if self.last_freed_bytes.is_some() && self.bar.dissolving_category().is_none() {
                self.clearing = None;
                self.clearing_active_cat = None;
            }
        }
        let freed = if self.clearing.is_some() {
            self.bar.released_bytes(&self.clearing_initial_cats)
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

        let page_t = self.page_slide.sample(ctx, time);
        if self.page_slide.returning() && page_t == 0.0 {
            self.tweak_page = None;
        }
        let tabs = self.category_tabs.sample(ctx, time);
        let bar_animating = self.bar.step_animations(
            &target_bytes,
            tabs.highlight,
            tabs.zoom,
            self.is_scanning,
            dt,
        );

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let card = ui.max_rect();
                let painter = ui.painter();

                painter.rect_filled(
                    card,
                    CornerRadius::same(CARD_RADIUS as u8),
                    CARD_BG,
                );
                painter.line_segment(
                    [
                        pos2(card.left() + CARD_RADIUS, card.top() + 1.0),
                        pos2(card.right() - CARD_RADIUS, card.top() + 1.0),
                    ],
                    Stroke::new(1.0_f32, Color32::from_white_alpha(22)),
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
                        sw: CARD_RADIUS as u8,
                        se: CARD_RADIUS as u8,
                    },
                    FOOTER_BG,
                );
                painter.line_segment(
                    [footer_rect.left_top(), footer_rect.right_top()],
                    Stroke::new(1.0_f32, SEPARATOR),
                );
                painter.line_segment(
                    [
                        pos2(footer_rect.left() + 1.0, footer_rect.top() + 1.0),
                        pos2(footer_rect.right() - 1.0, footer_rect.top() + 1.0),
                    ],
                    Stroke::new(1.0_f32, Color32::from_white_alpha(14)),
                );
                painter.rect_stroke(
                    card,
                    CornerRadius::same(CARD_RADIUS as u8),
                    Stroke::new(1.0_f32, Color32::from_white_alpha(20)),
                    egui::StrokeKind::Inside,
                );

                let bg_drag = ui.interact(card, ui.id().with("card_drag"), Sense::click_and_drag());
                if bg_drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                } else if bg_drag.clicked() && self.pinned_cat.is_some() {
                    self.pinned_cat = None;
                }

                if page_t >= 1.0 {
                    self.show_tweaks(ui, card, footer_rect, page_t, time);
                    if !self.tweak_page.as_ref().is_some_and(tweak_pc::Page::writing) {
                        close_button(ui, card);
                    }
                    return;
                }

                // --- HEADER LINE 1 ---
                let storage_active = self.tweak_page.is_none();
                let slide = vec2(-6.0 * page_t, 0.0);
                let window = card;
                let card = card.translate(slide);
                let storage_footer = footer_rect.translate(slide);
                let left_x = card.left() + PAD_X;
                let right_x = card.right() - PAD_X;
                let used_text = format_gb(self.display_used_f.round().max(0.0) as u64);
                let cap_text = format!(" of {} used", format_capacity(self.snapshot.total_bytes));
                let used_font = bold_font(24.0);
                let stable_used_w = ui.fonts(|f| {
                    let digit_w = ('0'..='9')
                        .map(|c| f.glyph_width(&used_font, c))
                        .fold(0.0_f32, f32::max);
                    used_text.chars().fold(0.0_f32, |acc, ch| {
                        acc + if ch.is_ascii_digit() {
                            digit_w
                        } else {
                            f.glyph_width(&used_font, ch)
                        }
                    })
                });

                let used_galley =
                    ui.fonts(|f| f.layout_no_wrap(used_text, used_font, Color32::WHITE));
                let used_w = stable_used_w.max(used_galley.size().x);
                painter.galley(pos2(left_x, card.top() + 20.0), used_galley, Color32::WHITE);

                let cap_galley = ui.fonts(|f| {
                    f.layout_no_wrap(cap_text, reg_font(13.0), SECONDARY_LABEL)
                });
                let cap_w = cap_galley.size().x;
                painter.galley(
                    pos2(left_x + used_w + 3.0, card.top() + 30.5),
                    cap_galley,
                    Color32::WHITE,
                );

                // Keep the action row fixed while disk usage animates.
                let tweak_rect = last_toolbar_action(card, 96.0);
                let rescan_rect = Rect::from_min_size(tweak_rect.left_top() - vec2(92.0, 0.0), vec2(82.0, 28.0));
                let deep_rect = Rect::from_min_size(rescan_rect.left_top() - vec2(118.0, 0.0), vec2(108.0, 28.0));
                let can_open = self.clearing.is_none() && self.pending_auto_clear.is_none()
                    && self.page_slide.returning();
                if tweak_pc::open_button(ui, tweak_rect, can_open) {
                    self.hovered_bar = None;
                    self.hovered_legend = None;
                    self.tweak_page.get_or_insert_with(|| tweak_pc::Page::new(String::new()));
                    self.page_slide.position(ctx, time, 1);
                }

                let count = self.drives.len();
                let drive_right = deep_rect.left() - 12.0;
                let track_pad = 3.0;
                let seg_w = 26.0;
                let seg_gap = 2.0;
                let track_w =
                    count as f32 * seg_w + count.saturating_sub(1) as f32 * seg_gap + track_pad * 2.0;
                let drive_left = drive_right - track_w;
                let can_switch = storage_active && self.clearing.is_none();
                if count > 1 && (count > 4 || drive_left < left_x + used_w + cap_w + 15.0) {
                    let rect = Rect::from_center_size(
                        pos2(drive_right - 27.0, deep_rect.center().y),
                        vec2(54.0, 28.0),
                    );
                    if let Some(drive) = drive_menu(ui, rect, &self.drives, &self.selected_drive, can_switch) {
                        self.switch_drive(drive);
                        self.subtitle.start(time);
                    }
                } else if count > 1 {
                    let track_rect = Rect::from_min_size(
                        pos2(drive_left, deep_rect.center().y - 14.0),
                        vec2(track_w, 28.0),
                    );
                    clean_button::paint_glass_pill(
                        ui,
                        track_rect,
                        Color32::from_rgb(0x1B, 0x1B, 0x1E),
                        0.88,
                        Color32::from_white_alpha(45),
                        0.0,
                        0.0,
                        Color32::TRANSPARENT,
                        CARD_BG,
                        1.0,
                    );
                    let origin = track_rect.min + vec2(track_pad, track_pad);
                    let tab_rect = |i: f32| {
                        Rect::from_min_size(
                            origin + vec2(i * (seg_w + seg_gap), 0.0),
                            vec2(seg_w, 22.0),
                        )
                    };
                    let mut selected = self.drives.iter()
                        .position(|d| d.eq_ignore_ascii_case(&self.selected_drive))
                        .unwrap_or(0);
                    let mut hovered_drive = None;
                    for index in 0..count {
                        let response = ui.interact(
                            tab_rect(index as f32),
                            ui.id().with(("drv_pill", index)),
                            if can_switch { Sense::click() } else { Sense::hover() },
                        );
                        if can_switch && index != selected {
                            if response.hovered() {
                                hovered_drive = Some(index);
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if response.clicked() {
                                selected = index;
                                self.switch_drive(self.drives[index].clone());
                                self.subtitle.start(time);
                            }
                        }
                    }
                    let position = self.drive_tabs.position(ctx, time, selected);
                    if let Some(index) = hovered_drive {
                        painter.rect_filled(
                            tab_rect(index as f32),
                            CornerRadius::same(11),
                            Color32::from_white_alpha(14),
                        );
                    }
                    if position < count as f32 {
                        let thumb_rect = tab_rect(position);
                        paint_glass(
                            ui,
                            thumb_rect,
                            GlassSpec {
                                mode: GlassMode::SegmentedThumb,
                                corner_radius: thumb_rect.height() * 0.5,
                                bevel: 4.0,
                                dispersion: 0.9,
                                press: 0.0,
                                hover: 0.20,
                                tint: Color32::from_rgb(0x34, 0x34, 0x38),
                                tint_opacity: 0.78,
                                rim: Color32::from_white_alpha(150),
                                backdrop_a: Color32::from_rgb(0x1E, 0x1E, 0x22),
                                backdrop_b: Color32::from_rgb(0x46, 0x46, 0x4C),
                                backdrop_split: 0.5,
                                focus: Color32::TRANSPARENT,
                                alpha: 1.0,
                            },
                        );
                    }
                    for (index, drive) in self.drives.iter().enumerate() {
                        let base = if hovered_drive == Some(index) {
                            Color32::from_rgb(0xD8, 0xDA, 0xDF)
                        } else {
                            SECONDARY_LABEL
                        };
                        let proximity = (1.0 - (position - index as f32).abs()).max(0.0);
                        let color = base.lerp_to_gamma(Color32::WHITE, proximity);
                        painter.text(
                            tab_rect(index as f32).center(),
                            Align2::CENTER_CENTER,
                            drive.trim_end_matches('\\'),
                            bold_font(11.0),
                            color,
                        );
                    }
                }
                if clean_button::toggle(
                    ui,
                    deep_rect,
                    self.deep_mode,
                    self.is_scanning,
                    storage_active && self.clearing.is_none(),
                ) {
                    self.deep_mode = !self.deep_mode;
                    self.start_rescan();
                }

                let rescan_enabled = storage_active && self.clearing.is_none();
                if refresh_action(ui, rescan_rect, "Rescan", rescan_enabled, self.rescan_angle) {
                    self.start_rescan();
                }

                // --- LUMINOUS OLED DOT-MATRIX BAR ---
                let bar_rect = matrix_rect(card);
                let (hbar, cbar) = self.bar.paint(
                    ui,
                    bar_rect,
                    self.snapshot.total_bytes,
                    self.display_used_f,
                    self.is_scanning,
                    self.clearing_bar_cat(),
                    time,
                );
                self.hovered_bar = hbar.filter(|_| self.tweak_page.is_none());
                if let Some(c) = cbar {
                    if storage_active && !self.is_scanning && self.clearing.is_none() {
                        self.pinned_cat = if self.pinned_cat == Some(c) { None } else { Some(c) };
                    }
                }

                // Read every tab before drawing the selection or resolving the footer action.
                let legend_rect = |idx: usize| category_rect(bar_rect, idx);
                let col_w = legend_rect(0).width() - 16.0;
                self.hovered_legend = None;
                if self.tweak_page.is_none() && !self.is_scanning && self.clearing.is_none() {
                    for (idx, cat) in Category::ALL.into_iter().enumerate() {
                        let resp = ui.interact(legend_rect(idx), ui.id().with(("legend", idx)), Sense::click());
                        if resp.hovered() {
                            self.hovered_legend = Some(cat);
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            self.pinned_cat = if self.pinned_cat == Some(cat) { None } else { Some(cat) };
                        }
                    }
                }
                let hovered = self.hovered_category();
                let active_focus = self.active_focus();
                if self.category_tabs.retarget(time, tabs, hovered, self.pinned_cat) {
                    ctx.request_repaint();
                }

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
                    self.subtitle.start(time);
                }
                let sub_ease = self.subtitle.progress(ctx, time);
                let sub_y_offset = (1.0 - sub_ease) * 3.0;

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
                            Color32::WHITE.gamma_multiply(sub_ease),
                        )
                    });
                    let nw = name_g.size().x;
                    painter.galley(pos2(x, sub_y), name_g, Color32::WHITE);
                    x += nw + 8.0;

                    let size_g = ui.fonts(|f| {
                        f.layout_no_wrap(
                            format_gb(self.bar.visible_bytes(cat).round().max(0.0) as u64),
                            reg_font(12.3),
                            SECONDARY_LABEL.gamma_multiply(sub_ease),
                        )
                    });
                    let sw = size_g.size().x;
                    painter.galley(pos2(x, sub_y), size_g, Color32::WHITE);
                    x += sw + 9.0;

                    if cat == Category::SystemData {
                        let badge_w = paint_immutable_badge(
                            painter,
                            pos2(x, sub_cy),
                            sub_ease,
                            9.5,
                            false,
                        );
                        x += badge_w + 9.0;
                    }

                    // Only Trash (single Recycle Bin) shows Open -> never show Open on multi-component groups
                    let show_open = cat == Category::Trash && self.pinned_cat == Some(cat);
                    let open_reserve = if show_open { 68.0 } else { 0.0 };
                    let detail = stats.detail_summary(cat);
                    let avail_w = (max_sub_x - open_reserve - x).max(20.0);
                    let clipped = fit_text_with_ellipsis(ui, &detail, reg_font(12.0), avail_w);
                    painter.text(
                        pos2(x, sub_y + 0.5),
                        Align2::LEFT_TOP,
                        clipped,
                        reg_font(12.0),
                        SECONDARY_LABEL.gamma_multiply(sub_ease),
                    );

                    if show_open {
                        let open_rect = Rect::from_min_size(
                            pos2(max_sub_x - 62.0, sub_cy - 11.0),
                            vec2(62.0, 22.0),
                        );
                        let open_alpha = sub_ease.min(tabs.pinned[cat.index()]);
                        let open_resp = ui.interact(
                            open_rect,
                            ui.id().with("open_trash_btn"),
                            if storage_active && open_alpha >= 0.5 { Sense::click() } else { Sense::hover() },
                        );
                        let hot = open_resp.hovered() || open_resp.has_focus();
                        if open_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        clean_button::paint_glass_pill(
                            ui,
                            open_rect,
                            Color32::from_rgb(0x23, 0x23, 0x26)
                                .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), f32::from(hot)),
                            0.78,
                            Color32::from_white_alpha(if hot { 195 } else { 145 }),
                            f32::from(hot),
                            if open_resp.is_pointer_button_down_on() { 1.0 } else { 0.0 },
                            if open_resp.has_focus() { SYSTEM_BLUE } else { Color32::TRANSPARENT },
                            CARD_BG,
                            open_alpha,
                        );
                        let open_col = if hot {
                            Color32::WHITE
                        } else {
                            SECONDARY_LABEL
                        }.gamma_multiply(open_alpha);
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
                        if storage_active && open_resp.clicked() {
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
                        SYSTEM_GREEN.gamma_multiply(sub_ease),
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
                            Color32::WHITE.gamma_multiply(sub_ease),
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
                        SECONDARY_LABEL.gamma_multiply(sub_ease),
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
                        SECONDARY_LABEL.gamma_multiply(sub_ease),
                    );
                }

                // Keep the ink and the opaque selection on the same moving edge.
                for (idx, cat) in Category::ALL.into_iter().enumerate() {
                    let hit_rect = legend_rect(idx);
                    let x = hit_rect.left() + 8.0;
                    let center_y = hit_rect.center().y;
                    let icon_r = Rect::from_min_size(pos2(x, center_y - 7.5), vec2(15.0, 15.0));
                    let focus = self.bar.focus(cat);
                    let highlight = tabs.highlight[cat.index()];
                    let name_col = Color32::from_rgb(0xEB, 0xEB, 0xF5)
                        .lerp_to_gamma(Color32::WHITE, highlight)
                        .gamma_multiply(focus);
                    let size_col = SECONDARY_LABEL
                        .lerp_to_gamma(Color32::WHITE, highlight)
                        .gamma_multiply(focus)
                        .blend(category_color(cat).gamma_multiply(self.bar.release_strength(cat)));
                    let name = painter.layout_no_wrap(cat.label().to_owned(), bold_font(12.2), name_col);
                    let size = painter.layout_no_wrap(
                        format_gb(self.bar.visible_bytes(cat).round().max(0.0) as u64),
                        reg_font(12.0),
                        size_col,
                    );
                    let name_pos = pos2(x + 22.0, center_y - name.size().y * 0.5);
                    let size_pos = pos2(x + col_w - size.size().x, center_y - size.size().y * 0.5);
                    let name_end = name_pos.x + name.size().x;
                    let draw_row = |p: &egui::Painter, solid: bool| {
                        if solid {
                            draw_category_icon_tinted(p, icon_r, cat, SELECTED_INK);
                            p.galley_with_override_text_color(name_pos, name.clone(), SELECTED_INK);
                            p.galley_with_override_text_color(size_pos, size.clone(), SELECTED_INK);
                        } else {
                            draw_category_icon(p, icon_r, cat, focus);
                            p.galley(name_pos, name.clone(), Color32::WHITE);
                            p.galley(size_pos, size.clone(), Color32::WHITE);
                        }
                        if cat == Category::SystemData && size_pos.x - name_end >= 56.0 {
                            paint_immutable_badge(p, pos2(name_end + 6.0, center_y), focus, 8.8, solid);
                        }
                    };
                    paint_category(&painter, hit_rect, cat, &tabs, draw_row);
                }

                let row = self.footer_row(freed);
                let clean_clicked = self.footer.show(
                    ui, storage_footer, row, dt, time, self.rescan_angle,
                );
                if clean_clicked && storage_active {
                    if let Some(cat) = self.pinned_cat {
                        self.start_clear(cat);
                    } else {
                        self.start_clear_all();
                    }
                }
                if page_t > 0.0 {
                    self.show_tweaks(ui, window, footer_rect, page_t, time);
                }
                close_button(ui, window);
            });

        if self.close_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if self.tweak_page.is_some() {
            if self.is_scanning {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            return;
        }

        if self.is_scanning
            || self.clearing.is_some()
            || bar_animating
            || ui_animating
            || self.bar.has_active_effects()
        {
            ctx.request_repaint();
        }
    }
}

impl DopamineApp {
    fn show_tweaks(&mut self, ui: &mut egui::Ui, card: Rect, footer: Rect, t: f32, time: f64) {
        let Some(page) = &mut self.tweak_page else {
            return;
        };
        // Composite over the rendered storage layer so the OpenGL bloom, text
        // and footer all travel and fade together. The window frame stays fixed.
        if t < 1.0 {
            let painter = ui.painter();
            let cover = 1.0 - (1.0 - t).powi(2);
            let body = CARD_BG.gamma_multiply(cover);
            let bottom = FOOTER_BG.gamma_multiply(cover);
            let body_rect = Rect::from_min_max(
                card.min + vec2(2.0, 16.0),
                footer.right_top() - vec2(2.0, 1.0),
            );
            let header = Rect::from_min_max(
                card.min + vec2(16.0, 4.0),
                pos2(card.right() - 16.0, body_rect.top()),
            );
            painter.rect_filled(header, 0, body);
            painter.rect_filled(body_rect, 0, body);
            painter.rect_filled(footer.shrink2(vec2(16.0, 2.0)), 0, bottom);
        }
        let mut layer = ui.new_child(egui::UiBuilder::new().id_salt("tweak_page").max_rect(card));
        let offset = vec2(12.0 * (1.0 - t), 0.0);
        if self.page_slide.returning() || t < 0.5 {
            layer.disable();
        }
        layer.set_opacity(t * t);
        if page.show(&mut layer, card.translate(offset), footer.translate(offset)) {
            self.page_slide.position(ui.ctx(), time, 0);
        }
    }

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
                SECONDARY_LABEL.gamma_multiply(alpha),
            );
        }
    }
}

fn drive_menu(
    ui: &egui::Ui,
    rect: Rect,
    drives: &[String],
    selected: &str,
    enabled: bool,
) -> Option<String> {
    let id = ui.id().with("drive_menu");
    let popup = id.with("choices");
    let response = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Select drive"));
    let hot = enabled && (response.hovered() || response.has_focus());
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if enabled && response.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    let painter = ui.painter();
    let ink = if enabled { Color32::WHITE } else { TERTIARY_LABEL };
    clean_button::paint_glass_pill(
        ui,
        rect,
        Color32::from_rgb(0x23, 0x23, 0x26)
            .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), f32::from(hot)),
        0.78,
        Color32::from_white_alpha(if hot { 195 } else { 145 }),
        f32::from(hot),
        if enabled && response.is_pointer_button_down_on() { 1.0 } else { 0.0 },
        if enabled && response.has_focus() { SYSTEM_BLUE } else { Color32::TRANSPARENT },
        CARD_BG,
        if enabled { 1.0 } else { 0.45 },
    );
    painter.text(rect.center() - vec2(7.0, 0.0), Align2::CENTER_CENTER,
        selected.trim_end_matches('\\'), bold_font(12.0), ink);
    let tip = rect.center() + vec2(12.0, 2.0);
    painter.add(egui::Shape::line(
        vec![tip - vec2(3.0, 3.0), tip, tip + vec2(3.0, -3.0)],
        Stroke::new(1.5_f32, ink),
    ));
    if !enabled {
        return None;
    }
    let mut choice = None;
    egui::popup_below_widget(ui, popup, &response, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(76.0);
        egui::ScrollArea::vertical().max_height(208.0).show(ui, |ui| {
            for drive in drives {
                let active = drive.eq_ignore_ascii_case(selected);
                if ui.selectable_label(active, drive.trim_end_matches('\\')).clicked() && !active {
                    choice = Some(drive.clone());
                }
            }
        });
    });
    choice
}

fn close_rect(window: Rect) -> Rect {
    // Align the glyph's right edge with the content below it.
    let center = window.right_top() + vec2(-PAD_X - 5.0, 35.0);
    Rect::from_center_size(center, vec2(28.0, 28.0))
}

fn last_toolbar_action(card: Rect, width: f32) -> Rect {
    let close = close_rect(card);
    Rect::from_min_size(close.left_top() - vec2(width + 12.0, 0.0), vec2(width, close.height()))
}

fn close_button(ui: &egui::Ui, window: Rect) {
    let rect = close_rect(window);
    let response = ui.interact(rect, ui.id().with("close_btn"), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close"));
    let hovered = response.hovered();
    let focused = response.has_focus();
    if hovered || focused || ui.rect_contains_pointer(window) {
        let painter = ui.painter();
        let down = response.is_pointer_button_down_on();
        let draw_rect = if down {
            Rect::from_center_size(rect.center(), rect.size() * 0.94)
        } else {
            rect
        };
        clean_button::paint_glass_pill(
            ui,
            draw_rect,
            Color32::from_rgb(0x22, 0x22, 0x25)
                .lerp_to_gamma(Color32::from_rgb(0x30, 0x30, 0x35), f32::from(hovered)),
            0.80,
            Color32::from_white_alpha(if hovered { 175 } else { 110 }),
            f32::from(hovered),
            f32::from(down),
            if focused { SYSTEM_BLUE } else { Color32::TRANSPARENT },
            CARD_BG,
            1.0,
        );
        let color = if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            Color32::WHITE
        } else {
            SECONDARY_LABEL
        };
        draw_close_icon(painter, draw_rect.center(), 10.5, color);
    }
    if response.clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn paint_immutable_badge(
    painter: &egui::Painter,
    left_center: Pos2,
    alpha: f32,
    font_size: f32,
    solid: bool,
) -> f32 {
    let text_col = if solid {
        SELECTED_INK
    } else {
        SYSTEM_RED.lerp_to_gamma(Color32::WHITE, 0.35).gamma_multiply(alpha)
    };
    let g = painter.layout_no_wrap("Immutable".to_string(), bold_font(font_size), text_col);
    let w = g.size().x + 10.0;
    let h = (g.size().y + 4.0).max(16.0);
    let r = Rect::from_min_size(pos2(left_center.x, left_center.y - h * 0.5), vec2(w, h));
    if !solid {
        let radius = CornerRadius::same((h * 0.5).round() as u8);
        painter.rect_filled(r, radius, SYSTEM_RED.gamma_multiply(0.16 * alpha));
        painter.rect_stroke(
            r,
            radius,
            Stroke::new(1.0_f32, SYSTEM_RED.gamma_multiply(0.38 * alpha)),
            egui::StrokeKind::Inside,
        );
    }
    painter.galley(
        pos2(r.left() + 5.0, r.center().y - g.size().y * 0.5),
        g,
        Color32::WHITE,
    );
    w
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn fit_text_with_ellipsis(ui: &egui::Ui, text: &str, font: FontId, max_width: f32) -> String {
    if text.is_empty() {
        return String::new();
    }
    let full_galley = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE));
    if full_galley.size().x <= max_width {
        return text.to_owned();
    }
    if max_width <= 0.0 {
        return "...".to_owned();
    }
    let ell_w = ui.fonts(|f| {
        f.layout_no_wrap("...".to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
    });
    let budget = max_width - ell_w;
    if budget <= 0.0 {
        return "...".to_owned();
    }
    if let Some(row) = full_galley.rows.first() {
        if row.glyphs.len() == text.chars().count() {
            let mut cut_byte = 0usize;
            for ((byte_idx, ch), glyph) in text.char_indices().zip(row.glyphs.iter()) {
                if glyph.pos.x + glyph.advance_width > budget {
                    break;
                }
                cut_byte = byte_idx + ch.len_utf8();
            }
            if cut_byte >= text.len() {
                return text.to_owned();
            }
            if cut_byte == 0 {
                return "...".to_owned();
            }
            let mut out = String::with_capacity(cut_byte + 3);
            out.push_str(&text[..cut_byte]);
            out.push_str("...");
            return out;
        }
    }
    let mut lo = 0usize;
    let mut hi = text.len();
    while lo < hi {
        let raw = lo + (hi - lo).div_ceil(2);
        let mut mid = floor_char_boundary(text, raw);
        if mid == lo {
            mid = ceil_char_boundary(text, raw);
        }
        let mut candidate = String::with_capacity(mid + 3);
        candidate.push_str(&text[..mid]);
        candidate.push_str("...");
        let w = ui.fonts(|f| f.layout_no_wrap(candidate, font.clone(), Color32::WHITE).size().x);
        if w <= max_width {
            lo = mid;
        } else {
            hi = floor_char_boundary(text, mid.saturating_sub(1));
        }
    }
    if lo == 0 {
        "...".to_owned()
    } else {
        let mut out = String::with_capacity(lo + 3);
        out.push_str(&text[..lo]);
        out.push_str("...");
        out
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

    #[test]
    fn char_boundary_helpers_handle_multibyte_utf8() {
        let s = "a·😀b";
        // 'a' (0..1), '·' (1..3), '😀' (3..7), 'b' (7..8)
        assert_eq!(floor_char_boundary(s, 0), 0);
        assert_eq!(floor_char_boundary(s, 2), 1);
        assert_eq!(floor_char_boundary(s, 5), 3);
        assert_eq!(floor_char_boundary(s, 99), s.len());
        assert_eq!(ceil_char_boundary(s, 2), 3);
        assert_eq!(ceil_char_boundary(s, 4), 7);
        assert_eq!(ceil_char_boundary(s, 99), s.len());
    }
}
