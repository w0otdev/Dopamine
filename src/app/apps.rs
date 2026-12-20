mod confirm;
mod list;

#[cfg(test)]
mod tests;

use super::{
    motion, paint_line, reg_font, sheet, PAD_X, SECONDARY_LABEL, SYSTEM_GREEN, SYSTEM_RED,
};
use crate::icons::{draw_check_icon, draw_spinner};
use crate::installed::{self, App, Inventory, Leftover, Outcome, Report};
use crate::model::format_gb;
use confirm::{Action, Prompt};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Ui};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;

struct Row {
    app: Arc<App>,
    search: String,
    size: Option<u64>,
    requested_icon: bool,
    texture: Option<egui::TextureHandle>,
}

impl Row {
    fn new(app: Arc<App>) -> Self {
        let search = format!(
            "{}\n{}\n{}\n{}",
            app.name,
            app.publisher,
            app.version,
            app.identity()
        )
        .to_lowercase();
        Self {
            search,
            size: app.estimate,
            app,
            requested_icon: false,
            texture: None,
        }
    }

    fn size_label(&self) -> String {
        let Some(size) = self.size else {
            return "Unknown".into();
        };
        let label = size_label(size);
        if self.app.estimate.is_some() {
            format!("~{label}")
        } else {
            label
        }
    }
}

fn size_label(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{} KB", bytes.div_ceil(1024)),
        1_048_576..=1_073_741_823 => format!("{} MB", bytes.div_ceil(1024 * 1024)),
        _ => format_gb(bytes),
    }
}

enum Update {
    Inventory(Inventory),
    Icon(usize, egui::ColorImage),
}

// Dropping a page or replacing a catalog disconnects its channels. A stale
// read can never populate a new list or change the selected uninstall target.
#[derive(Default)]
struct Catalog {
    cancel: Arc<AtomicBool>,
    updates: Option<Receiver<Update>>,
    icons: Option<Sender<(usize, Arc<App>)>>,
    rows: Vec<Row>,
    loading: bool,
    warning: Option<String>,
}

impl Drop for Catalog {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Catalog {
    fn start(ctx: &egui::Context) -> Self {
        let mut catalog = Self::default();
        let (tx, rx) = mpsc::channel();
        let (icons, requests) = mpsc::channel::<(usize, Arc<App>)>();
        let cancel = catalog.cancel.clone();
        let repaint = ctx.clone();
        let events = tx.clone();
        let job = thread::Builder::new()
            .name("installed-apps".into())
            .spawn(move || {
                installed::inventory(&cancel, |batch| {
                    if events.send(Update::Inventory(batch)).is_ok() {
                        repaint.request_repaint();
                    }
                });
            });
        if let Err(e) = job {
            catalog.warning = Some(e.to_string());
            return catalog;
        }
        let cancel = catalog.cancel.clone();
        let repaint = ctx.clone();
        let worker = thread::Builder::new()
            .name("app-icons".into())
            .spawn(move || {
                while let Ok((id, app)) = requests.recv() {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Some(image) = installed::load_icon(&app) {
                        if tx.send(Update::Icon(id, image)).is_err() {
                            break;
                        }
                        repaint.request_repaint();
                    }
                }
            });
        catalog.updates = Some(rx);
        catalog.icons = worker.ok().map(|_| icons);
        catalog.loading = true;
        catalog
    }

    fn apply(&mut self, event: Update, ctx: &egui::Context) -> bool {
        match event {
            Update::Inventory(Inventory::Apps(apps)) => {
                self.rows.extend(apps.into_iter().map(Row::new))
            }
            Update::Inventory(Inventory::Sizes(batch)) => {
                for (index, size) in batch {
                    if let Some(row) = self.rows.get_mut(index) {
                        row.size = Some(size);
                    }
                }
            }
            Update::Inventory(Inventory::Warning(reason)) => self.warning = Some(reason),
            Update::Inventory(Inventory::Done) => self.loading = false,
            Update::Icon(index, image) => {
                if let Some(row) = self.rows.get_mut(index) {
                    row.texture = Some(ctx.load_texture(
                        format!("app_icon_{index}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Sort {
    #[default]
    Largest,
    Smallest,
    Name,
    ReverseName,
}

enum Completed {
    Uninstalled(Arc<App>, Outcome),
    Cleaned(Report),
}

struct Work {
    message: String,
    result: Receiver<io::Result<Completed>>,
}

impl Work {
    fn start(ctx: &egui::Context, action: Action) -> io::Result<Self> {
        let message = match &action {
            Action::Uninstall(app) => format!("Uninstalling {}…", app.name),
            Action::Cleanup(app, _) => format!("Removing leftovers for {}…", app.name),
        };
        let (send, result) = mpsc::channel();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("app-removal".into())
            .spawn(move || {
                let completed = match action {
                    Action::Uninstall(app) => installed::uninstall(&app)
                        .map(|outcome| Completed::Uninstalled(app, outcome)),
                    Action::Cleanup(app, selected) => {
                        installed::cleanup(&app, &selected).map(Completed::Cleaned)
                    }
                };
                let _ = send.send(completed);
                ctx.request_repaint();
            })?;
        Ok(Self { message, result })
    }
}

#[derive(Default)]
pub(super) struct Page {
    catalog: Catalog,
    visible: Vec<usize>,
    query: String,
    drive: String,
    all_drives: bool,
    sort: Sort,
    reset_scroll: bool,
    sheet: sheet::Sheet<Prompt>,
    work: Option<Work>,
    notice: Option<(String, Color32)>,
    refresh_pending: bool,
}

impl Page {
    pub(super) fn new(drive: &str, ctx: &egui::Context) -> Self {
        Self {
            catalog: Catalog::start(ctx),
            drive: drive.trim_end_matches('\\').to_owned(),
            reset_scroll: true,
            ..Default::default()
        }
    }

    pub(super) fn writing(&self) -> bool {
        self.work.is_some()
    }

    pub(super) fn modal(&self) -> bool {
        self.sheet.visible()
    }

    pub(super) fn back(&mut self) -> bool {
        if self.writing() || self.modal() {
            return false;
        }
        if !self.query.is_empty() {
            self.query.clear();
            self.filter(true);
            return false;
        }
        true
    }

    fn filter(&mut self, reset: bool) {
        let needle = self.query.trim().to_lowercase();
        let rows = &self.catalog.rows;
        self.visible.clear();
        self.visible
            .extend(rows.iter().enumerate().filter_map(|(index, row)| {
                let drive = self.all_drives
                    || row
                        .app
                        .drive()
                        .is_some_and(|d| d.eq_ignore_ascii_case(&self.drive));
                (drive && row.search.contains(&needle)).then_some(index)
            }));
        self.visible.sort_unstable_by(|&a, &b| {
            let left = &rows[a];
            let right = &rows[b];
            let name = left.search.cmp(&right.search).then_with(|| a.cmp(&b));
            match self.sort {
                Sort::Largest => right.size.cmp(&left.size).then(name),
                Sort::Smallest => left
                    .size
                    .unwrap_or(u64::MAX)
                    .cmp(&right.size.unwrap_or(u64::MAX))
                    .then(name),
                Sort::Name => name,
                Sort::ReverseName => name.reverse(),
            }
        });
        self.reset_scroll |= reset;
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        self.catalog = Catalog::start(ctx);
        self.visible.clear();
        self.reset_scroll = true;
    }

    fn finish(&mut self, result: io::Result<Completed>) {
        self.work = None;
        self.refresh_pending = true;
        self.notice = Some(match result {
            Ok(Completed::Uninstalled(app, outcome)) => {
                if !outcome.leftovers.is_empty() {
                    self.sheet
                        .present(Prompt::leftovers(app, outcome.leftovers));
                }
                (outcome.message, SYSTEM_GREEN)
            }
            Ok(Completed::Cleaned(report)) => {
                if report.skipped == 0 {
                    (
                        format!("Removed {} leftover items.", report.removed),
                        SYSTEM_GREEN,
                    )
                } else {
                    (
                        format!(
                            "Removed {} · {} changed, protected or in use.",
                            report.removed, report.skipped
                        ),
                        SYSTEM_RED,
                    )
                }
            }
            Err(e) => (e.to_string(), SYSTEM_RED),
        });
    }

    /// A quick result can arrive before the previous confirmation finishes
    /// closing. Wait for that animation before presenting the next decision.
    pub(super) fn poll(&mut self, ctx: &egui::Context) -> bool {
        if self.modal() {
            return false;
        }
        if let Some(work) = &self.work {
            match work.result.try_recv() {
                Ok(result) => self.finish(result),
                Err(TryRecvError::Disconnected) => {
                    self.finish(Err(io::Error::other("App operation interrupted.")))
                }
                Err(TryRecvError::Empty) => return false,
            }
        }
        if self.refresh_pending && !self.modal() {
            self.refresh_pending = false;
            self.refresh(ctx);
            return true;
        }
        let mut changed = false;
        while let Some(event) = self
            .catalog
            .updates
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        {
            changed |= self.catalog.apply(event, ctx);
        }
        if changed {
            self.filter(false);
        }
        false
    }

    fn decision(&mut self, ctx: &egui::Context) -> Option<Action> {
        self.sheet.show(
            ctx,
            egui::Id::new("app_removal"),
            Prompt::draw,
            Prompt::accept,
        )
    }

    pub(super) fn show_sheet(&mut self, ctx: &egui::Context) {
        if let Some(action) = self.decision(ctx) {
            match Work::start(ctx, action) {
                Ok(work) => {
                    self.catalog.cancel.store(true, Ordering::Relaxed);
                    self.catalog.loading = false;
                    self.work = Some(work);
                }
                Err(e) => self.notice = Some((e.to_string(), SYSTEM_RED)),
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        card: Rect,
        footer: Rect,
        interactive: bool,
    ) -> bool {
        let active = interactive && !self.modal() && !self.writing();
        let time = ui.input(|i| i.time);
        let spinning = self.catalog.loading || self.writing();
        let angle = if spinning && motion::animations_enabled() {
            ui.ctx().request_repaint();
            (time * 5.8 % std::f64::consts::TAU) as f32
        } else {
            0.0
        };
        if self.header(ui, card, active, angle) {
            return true;
        }
        let list = Rect::from_min_max(
            card.left_top() + vec2(PAD_X - 8., 98.),
            footer.right_top() - vec2(PAD_X - 8., 4.),
        );
        self.list(ui, list, active);
        let left = footer.left_center() + vec2(PAD_X, 0.);
        let (message, color) = if let Some(work) = &self.work {
            (work.message.as_str(), SECONDARY_LABEL)
        } else if let Some((text, color)) = &self.notice {
            (text.as_str(), *color)
        } else if let Some(warning) = &self.catalog.warning {
            (warning.as_str(), SYSTEM_RED)
        } else if self.catalog.loading {
            ("Finding apps and measuring sizes…", SECONDARY_LABEL)
        } else {
            ("~ Estimated size reported by Windows", SECONDARY_LABEL)
        };
        let status = if spinning {
            draw_spinner(
                ui.painter(),
                left + vec2(8., 0.),
                15.,
                angle,
                SECONDARY_LABEL,
            );
            left + vec2(23., 0.)
        } else if color == SYSTEM_GREEN {
            draw_check_icon(ui.painter(), left + vec2(8., 0.), 15., SYSTEM_GREEN);
            left + vec2(23., 0.)
        } else {
            left
        };
        let filter = Rect::from_center_size(
            pos2(footer.right() - PAD_X - 69., footer.center().y),
            vec2(138., 30.),
        );
        let (bounds, cut) = paint_line(
            ui.painter(),
            status,
            Align2::LEFT_CENTER,
            message,
            reg_font(12.4),
            color,
            filter.left() - status.x - 12.,
        );
        if cut {
            ui.interact(bounds, ui.id().with("apps_status"), egui::Sense::hover())
                .on_hover_text(message);
        }
        self.drive_filter(ui, filter, active);
        false
    }
}
