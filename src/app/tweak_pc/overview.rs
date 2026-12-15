use super::{
    bold_font, fit_text_with_ellipsis, motion, muted_ink, paint_capsule_badge, paint_top_specular,
    reg_font, sub_bold_font, Group, Row, AMBER, BLUE, GREEN, RED, SURFACE_ELEVATED,
    SURFACE_GROUPED, WHITE,
};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui};

const SECTION_ACCENTS: [Color32; 9] = [
    BLUE,                                  // Performance (systemBlue #0A84FF)
    GREEN,                                 // Gaming & GPU (systemGreen #30D158)
    Color32::from_rgb(0x64, 0xD2, 0xFF),   // Privacy (systemCyan #64D2FF)
    Color32::from_rgb(0xFF, 0x37, 0x5F),   // Desktop & Explorer (systemPink #FF375F)
    Color32::from_rgb(0xBF, 0x5A, 0xF2),   // Preferences (systemPurple #BF5AF2)
    Color32::from_rgb(0xFF, 0xD6, 0x0A),   // Power (systemYellow #FFD60A)
    RED,                                   // System (systemRed #FF453A)
    AMBER,                                 // Services (systemOrange #FF9F0A)
    Color32::from_rgb(0x8E, 0x8E, 0x93),   // AI features (systemGray #8E8E93)
];

pub(super) struct Section {
    pub label: &'static str,
    pub groups: &'static [Group],
    hint: &'static str,
}

pub(super) const SECTIONS: [Section; 9] = [
    Section {
        label: "Performance",
        groups: &[Group::Performance],
        hint: "Scheduling and input",
    },
    Section {
        label: "Gaming & GPU",
        groups: &[Group::Gaming, Group::Graphics],
        hint: "Game Mode and graphics",
    },
    Section {
        label: "Privacy",
        groups: &[Group::Privacy],
        hint: "Activity and location",
    },
    Section {
        label: "Desktop & Explorer",
        groups: &[Group::Desktop, Group::Experience],
        hint: "Icons and Start menu",
    },
    Section {
        label: "Preferences",
        groups: &[Group::Preferences],
        hint: "Taskbar and appearance",
    },
    Section {
        label: "Power",
        groups: &[Group::Power],
        hint: "Sleep and power plans",
    },
    Section {
        label: "System",
        groups: &[Group::System],
        hint: "Startup and networking",
    },
    Section {
        label: "Services",
        groups: &[Group::Services],
        hint: "Indexing and built-in apps",
    },
    Section {
        label: "AI features",
        groups: &[Group::Ai],
        hint: "Recall and Copilot",
    },
];

pub(super) fn show(ui: &Ui, bounds: Rect, rows: &[Row]) -> Option<usize> {
    let cell = bounds.size() / 3.0;
    let mut clicked = None;
    for (index, section) in SECTIONS.iter().enumerate() {
        let origin = bounds.min + vec2((index % 3) as f32 * cell.x, (index / 3) as f32 * cell.y);
        let rect = Rect::from_min_size(origin, cell).shrink2(vec2(4.0, 4.0));
        let response = ui
            .interact(rect, ui.id().with(("section", index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, section.label)
        });
        if response.clicked() {
            clicked = Some(index);
        }

        let mut available = 0;
        let mut selected = 0;
        for row in rows {
            if section.groups.contains(&row.group) && row.blocked.is_none() {
                available += 1;
                selected += usize::from(row.selected.is_some());
            }
        }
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
        let p = ui.painter();
        let accent = SECTION_ACCENTS[index];
        let scale = 1.0 - 0.025 * press;
        let card = Rect::from_center_size(
            rect.center() + vec2(0.0, 0.8 * press),
            rect.size() * scale,
        );
        let card_fill = SURFACE_GROUPED
            .lerp_to_gamma(SURFACE_ELEVATED, hover * 0.85)
            .blend(accent.gamma_multiply(0.08 * hover));
        let card_rim = if response.has_focus() {
            BLUE.gamma_multiply(0.85)
        } else {
            Color32::from_white_alpha(20)
                .lerp_to_gamma(accent.gamma_multiply(0.32), hover * 0.75)
        };
        p.rect_filled(card, 12.0, card_fill);
        p.rect_stroke(
            card,
            12.0,
            Stroke::new(if response.has_focus() { 1.5_f32 } else { 1.0_f32 }, card_rim),
            egui::StrokeKind::Inside,
        );
        paint_top_specular(p, card, 12.0, (22.0 + 14.0 * hover - 12.0 * press) as u8);

        let center = card.left_center();
        let symbol = center + vec2(26.0 * scale, 0.0);
        let badge_rect = Rect::from_center_size(symbol, egui::Vec2::splat((32.0 + hover * 1.5) * scale));
        p.rect_filled(
            badge_rect,
            8.0,
            accent.gamma_multiply(0.18 + 0.08 * hover),
        );
        p.rect_stroke(
            badge_rect,
            8.0,
            Stroke::new(1.0_f32, accent.gamma_multiply(0.28 + 0.12 * hover)),
            egui::StrokeKind::Inside,
        );
        icon(
            p,
            symbol,
            section.groups[0],
            accent.lerp_to_gamma(WHITE, 0.22),
        );
        let x = card.left() + 52.0 * scale;
        let right = card.right() - 10.0 * scale;
        let (pill_ink, pill_fill, pill_rim) = if selected > 0 {
            (
                accent.lerp_to_gamma(WHITE, 0.35),
                accent.gamma_multiply(0.18),
                accent.gamma_multiply(0.35),
            )
        } else {
            (muted_ink(), Color32::from_white_alpha(18), Color32::TRANSPARENT)
        };
        let badge = paint_capsule_badge(
            p,
            pos2(right, center.y - 10.0 * scale),
            &count,
            sub_bold_font(11.0 * scale),
            pill_ink,
            pill_fill,
            pill_rim,
        );
        let title_font = bold_font(13.3 * scale);
        let title =
            fit_text_with_ellipsis(ui, section.label, title_font.clone(), badge.left() - x - 6.0);
        p.text(
            pos2(x, center.y - 10.0 * scale),
            Align2::LEFT_CENTER,
            title,
            title_font,
            WHITE,
        );
        let hint_font = reg_font(11.8 * scale);
        let hint = fit_text_with_ellipsis(ui, section.hint, hint_font.clone(), right - x);
        p.text(
            pos2(x, center.y + 10.5 * scale),
            Align2::LEFT_CENTER,
            hint,
            hint_font,
            muted_ink(),
        );
    }
    clicked
}

fn icon(p: &egui::Painter, center: Pos2, group: Group, color: Color32) {
    let stroke = Stroke::new(1.45_f32, color);
    let line = |points: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            points.iter().map(|&(x, y)| center + vec2(x, y)).collect(),
            stroke,
        ));
    };
    match group {
        Group::Performance => {
            line(&[
                (-7., 3.),
                (-4., 3.),
                (-2., -5.),
                (1., 6.),
                (4., -2.),
                (5., 1.),
                (8., 1.),
            ]);
        }
        Group::Privacy => {
            line(&[
                (0., -7.),
                (-6., -5.),
                (-5., 2.),
                (0., 7.),
                (5., 2.),
                (6., -5.),
                (0., -7.),
            ]);
            line(&[(-2., 0.), (0., 2.), (3., -2.)]);
        }
        Group::Graphics | Group::Desktop | Group::Gaming => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(15., 10.)),
                3,
                stroke,
                egui::StrokeKind::Middle,
            );
            if group == Group::Desktop {
                line(&[(-4., 7.), (4., 7.)]);
            } else if group == Group::Gaming {
                line(&[(-5., 0.), (-1., 0.)]);
                line(&[(-3., -2.), (-3., 2.)]);
                p.circle_filled(center + vec2(3., 0.), 1.4, color);
            } else {
                for x in [-3., 3.] {
                    p.circle_stroke(center + vec2(x, 0.), 1.8, stroke);
                }
            }
        }
        Group::Power => line(&[
            (1., -7.),
            (-5., 1.),
            (0., 1.),
            (-1., 7.),
            (5., -1.),
            (0., -1.),
            (1., -7.),
        ]),
        Group::Preferences => {
            for (y, x) in [(-5., -2.), (0., 3.), (5., -1.)] {
                line(&[(-6., y), (6., y)]);
                p.circle_filled(center + vec2(x, y), 2., color);
            }
        }
        Group::Experience => {
            for x in [-3.5, 3.5] {
                for y in [-3.5, 3.5] {
                    p.rect_filled(
                        Rect::from_center_size(center + vec2(x, y), vec2(5., 5.)),
                        1,
                        color,
                    );
                }
            }
        }
        Group::Ai => {
            line(&[
                (0., -7.),
                (-2., -2.),
                (-7., 0.),
                (-2., 2.),
                (0., 7.),
                (2., 2.),
                (7., 0.),
                (2., -2.),
                (0., -7.),
            ]);
            p.circle_filled(center + vec2(6., -6.), 1.5, color);
        }
        Group::System => {
            p.rect_stroke(
                Rect::from_center_size(center, vec2(10., 10.)),
                2,
                stroke,
                egui::StrokeKind::Middle,
            );
            p.rect_filled(Rect::from_center_size(center, vec2(5., 5.)), 1, color);
            for offset in [-3., 0., 3.] {
                for edge in [-1., 1.] {
                    line(&[(offset, 5. * edge), (offset, 7. * edge)]);
                    line(&[(5. * edge, offset), (7. * edge, offset)]);
                }
            }
        }
        Group::Services => {
            for y in [-4., 2.] {
                p.rect_stroke(
                    Rect::from_center_size(center + vec2(0., y + 1.), vec2(13., 5.)),
                    1,
                    stroke,
                    egui::StrokeKind::Middle,
                );
                p.circle_filled(center + vec2(-3.5, y + 1.), 1.1, color);
            }
        }
        Group::Legacy => {}
    }
}
