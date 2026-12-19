mod advanced;
mod controls;
mod overview;
mod quick;

use overview::SECTIONS;
use super::dropdown::dropdown;

use super::{
    bold_font, clean_button, fit_text_with_ellipsis, last_toolbar_action, motion, reg_font,
    sub_bold_font, PAD_X,
};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::{draw_close_icon, draw_rescan_icon};
use crate::tweaks::{self, debloat, Batch, Group, Pick, Row};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke};
use std::borrow::Cow;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const WHITE: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
const BLUE: Color32 = Color32::from_rgb(10, 132, 255);
const GREEN: Color32 = Color32::from_rgb(48, 209, 88);
const AMBER: Color32 = Color32::from_rgb(255, 159, 10);
const RED: Color32 = Color32::from_rgb(255, 69, 58);
const SURFACE_ELEVATED: Color32 = Color32::from_rgb(0x2C, 0x2C, 0x2E);
const SYSTEM_GRAY2: Color32 = Color32::from_rgb(0x63, 0x63, 0x66);
const SYSTEM_GRAY3: Color32 = Color32::from_rgb(0x48, 0x48, 0x4A);

#[inline]
fn muted_ink() -> Color32 {
    Color32::from_rgba_unmultiplied(0xEB, 0xEB, 0xF5, 153)
}

#[inline]
fn tertiary_label() -> Color32 {
    Color32::from_rgba_unmultiplied(0xEB, 0xEB, 0xF5, 115)
}

#[inline]
fn system_fill() -> Color32 {
    Color32::from_rgba_unmultiplied(120, 120, 128, 92)
}

#[inline]
fn tertiary_fill() -> Color32 {
    Color32::from_rgba_unmultiplied(118, 118, 128, 61)
}

enum Update {
    Progress(usize, usize),
    Apps,
    Ready(Vec<Row>, Option<(String, Color32)>),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View {
    Home,
    Section(usize),
    Backups,
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let needle = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

impl View {
    fn includes(self, row: &Row, query: &str) -> bool {
        if self == Self::Backups {
            if !row.restorable() {
                return false;
            }
        } else if row.group == Group::Legacy {
            return false;
        }
        if !query.is_empty() {
            return contains_ignore_ascii_case(&row.title, query)
                || contains_ignore_ascii_case(row.detail, query)
                || contains_ignore_ascii_case(row.group.label(), query)
                || SECTIONS.iter().any(|section| {
                    section.groups.contains(&row.group)
                        && contains_ignore_ascii_case(section.label, query)
                });
        }
        match self {
            Self::Home => false,
            Self::Section(i) => SECTIONS[i].groups.contains(&row.group),
            Self::Backups => true,
        }
    }
}

pub(super) struct Page {
    rows: Vec<Row>,
    receiver: Option<Receiver<Update>>,
    progress: Option<(usize, usize)>,
    advanced: Option<advanced::Editor>,
    view: View,
    search: String,
    search_focused: bool,
    pending: String,
    notice: Option<(String, Color32)>,
    reveal: motion::Transition,
    // Quick Dopamine dialog answers: (keep Bing, keep Office).
    quick: Option<(bool, bool)>,
    // Last answers, so the dialog can fade out after closing.
    quick_last: (bool, bool),
    removing: bool,
}

impl Page {
    pub(super) fn new(pending: String) -> Self {
        let mut page = Self {
            rows: Vec::new(),
            receiver: None,
            progress: None,
            advanced: None,
            view: View::Home,
            search: String::new(),
            search_focused: false,
            pending,
            notice: None,
            reveal: motion::Transition::default(),
            quick: None,
            quick_last: (true, true),
            removing: false,
        };
        page.start(None, Vec::new());
        page
    }

    pub(super) fn writing(&self) -> bool {
        self.progress.is_some()
    }

    fn start(&mut self, batch: Option<Batch>, apps: Vec<&'static str>) {
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        self.progress = (batch.is_some() || !apps.is_empty()).then_some((0, 0));
        self.removing = false;
        self.notice = None;
        std::thread::spawn(move || {
            // Best effort: System Restore may be off, and each change still has its own backup.
            let restore_point = (batch.is_some() || !apps.is_empty()).then(tweaks::create_restore_point);
            let mut notice = batch.map(|batch| {
                let restarts = batch.restarts.join(" · ");
                match batch.apply(|done, total| {
                    let _ = sender.send(Update::Progress(done, total));
                }) {
                    Ok(()) => (format!("Changes saved. {restarts}"), GREEN),
                    Err(error) => (error.to_string(), AMBER),
                }
            });
            // A failed batch was rolled back; do not remove apps on top of it.
            if !apps.is_empty() && notice.as_ref().is_none_or(|(_, color)| *color == GREEN) {
                let _ = sender.send(Update::Apps);
                let saved = notice.take().map(|(text, _)| text).unwrap_or_default();
                notice = Some(match debloat::remove(&apps) {
                    Ok(count) => (format!("Removed {count} apps. {saved}"), GREEN),
                    Err(error) => (format!("App removal failed: {error}. {saved}"), AMBER),
                });
            }
            if matches!(restore_point, Some(Err(_))) {
                notice = notice.map(|(text, color)| {
                    (format!("{text} No restore point (System Restore is off)."), color)
                });
            }
            let _ = sender.send(Update::Ready(tweaks::load(), notice));
        });
    }

    fn poll(&mut self, ui: &egui::Ui, time: f64) {
        while let Some(receiver) = &self.receiver {
            match receiver.try_recv() {
                Ok(Update::Progress(done, total)) => self.progress = Some((done, total)),
                Ok(Update::Apps) => self.removing = true,
                Ok(Update::Ready(rows, notice)) => {
                    self.rows = rows;
                    self.rows.sort_by_key(|row| row.blocked.is_some());
                    self.notice = notice;
                    self.receiver = None;
                    self.progress = None;
                    self.removing = false;
                    self.reveal.start(time);
                    if !self.pending.is_empty() {
                        self.restore_selection();
                    }
                    ui.ctx().request_repaint();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.receiver = None;
                    self.progress = None;
                    self.notice = Some((
                        "Windows settings could not be loaded. Refresh to retry.".into(),
                        AMBER,
                    ));
                }
            }
        }
    }

    // Reconnect pending choices to fresh rows after a refresh or power plan edit.
    fn selection_id(row: &Row) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        row.group.hash(&mut hash);
        row.title.hash(&mut hash);
        hash.finish()
    }

    fn selection(&self) -> String {
        self.rows
            .iter()
            .filter_map(|row| {
                let value = match row.selected? {
                    Pick::Undo => "u".to_owned(),
                    Pick::Set(n) => n.to_string(),
                };
                Some(format!("{:x}-{value}", Self::selection_id(row)))
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn restore_selection(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        for item in pending.split(',') {
            let Some((index, value)) = item.split_once('-') else {
                continue;
            };
            let Ok(key) = u64::from_str_radix(index, 16) else {
                continue;
            };
            let Some(row) = self
                .rows
                .iter_mut()
                .find(|row| Self::selection_id(row) == key)
            else {
                continue;
            };
            if row.blocked.is_some() {
                continue;
            }
            if value == "u" && (row.restorable() || row.revertible()) {
                row.selected = Some(Pick::Undo);
            } else if let Ok(n) = value.parse::<usize>() {
                if n < row.options.len() && row.active() != Some(n) && row.group != Group::Legacy {
                    row.selected = Some(Pick::Set(n));
                }
            }
        }
        if self.selection() != pending {
            self.notice = Some((
                "Some settings changed. Only available choices were kept.".into(),
                AMBER,
            ));
        }
    }

    pub(super) fn back(&mut self, time: f64) -> bool {
        if self.writing() {
            return true;
        }
        if self.advanced.take().is_some() {
            self.pending = self.selection();
            self.start(None, Vec::new());
        } else if self.quick.take().is_some() {
            return true;
        } else if !self.search.trim().is_empty() {
            self.search.clear();
        } else if self.view != View::Home {
            self.view = View::Home;
        } else {
            return false;
        }
        self.reveal.start(time);
        true
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, card: Rect, footer: Rect) -> bool {
        let time = ui.input(|i| i.time);
        self.poll(ui, time);
        if let Some(editor) = &mut self.advanced {
            let t = self.reveal.progress(ui.ctx(), time);
            let offset = vec2(12.0 * (1.0 - t), 0.0);
            ui.multiply_opacity(t);
            if editor.show(ui, card.translate(offset), footer.translate(offset)) {
                self.back(time);
                ui.ctx().request_repaint();
            }
            return false;
        }

        // Finish drawing the outgoing page on the frame that starts the slide.
        let mut return_to_storage = false;
        if self.header(ui, card, time) {
            ui.ctx().request_repaint();
            return_to_storage = !self.back(time);
        }
        if self.receiver.is_some() {
            let mut progress_buf = String::new();
            let (label, fraction) = match self.progress {
                _ if self.removing => ("Removing preinstalled apps…", 1.0),
                Some((done, total)) if done < total => {
                    use std::fmt::Write;
                    let _ = write!(progress_buf, "Saving settings  ·  {done} of {total}");
                    (progress_buf.as_str(), done as f32 / total as f32)
                }
                Some(_) => ("Verifying settings…", 1.0),
                None => ("Reading Windows settings…", 0.0),
            };
            controls::loading(ui, card.center(), time, label, fraction);
            return return_to_storage;
        }

        let t = self.reveal.progress(ui.ctx(), time);
        let offset = vec2(12.0 * (1.0 - t), 0.0);
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("settings").max_rect(card));
        pane.multiply_opacity(t);
        if t < 0.5 {
            pane.disable();
        }
        let content = Rect::from_min_max(
            card.min + vec2(PAD_X, 64.0),
            footer.right_top() - vec2(PAD_X - 10.0, 10.0),
        );
        if self.view == View::Home && self.search.trim().is_empty() {
            let quick_rect = Rect::from_min_size(
                card.min + vec2(PAD_X + 6.0, 70.0),
                vec2(card.width() - 2.0 * PAD_X - 12.0, 48.0),
            );
            if quick::button_big(&pane, quick_rect.translate(offset)) {
                self.quick = Some((true, true));
            }
            let overview_bounds = Rect::from_min_max(
                card.min + vec2(PAD_X, 126.0),
                footer.right_top() - vec2(PAD_X, 8.0),
            );
            if let Some(i) = overview::show(&pane, overview_bounds.translate(offset), &self.rows) {
                self.view = View::Section(i);
                self.search.clear();
                self.reveal.start(time);
                ui.ctx().request_repaint();
            }
        } else {
            self.list(&mut pane, content, t);
        }
        self.footer(ui, footer, time);
        let open = motion::control(ui.ctx(), ui.id().with("quick_open"), self.quick.is_some());
        if open > 0.001 {
            let mut keep = self.quick.unwrap_or(self.quick_last);
            let choice = quick::dialog(ui.ctx(), &mut keep, open);
            if self.quick.is_some() {
                self.quick_last = keep;
                match choice {
                    None => self.quick = Some(keep),
                    Some(quick::Choice::Cancel) => self.quick = None,
                    Some(quick::Choice::Confirm) => {
                        self.quick = None;
                        self.quick_dopamine(keep);
                    }
                }
            }
            ui.ctx().request_repaint();
        }
        return_to_storage
    }

    fn quick_dopamine(&mut self, (keep_bing, keep_office): (bool, bool)) {
        let had_selection = self.rows.iter().any(|row| row.selected.is_some());
        tweaks::select_quick(&mut self.rows, keep_bing);
        let batch = match Batch::prepare(&self.rows) {
            Ok(batch) => Some(batch),
            // Everything is already applied: only the app removal is left to do.
            Err(_) if !had_selection && self.rows.iter().all(|row| row.selected.is_none()) => None,
            Err(error) => {
                self.notice = Some((error.to_string(), AMBER));
                return;
            }
        };
        self.start(batch, debloat::packages(keep_bing, keep_office));
    }

    fn header(&mut self, ui: &mut egui::Ui, card: Rect, time: f64) -> bool {
        let back = last_toolbar_action(card, 96.0);
        let refresh = Rect::from_min_size(back.left_top() - vec2(92., 0.), vec2(82., 28.));
        if self.receiver.is_none() {
            let power =
                matches!(self.view, View::Section(i) if SECTIONS[i].groups.contains(&Group::Power));
            let search = Rect::from_min_size(refresh.left_top() - vec2(207., 0.), vec2(194., 28.));
            let was_empty = self.search.trim().is_empty();
            self.search_box(ui, search);
            if self.search.trim().is_empty() != was_empty {
                self.reveal.start(time);
                ui.ctx().request_repaint();
            }
            if power && self.search.trim().is_empty() {
                if button(ui, refresh, "edit_plan", "Edit plan", true, false).clicked() {
                    match advanced::Editor::new() {
                        Ok(editor) => {
                            self.advanced = Some(editor);
                            self.reveal.start(time);
                        }
                        Err(error) => self.notice = Some((error.to_string(), AMBER)),
                    }
                    ui.ctx().request_repaint();
                }
            } else if refresh_button(ui, refresh) {
                self.pending = self.selection();
                self.start(None, Vec::new());
            }
        }

        let (title, destination) = if !self.search.trim().is_empty() {
            let title = if self.view == View::Backups {
                "Backups"
            } else {
                "Search results"
            };
            (title, "Back")
        } else {
            match self.view {
                View::Home => ("Tweak PC", "Storage"),
                View::Section(i) => (SECTIONS[i].label, "Tweak PC"),
                View::Backups => ("Backups", "Tweak PC"),
            }
        };
        ui.painter().text(
            card.min + vec2(PAD_X, 20.),
            Align2::LEFT_TOP,
            title,
            bold_font(24.),
            WHITE,
        );
        back_button(ui, back, destination, !self.writing())
    }

    fn search_box(&mut self, ui: &mut egui::Ui, search: Rect) {
        let has_query = !self.search.is_empty();
        let focused = self.search_focused;
        paint_glass(
            ui,
            search,
            GlassSpec {
                mode: GlassMode::CapsulePill,
                corner_radius: search.height() * 0.5,
                bevel: 4.0,
                dispersion: 0.9,
                press: 0.0,
                hover: f32::from(focused) * 0.25,
                tint: Color32::from_rgb(0x1D, 0x1D, 0x20),
                tint_opacity: 0.85,
                rim: if focused {
                    Color32::from_rgba_unmultiplied(64, 156, 255, 190)
                } else {
                    Color32::from_white_alpha(65)
                },
                backdrop_a: Color32::from_rgb(0x00, 0x00, 0x00),
                backdrop_b: Color32::TRANSPARENT,
                backdrop_split: 0.0,
                focus: if focused { BLUE } else { Color32::TRANSPARENT },
                alpha: 1.0,
            },
        );
        let field = Rect::from_min_max(
            search.min + vec2(29., 3.),
            search.max - vec2(if has_query { 26. } else { 12. }, 3.),
        );
        let mut input = ui.new_child(egui::UiBuilder::new().id_salt("search_box").max_rect(field));
        let hint = if self.view == View::Backups {
            "Search backups"
        } else {
            "Search all settings  (Ctrl+F)"
        };
        let response = input.put(
            field,
            egui::TextEdit::singleline(&mut self.search)
                .frame(false)
                .font(reg_font(12.5))
                .hint_text(
                    egui::RichText::new(hint)
                        .font(reg_font(12.5))
                        .color(tertiary_label()),
                ),
        );
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            response.request_focus();
        }
        let focused_now = response.has_focus();
        if focused_now != self.search_focused {
            self.search_focused = focused_now;
            ui.ctx().request_repaint();
        }
        let focused = focused_now;

        let icon_color = if focused { WHITE } else { muted_ink() };
        let center = search.left_center() + vec2(15., -0.5);
        ui.painter()
            .circle_stroke(center, 4.3, Stroke::new(1.5_f32, icon_color));
        ui.painter().line_segment(
            [center + vec2(3.3, 3.3), center + vec2(6.5, 6.5)],
            Stroke::new(1.5_f32, icon_color),
        );
        if has_query {
            let clear =
                Rect::from_center_size(search.right_center() - vec2(14., 0.), vec2(22., 22.));
            let reset = ui
                .interact(clear, ui.id().with("clear_search"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            reset.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Clear search")
            });
            let hot = reset.hovered() || reset.has_focus();
            ui.painter().circle_filled(
                clear.center(),
                8.0,
                if hot { SYSTEM_GRAY2 } else { SYSTEM_GRAY3 },
            );
            draw_close_icon(
                ui.painter(),
                clear.center(),
                8.5,
                if hot {
                    WHITE
                } else {
                    Color32::from_white_alpha(220)
                },
            );
            if reset.clicked() {
                self.search.clear();
                response.request_focus();
            }
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, list: Rect, t: f32) {
        let query = self.search.trim();
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("list").max_rect(list));
        pane.set_clip_rect(ui.clip_rect().intersect(list));
        let mut count = 0;
        let scroll = egui::ScrollArea::vertical()
            .id_salt(self.view)
            .auto_shrink([false, false]);
        scroll.show(&mut pane, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let row_w = ui.available_width() - 10.0;
            for (index, row) in self.rows.iter_mut().enumerate() {
                if !self.view.includes(row, query) {
                    continue;
                }
                let (_, rect) = ui.allocate_space(vec2(row_w, 52.0));
                count += 1;
                if ui.is_rect_visible(rect) {
                    let slide = (1.0 - t) * (8.0 + count.min(6) as f32 * 2.0);
                    if controls::setting(
                        ui,
                        rect.translate(vec2(slide, 0.0)),
                        index,
                        row,
                        self.view == View::Backups,
                    ) {
                        self.notice = None;
                        ui.ctx().request_repaint();
                    }
                }
            }
        });
        if count == 0 {
            let text = if self.view == View::Backups && query.is_empty() {
                "No saved settings to restore"
            } else {
                "No matching settings"
            };
            ui.painter().text(
                list.center(),
                Align2::CENTER_CENTER,
                text,
                sub_bold_font(14.),
                muted_ink(),
            );
        }
    }

    fn footer(&mut self, ui: &egui::Ui, rect: Rect, time: f64) {
        let query_empty = self.search.trim().is_empty();
        let left = rect.left() + PAD_X;
        let mut end = rect.right() - PAD_X;
        let y = rect.center().y;
        let selected = self
            .rows
            .iter()
            .filter(|row| row.selected.is_some())
            .count();
        let batch = (selected > 0).then(|| Batch::prepare(&self.rows));
        if let Some(prepared) = &batch {
            let restoring = self
                .rows
                .iter()
                .filter_map(|row| row.selected)
                .all(|pick| pick == Pick::Undo);
            let action = if restoring { "Restore" } else { "Apply" };
            let label = format!("{action} ({selected})");
            let apply = primary_button(ui, rect, "footer_apply", label, prepared.is_ok());
            let clear = Rect::from_min_size(pos2(apply.rect.left() - 68., y - 14.), vec2(54., 28.));
            end = clear.left() - 12.;
            if button(ui, clear, "clear_selection", "Clear", true, false)
                .on_hover_text("Clear selection")
                .clicked()
            {
                for row in &mut self.rows {
                    row.selected = None;
                }
                self.notice = None;
                ui.ctx().request_repaint();
                return;
            }
            if apply.clicked() {
                if let Some(Ok(batch)) = batch {
                    self.start(Some(batch), Vec::new());
                    ui.ctx().request_repaint();
                    return;
                }
            }
        } else if self.view == View::Home && query_empty {
            let backups = self.rows.iter().filter(|row| row.restorable()).count();
            if backups > 0 {
                let response =
                    primary_button(ui, rect, "footer_backups", format!("Backups ({backups})"), true);
                end = response.rect.left() - 14.;
                if response.clicked() {
                    self.view = View::Backups;
                    self.reveal.start(time);
                    ui.ctx().request_repaint();
                }
            }
        }

        let muted = muted_ink();
        let message: (Cow<'_, str>, Color32) = match (&batch, &self.notice) {
            (Some(Err(error)), _) => (Cow::Owned(error.to_string()), AMBER),
            (_, Some((text, color))) => (Cow::Borrowed(text.as_str()), *color),
            (Some(Ok(batch)), _) if !batch.restarts.is_empty() => {
                (Cow::Owned(batch.restarts.join(" · ")), AMBER)
            }
            _ if selected > 1 => (Cow::Owned(format!("{selected} changes selected")), muted),
            _ if selected == 1 => (Cow::Borrowed("1 change selected"), muted),
            _ if self.view == View::Backups => {
                (Cow::Borrowed("Choose which settings to restore."), muted)
            }
            _ if self.view == View::Home && query_empty => {
                let available = self
                    .rows
                    .iter()
                    .filter(|row| row.group != Group::Legacy && row.blocked.is_none())
                    .count();
                (
                    Cow::Owned(format!("{available} settings available on this PC")),
                    muted,
                )
            }
            _ => (
                Cow::Borrowed("Original values are saved before each change."),
                muted,
            ),
        };
        let font = sub_bold_font(12.4);
        let line = fit_text_with_ellipsis(
            ui,
            message.0.lines().next().unwrap_or_default(),
            font.clone(),
            end - left,
        );
        let painted = ui
            .painter()
            .text(pos2(left, y), Align2::LEFT_CENTER, &line, font, message.1);
        if line != message.0.as_ref() {
            ui.interact(painted, ui.id().with("notice"), Sense::hover())
                .on_hover_text(message.0.as_ref());
        }
    }
}

fn button_response(
    ui: &egui::Ui,
    rect: Rect,
    id_salt: impl std::hash::Hash,
    label: &str,
    enabled: bool,
) -> egui::Response {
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

fn button_hover(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> f32 {
    motion::control(
        ui.ctx(),
        response.id.with("hover"),
        enabled && (response.hovered() || response.has_focus()),
    )
}

fn primary_button(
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
    let press = ui.ctx().animate_bool_with_time(
        response.id.with("press"),
        enabled && response.is_pointer_button_down_on(),
        0.08,
    );
    action.paint(
        ui,
        response.id,
        bounds,
        clean_button::Motion {
            alpha: if enabled { 1.0 } else { 0.4 },
            press,
            hover,
            focused: enabled && response.has_focus(),
        },
    );
    response
}

fn button_press(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> f32 {
    ui.ctx().animate_bool_with_time(
        response.id.with("press"),
        enabled && response.is_pointer_button_down_on(),
        0.08,
    )
}

fn press_rect(rect: Rect, press: f32) -> Rect {
    let scale = 1.0 - 0.04 * press;
    Rect::from_center_size(
        rect.center() + vec2(0.0, 0.8 * press),
        rect.size() * scale,
    )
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

fn apply_glass_widget_visuals(visuals: &mut egui::Visuals, corner_radius: u8) {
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

fn button(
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
    let alpha = if enabled { 1.0 } else { 0.4 };
    let draw_rect = press_rect(rect, press);
    let tint = if active {
        SURFACE_ELEVATED
    } else {
        Color32::from_rgb(0x23, 0x23, 0x26).lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover)
    };
    let ink = if !enabled {
        tertiary_label()
    } else if active {
        WHITE
    } else {
        Color32::from_rgb(0xD1, 0xD1, 0xD6).lerp_to_gamma(WHITE, hover)
    };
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

fn refresh_button(ui: &egui::Ui, rect: Rect) -> bool {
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
        Color32::from_rgb(0x23, 0x23, 0x26).lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover),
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

fn back_button(ui: &egui::Ui, rect: Rect, label: &str, enabled: bool) -> bool {
    let response = button_response(ui, rect, "back", label, enabled);
    let hover = button_hover(ui, &response, enabled);
    let press = button_press(ui, &response, enabled);
    let alpha = if enabled { 1.0 } else { 0.4 };
    let draw_rect = press_rect(rect, press);
    let scale = 1.0 - 0.04 * press;
    let ink = Color32::from_rgb(0xD1, 0xD1, 0xD6).lerp_to_gamma(WHITE, hover)
        .gamma_multiply(alpha);
    let focus = if enabled && response.has_focus() {
        BLUE
    } else {
        Color32::TRANSPARENT
    };
    let tint = Color32::from_rgb(0x23, 0x23, 0x26).lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover);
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

pub(super) fn open_button(ui: &egui::Ui, rect: Rect, enabled: bool) -> bool {
    let response = button_response(ui, rect, "open_tweak_pc", "Tweak PC", enabled);
    let hover = button_hover(ui, &response, enabled);
    let press = button_press(ui, &response, enabled);
    let alpha = if enabled { 1.0 } else { 0.4 };
    let draw_rect = press_rect(rect, press);
    let scale = 1.0 - 0.04 * press;
    let color = Color32::from_rgb(0xD1, 0xD1, 0xD6).lerp_to_gamma(WHITE, hover)
        .gamma_multiply(alpha);
    let focus = if enabled && response.has_focus() {
        BLUE
    } else {
        Color32::TRANSPARENT
    };
    let tint = Color32::from_rgb(0x23, 0x23, 0x26).lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover);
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
            at(0., -6.), at(1.6, -1.6), at(6., 0.), at(1.6, 1.6),
            at(0., 6.), at(-1.6, 1.6), at(-6., 0.), at(-1.6, -1.6),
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

#[cfg(test)]
mod tests {
    use super::contains_ignore_ascii_case;

    #[test]
    fn ascii_case_insensitive_search_matches() {
        assert!(contains_ignore_ascii_case("Disable Telemetry", ""));
        assert!(contains_ignore_ascii_case("Disable Telemetry", "tele"));
        assert!(contains_ignore_ascii_case("Disable Telemetry", "DISABLE"));
        assert!(contains_ignore_ascii_case("GPU Scheduling", "gpu sched"));
        assert!(!contains_ignore_ascii_case("GPU", "gpu scheduling"));
        assert!(!contains_ignore_ascii_case("Dark Mode", "light"));
    }
}
