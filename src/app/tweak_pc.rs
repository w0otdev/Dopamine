mod advanced;
mod controls;
mod footer;
mod job;
mod overview;
mod quick;

use job::{Job, Update, Work};
use overview::SECTIONS;
use super::dropdown::dropdown;

use super::{
    bold_font, clean_button, paint_line, last_toolbar_action, motion, reg_font,
    sheet, sub_bold_font, PAD_X,
};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::{draw_close_icon, draw_rescan_icon};
use crate::tweaks::{Batch, DeviceCache, Group, Pick, Row};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke};
use std::collections::HashMap;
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


#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View {
    Home,
    Section(usize),
    Backups,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Panel {
    Settings(View, bool),
    Editor,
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

#[derive(Default)]
struct FilteredRows {
    view: Option<View>,
    query: String,
    indices: Vec<usize>,
}

impl FilteredRows {
    fn matching(&mut self, rows: &[Row], view: View, query: &str) -> &[usize] {
        if self.view != Some(view) || self.query != query {
            self.view = Some(view);
            query.clone_into(&mut self.query);
            self.indices.clear();
            self.indices.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(index, row)| view.includes(row, query).then_some(index)),
            );
        }
        &self.indices
    }
}

pub(super) struct Page {
    ctx: egui::Context,
    started: std::time::Instant,
    devices: DeviceCache,
    rows: Vec<Row>,
    filtered: [FilteredRows; 2],
    footers: [Option<motion::Blend<footer::Footer>>; 2],
    counts: overview::Counts,
    prepared: Option<std::io::Result<Batch>>,
    receiver: Option<Receiver<Update>>,
    work: Work,
    work_label: motion::Blend<Work>,
    loading: motion::Slide,
    advanced: Option<advanced::Editor>,
    view: View,
    search: String,
    search_focused: bool,
    pending: String,
    notice: Option<(String, Color32)>,
    panels: motion::Blend<Panel>,
    previewing_suggestions: bool,
    suggestion_reveal: motion::Slide,
    suggestion_label: Option<motion::Blend<Option<Pick>>>,
    editing: bool,
    options: sheet::Sheet<quick::Options>,
}

impl Page {
    pub(super) fn new(pending: String, devices: DeviceCache, ctx: &egui::Context) -> Self {
        let mut page = Self {
            ctx: ctx.clone(),
            started: std::time::Instant::now(),
            devices,
            rows: Vec::new(),
            filtered: Default::default(),
            footers: Default::default(),
            counts: overview::Counts::default(),
            prepared: None,
            receiver: None,
            work: Work::Reading,
            work_label: motion::Blend::new(Work::Reading),
            loading: motion::Slide::new(1),
            advanced: None,
            view: View::Home,
            search: String::new(),
            search_focused: false,
            pending,
            notice: None,
            panels: motion::Blend::new(Panel::Settings(View::Home, false)),
            previewing_suggestions: false,
            suggestion_reveal: motion::Slide::new(0),
            suggestion_label: None,
            editing: false,
            options: sheet::Sheet::default(),
        };
        page.start(Job::Read);
        page
    }

    pub(super) fn options_visible(&self) -> bool {
        self.options.visible()
    }

    pub(super) fn writing(&self) -> bool {
        self.receiver.is_some() && !matches!(self.work, Work::Reading | Work::ReadingPlan)
    }

    fn start(&mut self, job: Job) {
        if self.receiver.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        self.started = std::time::Instant::now();
        self.work = job.stage();
        let devices = self.devices.clone();
        if self.loading.returning() {
            self.work_label = motion::Blend::new(self.work);
        }
        // A pending manual selection must be restored before Quick can decide
        // which bindings are available. A normal first visit has no selections.
        let preview = matches!(job, Job::Read) && self.rows.is_empty() && self.pending.is_empty();
        let ctx = self.ctx.clone();
        ctx.request_repaint();
        std::thread::spawn(move || {
            if preview {
                let rows = crate::tweaks::load_suggestions();
                if sender.send(Update::Suggestions(rows)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            job.run(devices, sender);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self, ui: &egui::Ui) {
        while let Some(receiver) = &self.receiver {
            match receiver.try_recv() {
                Ok(Update::Suggestions(rows)) => {
                    self.previewing_suggestions = true;
                    self.rows = rows;
                    self.selection_changed();
                }
                Ok(Update::Progress(work)) => self.work = work,
                Ok(Update::Power(result)) => {
                    self.receiver = None;
                    if let Some(editor) = self.advanced.as_mut().filter(|_| self.editing) {
                        editor.finish(result);
                    } else {
                        match result {
                            Ok(loaded) => {
                                self.advanced = Some(advanced::Editor::new(*loaded));
                                self.editing = true;
                            }
                            Err(error) => self.notice = Some((error.to_string(), AMBER)),
                        }
                    }
                    ui.ctx().request_repaint();
                }
                Ok(Update::Ready { rows, changed_only, notice }) => {
                    self.previewing_suggestions = false;
                    if changed_only {
                        for row in rows {
                            if let Some(old) = self.rows.iter_mut().find(|old| {
                                old.group == row.group && old.title == row.title
                            }) {
                                *old = row;
                            }
                        }
                    } else {
                        self.rows = rows;
                    }
                    self.rows.sort_by_key(|row| row.blocked.is_some());
                    self.filtered = Default::default();
                    self.notice = notice;
                    self.receiver = None;
                    if !self.pending.is_empty() {
                        self.restore_selection();
                    }
                    self.selection_changed();
                    ui.ctx().request_repaint();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.previewing_suggestions = false;
                    self.receiver = None;
                    let message = "Windows settings could not be loaded. Refresh to retry.";
                    if let Some(editor) = self.advanced.as_mut().filter(|_| self.editing) {
                        editor.finish(Err(std::io::Error::other(message)));
                    } else {
                        self.notice = Some((message.into(), AMBER));
                    }
                }
            }
        }
    }

    fn selection_changed(&mut self) {
        self.counts = overview::Counts::from_rows(&self.rows);
        self.prepared = None;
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
        let mut indices = HashMap::with_capacity(self.rows.len());
        for (index, row) in self.rows.iter().enumerate() {
            indices.entry(Self::selection_id(row)).or_insert(index);
        }
        for item in pending.split(',') {
            let Some((index, value)) = item.split_once('-') else {
                continue;
            };
            let Ok(key) = u64::from_str_radix(index, 16) else {
                continue;
            };
            let Some(&index) = indices.get(&key) else {
                continue;
            };
            let row = &mut self.rows[index];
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

    pub(super) fn back(&mut self) -> bool {
        if self.writing() {
            return true;
        }
        if self.work == Work::ReadingPlan {
            // Drop the channel before leaving so a late read cannot reopen the editor.
            self.receiver = None;
        }
        if self.editing {
            self.editing = false;
            self.pending = self.selection();
            self.start(Job::Read);
        } else if self.options.visible() {
            self.options.dismiss();
            return true;
        } else if !self.search.trim().is_empty() {
            self.search.clear();
        } else if self.view != View::Home {
            self.view = View::Home;
        } else {
            return false;
        }
        true
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, card: Rect, footer: Rect, interactive: bool) -> bool {
        let time = ui.input(|i| i.time);
        self.poll(ui);
        let active = interactive && !self.options.visible();
        let back = self.show_page(ui, card, footer, time, active);
        if let Some(action) = self.options.show(
            ui.ctx(),
            egui::Id::new("more_options"),
            quick::Options::show,
            quick::Options::take_action,
        ) {
            match action {
                quick::Action::Apply(indices) => match Batch::extended(&self.rows, &indices) {
                    Ok(batch) => {
                        self.pending = self.selection();
                        self.start(Job::Apply(batch));
                    }
                    Err(error) => self.notice = Some((error.to_string(), AMBER)),
                },
                quick::Action::Remove(apps) if !apps.is_empty() => self.start(Job::Remove(apps)),
                quick::Action::Remove(_) => {}
            }
        }
        back
    }

    fn show_page(&mut self, ui: &mut egui::Ui, card: Rect, footer: Rect, time: f64, active: bool) -> bool {
        let busy = self.receiver.is_some();
        // Fast plan reads can finish in a frame. Keep the outgoing values
        // visible until the new rows are ready, with no intervening flash.
        let plan_work = matches!(self.work, Work::ReadingPlan | Work::SavingPlan);
        let show_loader = busy && (!plan_work || self.started.elapsed().as_millis() >= 100);
        let loading = self.loading.position(ui.ctx(), time, usize::from(show_loader));
        let quick_reveal = self.suggestion_reveal.position(
            ui.ctx(), time, usize::from(self.previewing_suggestions || !show_loader),
        );
        if loading > 0.0 {
            let mut status = ui.new_child(egui::UiBuilder::new().id_salt("status").max_rect(card));
            status.multiply_opacity(loading * loading);
            let fraction = match self.work {
                Work::Saving(done, total) => Some(done as f32 / total.max(1) as f32),
                _ => None,
            };
            controls::loading(&status, card.center(), time, fraction);
            for (stage, amount) in self.work_label.frame(ui.ctx(), time, self.work) {
                if amount <= 0.0 {
                    continue;
                }
                let offset = if stage == self.work { 1.0 - amount } else { amount - 1.0 };
                status.painter().text(
                    card.center() + vec2(0.0, 15.0 + offset * 4.0),
                    Align2::CENTER_CENTER, stage.label(), sub_bold_font(13.0),
                    WHITE.gamma_multiply(amount * amount),
                );
            }
        }
        if busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
        }
        let target = if self.editing {
            Panel::Editor
        } else {
            Panel::Settings(self.view, !self.search.trim().is_empty())
        };
        let surfaces = self.panels.frame(ui.ctx(), time, target);
        let editor_t = surfaces.iter().find(|(panel, _)| *panel == Panel::Editor)
            .map_or(0.0, |(_, t)| *t);
        if !self.editing && editor_t == 0.0 {
            self.advanced = None;
        }

        // Keep the text field in a single stable layer across view changes.
        let back = last_toolbar_action(card, 96.0);
        let refresh = Rect::from_min_size(back.left_top() - vec2(92.0, 0.0), vec2(82.0, 28.0));
        let search_t = (1.0 - loading) * (1.0 - editor_t);
        if search_t > 0.0 {
            let search = Rect::from_min_size(refresh.left_top() - vec2(207., 0.), vec2(194., 28.));
            let mut toolbar = ui.new_child(egui::UiBuilder::new().id_salt("search").max_rect(search));
            toolbar.multiply_opacity(search_t * search_t);
            let editable = active && !busy && !self.editing && search_t > 0.9;
            self.search_box(&mut toolbar, search, editable);
        }

        let mut return_to_storage = false;
        // Draw the dominant surface last so the leaving controls cannot cover
        // a newly active hit area. Each side owns its virtualized row indices.
        let front = usize::from(surfaces[1].1 > surfaces[0].1);
        for slot in [1 - front, front] {
            let (panel, amount) = surfaces[slot];
            if amount <= 0.0 {
                continue;
            }
            let interactive = active && panel == target && amount > 0.9;
            let mut layer = ui.new_child(egui::UiBuilder::new().id_salt(panel).max_rect(card));
            layer.multiply_opacity(amount * amount);
            let direction = if panel == Panel::Settings(View::Home, false) { -1.0 } else { 1.0 };
            let offset = vec2(direction * 9.0 * (1.0 - amount), 0.0);
            let Panel::Settings(view, searching) = panel else {
                if loading >= 1.0 {
                    continue;
                }
                if let Some(editor) = &mut self.advanced {
                    layer.multiply_opacity((1.0 - loading).powi(2));
                    let enabled = interactive && !busy && loading < 0.1;
                    if editor.show(&mut layer, card.translate(offset), footer.translate(offset), enabled) {
                        self.back();
                        ui.ctx().request_repaint();
                    } else if let Some(request) = editor.request.take() {
                        self.start(Job::Power(request));
                    }
                }
                continue;
            };
            let (title, destination) = match (view, searching) {
                (View::Backups, true) => ("Backups", "Back"),
                (_, true) => ("Search results", "Back"),
                (View::Home, false) => ("Tweak PC", "Storage"),
                (View::Section(i), false) => (SECTIONS[i].label, "Tweak PC"),
                (View::Backups, false) => ("Backups", "Tweak PC"),
            };
            layer.painter().text(
                card.min + offset + vec2(PAD_X, 20.0), Align2::LEFT_TOP,
                title, bold_font(24.0), WHITE,
            );
            if back_button(&layer, back, destination, !self.writing()) && interactive {
                return_to_storage = !self.back();
                ui.ctx().request_repaint();
            }
            if view == View::Home && !searching && quick_reveal > 0.0 {
                let enabled = interactive && !return_to_storage && quick_reveal > 0.92
                    && (self.previewing_suggestions || !busy);
                self.suggestions(&mut layer, card.translate(offset), quick_reveal, enabled);
            }
            if loading >= 1.0 {
                continue;
            }
            layer.multiply_opacity((1.0 - loading).powi(2));
            let current = Panel::Settings(self.view, !self.search.trim().is_empty());
            let can_edit = interactive && !busy && loading < 0.1 && panel == current && !return_to_storage;
            let power = matches!(view, View::Section(i) if SECTIONS[i].groups.contains(&Group::Power));
            if power && !searching {
                if button(&layer, refresh, "edit_plan", "Edit plan", true, false).clicked() && can_edit {
                    self.start(Job::Power(advanced::Request::open()));
                }
            } else if refresh_button(&layer, refresh) && can_edit {
                self.pending = self.selection();
                self.start(Job::Refresh);
            }
            let can_edit = can_edit && self.receiver.is_none() && !self.editing;
            if view == View::Home && !searching {
                self.home(&layer, card.translate(offset), footer.translate(offset), can_edit);
            } else {
                let content = Rect::from_min_max(
                    card.min + vec2(PAD_X, 64.0),
                    footer.right_top() - vec2(PAD_X - 10.0, 10.0),
                );
                self.list(&mut layer, content, amount, slot, view, searching, can_edit);
            }
            let can_apply = can_edit && self.receiver.is_none() && !self.options.visible() && !self.editing;
            self.footer(&mut layer, footer, slot, view, searching, can_apply);
        }
        return_to_storage
    }

    fn suggestions(&mut self, ui: &mut egui::Ui, card: Rect, reveal: f32, enabled: bool) {
        let (rect, _) = quick::buttons(card);
        let mut layer = ui.new_child(egui::UiBuilder::new().id_salt("suggestions").max_rect(rect));
        layer.multiply_opacity(reveal * reveal);
        let pick = self.counts.suggestions;
        let labels = self.suggestion_label.get_or_insert_with(|| motion::Blend::new(pick));
        let Some(pick) = quick::suggestions(&layer, rect, pick, labels, enabled) else {
            return;
        };
        match Batch::suggestions(&self.rows, pick) {
            Ok(batch) => {
                self.pending = self.selection();
                let need_catalog = std::mem::take(&mut self.previewing_suggestions);
                if need_catalog {
                    // Discard the initial read's result. It can finish concurrently
                    // and must never overwrite the verified settings after a write.
                    self.receiver = None;
                }
                self.start(Job::Suggestions { batch, need_catalog });
            }
            Err(error) => self.notice = Some((error.to_string(), AMBER)),
        }
        ui.ctx().request_repaint();
    }

    fn home(&mut self, ui: &egui::Ui, card: Rect, footer: Rect, active: bool) {
        let (_, more) = quick::buttons(card);
        let more = button(ui, more, "more_tweaks", "More options", true, false);
        let bounds = Rect::from_min_max(
            card.min + vec2(PAD_X, 126.0),
            footer.right_top() - vec2(PAD_X, 8.0),
        );
        let section = overview::show(ui, bounds, &self.counts);
        if !active {
            return;
        }
        if more.clicked() {
            self.options.present(quick::Options::new(&self.rows));
        } else if let Some(i) = section {
            self.view = View::Section(i);
            self.search.clear();
            ui.ctx().request_repaint();
        }
    }

    fn search_box(&mut self, ui: &mut egui::Ui, search: Rect, editable: bool) {
        let has_query = !self.search.is_empty();
        let focus = motion::control(ui.ctx(), ui.id().with("focus"), editable && self.search_focused);
        paint_glass(
            ui,
            search,
            GlassSpec {
                mode: GlassMode::CapsulePill,
                corner_radius: search.height() * 0.5,
                bevel: 4.0,
                dispersion: 0.9,
                press: 0.0,
                hover: focus * 0.25,
                tint: Color32::from_rgb(0x1D, 0x1D, 0x20),
                tint_opacity: 0.85,
                rim: Color32::from_white_alpha(65).lerp_to_gamma(
                    Color32::from_rgba_unmultiplied(64, 156, 255, 190), focus,
                ),
                backdrop_a: Color32::from_rgb(0x00, 0x00, 0x00),
                backdrop_b: Color32::TRANSPARENT,
                backdrop_split: 0.0,
                focus: BLUE.gamma_multiply(focus),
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
            "Search settings  ·  Ctrl+F"
        };
        let response = input.put(
            field,
            egui::TextEdit::singleline(&mut self.search)
                .frame(false)
                .interactive(editable)
                .font(reg_font(12.5))
                .hint_text(
                    egui::RichText::new(hint)
                        .font(reg_font(12.5))
                        .color(tertiary_label()),
                ),
        );
        if editable && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            response.request_focus();
        }
        if response.changed() {
            ui.ctx().request_repaint();
        }
        let focused_now = editable && response.has_focus();
        if focused_now != self.search_focused {
            self.search_focused = focused_now;
            ui.ctx().request_repaint();
        }
        let icon_color = muted_ink().lerp_to_gamma(WHITE, focus);
        let center = search.left_center() + vec2(15., -0.5);
        ui.painter()
            .circle_stroke(center, 4.3, Stroke::new(1.5_f32, icon_color));
        ui.painter().line_segment(
            [center + vec2(3.3, 3.3), center + vec2(6.5, 6.5)],
            Stroke::new(1.5_f32, icon_color),
        );
        let id = ui.id().with("clear_search");
        let visible = motion::control(ui.ctx(), id.with("visible"), has_query);
        if visible > 0.0 {
            let clear = Rect::from_center_size(search.right_center() - vec2(14., 0.), vec2(22., 22.));
            let active = editable && has_query;
            let reset = ui.interact(clear, id, if active { Sense::click() } else { Sense::hover() });
            reset.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, active, "Clear search")
            });
            let hover = motion::control(ui.ctx(), id.with("hover"), active && (reset.hovered() || reset.has_focus()));
            let press = motion::control(ui.ctx(), id.with("press"), active && reset.is_pointer_button_down_on());
            ui.painter().circle_filled(
                clear.center(), 8.0 - press,
                SYSTEM_GRAY3.lerp_to_gamma(SYSTEM_GRAY2, hover).gamma_multiply(visible),
            );
            draw_close_icon(
                ui.painter(), clear.center(), 8.5 - press,
                Color32::from_white_alpha(220).lerp_to_gamma(WHITE, hover).gamma_multiply(visible),
            );
            if active && reset.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.search.clear();
                response.request_focus();
                ui.ctx().request_repaint();
            }
        }
    }

    fn list(
        &mut self, ui: &mut egui::Ui, list: Rect, t: f32, slot: usize,
        view: View, searching: bool, active: bool,
    ) {
        let query = if searching { self.search.trim() } else { "" };
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("list").max_rect(list));
        pane.set_clip_rect(ui.clip_rect().intersect(list));
        let cache = &mut self.filtered[slot];
        let indices = if searching && query.is_empty() {
            // Keep the previous results while the search field clears.
            cache.indices.as_slice()
        } else {
            cache.matching(&self.rows, view, query)
        };
        const ROW_HEIGHT: f32 = 52.0;
        pane.spacing_mut().item_spacing.y = 0.0;
        let mut changed = false;
        let scroll = egui::ScrollArea::vertical()
            .id_salt(view)
            .auto_shrink([false, false]);
        scroll.show_rows(&mut pane, ROW_HEIGHT, indices.len(), |ui, visible| {
            let row_w = ui.available_width() - 10.0;
            for position in visible {
                let (_, rect) = ui.allocate_space(vec2(row_w, ROW_HEIGHT));
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let index = indices[position];
                let slide = (1.0 - t) * (8.0 + (position + 1).min(6) as f32 * 2.0);
                if controls::setting(
                    ui,
                    rect.translate(vec2(slide, 0.0)),
                    index,
                    &mut self.rows[index],
                    view == View::Backups,
                    active,
                ) {
                    changed = true;
                }
            }
        });
        if indices.is_empty() {
            let text = if view == View::Backups && !searching {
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
        if changed {
            self.selection_changed();
            self.notice = None;
            ui.ctx().request_repaint();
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

fn button_press(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> f32 {
    motion::control(
        ui.ctx(),
        response.id.with("press"),
        enabled && response.is_pointer_button_down_on(),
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
    let alpha = 0.4 + 0.6 * motion::control(ui.ctx(), response.id.with("enabled"), enabled);
    let draw_rect = press_rect(rect, press);
    let tint = if active {
        SURFACE_ELEVATED
    } else {
        Color32::from_rgb(0x23, 0x23, 0x26).lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover)
    };
    let ink = if active {
        WHITE
    } else {
        Color32::from_rgb(0xD1, 0xD1, 0xD6).lerp_to_gamma(WHITE, hover)
    }.gamma_multiply(alpha);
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

pub(super) fn back_button(ui: &egui::Ui, rect: Rect, label: &str, enabled: bool) -> bool {
    let response = button_response(ui, rect, "back", label, enabled);
    let hover = button_hover(ui, &response, enabled);
    let press = button_press(ui, &response, enabled);
    let alpha = 0.4 + 0.6 * motion::control(ui.ctx(), response.id.with("enabled"), enabled);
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
    let alpha = 0.4 + 0.6 * motion::control(ui.ctx(), response.id.with("enabled"), enabled);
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
