use super::clean_button::{paint_glass_pill, Action, Motion};
use super::{motion, bold_font, button, paint_glass_capsule, BLUE, SURFACE_ELEVATED, button_hover, button_press, button_response, muted_ink, press_rect, reg_font, sub_bold_font, WHITE};
use crate::glass_ui::GlassMode;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense};

const AMBER: Color32 = Color32::from_rgb(0xFF, 0x9F, 0x0A);
const INK: Color32 = Color32::from_rgb(0x0A, 0x0D, 0x11);

pub(super) enum Choice {
    Confirm,
    Cancel,
}

/// The wide amber call to action above the section grid.
pub(super) fn button_big(ui: &egui::Ui, rect: Rect) -> bool {
    let response = button_response(ui, rect, "quick_dopamine", "Quick Dopamine", true);
    let hover = button_hover(ui, &response, true);
    let press = button_press(ui, &response, true);
    let draw = press_rect(rect, press);
    let fill = AMBER
        .blend(Color32::from_white_alpha((48.0 * hover) as u8))
        .blend(Color32::from_black_alpha((36.0 * press) as u8));
    let focus = if response.has_focus() { WHITE } else { Color32::TRANSPARENT };
    paint_glass_pill(
        ui,
        draw,
        fill,
        0.86,
        Color32::from_rgb(0xFF, 0xE2, 0xA8),
        hover,
        press,
        focus,
        Color32::from_rgb(0x00, 0x00, 0x00),
        1.0,
    );
    let p = ui.painter();
    p.text(draw.center() - vec2(0., 8.), Align2::CENTER_CENTER, "Quick Dopamine", bold_font(15.), INK);
    p.text(
        draw.center() + vec2(0., 10.),
        Align2::CENTER_CENTER,
        "Debloat Windows and turn off telemetry and ads in one go",
        sub_bold_font(11.5),
        INK.gamma_multiply(0.72),
    );
    response.clicked()
}

/// Keep / Remove choice for one product. Returns the new `keep` value.
fn keep_toggle(ui: &egui::Ui, track: Rect, id: egui::Id, label: &str, keep: bool) -> bool {
    let p = ui.painter();
    p.rect_filled(track, track.height() * 0.5, Color32::from_white_alpha(14));
    let half = vec2(track.width() * 0.5, track.height());
    let mut keep = keep;
    let mut focused = false;
    let mut labels = [(track.center(), "", WHITE); 2];
    for (index, (text, value)) in [("Keep", true), ("Remove", false)].into_iter().enumerate() {
        let seg = Rect::from_min_size(track.min + vec2(index as f32 * half.x, 0.), half);
        let response = ui
            .interact(seg, id.with(index), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, keep == value, format!("{text} {label}"))
        });
        if response.clicked() {
            keep = value;
        }
        focused |= response.has_focus();
        let hover = motion::control(ui.ctx(), id.with(("hover", index)), response.hovered() || response.has_focus());
        let on = motion::control(ui.ctx(), id.with(("on", index)), keep == value);
        let rest = muted_ink().lerp_to_gamma(WHITE, hover);
        let ink = rest.lerp_to_gamma(if value { WHITE } else { AMBER }, on);
        // Labels are drawn after the thumb below.
        labels[index] = (seg.center(), text, ink);
    }
    // The thumb slides between the two halves instead of jumping.
    let slide = motion::control(ui.ctx(), id.with("thumb"), !keep);
    let thumb = Rect::from_min_size(track.min + vec2(slide * half.x, 0.), half).shrink(3.);
    paint_glass_capsule(
        ui,
        thumb,
        GlassMode::CapsulePill,
        SURFACE_ELEVATED,
        0.84,
        Color32::from_white_alpha(150),
        0.,
        0.,
        if focused { BLUE } else { Color32::TRANSPARENT },
        1.0,
    );
    for (center, text, ink) in labels {
        ui.painter().text(center, Align2::CENTER_CENTER, text, sub_bold_font(12.2), ink);
    }
    keep
}

/// Asks which Microsoft products the user relies on before anything is removed.
/// `keep` is (Bing, Office).
/// `t` is the open animation (0 hidden, 1 shown); choices are ignored while it fades out.
pub(super) fn dialog(ctx: &egui::Context, keep: &mut (bool, bool), t: f32) -> Option<Choice> {
    let mut frame = egui::Frame::popup(&ctx.style())
        .inner_margin(egui::Margin::same(24))
        .corner_radius(egui::CornerRadius::same(18));
    frame.fill = frame.fill.gamma_multiply(t);
    frame.stroke.color = frame.stroke.color.gamma_multiply(t);
    frame.shadow.color = frame.shadow.color.gamma_multiply(t);
    // Rises 14pt into place while fading in.
    frame.outer_margin.top = (14.0 * (1.0 - t)) as i8;
    let modal = egui::Modal::new(egui::Id::new("quick_dopamine_dialog"))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha((190.0 * t) as u8))
        .show(ctx, |ui| {
            ui.multiply_opacity(t);
            let width = 380.0;
            let (rect, _) = ui.allocate_exact_size(vec2(width, 248.), Sense::hover());
            let p = ui.painter();
            p.text(rect.left_top(), Align2::LEFT_TOP, "Quick Dopamine", bold_font(20.), WHITE);
            p.text(
                rect.left_top() + vec2(0., 32.),
                Align2::LEFT_TOP,
                "Turns off telemetry and ads, applies safe tweaks\nand removes preinstalled bloat.",
                reg_font(12.5),
                muted_ink(),
            );
            let mut y = rect.top() + 92.;
            for (index, (title, detail, value)) in [
                ("Bing", "Start web search, News, Weather", &mut keep.0),
                ("Microsoft Office", "365, OneNote, Outlook, Teams", &mut keep.1),
            ]
            .into_iter()
            .enumerate()
            {
                let p = ui.painter();
                p.text(pos2(rect.left(), y + 9.), Align2::LEFT_CENTER, title, bold_font(13.1), WHITE);
                p.text(pos2(rect.left(), y + 27.), Align2::LEFT_CENTER, detail, reg_font(12.), muted_ink());
                let track = Rect::from_min_size(pos2(rect.right() - 150., y + 2.), vec2(150., 32.));
                *value = keep_toggle(ui, track, ui.id().with(("quick_keep", index)), title, *value);
                y += 52.;
            }

            let action = Action::Ready { label: "Debloat".into(), deep: true };
            let w = action.width(ui);
            let confirm = Rect::from_min_size(pos2(rect.right() - w, rect.bottom() - 32.), vec2(w, 32.));
            let response = button_response(ui, confirm, "quick_confirm", "Debloat", true);
            let hover = button_hover(ui, &response, true);
            let press = button_press(ui, &response, true);
            action.paint(ui, response.id, confirm, Motion { alpha: 1.0, press, hover, focused: response.has_focus() });
            let cancel = Rect::from_min_size(pos2(confirm.left() - 92., confirm.top() + 2.), vec2(80., 28.));
            ui.painter().text(
                pos2(rect.left(), confirm.center().y),
                Align2::LEFT_CENTER,
                "App removal can't be undone",
                reg_font(11.5),
                muted_ink(),
            );
            if button(ui, cancel, "quick_cancel", "Cancel", true, false).clicked() {
                return Some(Choice::Cancel);
            }
            response.clicked().then_some(Choice::Confirm)
        });
    if t < 0.99 {
        return None;
    }
    if modal.should_close() {
        return Some(Choice::Cancel);
    }
    modal.inner
}
