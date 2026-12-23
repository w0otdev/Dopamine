mod advanced;
mod controls;
mod footer;
mod job;
mod overview;
mod quick;
mod selection;
mod widgets;
use super::dropdown::dropdown;
use job::{Job, Update, Work};
use overview::SECTIONS;
use selection::Selection;
use widgets::*;
pub(super) use widgets::{back_button, open_button};

use super::{
    bold_font, clean_button, last_toolbar_action, motion, paint_line, reg_font, sheet,
    sub_bold_font, PAD_X,
};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::draw_close_icon;
use crate::tweaks::{Batch, DeviceCache, Group, Pick, Row};
use eframe::egui::{self, vec2, Align2, Color32, Rect, Sense, Stroke};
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

pub(super) struct Page {
    ctx: egui::Context,
    started: std::time::Instant,
    devices: DeviceCache,
    selection: Selection,
    footers: [Option<motion::Blend<footer::Footer>>; 2],
    receiver: Option<Receiver<Update>>,
    work: Work,
    work_label: motion::Blend<Work>,
    loading: motion::Slide,
    advanced: Option<advanced::Editor>,
    view: View,
    search: String,
    search_focused: bool,
    notice: Option<(String, Color32)>,
    panels: motion::Blend<Panel>,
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
            selection: Selection::new(pending),
            footers: Default::default(),
            receiver: None,
            work: Work::Reading,
            work_label: motion::Blend::new(Work::Reading),
            loading: motion::Slide::new(1),
            advanced: None,
            view: View::Home,
            search: String::new(),
            search_focused: false,
            notice: None,
            panels: motion::Blend::new(Panel::Settings(View::Home, false)),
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
        let ctx = self.ctx.clone();
        ctx.request_repaint();
        std::thread::spawn(move || {
            job.run(devices, sender);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self, ui: &egui::Ui) {
        while let Some(receiver) = &self.receiver {
            match receiver.try_recv() {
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
                Ok(Update::Ready { rows, notice }) => {
                    self.notice = notice;
                    self.receiver = None;
                    if let Some(rows) = rows {
                        if !self.selection.replace(rows) {
                            self.notice = Some((
                                "Some settings changed. Only available choices were kept.".into(),
                                AMBER,
                            ));
                        }
                    }
                    ui.ctx().request_repaint();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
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
            self.selection.remember();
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

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        card: Rect,
        footer: Rect,
        interactive: bool,
    ) -> bool {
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
                quick::Action::Apply(indices) => {
                    match Batch::extended(&self.selection.rows, &indices) {
                        Ok(batch) => {
                            self.selection.remember();
                            self.start(Job::Apply(batch));
                        }
                        Err(error) => self.notice = Some((error.to_string(), AMBER)),
                    }
                }
                quick::Action::Remove(apps) if !apps.is_empty() => self.start(Job::Remove(apps)),
                quick::Action::Remove(_) => {}
            }
        }
        back
    }

    fn show_page(
        &mut self,
        ui: &mut egui::Ui,
        card: Rect,
        footer: Rect,
        time: f64,
        active: bool,
    ) -> bool {
        let busy = self.receiver.is_some();
        // Fast plan reads can finish in a frame. Keep the outgoing values
        // visible until the new rows are ready, with no intervening flash.
        let plan_work = matches!(self.work, Work::ReadingPlan | Work::SavingPlan);
        let show_loader = busy && (!plan_work || self.started.elapsed().as_millis() >= 100);
        let loading = self
            .loading
            .position(ui.ctx(), time, usize::from(show_loader));
        let quick_reveal =
            self.suggestion_reveal
                .position(ui.ctx(), time, usize::from(!show_loader));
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
                let offset = if stage == self.work {
                    1.0 - amount
                } else {
                    amount - 1.0
                };
                status.painter().text(
                    card.center() + vec2(0.0, 15.0 + offset * 4.0),
                    Align2::CENTER_CENTER,
                    stage.label(),
                    sub_bold_font(13.0),
                    WHITE.gamma_multiply(amount * amount),
                );
            }
        }
        if busy {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(80));
        }
        let target = if self.editing {
            Panel::Editor
        } else {
            Panel::Settings(self.view, !self.search.trim().is_empty())
        };
        let surfaces = self.panels.frame(ui.ctx(), time, target);
        let editor_t = surfaces
            .iter()
            .find(|(panel, _)| *panel == Panel::Editor)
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
            let mut toolbar =
                ui.new_child(egui::UiBuilder::new().id_salt("search").max_rect(search));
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
            let direction = if panel == Panel::Settings(View::Home, false) {
                -1.0
            } else {
                1.0
            };
            let offset = vec2(direction * 9.0 * (1.0 - amount), 0.0);
            let Panel::Settings(view, searching) = panel else {
                if loading >= 1.0 {
                    continue;
                }
                if let Some(editor) = &mut self.advanced {
                    layer.multiply_opacity((1.0 - loading).powi(2));
                    let enabled = interactive && !busy && loading < 0.1;
                    if editor.show(
                        &mut layer,
                        card.translate(offset),
                        footer.translate(offset),
                        enabled,
                    ) {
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
                card.min + offset + vec2(PAD_X, 20.0),
                Align2::LEFT_TOP,
                title,
                bold_font(24.0),
                WHITE,
            );
            if back_button(&layer, back, destination, !self.writing()) && interactive {
                return_to_storage = !self.back();
                ui.ctx().request_repaint();
            }
            if view == View::Home && !searching && quick_reveal > 0.0 {
                let enabled = interactive && !return_to_storage && quick_reveal > 0.92 && !busy;
                self.suggestions(&mut layer, card.translate(offset), quick_reveal, enabled);
            }
            if loading >= 1.0 {
                continue;
            }
            layer.multiply_opacity((1.0 - loading).powi(2));
            let current = Panel::Settings(self.view, !self.search.trim().is_empty());
            let can_edit =
                interactive && !busy && loading < 0.1 && panel == current && !return_to_storage;
            let power =
                matches!(view, View::Section(i) if SECTIONS[i].groups.contains(&Group::Power));
            if power && !searching {
                if button(&layer, refresh, "edit_plan", "Edit plan", true, false).clicked()
                    && can_edit
                {
                    self.start(Job::Power(advanced::Request::open()));
                }
            } else if refresh_button(&layer, refresh) && can_edit {
                self.selection.remember();
                self.start(Job::Refresh);
            }
            let can_edit = can_edit && self.receiver.is_none() && !self.editing;
            if view == View::Home && !searching {
                self.home(
                    &layer,
                    card.translate(offset),
                    footer.translate(offset),
                    can_edit,
                );
            } else {
                let content = Rect::from_min_max(
                    card.min + vec2(PAD_X, 64.0),
                    footer.right_top() - vec2(PAD_X - 10.0, 10.0),
                );
                self.list(&mut layer, content, amount, slot, view, searching, can_edit);
            }
            let can_apply =
                can_edit && self.receiver.is_none() && !self.options.visible() && !self.editing;
            self.footer(&mut layer, footer, slot, view, searching, can_apply);
        }
        return_to_storage
    }

    fn suggestions(&mut self, ui: &mut egui::Ui, card: Rect, reveal: f32, enabled: bool) {
        let (rect, _) = quick::buttons(card);
        let mut layer = ui.new_child(egui::UiBuilder::new().id_salt("suggestions").max_rect(rect));
        layer.multiply_opacity(reveal * reveal);
        let pick = self.selection.counts.suggestions;
        let labels = self
            .suggestion_label
            .get_or_insert_with(|| motion::Blend::new(pick));
        let Some(pick) = quick::suggestions(&layer, rect, pick, labels, enabled) else {
            return;
        };
        match Batch::suggestions(&self.selection.rows, pick) {
            Ok(batch) => {
                self.selection.remember();
                self.start(Job::Apply(batch));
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
        let section = overview::show(ui, bounds, &self.selection.counts);
        if !active {
            return;
        }
        if more.clicked() {
            self.options
                .present(quick::Options::new(&self.selection.rows));
        } else if let Some(i) = section {
            self.view = View::Section(i);
            self.search.clear();
            ui.ctx().request_repaint();
        }
    }

    fn search_box(&mut self, ui: &mut egui::Ui, search: Rect, editable: bool) {
        let has_query = !self.search.is_empty();
        let focus = motion::control(
            ui.ctx(),
            ui.id().with("focus"),
            editable && self.search_focused,
        );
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
                rim: Color32::from_white_alpha(65)
                    .lerp_to_gamma(Color32::from_rgba_unmultiplied(64, 156, 255, 190), focus),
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
            let clear =
                Rect::from_center_size(search.right_center() - vec2(14., 0.), vec2(22., 22.));
            let active = editable && has_query;
            let reset = ui.interact(
                clear,
                id,
                if active {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            reset.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, active, "Clear search")
            });
            let hover = motion::control(
                ui.ctx(),
                id.with("hover"),
                active && (reset.hovered() || reset.has_focus()),
            );
            let press = motion::control(
                ui.ctx(),
                id.with("press"),
                active && reset.is_pointer_button_down_on(),
            );
            ui.painter().circle_filled(
                clear.center(),
                8.0 - press,
                SYSTEM_GRAY3
                    .lerp_to_gamma(SYSTEM_GRAY2, hover)
                    .gamma_multiply(visible),
            );
            draw_close_icon(
                ui.painter(),
                clear.center(),
                8.5 - press,
                Color32::from_white_alpha(220)
                    .lerp_to_gamma(WHITE, hover)
                    .gamma_multiply(visible),
            );
            if active
                && reset
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                self.search.clear();
                response.request_focus();
                ui.ctx().request_repaint();
            }
        }
    }

    fn list(
        &mut self,
        ui: &mut egui::Ui,
        list: Rect,
        t: f32,
        slot: usize,
        view: View,
        searching: bool,
        active: bool,
    ) {
        let query = if searching { self.search.trim() } else { "" };
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("list").max_rect(list));
        pane.set_clip_rect(ui.clip_rect().intersect(list));
        let cache = &mut self.selection.filtered[slot];
        let indices = if searching && query.is_empty() {
            // Keep the previous results while the search field clears.
            cache.indices.as_slice()
        } else {
            cache.matching(&self.selection.rows, view, query)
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
                    &mut self.selection.rows[index],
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
            self.selection.selection_changed();
            self.notice = None;
            ui.ctx().request_repaint();
        }
    }
}
