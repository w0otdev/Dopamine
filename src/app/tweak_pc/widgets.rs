use super::{
    bold_font, clean_button, motion, system_fill, tertiary_fill, BLUE, PAD_X, SURFACE_ELEVATED,
    WHITE,
};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::draw_rescan_icon;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke};

pub(super) fn button_response(
    ui: &egui::Ui,
    rect: Rect,
    id_salt: impl std::hash::Hash,
    label: &str,
    enabled: bool,
) -> egui::Response {
    let enabled = enabled && ui.opacity() >= 0.8;
    let id = ui.id().with(("tweak_button", id_salt));
    let response = ui.interact(
        rect,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub(super) fn button_hover(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> f32 {
    motion::control(
        ui.ctx(),
        response.id.with("hover"),
        enabled && (response.hovered() || response.has_focus()),
    )
}

pub(super) fn primary_button(
    ui: &egui::Ui,
    footer: Rect,
    id_salt: impl std::hash::Hash,
    label: String,
    enabled: bool,
) -> egui::Response {
    let action = clean_button::Action::Ready { label, deep: false };
    let width = action.width(ui);
    let bounds = Rect::from_min_size(
        pos2(footer.right() - PAD_X - width, footer.center().y - 16.),
        vec2(width, 32.),
    );
    let response = button_response(ui, bounds, id_salt, action.label(), enabled);
    let hover = button_hover(ui, &response, enabled);
    let press = button_press(ui, &response, enabled);
    action.paint(
        ui,
        response.id,
        bounds,
        clean_button::Motion {
            alpha: 0.4 + 0.6 * motion::control(ui.ctx(), response.id.with("enabled"), enabled),
            press,
            hover,
            focused: enabled && response.has_focus(),
        },
    );
    response
}

pub(super) fn button_press(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> f32 {
    motion::control(
        ui.ctx(),
        response.id.with("press"),
        enabled && response.is_pointer_button_down_on(),
    )
}

pub(super) fn press_rect(rect: Rect, press: f32) -> Rect {
    let scale = 1.0 - 0.04 * press;
    Rect::from_center_size(rect.center() + vec2(0.0, 0.8 * press), rect.size() * scale)
}

pub(super) fn paint_glass_capsule(
    ui: &egui::Ui,
    rect: Rect,
    mode: GlassMode,
    tint: Color32,
    tint_opacity: f32,
    rim: Color32,
    hover: f32,
    press: f32,
    focus: Color32,
    alpha: f32,
) {
    paint_glass(
        ui,
        rect,
        GlassSpec {
            mode,
            corner_radius: rect.height() * 0.5,
            bevel: 4.5,
            dispersion: 1.0,
            press,
            hover,
            tint,
            tint_opacity,
            rim,
            backdrop_a: Color32::from_rgb(0x00, 0x00, 0x00),
            backdrop_b: Color32::TRANSPARENT,
            backdrop_split: 0.0,
            focus,
            alpha,
        },
    );
}

pub(super) fn apply_glass_widget_visuals(visuals: &mut egui::Visuals, corner_radius: u8) {
    let radius = egui::CornerRadius::same(corner_radius);
    visuals.selection.bg_fill = BLUE.gamma_multiply(0.32);
    for (widget, fill, rim) in [
        (
            &mut visuals.widgets.inactive,
            tertiary_fill(),
            Color32::from_white_alpha(30),
        ),
        (
            &mut visuals.widgets.hovered,
            system_fill(),
            Color32::from_white_alpha(52),
        ),
        (
            &mut visuals.widgets.active,
            system_fill(),
            BLUE.gamma_multiply(0.65),
        ),
    ] {
        widget.corner_radius = radius;
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0_f32, rim);
    }
}

pub(super) fn button(
    ui: &egui::Ui,
    rect: Rect,
    id_salt: impl std::hash::Hash,
    label: &str,
    enabled: bool,
    active: bool,
) -> egui::Response {
    let response = button_response(ui, rect, id_salt, label, enabled);
    let hover = button_hover(ui, &response, enabled);
    let press = button_press(ui, &response, enabled);
    let alpha = 0.4 + 0.6 * motion::control(ui.ctx(), response.id.with("enabled"), enabled);
    let draw_rect = press_rect(rect, press);
    let tint = if active {
        SURFACE_ELEVATED
    } else {
        Color32::from_rgb(0x23, 0x23, 0x26)
            .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover)
    };
    let ink = if active {
        WHITE
    } else {
        Color32::from_rgb(0xD1, 0xD1, 0xD6).lerp_to_gamma(WHITE, hover)
    }
    .gamma_multiply(alpha);
    let focus = if enabled && response.has_focus() {
        BLUE
    } else {
        Color32::TRANSPARENT
    };
    paint_glass_capsule(
        ui,
        draw_rect,
        GlassMode::CapsulePill,
        tint,
        if active { 0.84 } else { 0.78 },
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        press,
        focus,
        alpha,
    );
    ui.painter().text(
        draw_rect.center(),
        Align2::CENTER_CENTER,
        label,
        bold_font(12.2 * (1.0 - 0.04 * press)),
        ink,
    );
    response
}

pub(super) fn refresh_button(ui: &egui::Ui, rect: Rect) -> bool {
    let response = button_response(ui, rect, "refresh", "Refresh", true);
    let hover = button_hover(ui, &response, true);
    let press = button_press(ui, &response, true);
    let draw_rect = press_rect(rect, press);
    let ink = Color32::from_rgb(0xD1, 0xD1, 0xD6).lerp_to_gamma(WHITE, hover);
    let focus = if response.has_focus() {
        BLUE
    } else {
        Color32::TRANSPARENT
    };
    paint_glass_capsule(
        ui,
        draw_rect,
        GlassMode::CapsulePill,
        Color32::from_rgb(0x23, 0x23, 0x26)
            .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover),
        0.78,
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        press,
        focus,
        1.0,
    );
    let scale = 1.0 - 0.04 * press;
    draw_rescan_icon(
        ui.painter(),
        draw_rect.left_center() + vec2(14.0 * scale, 0.0),
        12.5 * scale,
        ink,
        0.0,
    );
    ui.painter().text(
        draw_rect.right_center() - vec2(10.0 * scale, 0.0),
        Align2::RIGHT_CENTER,
        "Refresh",
        bold_font(12.2 * scale),
        ink,
    );
    response.clicked()
}

pub(in crate::app) fn back_button(ui: &egui::Ui, rect: Rect, label: &str, enabled: bool) -> bool {
    let response = button_response(ui, rect, "back", label, enabled);
    let hover = button_hover(ui, &response, enabled);
    let press = button_press(ui, &response, enabled);
    let alpha = 0.4 + 0.6 * motion::control(ui.ctx(), response.id.with("enabled"), enabled);
    let draw_rect = press_rect(rect, press);
    let scale = 1.0 - 0.04 * press;
    let ink = Color32::from_rgb(0xD1, 0xD1, 0xD6)
        .lerp_to_gamma(WHITE, hover)
        .gamma_multiply(alpha);
    let focus = if enabled && response.has_focus() {
        BLUE
    } else {
        Color32::TRANSPARENT
    };
    let tint = Color32::from_rgb(0x23, 0x23, 0x26)
        .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover);
    paint_glass_capsule(
        ui,
        draw_rect,
        GlassMode::CapsulePill,
        tint,
        0.78,
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        press,
        focus,
        alpha,
    );
    let center = draw_rect.center() - vec2((29. + hover * 1.5) * scale, 0.);
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(2. * scale, -4.5 * scale),
            center - vec2(2.5 * scale, 0.),
            center + vec2(2. * scale, 4.5 * scale),
        ],
        Stroke::new(1.75_f32, ink),
    ));
    ui.painter().text(
        draw_rect.center() + vec2(8. * scale, 0.),
        Align2::CENTER_CENTER,
        label,
        bold_font(12.2 * scale),
        ink,
    );
    enabled && response.clicked()
}

pub(in crate::app) fn open_button(ui: &egui::Ui, rect: Rect, enabled: bool) -> bool {
    let response = button_response(ui, rect, "open_tweak_pc", "Tweak PC", enabled);
    let hover = button_hover(ui, &response, enabled);
    let press = button_press(ui, &response, enabled);
    let alpha = 0.4 + 0.6 * motion::control(ui.ctx(), response.id.with("enabled"), enabled);
    let draw_rect = press_rect(rect, press);
    let scale = 1.0 - 0.04 * press;
    let color = Color32::from_rgb(0xD1, 0xD1, 0xD6)
        .lerp_to_gamma(WHITE, hover)
        .gamma_multiply(alpha);
    let focus = if enabled && response.has_focus() {
        BLUE
    } else {
        Color32::TRANSPARENT
    };
    let tint = Color32::from_rgb(0x23, 0x23, 0x26)
        .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover);
    paint_glass_capsule(
        ui,
        draw_rect,
        GlassMode::CapsulePill,
        tint,
        0.78,
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        press,
        focus,
        alpha,
    );
    let painter = ui.painter();
    let center = draw_rect.center();
    // Four-point sparkle.
    let at = |x: f32, y: f32| center + vec2(-29.0 + x, y) * scale;
    painter.add(egui::Shape::closed_line(
        vec![
            at(0., -6.),
            at(1.6, -1.6),
            at(6., 0.),
            at(1.6, 1.6),
            at(0., 6.),
            at(-1.6, 1.6),
            at(-6., 0.),
            at(-1.6, -1.6),
        ],
        Stroke::new(1.4_f32, color),
    ));
    painter.text(
        center + vec2(10.0 * scale, 0.0),
        Align2::CENTER_CENTER,
        "Tweak PC",
        bold_font(12.2 * scale),
        color,
    );
    enabled
        && response
            .on_hover_text("Optimize Windows, customize preferences and restore settings")
            .clicked()
}
