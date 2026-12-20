use super::clean_button::paint_glass_pill;
use super::{
    bold_font, button, button_hover, button_press, button_response, controls, motion, muted_ink,
    paint_glass_capsule, paint_line, press_rect, reg_font, sheet, sub_bold_font, AMBER, BLUE,
    SURFACE_ELEVATED, WHITE,
};
use crate::glass_ui::GlassMode;
use crate::tweaks::{self, debloat, Pick, Risk, Row};
use eframe::egui::{self, vec2, Align2, Color32, Rect, Sense, Ui};
use std::io;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const INK: Color32 = Color32::from_rgb(0x0A, 0x0D, 0x11);

pub(super) fn buttons(card: Rect) -> (Rect, Rect) {
    let bounds = Rect::from_min_size(
        card.min + vec2(super::PAD_X + 6., 70.),
        vec2(card.width() - 2. * super::PAD_X - 12., 48.),
    );
    let more = Rect::from_min_size(bounds.right_center() - vec2(126., 20.), vec2(126., 40.));
    (bounds.with_max_x(more.left() - 12.), more)
}

fn copy(pick: Option<Pick>) -> (&'static str, &'static str) {
    match pick {
        Some(Pick::Set(_)) => (
            "Quick Dopamine",
            "Hide Windows tips and suggested app installs for this account",
        ),
        Some(Pick::Undo) => (
            "Restore suggestions",
            "Bring back your saved Windows tips and app suggestions",
        ),
        None => ("Quick Dopamine", "No suggestion settings to change"),
    }
}

pub(super) fn suggestions(
    ui: &Ui,
    rect: Rect,
    pick: Option<Pick>,
    labels: &mut motion::Blend<Option<Pick>>,
    active: bool,
) -> Option<Pick> {
    let time = ui.input(|i| i.time);
    let layers = labels.frame(ui.ctx(), time, pick);
    let (label, detail) = copy(pick);
    let enabled = active
        && pick.is_some()
        && layers
            .iter()
            .any(|&(shown, amount)| shown == pick && amount > 0.92);
    let response = button_response(ui, rect, ("quick", label), detail, enabled);
    let hover = button_hover(ui, &response, enabled);
    let press = button_press(ui, &response, enabled);
    let draw = press_rect(rect, press);
    let fill = AMBER
        .blend(Color32::from_white_alpha((48.0 * hover) as u8))
        .blend(Color32::from_black_alpha((36.0 * press) as u8));
    let focus = if response.has_focus() {
        WHITE
    } else {
        Color32::TRANSPARENT
    };
    let alpha =
        0.5 + 0.5 * motion::control(ui.ctx(), ui.id().with("suggestion_enabled"), pick.is_some());
    paint_glass_pill(
        ui,
        draw,
        fill,
        0.86,
        Color32::from_rgb(0xFF, 0xE2, 0xA8),
        hover,
        press,
        focus,
        Color32::BLACK,
        alpha,
    );
    for (value, amount) in layers {
        if amount <= 0.0 {
            continue;
        }
        let (heading, caption) = copy(value);
        let shift = if value == pick {
            1.0 - amount
        } else {
            amount - 1.0
        };
        let ink = INK.gamma_multiply(amount * amount);
        ui.painter().text(
            draw.center() + vec2(0., -8. + shift * 3.),
            Align2::CENTER_CENTER,
            heading,
            bold_font(15.),
            ink,
        );
        ui.painter().text(
            draw.center() + vec2(0., 10. + shift * 5.),
            Align2::CENTER_CENTER,
            caption,
            sub_bold_font(11.5),
            ink.gamma_multiply(0.72),
        );
    }
    pick.filter(|_| enabled && response.clicked())
}

pub(super) enum Action {
    Apply(Vec<usize>),
    Remove(Vec<debloat::App>),
}

struct OptionRow<T> {
    value: T,
    label: String,
    detail: String,
    moderate: bool,
    checked: bool,
    thumb: motion::Slide,
}

fn choices<T>(ui: &mut Ui, entries: &mut [OptionRow<T>], time: f64, active: bool) -> usize {
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().show_rows(ui, 36.0, entries.len(), |ui, range| {
        for index in range {
            let entry = &mut entries[index];
            let (_, row) = ui.allocate_space(vec2(ui.available_width() - 8.0, 36.0));
            let id = ui.id().with(("option", index));
            let sense = if active {
                Sense::click()
            } else {
                Sense::hover()
            };
            let response = ui.interact(row, id, sense);
            if active && response.clicked() {
                entry.checked = !entry.checked;
            }
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    active,
                    entry.checked,
                    &entry.label,
                )
            });
            let hot = active && (response.hovered() || response.has_focus());
            let pressed = active && response.is_pointer_button_down_on();
            let t = entry
                .thumb
                .position(ui.ctx(), time, usize::from(entry.checked));
            controls::switch(
                ui,
                id,
                row.right_center() - vec2(28.0, 0.0),
                t,
                hot,
                pressed,
                true,
            );
            let font = bold_font(12.5);
            let width = row.width() - if entry.moderate { 145.0 } else { 74.0 };
            paint_line(
                ui.painter(),
                row.left_center(),
                Align2::LEFT_CENTER,
                &entry.label,
                font,
                WHITE,
                width,
            );
            if entry.moderate {
                ui.painter().text(
                    row.right_center() - vec2(70.0, 0.0),
                    Align2::RIGHT_CENTER,
                    "Moderate",
                    sub_bold_font(11.5),
                    AMBER,
                );
            }
            if active {
                response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_ui(|ui| {
                        ui.set_max_width(390.0);
                        ui.label(&entry.label);
                        ui.label(&entry.detail);
                    });
            }
        }
    });
    entries.iter().filter(|entry| entry.checked).count()
}

enum Inventory {
    Idle,
    Reading(Receiver<io::Result<Vec<debloat::App>>>),
    Ready(Vec<OptionRow<debloat::App>>),
    Failed,
}

/// Only the visible tab can be applied. App removals always start empty.
pub(super) struct Options {
    suggestions: Vec<OptionRow<usize>>,
    apps: Inventory,
    app_tab: bool,
    thumb: motion::Slide,
    inventory_reveal: motion::Slide,
    totals: [sheet::Total; 2],
}

impl Options {
    pub(super) fn new(rows: &[Row]) -> Self {
        let suggestions = tweaks::suggested_indices(rows, true)
            .into_iter()
            .map(|index| {
                let row = &rows[index];
                let checked = row.risk == Risk::Safe;
                OptionRow {
                    value: index,
                    label: row.title.clone(),
                    detail: row.detail.to_owned(),
                    moderate: row.risk == Risk::Moderate,
                    checked,
                    thumb: motion::Slide::snappy(usize::from(checked)),
                }
            })
            .collect();
        Self {
            suggestions,
            apps: Inventory::Idle,
            app_tab: false,
            thumb: motion::Slide::snappy(0),
            inventory_reveal: motion::Slide::new(0),
            totals: Default::default(),
        }
    }

    fn read_apps(&mut self, ctx: &egui::Context) {
        let (sender, receiver) = mpsc::channel();
        self.apps = Inventory::Reading(receiver);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(debloat::installed());
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        if let Inventory::Reading(receiver) = &self.apps {
            match receiver.try_recv() {
                Ok(Ok(apps)) => {
                    self.apps = Inventory::Ready(
                        apps.into_iter()
                            .map(|app| OptionRow {
                                label: app.label().to_owned(),
                                detail: app.identity().to_owned(),
                                moderate: false,
                                checked: false,
                                thumb: motion::Slide::snappy(0),
                                value: app,
                            })
                            .collect(),
                    );
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => self.apps = Inventory::Failed,
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    pub(super) fn take_action(&mut self) -> Action {
        if !self.app_tab {
            let selected = self
                .suggestions
                .iter()
                .filter(|row| row.checked)
                .map(|row| row.value)
                .collect();
            return Action::Apply(selected);
        }
        let mut selected = Vec::new();
        if let Inventory::Ready(apps) = &self.apps {
            selected.extend(
                apps.iter()
                    .filter(|row| row.checked)
                    .map(|row| row.value.clone()),
            );
        }
        Action::Remove(selected)
    }

    fn tabs(&mut self, ui: &Ui, track: Rect, time: f64, active: bool) -> f32 {
        ui.painter()
            .rect_filled(track, 18.0, Color32::from_white_alpha(14));
        let half = vec2(track.width() * 0.5, track.height());
        let mut focused = false;
        let mut labels = [(track.center(), "", 0.0); 2];
        for (index, label) in ["Windows tweaks", "Remove apps"].into_iter().enumerate() {
            let segment = Rect::from_min_size(track.min + vec2(index as f32 * half.x, 0.0), half);
            let response = button_response(ui, segment, ("more", index), label, active);
            if active && response.clicked() {
                self.app_tab = index == 1;
                if self.app_tab && matches!(self.apps, Inventory::Idle) {
                    self.read_apps(ui.ctx());
                }
            }
            focused |= response.has_focus();
            labels[index] = (segment.center(), label, button_hover(ui, &response, active));
        }
        let t = self
            .thumb
            .position(ui.ctx(), time, usize::from(self.app_tab));
        let thumb = Rect::from_min_size(track.min + vec2(t * half.x, 0.), half).shrink(3.);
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
        for (index, (center, text, hover)) in labels.into_iter().enumerate() {
            let amount = 1.0 - (index as f32 - t).abs();
            let color = muted_ink().lerp_to_gamma(WHITE, amount.max(hover));
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                text,
                sub_bold_font(13.0),
                color,
            );
        }
        t
    }

    fn tweaks(&mut self, ui: &mut Ui, rect: Rect, time: f64, active: bool) -> usize {
        ui.painter().text(
            rect.left_top(),
            Align2::LEFT_TOP,
            "Choose the settings to change. Originals are saved in Backups.",
            reg_font(12.5),
            muted_ink(),
        );
        let list = rect.shrink2(vec2(0., 40.));
        if self.suggestions.is_empty() {
            ui.painter().text(
                list.center(),
                Align2::CENTER_CENTER,
                "No additional tweaks available",
                bold_font(13.),
                WHITE,
            );
            return 0;
        }
        let mut pane = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("tweaks_preview")
                .max_rect(list),
        );
        pane.set_clip_rect(ui.clip_rect().intersect(list));
        choices(&mut pane, &mut self.suggestions, time, active)
    }

    fn applications(&mut self, ui: &mut Ui, rect: Rect, time: f64, active: bool) -> usize {
        ui.painter().text(
            rect.left_top(),
            Align2::LEFT_TOP,
            "Choose apps to remove from this account. Local app data may be lost.",
            reg_font(12.5),
            muted_ink(),
        );
        let list = rect.shrink2(vec2(0., 40.));
        let loaded = matches!(self.apps, Inventory::Ready(_) | Inventory::Failed);
        let reveal = self
            .inventory_reveal
            .position(ui.ctx(), time, usize::from(loaded));
        if reveal < 1.0 {
            let mut waiting = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("reading_apps")
                    .max_rect(list),
            );
            waiting.multiply_opacity(1.0 - reveal);
            controls::loading(&waiting, list.center(), time, None);
            waiting.painter().text(
                list.center() + vec2(0., 15.),
                Align2::CENTER_CENTER,
                "Finding installed apps…",
                sub_bold_font(13.),
                WHITE,
            );
        }
        let mut selected = 0;
        if reveal > 0.0 {
            let mut pane =
                ui.new_child(egui::UiBuilder::new().id_salt("app_choices").max_rect(list));
            pane.set_clip_rect(ui.clip_rect().intersect(list));
            pane.multiply_opacity(reveal);
            match &mut self.apps {
                Inventory::Ready(apps) if !apps.is_empty() => {
                    selected = choices(&mut pane, apps, time, active && reveal > 0.9);
                }
                Inventory::Failed => {
                    pane.painter().text(
                        list.center() - vec2(0., 22.),
                        Align2::CENTER_CENTER,
                        "Windows couldn’t list the apps.",
                        reg_font(13.),
                        muted_ink(),
                    );
                    let retry =
                        Rect::from_center_size(list.center() + vec2(0., 16.), vec2(88., 30.));
                    if button(&pane, retry, "read_again", "Retry", true, false).clicked() && active
                    {
                        self.read_apps(ui.ctx());
                    }
                }
                Inventory::Ready(_) => {
                    pane.painter().text(
                        list.center(),
                        Align2::CENTER_CENTER,
                        "No bundled apps found",
                        reg_font(13.),
                        muted_ink(),
                    );
                }
                _ => {}
            }
        }
        selected
    }

    pub(super) fn show(
        ui: &mut Ui,
        options: &mut Self,
        phase: sheet::Phase,
    ) -> Option<sheet::Choice> {
        options.poll();
        let time = ui.input(|i| i.time);
        let (rect, _) = ui.allocate_exact_size(vec2(464., 310.), Sense::hover());
        let track = Rect::from_min_size(rect.min, vec2(rect.width(), 36.));
        let t = options.tabs(ui, track, time, phase.interactive);
        let body = rect.with_min_y(track.bottom() + 16.);
        let mut choice = None;
        for (apps, alpha) in [(false, 1.0 - t), (true, t)] {
            if alpha <= 0.0 {
                continue;
            }
            let active = phase.interactive && apps == options.app_tab && alpha >= 0.9;
            let mut pane = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("preview", apps))
                    .max_rect(body),
            );
            pane.multiply_opacity(alpha * alpha);
            let (selected, label) = if apps {
                (
                    options.applications(&mut pane, body, time, active),
                    "Remove selected",
                )
            } else {
                (
                    options.tweaks(&mut pane, body, time, active),
                    "Apply selected",
                )
            };
            options.totals[usize::from(apps)].show(&pane, body, time, selected, 0, 0);
            let result = sheet::actions(&pane, body, label, selected > 0, active);
            if active {
                choice = result;
            }
        }
        choice
    }
}
