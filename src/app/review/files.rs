use super::{bold_font, checkbox, link, motion, paint_line, reg_font, sheet, SECONDARY_LABEL};
use crate::model::{
    format_count, format_gb, CleanGroup, CleanItem, CleanTarget, DiskSnapshot, FileSelection,
};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Ui};
use std::path::Path;

/// A view into the exact items the worker will receive. No paths are copied
/// when opening the list. Only visible rows need text or animation state.
pub(super) struct Files {
    pub selection: FileSelection,
    len: usize,
    pub count: usize,
    pub bytes: u64,
    counter: motion::Blend<usize>,
    available: String,
    total: sheet::Total,
}

impl Files {
    pub fn new(checked: bool, available: u64, bytes: u64) -> Self {
        let len = available as usize;
        let count = if checked { len } else { 0 };
        Self {
            selection: FileSelection::new(checked),
            len,
            count,
            counter: motion::Blend::new(count),
            available: format_count(available),
            bytes: if checked { bytes } else { 0 },
            total: sheet::Total::default(),
        }
    }

    pub fn partial(&self) -> bool {
        self.count > 0 && self.count < self.len
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        group: CleanGroup,
        snapshot: &DiskSnapshot,
        active: bool,
        time: f64,
    ) -> bool {
        let title = match group {
            CleanGroup::Downloads => "Apps & installers in Downloads",
            CleanGroup::Duplicates(crate::model::Category::Media) => "Duplicate media",
            _ => "Duplicate documents",
        };
        ui.painter().text(
            rect.left_top(),
            Align2::LEFT_TOP,
            title,
            bold_font(20.),
            Color32::WHITE,
        );
        let picker = Rect::from_min_size(rect.right_top() - vec2(94., 0.), vec2(94., 26.));
        let mut all = self.count > 0;
        let (_, changed, ink) = checkbox(
            ui,
            picker,
            ui.id().with("all"),
            "All files",
            &mut all,
            active,
            self.partial(),
        );
        ui.painter().text(
            picker.left_center() + vec2(30., 0.),
            Align2::LEFT_CENTER,
            "All files",
            bold_font(12.5),
            ink,
        );
        let stats = &snapshot.groups[&group];
        if changed {
            self.selection = FileSelection::new(all);
            self.count = if all { self.len } else { 0 };
            self.bytes = if all { stats.bytes } else { 0 };
        }
        let list = rect
            .with_min_y(rect.top() + 56.)
            .with_max_y(rect.bottom() - 48.);
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("files").max_rect(list));
        pane.set_clip_rect(ui.clip_rect().intersect(list));
        pane.spacing_mut().item_spacing.y = 0.;
        let height = if group == CleanGroup::Downloads {
            34.
        } else {
            48.
        };
        egui::ScrollArea::vertical()
            .min_scrolled_height(0.)
            .show_rows(&mut pane, height, self.len, |ui, range| {
                for &index in &stats.file_indices[range] {
                    let item = &snapshot.clean_items[index];
                    let mut checked = self.selection.includes(index);
                    let (_, bounds) = ui.allocate_space(vec2(ui.available_width() - 8., height));
                    if file_row(ui, bounds, item, index, &mut checked, active) {
                        self.selection.set(index, checked);
                        if checked {
                            self.count += 1;
                            self.bytes = self.bytes.saturating_add(item.bytes);
                        } else {
                            self.count -= 1;
                            self.bytes = self.bytes.saturating_sub(item.bytes);
                        }
                    }
                }
            });
        for (count, amount) in self.counter.frame(ui.ctx(), time, self.count) {
            if amount <= 0. {
                continue;
            }
            let delta = if count == self.count {
                1. - amount
            } else {
                amount - 1.
            };
            ui.painter().text(
                rect.left_top() + vec2(0., 32. + 3. * delta),
                Align2::LEFT_TOP,
                format!(
                    "{} of {} selected to move to the Recycle Bin",
                    format_count(count as u64),
                    self.available
                ),
                reg_font(12.2),
                Color32::from_gray(190).gamma_multiply(amount * amount),
            );
        }
        self.total.show(ui, rect, time, self.count, 0, self.bytes);
        let done = Rect::from_min_size(rect.right_bottom() - vec2(72., 32.), vec2(72., 32.));
        link(ui, done, ui.id().with("done"), "Done", active)
    }
}

fn file_row(
    ui: &Ui,
    rect: Rect,
    item: &CleanItem,
    index: usize,
    checked: &mut bool,
    active: bool,
) -> bool {
    let (path, original) = match &item.target {
        CleanTarget::Download { path, .. } => (path.as_path(), None),
        CleanTarget::Duplicate { path, original, .. } => (path.as_path(), Some(original.as_path())),
        _ => return false,
    };
    let id = ui.id().with(("file", index));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let (response, changed, ink) = checkbox(ui, rect, id, &name, checked, active, false);
    let x = rect.left() + 31.;
    let y = rect.center().y;
    let width = rect.width() - 122.;
    let at = pos2(x, if original.is_some() { y - 8. } else { y });
    paint_line(
        ui.painter(),
        at,
        Align2::LEFT_CENTER,
        &name,
        bold_font(12.5),
        ink,
        width,
    );
    if let Some(kept) = original {
        let folder = |p: &Path| {
            p.parent()
                .and_then(Path::file_name)
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let keep = kept.file_name().unwrap_or_default().to_string_lossy();
        let detail = if path.parent() == kept.parent() {
            format!("Keep {keep} in {}", folder(kept))
        } else {
            format!(
                "From {}   ·   Keep {keep} in {}",
                folder(path),
                folder(kept)
            )
        };
        paint_line(
            ui.painter(),
            pos2(x, y + 9.),
            Align2::LEFT_CENTER,
            &detail,
            reg_font(11.5),
            SECONDARY_LABEL,
            rect.width() - 43.,
        );
    }
    ui.painter().text(
        pos2(rect.right() - 6., at.y),
        Align2::RIGHT_CENTER,
        format_gb(item.bytes),
        reg_font(12.3),
        ink,
    );
    if active {
        response.on_hover_ui(|ui| {
            ui.set_max_width(420.);
            ui.label(format!("To Trash   {}", path.display()));
            if let Some(kept) = original {
                ui.label(format!("Keep   {}", kept.display()));
            }
        });
    }
    changed
}
