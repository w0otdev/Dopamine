//! iOS 26-style pull-down menu shared by every dropdown in the app.
//!
//! The button is the same glass pill as the other toolbar buttons, with the
//! up/down chevron SF Symbol. The menu is a floating glass panel that springs
//! out of the button (scale + fade from the anchor edge), with a checkmark
//! column for the current item and a rounded highlight on hover.

use super::clean_button::paint_glass_pill;
use super::{motion, paint_line, sub_bold_font};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::draw_check_icon;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Ui};

const BLUE: Color32 = Color32::from_rgb(0x0A, 0x84, 0xFF);
const ROW_H: f32 = 34.0;
const PAD: f32 = 6.0;
const CHECK_COL: f32 = 30.0;

// chevron.up.chevron.down
fn chevrons(p: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    p.add(egui::Shape::line(
        vec![c + vec2(-3., -1.8), c + vec2(0., -4.8), c + vec2(3., -1.8)],
        stroke,
    ));
    p.add(egui::Shape::line(
        vec![c + vec2(-3., 1.8), c + vec2(0., 4.8), c + vec2(3., 1.8)],
        stroke,
    ));
}

/// Returns the newly picked index (never the one already selected).
pub(super) fn dropdown(
    ui: &Ui,
    rect: Rect,
    id: Id,
    label: &str,
    options: &[impl AsRef<str>],
    selected: Option<usize>,
    enabled: bool,
    option_help: Option<&dyn Fn(usize) -> String>,
) -> Option<usize> {
    let popup = id.with("menu");
    let response = ui.interact(
        rect,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, enabled, label));
    if enabled && response.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    let open = ui.memory(|m| m.is_popup_open(popup));
    if open && !enabled {
        ui.memory_mut(|m| m.close_popup());
    }
    let open = enabled && open;
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let hover = motion::control(
        ui.ctx(),
        id.with("hover"),
        enabled && (response.hovered() || response.has_focus() || open),
    );
    let press = motion::control(
        ui.ctx(),
        id.with("press"),
        enabled && response.is_pointer_button_down_on(),
    );
    let alpha = 0.45 + 0.55 * motion::control(ui.ctx(), id.with("enabled"), enabled);
    paint_glass_pill(
        ui,
        rect,
        Color32::from_rgb(0x23, 0x23, 0x26)
            .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover),
        0.78,
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        press,
        if enabled && response.has_focus() {
            BLUE
        } else {
            Color32::TRANSPARENT
        },
        Color32::BLACK,
        alpha,
    );
    let ink = Color32::from_rgb(0xD1, 0xD1, 0xD6)
        .lerp_to_gamma(Color32::WHITE, hover)
        .gamma_multiply(alpha);
    let p = ui.painter();
    paint_line(
        p,
        pos2(rect.left() + 13., rect.center().y),
        Align2::LEFT_CENTER,
        label,
        sub_bold_font(12.2),
        ink,
        rect.width() - 38.,
    );
    chevrons(
        p,
        pos2(rect.right() - 14., rect.center().y),
        ink.gamma_multiply(0.75),
    );

    let t = motion::control(ui.ctx(), popup.with("open"), open);
    if t <= 0.001 {
        return None;
    }

    let font = sub_bold_font(13.0);
    let widest = ui.fonts(|fonts| {
        options
            .iter()
            .map(|option| {
                fonts
                    .layout_no_wrap(option.as_ref().to_owned(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            })
            .fold(0.0, f32::max)
    });
    let screen = ui.ctx().screen_rect().shrink(8.0);
    let width = (widest + CHECK_COL + 2. * PAD + 18.)
        .max(rect.width())
        .max(150.)
        .min(screen.width());
    let desired = options.len() as f32 * ROW_H + 2. * PAD;
    let space_below = screen.bottom() - rect.bottom() - 6.0;
    let space_above = rect.top() - screen.top() - 6.0;
    let below = desired <= space_below || space_below >= space_above;
    let height = desired.min(space_below.max(space_above));
    let top = if below {
        rect.bottom() + 6.
    } else {
        rect.top() - 6. - height
    };
    let left = rect.left().min(screen.right() - width).max(screen.left());
    let full = Rect::from_min_size(pos2(left, top), vec2(width, height));

    // Springs out of the edge that touches the button.
    let anchor = pos2(
        rect.center().x.clamp(full.left(), full.right()),
        if below { full.top() } else { full.bottom() },
    );
    let scale = 0.82 + 0.18 * t;
    let panel = Rect::from_min_max(
        anchor + (full.min - anchor) * scale,
        anchor + (full.max - anchor) * scale,
    );

    let mut chosen = None;
    let opacity = ui.opacity();
    let interactive = open && t >= 0.9 && opacity >= 0.8;
    egui::Area::new(popup)
        .fade_in(false)
        .order(egui::Order::Foreground)
        .fixed_pos(full.min)
        .default_size(full.size())
        .interactable(open)
        .show(ui.ctx(), |ui| {
            ui.multiply_opacity(opacity);
            ui.allocate_exact_size(full.size(), Sense::hover());
            paint_glass(
                ui,
                panel,
                GlassSpec {
                    mode: GlassMode::CapsulePill,
                    corner_radius: 16. * scale,
                    bevel: 5.0,
                    dispersion: 1.0,
                    press: 0.0,
                    hover: 0.0,
                    tint: Color32::from_rgb(0x26, 0x26, 0x2A),
                    tint_opacity: 0.92,
                    rim: Color32::from_white_alpha(170),
                    backdrop_a: Color32::from_rgb(0x12, 0x12, 0x14),
                    backdrop_b: Color32::TRANSPARENT,
                    backdrop_split: 0.0,
                    focus: Color32::TRANSPARENT,
                    alpha: t,
                },
            );
            ui.multiply_opacity(t);
            let list = panel.shrink(PAD * scale);
            let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("choices").max_rect(list));
            pane.set_clip_rect(ui.clip_rect().intersect(list));
            pane.spacing_mut().item_spacing.y = 0.0;
            let row_height = ROW_H * scale;
            egui::ScrollArea::vertical()
                .id_salt(popup)
                .min_scrolled_height(0.0)
                .auto_shrink([false, false])
                .show_rows(&mut pane, row_height, options.len(), |ui, visible| {
                    for index in visible {
                        let (_, row) = ui.allocate_space(vec2(ui.available_width(), row_height));
                        if !ui.is_rect_visible(row) {
                            continue;
                        }
                        let label = options[index].as_ref();
                        let sense = if interactive {
                            Sense::click()
                        } else {
                            Sense::hover()
                        };
                        let response = ui.interact(row, popup.with(index), sense);
                        let hot = interactive && (response.hovered() || response.has_focus());
                        let checked = selected == Some(index);
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                interactive,
                                checked,
                                label,
                            )
                        });
                        if hot {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let hover = motion::control(ui.ctx(), response.id.with("hover"), hot);
                        let p = ui.painter();
                        if hover > 0.0 {
                            p.rect_filled(row, 10., Color32::from_white_alpha((22. * hover) as u8));
                        }
                        let mark = motion::control(ui.ctx(), response.id.with("checked"), checked);
                        if mark > 0.0 {
                            draw_check_icon(
                                p,
                                row.left_center() + vec2(15., 0.),
                                10.,
                                Color32::WHITE.gamma_multiply(mark),
                            );
                        }
                        let (_, clipped) = paint_line(
                            p,
                            row.left_center() + vec2(CHECK_COL, 0.0),
                            Align2::LEFT_CENTER,
                            label,
                            font.clone(),
                            Color32::WHITE,
                            row.width() - CHECK_COL - 8.0,
                        );
                        if interactive && response.clicked() {
                            chosen = Some(index);
                        }
                        if hot && (clipped || option_help.is_some()) {
                            response.on_hover_ui(|ui| {
                                if clipped {
                                    ui.label(label);
                                }
                                if let Some(help) = option_help {
                                    ui.label(help(index));
                                }
                            });
                        }
                    }
                });
        });

    let clicked_outside = open
        && ui.input(|i| {
            i.pointer.any_click()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|pos| !full.contains(pos) && !rect.contains(pos))
        });
    if chosen.is_some() || clicked_outside {
        ui.memory_mut(|m| m.close_popup());
    }
    chosen.filter(|&index| Some(index) != selected)
}
