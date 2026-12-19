use super::{bold_font, motion, reg_font, sheet, DopamineApp, SECONDARY_LABEL, SYSTEM_BLUE};
use crate::icons::{draw_category_icon, draw_check_icon};
use crate::model::{format_count, format_gb, Category, CleanGroup, ClearSelection, DiskSnapshot};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke, Ui};

struct Entry {
    group: CleanGroup,
    description: String,
    bytes: u64,
    checked: bool,
    mark: motion::Slide,
}

pub(super) struct Review {
    title: String,
    entries: Vec<Entry>,
    warning: &'static str,
}

fn description(snapshot: &DiskSnapshot, group: CleanGroup) -> String {
    match group {
        CleanGroup::Files(category) => match category {
            Category::Developer => "Build folders and developer caches",
            Category::SocialBrowser => "Browser and social app caches",
            Category::Media => "Media app caches",
            Category::Installers => "Update packages and installer caches",
            Category::Caches => "Caches and temporary files",
            _ => category.label(),
        }.into(),
        CleanGroup::Duplicates(Category::Media) => "Duplicate media files to Trash".into(),
        CleanGroup::Duplicates(_) => "Duplicate documents to Trash".into(),
        CleanGroup::Downloads => "Programs and installers in Downloads to Trash".into(),
        CleanGroup::Registry => {
            let count = snapshot.categories[Category::Caches.index()].registry_count;
            format!("{} unused registry entries", format_count(count))
        }
        CleanGroup::Windows => "Old Windows components (WinSxS)".into(),
        CleanGroup::Trash => "Permanently empty the Recycle Bin".into(),
    }
}

impl Review {
    pub(super) fn new(app: &DopamineApp) -> Self {
        let snapshot = &app.snapshot;
        let drive = snapshot.drive_root.trim_end_matches('\\');
        let mut entries = Vec::new();
        for (&group, &bytes) in &snapshot.groups {
            let category = group.category();
            if app.pinned_cat.is_some_and(|pinned| pinned != category)
                || !app.is_cat_clearable(category)
            {
                continue;
            }
            // Never bundle registry, servicing, personal files or the bin
            // into a cache cleanup, even in a single-category review.
            let checked = matches!(group, CleanGroup::Files(_));
            entries.push(Entry {
                group,
                description: description(snapshot, group),
                bytes,
                checked,
                mark: motion::Slide::snappy(usize::from(checked)),
            });
        }
        // When a category has only one action the descriptive final button
        // serves as its confirmation.
        if let [only] = entries.as_mut_slice() {
            if app.pinned_cat.is_some() {
                only.checked = true;
                only.mark = motion::Slide::snappy(1);
            }
        }
        let warning = if entries.iter().all(|entry| entry.group.recycles()) {
            "Files move to Trash. Dopamine checks duplicate copies against the original."
        } else if entries.iter().any(|entry| entry.group.recycles()) {
            "Files marked “to Trash” move there last. Other changes are permanent."
        } else {
            "Selected items will be deleted permanently."
        };
        Self {
            title: format!("What should we clear on {drive}?"),
            entries,
            warning,
        }
    }

    pub(super) fn selection(&self) -> ClearSelection {
        let groups = self.entries.iter()
            .filter(|entry| entry.checked)
            .map(|entry| entry.group)
            .collect();
        ClearSelection::Reviewed(groups)
    }

    pub(super) fn show(ui: &mut Ui, review: &mut Self, phase: sheet::Phase) -> Option<sheet::Choice> {
        let time = ui.input(|i| i.time);
        let row_h = (280.0 / review.entries.len().max(1) as f32).min(36.0).floor();
        let height = 116.0 + review.entries.len() as f32 * row_h;
        let (rect, _) = ui.allocate_exact_size(vec2(488.0, height), Sense::hover());
        let p = ui.painter();
        p.text(rect.left_top(), Align2::LEFT_TOP, &review.title, bold_font(20.0), Color32::WHITE);
        p.text(
            rect.left_top() + vec2(0.0, 31.0),
            Align2::LEFT_TOP,
            review.warning,
            reg_font(12.2),
            Color32::from_gray(190),
        );

        let mut selected = 0;
        let mut bytes = 0u64;
        for (index, entry) in review.entries.iter_mut().enumerate() {
            let row = Rect::from_min_size(
                rect.left_top() + vec2(0.0, 58.0 + index as f32 * row_h),
                vec2(rect.width(), row_h),
            );
            let id = ui.id().with(("review", entry.group));
            let sense = if phase.interactive { Sense::click() } else { Sense::hover() };
            let response = ui.interact(row, id, sense)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if phase.interactive && response.clicked() {
                entry.checked = !entry.checked;
            }
            response.widget_info(|| egui::WidgetInfo::selected(
                egui::WidgetType::Checkbox, phase.interactive, entry.checked, &entry.description,
            ));
            let hover = motion::control(ui.ctx(), id.with("hover"), response.hovered() || response.has_focus());
            let mark = entry.mark.position(ui.ctx(), time, usize::from(entry.checked));
            let offset = (1.0 - phase.amount) * (row.center().y - rect.center().y) * 0.045;
            let y = row.center().y - offset;
            let x = row.left();
            p.rect_filled(
                row.shrink2(vec2(0.0, 1.0)),
                9.0,
                Color32::from_white_alpha((16.0 * hover) as u8),
            );
            let center = pos2(x + 13.0, y);
            p.circle_stroke(center, 8.0, Stroke::new(1.4, SECONDARY_LABEL.lerp_to_gamma(SYSTEM_BLUE, mark)));
            if mark > 0.0 {
                p.circle_filled(center, 8.0 * mark, SYSTEM_BLUE.gamma_multiply(mark));
                draw_check_icon(p, center, 9.0, Color32::WHITE.gamma_multiply(mark * mark));
            }
            draw_category_icon(p, Rect::from_center_size(pos2(x + 41.0, y), vec2(16.0, 16.0)),
                entry.group.category(), 0.6 + 0.4 * mark);
            let ink = Color32::from_gray(168).lerp_to_gamma(Color32::WHITE, mark);
            p.text(pos2(x + 58.0, y), Align2::LEFT_CENTER, &entry.description, bold_font(12.5), ink);
            if entry.bytes > 0 {
                p.text(
                    pos2(row.right() - 6.0, y),
                    Align2::RIGHT_CENTER,
                    format_gb(entry.bytes),
                    reg_font(12.3),
                    ink,
                );
            }
            if entry.checked {
                selected += 1;
                bytes = bytes.saturating_add(entry.bytes);
            }
        }
        let summary = if selected == 0 {
            "Select an item to continue".to_owned()
        } else if bytes == 0 {
            format!("{selected} selected")
        } else {
            format!("{} selected", format_gb(bytes))
        };
        p.text(
            pos2(rect.left(), rect.bottom() - 16.0),
            Align2::LEFT_CENTER,
            summary,
            bold_font(13.0),
            Color32::from_gray(205),
        );
        let label = match review.entries.as_slice() {
            [entry] if entry.group.recycles() => "Move to Trash",
            [entry] if entry.group == CleanGroup::Trash => "Empty Trash",
            [entry] if entry.group == CleanGroup::Registry => "Clean registry",
            [entry] if entry.group == CleanGroup::Windows => "Clean WinSxS",
            _ => "Clear selected",
        };
        sheet::actions(ui, rect, label, selected > 0, phase.interactive)
    }
}
