use super::{button, motion, muted_ink, paint_line, primary_button, sub_bold_font, Page, View, AMBER, PAD_X};
use crate::tweaks::Batch;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Ui};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    None,
    Backups(usize),
    Apply { count: usize, restore: bool, valid: bool },
}

pub(super) enum Command {
    Clear,
    Apply,
    Backups,
}

#[derive(Clone, PartialEq)]
pub(super) struct Footer {
    action: Action,
    message: String,
    color: Color32,
}

impl Footer {
    pub(super) fn new(page: &Page, view: View, searching: bool) -> Self {
        let count = page.selection.counts.selected;
        let home = view == View::Home && !searching;
        let action = if count > 0 {
            Action::Apply {
                count,
                restore: page.selection.counts.restoring == count,
                valid: page.selection.prepared.as_ref().is_some_and(Result::is_ok),
            }
        } else if home && page.selection.counts.backups > 0 {
            Action::Backups(page.selection.counts.backups)
        } else {
            Action::None
        };
        let muted = muted_ink();
        let (message, color) = match (&page.selection.prepared, &page.notice) {
            (Some(Err(error)), _) => (error.to_string(), AMBER),
            (_, Some(notice)) => notice.clone(),
            (Some(Ok(batch)), _) if !batch.restarts.is_empty() => (batch.restarts.join(" · "), AMBER),
            _ if count > 1 => (format!("{count} changes selected"), muted),
            _ if count == 1 => ("1 change selected".into(), muted),
            _ if view == View::Backups => ("Choose which settings to restore.".into(), muted),
            _ if home => (format!("{} settings available on this PC", page.selection.counts.available), muted),
            _ => ("Original values are saved before each change.".into(), muted),
        };
        Self { action, message, color }
    }

    fn paint(&self, ui: &Ui, rect: Rect, active: bool) -> Option<Command> {
        let left = rect.left() + PAD_X;
        let y = rect.center().y;
        let mut end = rect.right() - PAD_X;
        let mut command = None;
        match self.action {
            Action::None => {}
            Action::Backups(count) => {
                let response = primary_button(ui, rect, "backups", format!("Backups ({count})"), true);
                end = response.rect.left() - 14.0;
                if active && response.clicked() {
                    command = Some(Command::Backups);
                }
            }
            Action::Apply { count, restore, valid } => {
                let verb = if restore { "Restore" } else { "Apply" };
                let apply = primary_button(ui, rect, verb, format!("{verb} ({count})"), valid);
                let clear = Rect::from_min_size(pos2(apply.rect.left() - 68.0, y - 14.0), vec2(54.0, 28.0));
                end = clear.left() - 12.0;
                let reset = button(ui, clear, "clear", "Clear", true, false);
                if active && reset.on_hover_text("Clear selection").clicked() {
                    command = Some(Command::Clear);
                } else if active && valid && apply.clicked() {
                    command = Some(Command::Apply);
                }
            }
        }
        let mut lines = self.message.lines();
        let summary = lines.next().unwrap_or_default();
        let detail = lines.next();
        let summary_y = if detail.is_some() { y - 9.0 } else { y };
        let (mut painted, clipped) = paint_line(
            ui.painter(), pos2(left, summary_y), Align2::LEFT_CENTER, summary,
            sub_bold_font(12.4), self.color, end - left,
        );
        if let Some(detail) = detail {
            let (second, _) = paint_line(
                ui.painter(), pos2(left, y + 9.0), Align2::LEFT_CENTER, detail,
                sub_bold_font(11.5), muted_ink(), end - left,
            );
            painted = painted.union(second);
        }
        if active && (clipped || detail.is_some()) {
            ui.interact(painted, ui.id().with("notice"), Sense::hover())
                .on_hover_ui(|ui| {
                    ui.set_max_width(460.0);
                    ui.label(&self.message);
                });
        }
        command
    }
}

impl Page {
    pub(super) fn footer(&mut self, ui: &mut Ui, rect: Rect, slot: usize, view: View, searching: bool, active: bool) {
        // Only rebuild edits when the selection changes. The displayed footer
        // can outlive the batch while the worker starts saving it.
        if self.selection.counts.selected > 0 && self.selection.prepared.is_none() && self.receiver.is_none() {
            self.selection.prepared = Some(Batch::prepare(&self.selection.rows));
        }
        let next = Footer::new(self, view, searching);
        let action = next.action;
        let transition = self.footers[slot].get_or_insert_with(|| motion::Blend::new(next.clone()));
        let time = ui.input(|i| i.time);
        let mut command = None;
        for (side, (footer, t)) in transition.layers(ui.ctx(), time, next).into_iter().enumerate() {
            if t <= 0.0 {
                continue;
            }
            let live = active && footer.action == action && t > 0.9;
            let offset = if footer.action == action { 1.0 - t } else { t - 1.0 };
            let bounds = rect.translate(vec2(0.0, offset * 4.0));
            let mut layer = ui.new_child(egui::UiBuilder::new().id_salt(("footer", side)).max_rect(bounds));
            layer.multiply_opacity(t * t);
            command = footer.paint(&layer, bounds, live).or(command);
        }
        match command {
            Some(Command::Clear) => {
                for row in &mut self.selection.rows {
                    row.selected = None;
                }
                self.selection.selection_changed();
                self.notice = None;
            }
            Some(Command::Apply) => {
                if let Some(Ok(batch)) = self.selection.prepared.take() {
                    self.start(super::Job::Apply(batch));
                }
            }
            Some(Command::Backups) => self.view = View::Backups,
            None => return,
        }
        ui.ctx().request_repaint();
    }
}
