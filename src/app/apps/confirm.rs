use super::{motion, paint_line, reg_font, sheet, size_label, App, Leftover, Row};
use crate::app::{bold_font, review, SYSTEM_BLUE};
use eframe::egui::{self, vec2, Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui};
use std::sync::Arc;

const WHITE: Color32 = Color32::WHITE;
const LABEL: Color32 = Color32::from_gray(185);

pub(super) enum Action {
    Uninstall(Arc<App>),
    Cleanup(Arc<App>, Vec<Arc<Leftover>>),
}

pub(super) enum Prompt {
    Uninstall {
        app: Arc<App>,
        size: String,
    },
    Leftovers {
        app: Arc<App>,
        entries: Vec<(Arc<Leftover>, bool)>,
    },
}

impl Prompt {
    pub(super) fn uninstall(row: &Row) -> Self {
        Self::Uninstall {
            app: row.app.clone(),
            size: row.size_label(),
        }
    }

    pub(super) fn leftovers(app: Arc<App>, items: Vec<Leftover>) -> Self {
        Self::Leftovers {
            app,
            entries: items
                .into_iter()
                .map(|item| (Arc::new(item), true))
                .collect(),
        }
    }

    pub(super) fn accept(&mut self) -> Action {
        match self {
            Self::Uninstall { app, .. } => Action::Uninstall(app.clone()),
            Self::Leftovers { app, entries } => Action::Cleanup(
                app.clone(),
                entries
                    .iter()
                    .filter(|(_, checked)| *checked)
                    .map(|(item, _)| item.clone())
                    .collect(),
            ),
        }
    }

    pub(super) fn draw(
        ui: &mut Ui,
        prompt: &mut Self,
        phase: sheet::Phase,
    ) -> Option<sheet::Choice> {
        match prompt {
            Self::Uninstall { app, size } => {
                let (_, rect) = ui.allocate_space(vec2(472., 300.));
                let p = ui.painter();
                p.text(
                    rect.min,
                    Align2::LEFT_TOP,
                    "Uninstall this app?",
                    bold_font(20.),
                    WHITE,
                );
                let location = app
                    .folder
                    .as_deref()
                    .and_then(|p| p.to_str())
                    .unwrap_or(app.identity());
                let fields = [
                    ("Name", app.name.as_str()),
                    ("Publisher", app.publisher.as_str()),
                    ("Version", app.version.as_str()),
                    ("Size", size.as_str()),
                    ("Installed for", app.scope()),
                    ("Location", location),
                    ("Uninstaller", app.uninstaller()),
                ];
                for (index, (label, value)) in fields.into_iter().enumerate() {
                    let origin = rect.min + vec2(0., 48. + index as f32 * 23.);
                    p.text(origin, Align2::LEFT_CENTER, label, reg_font(12.3), LABEL);
                    let value = if value.is_empty() { "Unknown" } else { value };
                    let font = if index == 0 {
                        bold_font(14.)
                    } else {
                        reg_font(12.3)
                    };
                    let (bounds, cut) = paint_line(
                        p,
                        origin + vec2(106., 0.),
                        Align2::LEFT_CENTER,
                        value,
                        font,
                        WHITE,
                        rect.width() - 106.,
                    );
                    if cut {
                        ui.interact(bounds, ui.id().with(("field", index)), Sense::hover())
                            .on_hover_text(value);
                    }
                }
                p.hline(
                    rect.x_range(),
                    rect.top() + 207.,
                    Stroke::new(1_f32, Color32::from_gray(57)),
                );
                p.text(rect.min + vec2(0., 219.), Align2::LEFT_TOP,
                    "The uninstaller may remove app data. You can review any\nremaining files and registry entries before deleting them.",
                    reg_font(12.3), LABEL);
                actions(
                    ui,
                    rect,
                    "Cancel",
                    "Uninstall",
                    phase.interactive,
                    app.can_remove(),
                )
            }
            Self::Leftovers { app, entries } => review_items(ui, app, entries, phase),
        }
    }
}

fn review_items(
    ui: &mut Ui,
    app: &App,
    entries: &mut [(Arc<Leftover>, bool)],
    phase: sheet::Phase,
) -> Option<sheet::Choice> {
    let (_, rect) = ui.allocate_space(vec2(524., 138. + 44. * entries.len().min(5) as f32));
    let painter = ui.painter().clone();
    let p = &painter;
    let active = phase.interactive;
    let title = p.text(
        rect.min,
        Align2::LEFT_TOP,
        "Review leftovers",
        bold_font(20.),
        WHITE,
    );
    paint_line(
        p,
        title.right_center() + vec2(12., 1.),
        Align2::LEFT_CENTER,
        &app.name,
        reg_font(13.),
        LABEL,
        rect.width() - title.width() - 12.,
    );
    p.text(
        rect.min + vec2(0., 33.),
        Align2::LEFT_TOP,
        "Selected files and registry entries will be permanently deleted.",
        reg_font(12.5),
        LABEL,
    );
    let select_rect = Rect::from_min_size(rect.min + vec2(0., 56.), vec2(rect.width(), 26.));
    let count = entries.iter().filter(|(_, yes)| *yes).count();
    let mut all = count == entries.len();
    let (_, changed, ink) = review::checkbox(
        ui,
        select_rect,
        ui.id().with("leftover_all"),
        "Select all",
        &mut all,
        active,
        count > 0 && count < entries.len(),
    );
    if changed {
        for (_, checked) in entries.iter_mut() {
            *checked = all;
        }
    }
    p.text(
        select_rect.left_center() + vec2(31., 0.),
        Align2::LEFT_CENTER,
        "Select all",
        bold_font(12.5),
        ink,
    );
    let list = rect
        .with_min_y(rect.top() + 85.)
        .with_max_y(rect.bottom() - 53.);
    let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("leftovers").max_rect(list));
    pane.set_clip_rect(ui.clip_rect().intersect(list));
    pane.spacing_mut().item_spacing.y = 0.;
    egui::ScrollArea::vertical()
        .min_scrolled_height(0.)
        .enable_scrolling(active)
        .show_rows(&mut pane, 44., entries.len(), |ui, range| {
            for index in range {
                let (item, checked) = &mut entries[index];
                let (_, row) = ui.allocate_space(vec2(list.width() - 8., 44.));
                let id = ui.id().with(("leftover", index));
                let (response, _, ink) =
                    review::checkbox(ui, row, id, &item.label, checked, active, false);
                let start = row.left_center() + vec2(31., 0.);
                let p = ui.painter();
                let (_, cut_name) = paint_line(
                    p,
                    start - vec2(0., 8.),
                    Align2::LEFT_CENTER,
                    &item.label,
                    bold_font(12.8),
                    ink,
                    row.width() - 130.,
                );
                let (_, cut_path) = paint_line(
                    p,
                    start + vec2(0., 9.),
                    Align2::LEFT_CENTER,
                    &item.location,
                    reg_font(11.3),
                    LABEL,
                    row.width() - 36.,
                );
                let tag = item
                    .bytes
                    .map(size_label)
                    .unwrap_or_else(|| "Registry".into());
                p.text(
                    row.right_center() - vec2(6., 8.),
                    Align2::RIGHT_CENTER,
                    tag,
                    reg_font(11.8),
                    LABEL,
                );
                if cut_name || cut_path {
                    response.on_hover_ui(|ui| {
                        ui.label(&item.label);
                        ui.label(&item.location);
                    });
                }
            }
        });
    let selected = entries.iter().filter(|(_, yes)| *yes).count();
    p.text(
        rect.left_bottom() - vec2(0., 16.),
        Align2::LEFT_CENTER,
        format!("{selected} of {} selected", entries.len()),
        reg_font(12.),
        LABEL,
    );
    actions(
        ui,
        rect,
        "Keep leftovers",
        "Delete selected",
        active,
        selected > 0,
    )
}

fn actions(
    ui: &Ui,
    rect: Rect,
    cancel: &str,
    confirm: &str,
    active: bool,
    enabled: bool,
) -> Option<sheet::Choice> {
    let width = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), bold_font(13.), WHITE)
            .size()
            .x
            + 32.
    };
    let confirm_rect = Rect::from_min_size(
        rect.right_bottom() - vec2(width(confirm), 32.),
        vec2(width(confirm), 32.),
    );
    let cancel_rect = Rect::from_min_size(
        confirm_rect.left_top() - vec2(width(cancel) + 10., 0.),
        vec2(width(cancel), 32.),
    );
    for (label, bounds, destructive) in
        [(cancel, cancel_rect, false), (confirm, confirm_rect, true)]
    {
        let id = ui.id().with(("apps_prompt", label));
        let allowed = active && (!destructive || enabled);
        let response = ui.interact(
            bounds,
            id,
            if allowed {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, allowed, label));
        let focus = allowed && response.has_focus();
        let hover = motion::control(
            ui.ctx(),
            id.with("hover"),
            allowed && (response.hovered() || focus),
        );
        let press = motion::control(
            ui.ctx(),
            id.with("press"),
            allowed && response.is_pointer_button_down_on(),
        );
        let shape = Rect::from_center_size(bounds.center(), bounds.size() * (1. - 0.04 * press));
        let alpha = if !enabled && destructive { 0.4 } else { 1. };
        let base = if destructive {
            Color32::from_rgb(210, 45, 48)
        } else {
            Color32::from_gray(60)
        };
        ui.painter().rect_filled(
            shape,
            16.,
            base.lerp_to_gamma(WHITE, hover * 0.13)
                .gamma_multiply(alpha),
        );
        if focus {
            ui.painter().rect_stroke(
                shape.expand(2.),
                18.,
                Stroke::new(1.5_f32, SYSTEM_BLUE),
                StrokeKind::Outside,
            );
        }
        ui.painter().text(
            bounds.center(),
            Align2::CENTER_CENTER,
            label,
            bold_font(13.),
            WHITE.gamma_multiply(alpha),
        );
        if allowed
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            return Some(if destructive {
                sheet::Choice::Confirm
            } else {
                sheet::Choice::Cancel
            });
        }
    }
    None
}
