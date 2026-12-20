mod apps;
mod clean_button;
mod dropdown;
mod footer;
mod legal;
mod motion;
mod review;
mod sheet;
mod subtitle;
mod tweak_pc;
mod update;

use crate::bar::StorageBarState;
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::{
    category_color, draw_category_icon, draw_category_icon_tinted, draw_close_icon, draw_rescan_icon,
};
use crate::model::{
    format_capacity, format_count, format_gb, Category, CleanGroup, ClearSelection, DiskSnapshot, WorkerEvent,
    CLEAR_CACHE_THRESHOLD,
};
use crate::scanner::{
    is_process_elevated, list_fixed_drives, relaunch_as_admin, spawn_clear_selected, spawn_scan,
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Stroke, pos2,
    vec2,
};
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
const CARD_BG: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
const FOOTER_BG: Color32 = Color32::from_rgb(0x12, 0x12, 0x14);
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

fn category_input(
    ui: &egui::Ui,
    bar: Rect,
    bar_click: Option<Category>,
    scanning: bool,
    enabled: bool,
) -> (Option<Category>, Option<Category>) {
    if !enabled {
        return (None, None);
    }
    let mut hovered = None;
    let mut clicked = bar_click.filter(|_| !scanning);
    for (idx, cat) in Category::ALL.into_iter().enumerate() {
        if scanning && cat != Category::Apps {
            continue;
        }
        let response = ui.interact(category_rect(bar, idx), ui.id().with(("legend", idx)), Sense::click());
        if response.hovered() {
            hovered = Some(cat);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            clicked = Some(cat);
        }
    }
    (hovered, clicked)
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
    let active = motion::control(ui.ctx(), response.id.with("enabled"), enabled);
    let press = motion::control(
        ui.ctx(), response.id.with("press"), enabled && response.is_pointer_button_down_on(),
    );
    let alpha = 0.45 + 0.55 * active;
    let color = TERTIARY_LABEL
        .lerp_to_gamma(Color32::from_rgb(0xD1, 0xD1, 0xD6), active)
        .lerp_to_gamma(Color32::WHITE, hover);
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
        press,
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


struct CleanupResult {
    message: String,
    complete: bool,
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
            parts.push(format!("{} registry entries removed", format_count(registry)));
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
        Self { message: parts.join("  ·  "), complete }
    }
}

pub struct DopamineApp {
    hwnd: HWND,
    last_client_px: (i32, i32),
    drives: Vec<String>,
    selected_drive: String,
    deep_mode: bool,
    is_elevated: bool,
    pending_auto_clear: Option<ClearScope>,
    review: sheet::Sheet<review::Review>,
    close_requested: bool,
    snapshot: DiskSnapshot,
    scanning_bytes: [u64; 9],
    scanned_total: u64,
    display_used_f: f64,
    display_free_f: f64,
    is_scanning: bool,
    clearing: Option<&'static str>,
    clearing_active_cat: Option<Category>,
    clearing_initial_used: u64,
    clearing_initial_cats: [u64; 9],
    trash_protected: bool,
    reported_freed: u64,
    last_cleanup: Option<CleanupResult>,
    status_path: String,
    hovered_bar: Option<Category>,
    hovered_legend: Option<Category>,
    pinned_cat: Option<Category>,
    rescan_spin_vel: f32,
    subtitle: subtitle::Subtitle,
    release: update::Indicator,
    category_tabs: motion::Categories,
    drive_tabs: motion::Slide,
    page_slide: motion::Slide,
    footer: footer::Footer,
    legal_page: sheet::Sheet<legal::Page>,
    tweak_page: Option<tweak_pc::Page>,
    apps_page: Option<apps::Page>,
    devices: crate::tweaks::DeviceCache,
    bar: StorageBarState,
    rx: Receiver<WorkerEvent>,
    tx: mpsc::Sender<WorkerEvent>,
    worker_cancel: Arc<AtomicBool>,
    last_frame: Instant,
    rescan_angle: f32,
}

impl DopamineApp {
    pub fn new(hwnd: HWND, launch: LaunchOptions, ctx: &egui::Context) -> Self {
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
        let devices = crate::tweaks::DeviceCache::default();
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
        spawn_scan(selected_drive.clone(), deep_mode, tx.clone(), cancel.clone(), Vec::new());

        Self {
            hwnd,
            last_client_px: (0, 0),
            drives,
            selected_drive,
            deep_mode,
            is_elevated,
            pending_auto_clear,
            review: sheet::Sheet::default(),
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
            subtitle: subtitle::Subtitle::default(),
            release: update::Indicator::check(ctx),
            category_tabs: motion::Categories::default(),
            drive_tabs: motion::Slide::snappy(drive_index),
            page_slide: motion::Slide::new(usize::from(tweaks.is_some())),
            footer: footer::Footer::default(),
            legal_page: sheet::Sheet::default(),
            tweak_page: tweaks.map(|pending| tweak_pc::Page::new(pending, devices.clone(), ctx)),
            apps_page: None,
            devices,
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

    fn switch_drive(&mut self, drive: String) {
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

    fn start_clear(&mut self, selection: ClearSelection) {
        if self.is_scanning || self.clearing.is_some() || self.detail_open() {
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
                    if relaunch_as_admin(
                        self.hwnd,
                        &self.selected_drive,
                        Some(clear_scope_arg(scope)),
                    ) {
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
                        bytes_freed, bytes_recycled, registry_cleared, dism_cleaned, partial,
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
        let stats = &self.snapshot.categories[cat.index()];
        match cat {
            Category::SystemData | Category::Apps => false,
            Category::Trash => !self.trash_protected && self.snapshot.groups.contains_key(&CleanGroup::Trash),
            Category::Caches if stats.registry_count > 0 => true,
            Category::Installers if self.snapshot.groups.contains_key(&CleanGroup::Windows) => true,
            _ => stats.clearable_bytes >= CLEAR_CACHE_THRESHOLD,
        }
    }

    fn category_needs_admin(&self, category: Category) -> bool {
        self.deep_mode && !self.is_elevated && self.snapshot.groups.iter().any(|(group, stats)| {
            group.category() == category && stats.requires_admin
        })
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
    fn on_exit(&mut self) {
        if self.is_scanning {
            self.worker_cancel.store(true, Ordering::Relaxed);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [
            CARD_BG.r() as f32 / 255.0,
            CARD_BG.g() as f32 / 255.0,
            CARD_BG.b() as f32 / 255.0,
            1.0,
        ]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let time = ctx.input(|i| i.time);
        motion::begin_frame(time);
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

        if self.apps_page.as_mut().is_some_and(|page| page.poll(ctx)) {
            self.start_rescan();
        }
        let busy = self.clearing.is_some() || self.page_writing();
        if busy && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let sheet_visible = self.legal_page.visible()
            || self.review.visible()
            || self.apps_page.as_ref().is_some_and(apps::Page::modal)
            || self.tweak_page.as_ref().is_some_and(tweak_pc::Page::options_visible);
        if !sheet_visible && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if ctx.memory(|m| m.any_popup_open()) {
                ctx.memory_mut(|m| m.close_popup());
            } else if let Some(page) = &mut self.apps_page {
                if page.back() {
                    self.page_slide.position(ctx, time, 0);
                }
            } else if let Some(page) = &mut self.tweak_page {
                if !page.back() {
                    self.page_slide.position(ctx, time, 0);
                }
            } else if self.pinned_cat.is_some() {
                self.pinned_cat = None;
            } else if !busy {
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
            if self.last_cleanup.is_some() && self.bar.dissolving_category().is_none() {
                self.clearing = None;
                self.clearing_active_cat = None;
            }
        }
        let freed = if self.clearing.is_some() {
            // Moving files to Trash releases LEDs in their source category
            // but cannot increase the disk-space counter.
            self.bar.released_bytes(&self.clearing_initial_cats).min(self.reported_freed as f64)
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
            self.apps_page = None;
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
                crate::glass_ui::paint_glass(
                    ui,
                    card,
                    GlassSpec {
                        mode: GlassMode::FrameRim,
                        corner_radius: CARD_RADIUS,
                        bevel: 4.5,
                        dispersion: 0.0,
                        press: 0.0,
                        hover: 0.0,
                        tint: Color32::TRANSPARENT,
                        tint_opacity: 0.0,
                        rim: Color32::WHITE,
                        backdrop_a: Color32::TRANSPARENT,
                        backdrop_b: Color32::TRANSPARENT,
                        backdrop_split: 0.0,
                        focus: Color32::TRANSPARENT,
                        alpha: 1.0,
                    },
                );

                let bg_drag = ui.interact(card, ui.id().with("card_drag"), Sense::click_and_drag());
                if !sheet_visible && bg_drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                } else if !sheet_visible && bg_drag.clicked() && self.pinned_cat.is_some() {
                    self.pinned_cat = None;
                }

                if page_t >= 1.0 {
                    self.show_page(ui, card, footer_rect, page_t, time);
                    let writing = self.page_writing();
                    close_button(ui, card, !writing && !sheet_visible);
                    return;
                }

                // --- HEADER LINE 1 ---
                let storage_active = !self.detail_open() && !sheet_visible;
                let slide = vec2(-6.0 * page_t, 0.0);
                let window = card;
                let card = card.translate(slide);
                let storage_footer = footer_rect.translate(slide);
                let left_x = card.left() + PAD_X;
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
                let can_open = storage_active && self.clearing.is_none()
                    && self.pending_auto_clear.is_none() && self.page_slide.returning();
                if tweak_pc::open_button(ui, tweak_rect, can_open) {
                    self.hovered_bar = None;
                    self.hovered_legend = None;
                    self.tweak_page.get_or_insert_with(|| {
                        tweak_pc::Page::new(String::new(), self.devices.clone(), ctx)
                    });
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
                let can_switch = storage_active && self.tweak_page.is_none() && self.clearing.is_none();
                if count > 1 && (count > 4 || drive_left < left_x + used_w + cap_w + 15.0) {
                    let rect = Rect::from_center_size(
                        pos2(drive_right - 31.0, deep_rect.center().y),
                        vec2(62.0, 28.0),
                    );
                    if let Some(drive) = drive_menu(ui, rect, &self.drives, &self.selected_drive, can_switch) {
                        self.switch_drive(drive);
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
                    let mut drive_hover = [0.0; 4];
                    for (index, hover) in drive_hover.iter_mut().take(count).enumerate() {
                        let response = ui.interact(
                            tab_rect(index as f32),
                            ui.id().with(("drv_pill", index)),
                            if can_switch { Sense::click() } else { Sense::hover() },
                        );
                        let enabled = can_switch && index != selected;
                        let hot = enabled && (response.hovered() || response.has_focus());
                        *hover = motion::control(ctx, response.id.with("hover"), hot);
                        if hot {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if enabled && response.clicked() {
                            selected = index;
                            self.switch_drive(self.drives[index].clone());
                        }
                        if *hover > 0.0 {
                            painter.rect_filled(
                                tab_rect(index as f32),
                                CornerRadius::same(11),
                                Color32::from_white_alpha((14.0 * *hover) as u8),
                            );
                        }
                    }
                    let position = self.drive_tabs.position(ctx, time, selected);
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
                        let base = SECONDARY_LABEL.lerp_to_gamma(
                            Color32::from_rgb(0xD8, 0xDA, 0xDF), drive_hover[index],
                        );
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
                    can_switch,
                ) {
                    self.deep_mode = !self.deep_mode;
                    self.start_rescan();
                }

                if refresh_action(ui, rescan_rect, "Rescan", can_switch, self.rescan_angle) {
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
                self.hovered_bar = hbar.filter(|_| can_switch);
                let legend_rect = |idx: usize| category_rect(bar_rect, idx);
                let col_w = legend_rect(0).width() - 16.0;
                let (hovered, clicked) = category_input(
                    ui, bar_rect, cbar, self.is_scanning, can_switch && self.pending_auto_clear.is_none(),
                );
                self.hovered_legend = hovered;
                if let Some(category) = clicked {
                    if category == Category::Apps {
                        self.hovered_bar = None;
                        self.hovered_legend = None;
                        self.pinned_cat = None;
                        self.apps_page = Some(apps::Page::new(&self.selected_drive, ctx));
                        self.page_slide.position(ctx, time, 1);
                    } else {
                        self.pinned_cat = (self.pinned_cat != Some(category)).then_some(category);
                    }
                }
                let can_switch = can_switch && self.apps_page.is_none();
                let hovered = self.hovered_category();
                if self.category_tabs.retarget(time, tabs, hovered, self.pinned_cat) {
                    ctx.request_repaint();
                }

                self.show_subtitle(ui, card, time, can_switch, &tabs);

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
                    let name = painter.layout_no_wrap(cat.label().to_owned(), bold_font(12.2), Color32::WHITE);
                    let size = painter.layout_no_wrap(
                        format_gb(self.bar.visible_bytes(cat).round().max(0.0) as u64),
                        reg_font(12.0),
                        Color32::WHITE,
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
                            p.galley_with_override_text_color(name_pos, name.clone(), name_col);
                            p.galley_with_override_text_color(size_pos, size.clone(), size_col);
                        }
                        if cat == Category::SystemData && size_pos.x - name_end >= 56.0 {
                            paint_immutable_badge(p, pos2(name_end + 6.0, center_y), focus, 8.8, solid);
                        }
                    };
                    paint_category(&painter, hit_rect, cat, &tabs, draw_row);
                }

                let row = self.footer_row(freed);
                let command = self.footer.show(
                    ui, storage_footer, row, dt, time, self.rescan_angle, can_switch,
                );
                legal::links(ui, storage_footer, &mut self.legal_page, can_switch);
                if can_switch && !self.legal_page.visible() && !self.is_scanning {
                    match command {
                        Some(footer::Command::Review) => {
                            let review = review::Review::new(self);
                            self.review.present(review);
                        }
                        Some(footer::Command::Quick) if self.pinned_cat.is_none() => {
                            self.start_clear(ClearSelection::BrowserCaches);
                        }
                        _ => {}
                    }
                }
                if page_t > 0.0 {
                    self.show_page(ui, window, footer_rect, page_t, time);
                }
                let writing = self.page_writing();
                close_button(ui, window, !writing && self.clearing.is_none() && !sheet_visible);
            });

        if let Some(page) = &mut self.apps_page {
            page.show_sheet(ctx);
        }
        self.legal_page.show(ctx, egui::Id::new("legal"), legal::Page::show, |_| ());
        if let Some(selection) = self.review.show(
            ctx,
            egui::Id::new("cleanup_review"),
            |ui, review, phase| review.show(ui, phase, &self.snapshot),
            review::Review::take_selection,
        ) {
            self.start_clear(selection);
        }

        if self.close_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if self.detail_open() {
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
    fn detail_open(&self) -> bool {
        self.tweak_page.is_some() || self.apps_page.is_some()
    }

    fn page_writing(&self) -> bool {
        self.tweak_page.as_ref().is_some_and(tweak_pc::Page::writing)
            || self.apps_page.as_ref().is_some_and(apps::Page::writing)
    }

    fn show_page(&mut self, ui: &mut egui::Ui, card: Rect, footer: Rect, t: f32, time: f64) {
        // Composite over the rendered storage layer so the matrix bloom, text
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
        let id = if self.apps_page.is_some() { "apps_page" } else { "tweak_page" };
        let mut layer = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(card));
        let offset = vec2(12.0 * (1.0 - t), 0.0);
        let interactive = !self.page_slide.returning() && t >= 0.9;
        layer.multiply_opacity(t * t);
        let card = card.translate(offset);
        let footer = footer.translate(offset);
        let back = if let Some(page) = &mut self.apps_page {
            page.show(&mut layer, card, footer, interactive)
        } else {
            self.tweak_page.as_mut().is_some_and(|page| page.show(&mut layer, card, footer, interactive))
        };
        if back {
            self.page_slide.position(ui.ctx(), time, 0);
        }
    }

    fn category_clear_copy(&self, cat: Category) -> (String, &'static str) {
        let stats = &self.snapshot.categories[cat.index()];
        let size = format_gb(stats.clearable_bytes);
        let groups = &self.snapshot.groups;
        match cat {
            Category::Caches if stats.registry_count > 0 => {
                let entries = format_count(stats.registry_count);
                if stats.clearable_bytes > 0 {
                    (format!("{size} of caches and {entries} registry entries to review."), "Review caches")
                } else {
                    (format!("{entries} registry entries to review."), "Review registry")
                }
            }
            Category::Caches => (format!("Caches and temporary files use {size}."), "Review caches"),
            Category::SocialBrowser => (
                format!("Browser and social app caches use {size}."), "Review caches",
            ),
            Category::Installers if groups.contains_key(&CleanGroup::Downloads) => (
                format!("{size} to review, including installers in Downloads."), "Review installers",
            ),
            Category::Installers if groups.contains_key(&CleanGroup::Windows) => {
                if stats.clearable_bytes > 0 {
                    (format!("{size} of updates and old Windows components to review."), "Review updates")
                } else {
                    ("Old Windows components can be cleaned with DISM.".into(), "Review WinSxS")
                }
            }
            Category::Installers => (format!("Update packages use {size}."), "Review updates"),
            Category::Developer => (
                format!("Developer caches and build folders use {size}."), "Review folders",
            ),
            Category::Media | Category::Documents if groups.contains_key(&CleanGroup::Duplicates(cat)) => {
                if groups.contains_key(&CleanGroup::Files(cat)) {
                    (format!("{size} of media caches and duplicates to review."), "Review media")
                } else {
                    (format!("{size} of duplicate files can move to Trash."), "Review duplicates")
                }
            }
            Category::Media => (format!("Media app caches use {size}."), "Review media"),
            Category::Trash => (format!("The Recycle Bin holds {size}."), "Review Trash"),
            _ => (format!("{size} to review."), "Review"),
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
    let labels: Vec<&str> = drives.iter().map(|d| d.trim_end_matches('\\')).collect();
    let current = drives.iter().position(|d| d.eq_ignore_ascii_case(selected));
    dropdown::dropdown(
        ui,
        rect,
        ui.id().with("drive_menu"),
        selected.trim_end_matches('\\'),
        &labels,
        current,
        enabled,
        None,
    )
    .map(|index| drives[index].clone())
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

fn close_button(ui: &egui::Ui, window: Rect, enabled: bool) {
    let rect = close_rect(window);
    let id = ui.id().with("close_btn");
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Close"));
    let hovered = enabled && response.hovered();
    let focused = enabled && response.has_focus();
    let shown = enabled && (hovered || focused || ui.rect_contains_pointer(window));
    let alpha = motion::control(ui.ctx(), id.with("visible"), shown);
    let hover = motion::control(ui.ctx(), id.with("hover"), hovered || focused);
    let press = motion::control(ui.ctx(), id.with("press"), enabled && response.is_pointer_button_down_on());
    if alpha > 0.0 {
        let draw = Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.06 * press));
        clean_button::paint_glass_pill(
            ui,
            draw,
            Color32::from_rgb(0x22, 0x22, 0x25)
                .lerp_to_gamma(Color32::from_rgb(0x30, 0x30, 0x35), hover),
            0.80,
            Color32::from_white_alpha((110.0 + 65.0 * hover) as u8),
            hover,
            press,
            if focused { SYSTEM_BLUE } else { Color32::TRANSPARENT },
            CARD_BG,
            alpha,
        );
        let color = SECONDARY_LABEL.lerp_to_gamma(Color32::WHITE, hover).gamma_multiply(alpha);
        draw_close_icon(ui.painter(), draw.center(), 10.5, color);
    }
    if enabled && response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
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
    let g = painter.layout_no_wrap("Immutable".to_string(), bold_font(font_size), Color32::WHITE);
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
    painter.galley_with_override_text_color(
        pos2(r.left() + 5.0, r.center().y - g.size().y * 0.5),
        g,
        text_col,
    );
    w
}

/// Lay out once, including Unicode truncation. Keep animated color out of
/// egui's layout cache key so a fade reuses the same glyph positions.
fn paint_line(
    painter: &egui::Painter,
    position: Pos2,
    anchor: Align2,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> (Rect, bool) {
    if text.is_empty() || max_width <= 0.0 {
        return (Rect::from_min_size(position, egui::Vec2::ZERO), !text.is_empty());
    }
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, Color32::WHITE, max_width);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    let galley = painter.layout_job(job);
    let rect = anchor.anchor_size(position, galley.size());
    let elided = galley.elided;
    painter.galley_with_override_text_color(rect.min, galley, color);
    (rect, elided)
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
    fn single_line_truncation_handles_multibyte_utf8() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app_fonts());
        let _ = ctx.run(Default::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let draw = |width| paint_line(
                &painter, Pos2::ZERO, Align2::LEFT_TOP, "Việt · tài liệu",
                reg_font(12.0), Color32::WHITE, width,
            );
            let (short, elided) = draw(40.0);
            assert!(elided && short.width() <= 41.0);
            assert!(!draw(300.0).1);
        });
    }
}
