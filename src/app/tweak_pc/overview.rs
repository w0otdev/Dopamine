use super::{bold_font, fit_text_with_ellipsis, motion, reg_font, Group, Row, MUTED, WHITE};
use crate::model::Category;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui};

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
        let rect = Rect::from_min_size(origin, cell).shrink2(vec2(4.0, 6.0));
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
        let accent = Category::ALL[index].color();
        let center = rect.left_center() + vec2(0.0, press);
        p.rect_filled(rect, 10, accent.gamma_multiply(hover * 0.10 + press * 0.06));
        if index < 6 {
            p.hline(
                rect.left() + 8.0..=rect.right() - 8.0,
                origin.y + cell.y,
                Stroke::new(1.0_f32, Color32::from_white_alpha(15)),
            );
        }

        let symbol = center + vec2(21.0, 0.0);
        p.rect_filled(
            Rect::from_center_size(symbol, egui::Vec2::splat(30.0 + hover * 3.0)),
            9,
            accent.gamma_multiply(0.14 + 0.10 * hover),
        );
        icon(
            p,
            symbol,
            section.groups[0],
            accent.lerp_to_gamma(WHITE, 0.18),
        );
        let x = rect.left() + 45.0;
        let right = rect.right() - 9.0;
        let number = p.text(
            pos2(right, center.y - 10.0),
            Align2::RIGHT_CENTER,
            count,
            reg_font(12.0),
            if selected > 0 {
                accent.lerp_to_gamma(WHITE, 0.35)
            } else {
                MUTED
            },
        );
        let title =
            fit_text_with_ellipsis(ui, section.label, bold_font(13.5), number.left() - x - 5.0);
        p.text(
            pos2(x, center.y - 10.0),
            Align2::LEFT_CENTER,
            title,
            bold_font(13.5),
            WHITE,
        );
        let hint = fit_text_with_ellipsis(ui, section.hint, reg_font(12.0), right - x);
        p.text(
            pos2(x, center.y + 10.0),
            Align2::LEFT_CENTER,
            hint,
            reg_font(12.0),
            MUTED,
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
