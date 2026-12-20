mod files;

use super::{
    bold_font, motion, paint_line, reg_font, sheet, DopamineApp, SECONDARY_LABEL, SYSTEM_BLUE,
};
use crate::icons::{draw_category_icon, draw_check_icon};
use crate::model::{format_count, format_gb, Category, CleanGroup, ClearSelection, DiskSnapshot};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Rect, Sense, Stroke, Ui};
use files::Files;
use std::collections::BTreeMap;

struct Entry {
    group: CleanGroup,
    description: String,
    count: u64,
    bytes: u64,
    checked: bool,
    files: Option<Files>,
}

pub(super) struct Review {
    title: String,
    entries: Vec<Entry>,
    warning: &'static str,
    total: sheet::Total,
    file_group: Option<usize>,
    detail: motion::Slide,
}

fn description(group: CleanGroup, count: u64) -> String {
    match group {
        CleanGroup::Files(category) => match category {
            Category::Developer => "Build folders and developer caches",
            Category::SocialBrowser => "Browser and social app caches",
            Category::Media => "Media app caches",
            Category::Installers => "Update packages and installer caches",
            Category::Caches => "Caches and temporary files",
            _ => category.label(),
        }
        .into(),
        CleanGroup::Duplicates(Category::Media) => {
            format!("Duplicate media to Trash ({})", format_count(count))
        }
        CleanGroup::Duplicates(_) => {
            format!("Duplicate documents to Trash ({})", format_count(count))
        }
        CleanGroup::Downloads => {
            format!("Downloads apps & setups to Trash ({})", format_count(count))
        }
        CleanGroup::Registry => format!("{} unused registry entries", format_count(count)),
        CleanGroup::Windows => "Old Windows components (WinSxS)".into(),
        CleanGroup::Trash => "Permanently empty the Recycle Bin".into(),
    }
}

impl Review {
    pub(super) fn new(app: &DopamineApp) -> Self {
        let snapshot = &app.snapshot;
        let drive = snapshot.drive_root.trim_end_matches('\\');
        let mut entries = Vec::new();
        for (&group, stats) in snapshot.groups.iter() {
            let category = group.category();
            if app.pinned_cat.is_some_and(|pinned| pinned != category)
                || !app.is_cat_clearable(category)
            {
                continue;
            }
            entries.push(Entry {
                group,
                description: description(group, stats.count),
                count: stats.count,
                bytes: stats.bytes,
                checked: matches!(group, CleanGroup::Files(_)),
                files: None,
            });
        }
        // A single pinned action has a descriptive final confirmation.
        if let [only] = entries.as_mut_slice() {
            if app.pinned_cat.is_some() {
                only.checked = true;
            }
        }
        let warning = if entries
            .iter()
            .all(|entry| entry.group == CleanGroup::Downloads)
        {
            "Only programs and installers at the top of Downloads move to the Recycle Bin."
        } else if entries.iter().all(|entry| entry.group.recycles()) {
            "Files move to Trash. Each duplicate is checked against the original first."
        } else if entries.iter().any(|entry| entry.group.recycles()) {
            "Items marked “to Trash” move to the Recycle Bin. Other changes are permanent."
        } else {
            "Selected items will be deleted permanently."
        };
        Self {
            title: format!("What should we clear on {drive}?"),
            entries,
            warning,
            total: sheet::Total::default(),
            file_group: None,
            detail: motion::Slide::snappy(0),
        }
    }

    pub(super) fn take_selection(&mut self) -> ClearSelection {
        let mut groups = Vec::new();
        let mut selected_files = BTreeMap::new();
        for entry in self.entries.iter_mut().filter(|entry| entry.checked) {
            groups.push(entry.group);
            if let Some(files) = entry.files.as_mut().filter(|files| files.partial()) {
                selected_files.insert(entry.group, std::mem::take(&mut files.selection));
            }
        }
        ClearSelection::Reviewed {
            groups,
            selected_files,
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        phase: sheet::Phase,
        snapshot: &DiskSnapshot,
    ) -> Option<sheet::Choice> {
        let time = ui.input(|i| i.time);
        if !self.detail.returning()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.detail.position(ui.ctx(), time, 0);
        }
        let t = self.detail.sample(ui.ctx(), time);
        let row_h = (280.0 / self.entries.len().max(1) as f32).min(36.0).floor();
        let base = 116.0 + self.entries.len() as f32 * row_h;
        let height = egui::lerp(base..=base.max(344.0), t);
        let (rect, _) = ui.allocate_exact_size(vec2(488.0, height), Sense::hover());
        let mut choice = None;
        if t < 1.0 {
            let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("groups").max_rect(rect));
            pane.multiply_opacity((1.0 - t).powi(2));
            let bounds = rect.translate(vec2(-10.0 * t, 0.0));
            let active = phase.interactive && self.detail.returning() && t == 0.0;
            let phase = sheet::Phase {
                interactive: active,
                ..phase
            };
            choice = self.groups(&pane, bounds, row_h, phase, time);
        }
        if t > 0.0 {
            if let Some(index) = self.file_group {
                let entry = &mut self.entries[index];
                let mut pane = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("files", entry.group))
                        .max_rect(rect),
                );
                pane.multiply_opacity(t * t);
                let bounds = rect.translate(vec2(10.0 * (1.0 - t), 0.0));
                let active = phase.interactive && !self.detail.returning() && t > 0.92;
                if let Some(files) = &mut entry.files {
                    let before = files.count;
                    let done = files.show(&mut pane, bounds, entry.group, snapshot, active, time);
                    entry.checked = files.count > 0;
                    if files.count != before {
                        let count = if files.partial() {
                            files.count as u64
                        } else {
                            entry.count
                        };
                        entry.description = description(entry.group, count);
                    }
                    if done {
                        self.detail.position(ui.ctx(), time, 0);
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        choice
    }

    fn groups(
        &mut self,
        ui: &Ui,
        rect: Rect,
        row_h: f32,
        phase: sheet::Phase,
        time: f64,
    ) -> Option<sheet::Choice> {
        let active = phase.interactive;
        let p = ui.painter();
        p.text(
            rect.left_top(),
            Align2::LEFT_TOP,
            &self.title,
            bold_font(20.0),
            Color32::WHITE,
        );
        p.text(
            rect.left_top() + vec2(0.0, 31.0),
            Align2::LEFT_TOP,
            self.warning,
            reg_font(12.2),
            Color32::from_gray(190),
        );
        let mut selected = 0;
        let mut permanent = 0u64;
        let mut recycled = 0u64;
        for (index, entry) in self.entries.iter_mut().enumerate() {
            let mut row = Rect::from_min_size(
                rect.left_top() + vec2(0.0, 58.0 + index as f32 * row_h),
                vec2(rect.width(), row_h),
            );
            let id = ui.id().with(("review", entry.group));
            let offset = (1.0 - phase.amount) * (row.center().y - rect.center().y) * 0.045;
            row = row.translate(vec2(0., -offset));
            if entry.group.recycles() {
                let view = row.with_min_x(row.right() - 58.);
                row.max.x = view.left() - 4.;
                if link(ui, view, id.with("inspect"), "Files", active) {
                    if entry.files.is_none() {
                        entry.files = Some(Files::new(entry.checked, entry.count, entry.bytes));
                    }
                    self.file_group = Some(index);
                    self.detail.position(ui.ctx(), time, 1);
                    ui.ctx().request_repaint();
                }
            }
            let partial = entry.files.as_ref().is_some_and(Files::partial);
            let (response, changed, ink) = checkbox(
                ui,
                row,
                id,
                &entry.description,
                &mut entry.checked,
                active,
                partial,
            );
            if changed {
                entry.files = None;
                entry.description = description(entry.group, entry.count);
            }
            let bytes = entry
                .files
                .as_ref()
                .filter(|files| files.partial())
                .map_or(entry.bytes, |files| files.bytes);
            let y = row.center().y;
            draw_category_icon(
                p,
                Rect::from_center_size(pos2(row.left() + 41., y), vec2(16., 16.)),
                entry.group.category(),
                ink.r() as f32 / 255.,
            );
            let (_, clipped) = paint_line(
                p,
                pos2(row.left() + 58., y),
                Align2::LEFT_CENTER,
                &entry.description,
                bold_font(12.5),
                ink,
                row.width() - 148.,
            );
            if clipped && active {
                response.on_hover_text(&entry.description);
            }
            if bytes > 0 {
                p.text(
                    pos2(row.right() - 6., y),
                    Align2::RIGHT_CENTER,
                    format_gb(bytes),
                    reg_font(12.3),
                    ink,
                );
            }
            if entry.checked {
                selected += 1;
                if entry.group.recycles() {
                    recycled = recycled.saturating_add(bytes);
                } else {
                    permanent = permanent.saturating_add(bytes);
                }
            }
        }
        self.total
            .show(ui, rect, time, selected, permanent, recycled);
        let label = match self.entries.as_slice() {
            [entry] if entry.group.recycles() => "Move to Trash",
            [entry] if entry.group == CleanGroup::Trash => "Empty Trash",
            [entry] if entry.group == CleanGroup::Registry => "Clean registry",
            [entry] if entry.group == CleanGroup::Windows => "Clean WinSxS",
            _ => "Clear selected",
        };
        sheet::actions(
            ui,
            rect,
            label,
            selected > 0,
            active && self.detail.returning(),
        )
    }
}

pub(super) fn checkbox(
    ui: &Ui,
    row: Rect,
    id: Id,
    label: &str,
    checked: &mut bool,
    active: bool,
    partial: bool,
) -> (egui::Response, bool, Color32) {
    let sense = if active {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(row, id, sense);
    let changed = active && response.clicked();
    if changed {
        *checked = !*checked;
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, active, *checked, label)
    });
    let hover = motion::control(
        ui.ctx(),
        id.with("hover"),
        active && (response.hovered() || response.has_focus()),
    );
    let mark = motion::control(ui.ctx(), id.with("mark"), *checked);
    let mixed = motion::control(ui.ctx(), id.with("mixed"), partial && !changed);
    let p = ui.painter();
    p.rect_filled(
        row.shrink2(vec2(0., 1.)),
        9.,
        Color32::from_white_alpha((16. * hover) as u8),
    );
    let center = row.left_center() + vec2(13., 0.);
    p.circle_stroke(
        center,
        8.,
        Stroke::new(1.4_f32, SECONDARY_LABEL.lerp_to_gamma(SYSTEM_BLUE, mark)),
    );
    if mark > 0. {
        p.circle_filled(center, 8. * mark, SYSTEM_BLUE.gamma_multiply(mark));
        let ink = Color32::WHITE.gamma_multiply(mark * mark);
        draw_check_icon(p, center, 9., ink.gamma_multiply(1. - mixed));
        if mixed > 0. {
            p.line_segment(
                [center - vec2(4., 0.), center + vec2(4., 0.)],
                Stroke::new(1.8_f32, ink.gamma_multiply(mixed)),
            );
        }
    }
    let ink = Color32::from_gray(168).lerp_to_gamma(Color32::WHITE, mark);
    (
        response.on_hover_cursor(egui::CursorIcon::PointingHand),
        changed,
        ink,
    )
}

fn link(ui: &Ui, rect: Rect, id: Id, label: &str, active: bool) -> bool {
    let response = ui.interact(
        rect,
        id,
        if active {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, active, label));
    let hot = active && (response.hovered() || response.has_focus());
    let hover = motion::control(ui.ctx(), id.with("hover"), hot);
    let press = motion::control(
        ui.ctx(),
        id.with("press"),
        active && response.is_pointer_button_down_on(),
    );
    let ink = Color32::from_rgb(87, 171, 255).lerp_to_gamma(Color32::WHITE, hover * 0.4);
    ui.painter().rect_filled(
        rect.shrink(1.),
        9.,
        Color32::from_white_alpha((hover * 19.) as u8),
    );
    ui.painter().text(
        rect.center() + vec2(0., press),
        Align2::CENTER_CENTER,
        label,
        bold_font(12.5),
        ink,
    );
    active
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}
