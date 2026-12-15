mod advanced;
mod controls;
mod overview;

use overview::SECTIONS;

use super::{
    bold_font, clean_button, fit_text_with_ellipsis, last_toolbar_action, motion, refresh_action,
    reg_font, sub_bold_font, PAD_X,
};
use crate::icons::draw_close_icon;
use crate::tweaks::{self, Batch, Group, Pick, Row};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke};
use std::sync::mpsc::{self, Receiver, TryRecvError};

const WHITE: Color32 = Color32::from_rgb(0xF3, 0xF4, 0xF6);
const MUTED: Color32 = Color32::from_rgb(0x9A, 0x9D, 0xA2);
const BLUE: Color32 = Color32::from_rgb(117, 184, 255);
const GREEN: Color32 = Color32::from_rgb(103, 222, 158);
const AMBER: Color32 = Color32::from_rgb(255, 193, 96);

enum Update {
    Progress(usize, usize),
    Ready(Vec<Row>, Option<(String, Color32)>),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View {
    Home,
    Section(usize),
    Backups,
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
            return row.title.to_lowercase().contains(query)
                || row.detail.to_lowercase().contains(query)
                || row.group.label().to_lowercase().contains(query)
                || SECTIONS.iter().any(|section| {
                    section.groups.contains(&row.group)
                        && section.label.to_lowercase().contains(query)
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
    pending: String,
    notice: Option<(String, Color32)>,
    reveal: motion::Transition,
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
            pending,
            notice: None,
            reveal: motion::Transition::default(),
        };
        page.start(None);
        page
    }

    pub(super) fn writing(&self) -> bool {
        self.progress.is_some()
    }

    fn start(&mut self, batch: Option<Batch>) {
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        self.progress = batch.as_ref().map(|_| (0, 0));
        self.notice = None;
        std::thread::spawn(move || {
            let notice = batch.map(|batch| {
                let restarts = batch.restarts.join(" · ");
                match batch.apply(|done, total| {
                    let _ = sender.send(Update::Progress(done, total));
                }) {
                    Ok(()) => (format!("Changes saved. {restarts}"), GREEN),
                    Err(error) => (error.to_string(), AMBER),
                }
            });
            let _ = sender.send(Update::Ready(tweaks::load(), notice));
        });
    }

    fn poll(&mut self, ui: &egui::Ui, time: f64) {
        while let Some(receiver) = &self.receiver {
            match receiver.try_recv() {
                Ok(Update::Progress(done, total)) => self.progress = Some((done, total)),
                Ok(Update::Ready(rows, notice)) => {
                    self.rows = rows;
                    self.rows.sort_by_key(|row| row.blocked.is_some());
                    self.notice = notice;
                    self.receiver = None;
                    self.progress = None;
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
            if value == "u" && row.restorable() {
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
            self.start(None);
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

        if self.header(ui, card, time) {
            ui.ctx().request_repaint();
            if !self.back(time) {
                return true;
            }
        }
        if self.receiver.is_some() {
            let (label, fraction) = match self.progress {
                Some((done, total)) if done < total => (
                    format!("Saving settings  ·  {done} of {total}"),
                    done as f32 / total as f32,
                ),
                Some(_) => ("Verifying settings…".into(), 1.0),
                None => ("Reading Windows settings…".into(), 0.0),
            };
            controls::loading(ui, card.center(), time, &label, fraction);
            return false;
        }

        let t = self.reveal.progress(ui.ctx(), time);
        let offset = vec2(12.0 * (1.0 - t), 0.0);
        let query = self.search.trim().to_lowercase();
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("settings").max_rect(card));
        pane.multiply_opacity(t);
        if t < 0.5 {
            pane.disable();
        }
        let content = Rect::from_min_max(
            card.min + vec2(PAD_X - 8.0, 63.0),
            footer.right_top() - vec2(PAD_X - 8.0, 8.0),
        );
        if self.view == View::Home && query.is_empty() {
            if let Some(i) = overview::show(&pane, content.translate(offset), &self.rows) {
                self.view = View::Section(i);
                self.search.clear();
                self.reveal.start(time);
                ui.ctx().request_repaint();
            }
        } else {
            self.list(&mut pane, content, &query, t);
        }
        self.footer(ui, footer, &query, time);
        false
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
                if button(ui, refresh, "Edit plan", true, false).clicked() {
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
                self.start(None);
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
        ui.painter()
            .rect_filled(search, 8, Color32::from_white_alpha(12));
        let center = search.left_center() + vec2(15., -1.);
        ui.painter()
            .circle_stroke(center, 4.5, Stroke::new(1.5_f32, MUTED));
        ui.painter().line_segment(
            [center + vec2(3.5, 3.5), center + vec2(7., 7.)],
            Stroke::new(1.5_f32, MUTED),
        );
        let field = Rect::from_min_max(search.min + vec2(29., 3.), search.max - vec2(26., 3.));
        let mut input = ui.new_child(egui::UiBuilder::new().id_salt("search_box").max_rect(field));
        let hint = if self.view == View::Backups {
            "Search backups"
        } else {
            "Search all settings"
        };
        let response = input.put(
            field,
            egui::TextEdit::singleline(&mut self.search)
                .frame(false)
                .font(reg_font(12.5))
                .hint_text(hint),
        );
        if response.has_focus() {
            ui.painter().rect_stroke(
                search,
                8,
                Stroke::new(1.0_f32, BLUE.gamma_multiply(0.55)),
                egui::StrokeKind::Inside,
            );
        }
        if !self.search.is_empty() {
            let clear =
                Rect::from_center_size(search.right_center() - vec2(14., 0.), vec2(23., 23.));
            let reset = ui
                .interact(clear, ui.id().with("clear_search"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            reset.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Clear search")
            });
            draw_close_icon(
                ui.painter(),
                clear.center(),
                9.,
                if reset.hovered() || reset.has_focus() {
                    WHITE
                } else {
                    MUTED
                },
            );
            if reset.clicked() {
                self.search.clear();
                response.request_focus();
            }
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, list: Rect, query: &str, t: f32) {
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("list").max_rect(list));
        pane.set_clip_rect(ui.clip_rect().intersect(list));
        let mut count = 0;
        let scroll = egui::ScrollArea::vertical()
            .id_salt((self.view, query))
            .auto_shrink([false, false]);
        scroll.show(&mut pane, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, row) in self.rows.iter_mut().enumerate() {
                if !self.view.includes(row, query) {
                    continue;
                }
                let (_, rect) = ui.allocate_space(vec2(ui.available_width() - 9., 51.));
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
                MUTED,
            );
        }
    }

    fn footer(&mut self, ui: &egui::Ui, rect: Rect, query: &str, time: f64) {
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
            let apply = primary_button(ui, rect, label, prepared.is_ok());
            let clear = Rect::from_min_size(pos2(apply.rect.left() - 68., y - 14.), vec2(54., 28.));
            end = clear.left() - 12.;
            if button(ui, clear, "Clear", true, false)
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
                    self.start(Some(batch));
                    ui.ctx().request_repaint();
                    return;
                }
            }
        } else if self.view == View::Home && query.is_empty() {
            let backups = self.rows.iter().filter(|row| row.restorable()).count();
            if backups > 0 {
                let response = primary_button(ui, rect, format!("Backups ({backups})"), true);
                end = response.rect.left() - 14.;
                if response.clicked() {
                    self.view = View::Backups;
                    self.reveal.start(time);
                    ui.ctx().request_repaint();
                }
            }
        }

        let message = match (&batch, &self.notice) {
            (Some(Err(error)), _) => (error.to_string(), AMBER),
            (_, Some(notice)) => notice.clone(),
            (Some(Ok(batch)), _) if !batch.restarts.is_empty() => {
                (batch.restarts.join(" · "), AMBER)
            }
            _ if selected > 1 => (format!("{selected} changes selected"), MUTED),
            _ if selected == 1 => ("1 change selected".into(), MUTED),
            _ if self.view == View::Backups => ("Choose which settings to restore.".into(), MUTED),
            _ if self.view == View::Home && query.is_empty() => {
                let available = self
                    .rows
                    .iter()
                    .filter(|row| row.group != Group::Legacy && row.blocked.is_none())
                    .count();
                (format!("{available} settings available on this PC"), MUTED)
            }
            _ => (
                "Original values are saved before each change.".into(),
                MUTED,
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
        if line != message.0 {
            ui.interact(painted, ui.id().with("notice"), Sense::hover())
                .on_hover_text(message.0);
        }
    }
}

fn button_response(ui: &egui::Ui, rect: Rect, label: &str, enabled: bool) -> egui::Response {
    let id = ui
        .id()
        .with(("tweak_button", label, rect.center().y.to_bits()));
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

fn primary_button(ui: &egui::Ui, footer: Rect, label: String, enabled: bool) -> egui::Response {
    let action = clean_button::Action::Ready { label, deep: false };
    let width = action.width(ui);
    let bounds = Rect::from_min_size(
        pos2(footer.right() - PAD_X - width, footer.center().y - 16.),
        vec2(width, 32.),
    );
    let response = button_response(ui, bounds, action.label(), enabled);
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

fn button(ui: &egui::Ui, rect: Rect, label: &str, enabled: bool, active: bool) -> egui::Response {
    let response = button_response(ui, rect, label, enabled);
    let hover = button_hover(ui, &response, enabled);
    let fill = if active {
        Color32::from_rgb(0x36, 0x38, 0x3B)
    } else {
        Color32::from_white_alpha((14. * hover) as u8)
    };
    let ink = if !enabled {
        MUTED.gamma_multiply(0.5)
    } else if active {
        WHITE
    } else {
        MUTED.lerp_to_gamma(WHITE, hover)
    };
    ui.painter().rect_filled(rect, 8, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        bold_font(12.2),
        ink,
    );
    response
}

fn refresh_button(ui: &egui::Ui, rect: Rect) -> bool {
    refresh_action(ui, rect, "Refresh", true, 0.0)
}

fn back_button(ui: &egui::Ui, rect: Rect, label: &str, enabled: bool) -> bool {
    let response = button_response(ui, rect, label, enabled);
    let hover = button_hover(ui, &response, enabled);
    let ink = if enabled {
        BLUE
    } else {
        MUTED.gamma_multiply(0.5)
    };
    ui.painter()
        .rect_filled(rect, 8, ink.gamma_multiply(0.10 + 0.12 * hover));
    let center = rect.center() - vec2(29. + hover * 2., 0.);
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(2., -4.5),
            center - vec2(2.5, 0.),
            center + vec2(2., 4.5),
        ],
        Stroke::new(1.6_f32, ink),
    ));
    ui.painter().text(
        rect.center() + vec2(9., 0.),
        Align2::CENTER_CENTER,
        label,
        bold_font(12.2),
        ink,
    );
    enabled && response.clicked()
}

pub(super) fn open_button(ui: &egui::Ui, rect: Rect, enabled: bool) -> bool {
    let response = button_response(ui, rect, "Tweak PC", enabled);
    let hover = button_hover(ui, &response, enabled);
    let color = if enabled {
        BLUE
    } else {
        MUTED.gamma_multiply(0.5)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 8, color.gamma_multiply(0.10 + 0.12 * hover));
    let center = rect.center();
    for (y, x) in [(-5.0, -2.0), (0.0, 3.0), (5.0, -1.0)] {
        let mid = center + vec2(-30.0, y);
        painter.line_segment(
            [mid - vec2(6.0, 0.0), mid + vec2(6.0, 0.0)],
            Stroke::new(1.4_f32, color),
        );
        painter.circle_filled(mid + vec2(x, 0.0), 1.9, color);
    }
    painter.text(
        center + vec2(10.0, 0.0),
        Align2::CENTER_CENTER,
        "Tweak PC",
        bold_font(12.2),
        color,
    );
    enabled
        && response
            .on_hover_text("Optimize Windows, customize preferences and restore settings")
            .clicked()
}
