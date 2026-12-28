mod apps;
mod categories;
mod clean_button;
mod dropdown;
mod explorer;
mod footer;
mod header;
mod launch;
mod legal;
mod motion;
mod review;
mod sheet;
mod storage;
mod subtitle;
mod tweak_pc;
mod update;

use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::{draw_close_icon, draw_rescan_icon};
use crate::model::{Category, ClearSelection};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Stroke,
};
pub use launch::{parse_launch_args, LaunchOptions};
use std::sync::LazyLock;
use std::time::Instant;
use storage::Storage;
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
        let response = ui.interact(
            category_rect(bar, idx),
            ui.id().with(("legend", idx)),
            Sense::click(),
        );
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

fn refresh_action(ui: &egui::Ui, rect: Rect, label: &str, enabled: bool, angle: f32) -> bool {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.id().with(("refresh", label)), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let hover = motion::control(
        ui.ctx(),
        response.id.with("hover"),
        enabled && (response.hovered() || response.has_focus()),
    );
    let active = motion::control(ui.ctx(), response.id.with("enabled"), enabled);
    let press = motion::control(
        ui.ctx(),
        response.id.with("press"),
        enabled && response.is_pointer_button_down_on(),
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
    draw_rescan_icon(
        painter,
        rect.left_center() + vec2(14.0, 0.0),
        12.5,
        color,
        angle,
    );
    painter.text(
        rect.right_center() - vec2(10.0, 0.0),
        Align2::RIGHT_CENTER,
        label,
        bold_font(12.2),
        color,
    );
    enabled
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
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

pub struct DopamineApp {
    hwnd: HWND,
    last_client_px: (i32, i32),
    storage: Storage,
    review: sheet::Sheet<review::Review>,
    subtitle: subtitle::Subtitle,
    release: update::Indicator,
    category_tabs: motion::Categories,
    drive_tabs: motion::Slide,
    page_slide: motion::Slide,
    footer: footer::Footer,
    legal_page: sheet::Sheet<legal::Page>,
    tweak_page: Option<tweak_pc::Page>,
    apps_page: Option<apps::Page>,
    explorer_page: Option<explorer::Page>,
    devices: crate::tweaks::DeviceCache,
    last_frame: Instant,
}

impl DopamineApp {
    pub fn new(hwnd: HWND, launch: LaunchOptions, ctx: &egui::Context) -> Self {
        let storage = Storage::new(&launch);
        let drive_index = storage
            .drives
            .iter()
            .position(|d| d == &storage.selected_drive)
            .unwrap_or(0);
        let devices = crate::tweaks::DeviceCache::default();
        let tweaks = launch.tweaks;

        Self {
            hwnd,
            last_client_px: (0, 0),
            storage,
            review: sheet::Sheet::default(),
            subtitle: subtitle::Subtitle::default(),
            release: update::Indicator::check(ctx),
            category_tabs: motion::Categories::default(),
            drive_tabs: motion::Slide::snappy(drive_index),
            page_slide: motion::Slide::new(usize::from(tweaks.is_some())),
            footer: footer::Footer::default(),
            legal_page: sheet::Sheet::default(),
            tweak_page: tweaks.map(|pending| tweak_pc::Page::new(pending, devices.clone(), ctx)),
            apps_page: None,
            explorer_page: None,
            devices,
            last_frame: Instant::now(),
        }
    }

    fn start_clear(&mut self, selection: ClearSelection) {
        if !self.detail_open() {
            self.storage.start_clear(self.hwnd, selection);
        }
    }

    fn open_explorer(&mut self, scope: explorer::Scope, ctx: &egui::Context, time: f64) {
        self.storage.hovered_bar = None;
        self.storage.hovered_legend = None;
        self.storage.pinned_cat = None;
        self.apps_page = None;
        self.tweak_page = None;
        self.explorer_page = Some(explorer::Page::new(
            scope,
            &self.storage.drives,
            &self.storage.snapshot,
            ctx,
        ));
        self.page_slide.position(ctx, time, 1);
    }
}

impl eframe::App for DopamineApp {
    fn on_exit(&mut self) {
        self.storage.cancel_scan();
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
            self.storage.start_rescan();
        }
        if let Some(page) = &mut self.explorer_page {
            page.poll(ctx, &self.storage.snapshot);
            if let Some(cleanup) = page.take_cleanup() {
                self.storage.apply_explorer_cleanup(cleanup);
            }
            if page.take_open_apps() {
                self.explorer_page = None;
                self.apps_page = Some(apps::Page::new(&self.storage.selected_drive, ctx));
            }
        }
        let busy = self.storage.clearing.is_some() || self.page_writing();
        if busy && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let sheet_visible = self.legal_page.visible()
            || self.review.visible()
            || self.apps_page.as_ref().is_some_and(apps::Page::modal)
            || self
                .explorer_page
                .as_ref()
                .is_some_and(explorer::Page::modal)
            || self
                .tweak_page
                .as_ref()
                .is_some_and(tweak_pc::Page::options_visible);
        if !sheet_visible && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if ctx.memory(|m| m.any_popup_open()) {
                ctx.memory_mut(|m| m.close_popup());
            } else if let Some(page) = &mut self.explorer_page {
                if page.back(ctx) {
                    self.page_slide.position(ctx, time, 0);
                }
            } else if let Some(page) = &mut self.apps_page {
                if page.back() {
                    self.page_slide.position(ctx, time, 0);
                }
            } else if let Some(page) = &mut self.tweak_page {
                if !page.back() {
                    self.page_slide.position(ctx, time, 0);
                }
            } else if self.storage.pinned_cat.is_some() {
                self.storage.pinned_cat = None;
            } else if !busy {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        }

        self.storage.drain_events();

        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;

        let page_t = self.page_slide.sample(ctx, time);
        if self.page_slide.returning() && page_t == 0.0 {
            self.tweak_page = None;
            self.apps_page = None;
            self.explorer_page = None;
        }
        let tabs = self.category_tabs.sample(ctx, time);
        let pause_cleanup = self.detail_open() && !self.page_slide.returning();
        let (freed, animating) = self.storage.animate(dt, tabs, pause_cleanup);

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let card = ui.max_rect();
                let painter = ui.painter();

                painter.rect_filled(card, CornerRadius::same(CARD_RADIUS as u8), CARD_BG);

                let footer_h = 64.0;
                let footer_rect =
                    Rect::from_min_max(pos2(card.left(), card.bottom() - footer_h), card.max);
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
                paint_glass(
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
                } else if !sheet_visible && bg_drag.clicked() && self.storage.pinned_cat.is_some() {
                    self.storage.pinned_cat = None;
                }

                if page_t >= 1.0 {
                    self.show_page(ui, card, footer_rect, page_t, time);
                    let writing = self.page_writing();
                    close_button(ui, card, !writing && !sheet_visible);
                    return;
                }

                let storage_active = !self.detail_open() && !sheet_visible;
                let slide = vec2(-6.0 * page_t, 0.0);
                let window = card;
                let card = card.translate(slide);
                let storage_footer = footer_rect.translate(slide);
                let can_switch = self.storage_header(ui, card, time, storage_active);
                let can_switch = self.storage_categories(ui, card, time, tabs, can_switch);

                let row = self.storage.footer_row(freed);
                let command = self.footer.show(
                    ui,
                    storage_footer,
                    row,
                    dt,
                    time,
                    self.storage.rescan_angle,
                    can_switch,
                );
                legal::links(ui, storage_footer, &mut self.legal_page, can_switch);
                if can_switch && !self.legal_page.visible() && !self.storage.is_scanning {
                    match command {
                        Some(footer::Command::Review) => {
                            let review = review::Review::new(&self.storage);
                            self.review.present(review);
                        }
                        Some(footer::Command::Quick) if self.storage.pinned_cat.is_none() => {
                            self.start_clear(ClearSelection::BrowserCaches);
                        }
                        _ => {}
                    }
                }
                if page_t > 0.0 {
                    self.show_page(ui, window, footer_rect, page_t, time);
                }
                let writing = self.page_writing();
                close_button(
                    ui,
                    window,
                    !writing && self.storage.clearing.is_none() && !sheet_visible,
                );
            });

        if let Some(page) = &mut self.apps_page {
            page.show_sheet(ctx);
        }
        if let Some(page) = &mut self.explorer_page {
            page.show_sheet(ctx);
        }
        self.legal_page
            .show(ctx, egui::Id::new("legal"), legal::Page::show, |_| ());
        if let Some(selection) = self.review.show(
            ctx,
            egui::Id::new("cleanup_review"),
            |ui, review, phase| review.show(ui, phase, &self.storage.snapshot),
            review::Review::take_selection,
        ) {
            self.start_clear(selection);
        }

        if self.storage.close_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if self.detail_open() {
            if self.storage.is_scanning {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            return;
        }

        if self.storage.is_scanning
            || self.storage.clearing.is_some()
            || animating
            || self.storage.bar.has_active_effects()
        {
            ctx.request_repaint();
        }
    }
}

impl DopamineApp {
    fn detail_open(&self) -> bool {
        self.tweak_page.is_some() || self.apps_page.is_some() || self.explorer_page.is_some()
    }

    fn page_writing(&self) -> bool {
        self.tweak_page
            .as_ref()
            .is_some_and(tweak_pc::Page::writing)
            || self.apps_page.as_ref().is_some_and(apps::Page::writing)
            || self
                .explorer_page
                .as_ref()
                .is_some_and(explorer::Page::writing)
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
        let id = if self.explorer_page.is_some() {
            "explorer_page"
        } else if self.apps_page.is_some() {
            "apps_page"
        } else {
            "tweak_page"
        };
        let mut layer = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(card));
        let offset = vec2(12.0 * (1.0 - t), 0.0);
        let interactive = !self.page_slide.returning() && t >= 0.9;
        layer.multiply_opacity(t * t);
        let card = card.translate(offset);
        let footer = footer.translate(offset);
        let back = if let Some(page) = &mut self.explorer_page {
            page.show(&mut layer, card, footer, interactive)
        } else if let Some(page) = &mut self.apps_page {
            page.show(&mut layer, card, footer, interactive)
        } else {
            self.tweak_page
                .as_mut()
                .is_some_and(|page| page.show(&mut layer, card, footer, interactive))
        };
        if back {
            self.page_slide.position(ui.ctx(), time, 0);
        }
    }
}

fn close_rect(window: Rect) -> Rect {
    // Align the glyph's right edge with the content below it.
    let center = window.right_top() + vec2(-PAD_X - 5.0, 35.0);
    Rect::from_center_size(center, vec2(28.0, 28.0))
}

fn last_toolbar_action(card: Rect, width: f32) -> Rect {
    let close = close_rect(card);
    Rect::from_min_size(
        close.left_top() - vec2(width + 12.0, 0.0),
        vec2(width, close.height()),
    )
}

fn close_button(ui: &egui::Ui, window: Rect, enabled: bool) {
    let rect = close_rect(window);
    let id = ui.id().with("close_btn");
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Close"));
    let hovered = enabled && response.hovered();
    let focused = enabled && response.has_focus();
    let shown = enabled && (hovered || focused || ui.rect_contains_pointer(window));
    let alpha = motion::control(ui.ctx(), id.with("visible"), shown);
    let hover = motion::control(ui.ctx(), id.with("hover"), hovered || focused);
    let press = motion::control(
        ui.ctx(),
        id.with("press"),
        enabled && response.is_pointer_button_down_on(),
    );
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
            if focused {
                SYSTEM_BLUE
            } else {
                Color32::TRANSPARENT
            },
            CARD_BG,
            alpha,
        );
        let color = SECONDARY_LABEL
            .lerp_to_gamma(Color32::WHITE, hover)
            .gamma_multiply(alpha);
        draw_close_icon(ui.painter(), draw.center(), 10.5, color);
    }
    if enabled
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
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
        SYSTEM_RED
            .lerp_to_gamma(Color32::WHITE, 0.35)
            .gamma_multiply(alpha)
    };
    let g = painter.layout_no_wrap(
        "Immutable".to_string(),
        bold_font(font_size),
        Color32::WHITE,
    );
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
        return (
            Rect::from_min_size(position, egui::Vec2::ZERO),
            !text.is_empty(),
        );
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
        let args: Vec<String> = vec!["--deep", "--drive", "d:", "--clear", "Installers"]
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
            let draw = |width| {
                paint_line(
                    &painter,
                    Pos2::ZERO,
                    Align2::LEFT_TOP,
                    "Việt · tài liệu",
                    reg_font(12.0),
                    Color32::WHITE,
                    width,
                )
            };
            let (short, elided) = draw(40.0);
            assert!(elided && short.width() <= 41.0);
            assert!(!draw(300.0).1);
        });
    }
}
