use super::clean_button::paint_glass_pill;
use super::{bold_font, paint_line, motion, Group, Pick, Row};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Ui};
pub(super) struct Section {
    pub label: &'static str,
    pub groups: &'static [Group],
}

pub(super) const SECTIONS: [Section; 9] = [
    Section {
        label: "Performance",
        groups: &[Group::Performance],
    },
    Section {
        label: "Gaming & GPU",
        groups: &[Group::Gaming, Group::Graphics],
    },
    Section {
        label: "Privacy",
        groups: &[Group::Privacy],
    },
    Section {
        label: "Desktop & Explorer",
        groups: &[Group::Desktop, Group::Experience],
    },
    Section {
        label: "Preferences",
        groups: &[Group::Preferences],
    },
    Section {
        label: "Power",
        groups: &[Group::Power],
    },
    Section {
        label: "System",
        groups: &[Group::System],
    },
    Section {
        label: "Services",
        groups: &[Group::Services],
    },
    Section {
        label: "AI features",
        groups: &[Group::Ai],
    },
];

#[derive(Default)]
struct SectionCount {
    available: usize,
    selected: usize,
}

#[derive(Default)]
pub(super) struct Counts {
    sections: [SectionCount; SECTIONS.len()],
    pub available: usize,
    pub backups: usize,
    pub suggestions: Option<Pick>,
    pub selected: usize,
    pub restoring: usize,
}

impl Counts {
    pub(super) fn from_rows(rows: &[Row]) -> Self {
        let mut counts = Self {
            suggestions: crate::tweaks::suggestion_action(rows),
            ..Default::default()
        };
        for row in rows {
            let selected = usize::from(row.selected.is_some());
            counts.selected += selected;
            counts.restoring += usize::from(row.selected == Some(Pick::Undo));
            counts.backups += usize::from(row.restorable());
            if row.group == Group::Legacy || row.blocked.is_some() {
                continue;
            }
            counts.available += 1;
            if let Some(index) = SECTIONS.iter().position(|s| s.groups.contains(&row.group)) {
                counts.sections[index].available += 1;
                counts.sections[index].selected += selected;
            }
        }
        counts
    }
}

pub(super) fn show(ui: &Ui, bounds: Rect, counts: &Counts) -> Option<usize> {
    let p = ui.painter();
    let cell = bounds.size() / 3.0;
    let mut clicked = None;
    for (index, section) in SECTIONS.iter().enumerate() {
        let origin = bounds.min + vec2((index % 3) as f32 * cell.x, (index / 3) as f32 * cell.y);
        let cell_rect = Rect::from_min_size(origin, cell);
        let rect = Rect::from_center_size(cell_rect.center(), vec2(cell.x - 12.0, 40.0));
        let response = ui
            .interact(rect, ui.id().with(("section", index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, section.label)
        });
        if response.clicked() {
            clicked = Some(index);
        }

        let SectionCount { available, selected } = counts.sections[index];
        let count = if selected > 0 {
            format!("{selected} / {available}")
        } else {
            available.to_string()
        };
        let hover = motion::control(
            ui.ctx(),
            response.id.with("hover"),
            response.hovered() || response.has_focus(),
        );
        let press = motion::control(
            ui.ctx(),
            response.id.with("press"),
            response.is_pointer_button_down_on(),
        );
        let tint = Color32::from_rgb(0x28, 0x28, 0x2C)
            .lerp_to_gamma(Color32::from_rgb(0x34, 0x34, 0x39), hover);
        let focus = if response.has_focus() {
            Color32::from_rgb(0x0A, 0x84, 0xFF)
        } else {
            Color32::TRANSPARENT
        };
        paint_glass_pill(
            ui,
            rect,
            tint,
            0.78 + 0.08 * hover,
            Color32::from_white_alpha((165.0 + 45.0 * hover) as u8),
            hover,
            press,
            focus,
            Color32::from_rgb(0x12, 0x12, 0x14),
            1.0,
        );

        let y = rect.center().y + press;
        let right = rect.right() - 16.0;
        let count_col = if selected > 0 {
            Color32::from_rgb(0x47, 0xA3, 0xFF)
        } else {
            Color32::from_rgb(0x8E, 0x8E, 0x93)
        };
        let num_rect = p.text(
            pos2(right, y),
            Align2::RIGHT_CENTER,
            count,
            bold_font(12.2),
            count_col,
        );
        let x = rect.left() + 16.0;
        paint_line(
            p, pos2(x, y), Align2::LEFT_CENTER, section.label, bold_font(12.2),
            Color32::WHITE, num_rect.left() - x - 8.0,
        );
    }
    clicked
}
