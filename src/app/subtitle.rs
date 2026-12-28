use super::{
    bold_font, clean_button, explorer, motion, paint_immutable_badge, paint_line, reg_font,
    DopamineApp, CARD_BG, PAD_X, SECONDARY_LABEL, SYSTEM_BLUE, SYSTEM_GREEN,
};
use crate::icons::{draw_category_icon, draw_check_icon, draw_open_arrow_icon};
use crate::model::{format_gb, Category};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Ui};
use std::process::Command;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Empty,
    Progress(&'static str, char),
    Category(Category),
    Result(bool),
    Available,
}

/// A busy scan sends byte totals much faster than a path can be read.
/// Sample just the latest path, letting the previous line settle in place.
struct Paths {
    lines: [String; 2],
    slot: usize,
    next_change: f64,
    slide: motion::Slide,
}

impl Default for Paths {
    fn default() -> Self {
        Self {
            lines: Default::default(),
            slot: 0,
            next_change: 0.0,
            slide: motion::Slide::snappy(0),
        }
    }
}

impl Paths {
    fn update(&mut self, path: &str, time: f64, new_phase: bool) {
        if new_phase {
            self.lines[0].clear();
            self.lines[1].clear();
            self.next_change = time;
        }
        if time >= self.next_change && path != self.lines[self.slot] {
            self.slot = 1 - self.slot;
            path.clone_into(&mut self.lines[self.slot]);
            self.next_change = time + 0.22;
        }
    }

    fn draw(&mut self, ui: &Ui, pos: Pos2, width: f32, color: Color32, time: f64) {
        let t = self.slide.position(ui.ctx(), time, self.slot);
        for (slot, amount) in [1.0 - t, t].into_iter().enumerate() {
            if amount <= 0.0 || self.lines[slot].is_empty() {
                continue;
            }
            let offset = if slot == self.slot {
                1.0 - amount
            } else {
                amount - 1.0
            };
            paint_line(
                ui.painter(),
                pos + vec2(0.0, offset * 3.0),
                Align2::LEFT_TOP,
                &self.lines[slot],
                reg_font(12.2),
                color.gamma_multiply(amount * amount),
                width,
            );
        }
    }
}

pub(super) struct Subtitle {
    blend: motion::Blend<Kind>,
    current: Kind,
    details: [String; 2],
    paths: [Paths; 2],
}

impl Default for Subtitle {
    fn default() -> Self {
        Self {
            blend: motion::Blend::new(Kind::Empty),
            current: Kind::Empty,
            details: Default::default(),
            paths: Default::default(),
        }
    }
}

impl DopamineApp {
    pub(super) fn show_subtitle(
        &mut self,
        ui: &Ui,
        card: Rect,
        time: f64,
        active: bool,
        tabs: &motion::CategoryFrame,
    ) {
        let drive = self.storage.selected_drive.chars().next().unwrap_or_default();
        let next = if self.storage.is_scanning {
            let lead = if self.storage.deep_mode {
                "Deep scanning"
            } else {
                "Calculating"
            };
            Kind::Progress(lead, drive)
        } else if let Some(lead) = self.storage.clearing {
            Kind::Progress(lead, drive)
        } else if let Some(cat) = self.storage.active_focus() {
            Kind::Category(cat)
        } else if let Some(result) = &self.storage.last_cleanup {
            Kind::Result(result.complete)
        } else {
            Kind::Available
        };
        let layers = self.subtitle.blend.frame(ui.ctx(), time, next);
        let changed = self.subtitle.current != next;
        self.subtitle.current = next;
        let end = card.right_top() + vec2(-PAD_X, 64.0);
        let right = end.x - self.release.show(ui, end, time, active);
        let painter = ui.painter();
        let mut launch_explorer = false;

        for (slot, (kind, t)) in layers.into_iter().enumerate() {
            let detail = &mut self.subtitle.details[slot];
            // Keep both lines until the old one is fully transparent. A new
            // worker event may already have replaced the underlying snapshot.
            if kind == next {
                match kind {
                    Kind::Progress(..) => {
                        self.subtitle.paths[slot].update(&self.storage.status_path, time, changed);
                    }
                    Kind::Category(cat) if changed => {
                        *detail = self.storage.snapshot.categories[cat.index()].detail_summary(cat);
                    }
                    Kind::Result(_) => {
                        if let Some(result) = &self.storage.last_cleanup {
                            if *detail != result.message {
                                detail.clone_from(&result.message);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if t <= 0.0 {
                continue;
            }
            let alpha = t * t;
            let rise = if kind == next { 3.0 } else { -3.0 };
            let origin = card.min + vec2(PAD_X, 56.0 + rise * (1.0 - t));
            let white = Color32::WHITE.gamma_multiply(alpha);
            let muted = SECONDARY_LABEL.gamma_multiply(alpha);
            let mut x = origin.x;
            match kind {
                Kind::Empty => {}
                Kind::Progress(lead, _) => {
                    let heading = painter.text(
                        origin,
                        Align2::LEFT_TOP,
                        lead,
                        bold_font(12.5),
                        Color32::from_gray(202).gamma_multiply(alpha),
                    );
                    x = heading.right() + 9.0;
                    self.subtitle.paths[slot].draw(
                        ui,
                        pos2(x, origin.y + 0.3),
                        right - x,
                        muted,
                        time,
                    );
                }
                Kind::Category(cat) => {
                    let cy = origin.y + 7.5;
                    let icon = Rect::from_min_size(origin, vec2(15.0, 15.0));
                    draw_category_icon(painter, icon, cat, alpha);
                    let label = painter.text(
                        origin + vec2(22.0, 0.0),
                        Align2::LEFT_TOP,
                        cat.label(),
                        bold_font(12.5),
                        white,
                    );
                    let bytes = format_gb(self.storage.bar.visible_bytes(cat).round().max(0.0) as u64);
                    let size = painter.text(
                        pos2(label.right() + 8.0, origin.y),
                        Align2::LEFT_TOP,
                        bytes,
                        reg_font(12.3),
                        muted,
                    );
                    x = size.right() + 9.0;
                    if cat == Category::SystemData {
                        x += paint_immutable_badge(painter, pos2(x, cy), alpha, 9.5, false) + 9.0;
                    }
                    let pin = tabs.pinned[cat.index()];
                    let mut end = right;
                    if cat == Category::Trash && pin > 0.0 {
                        let enabled =
                            active && kind == next && self.storage.pinned_cat == Some(cat) && t > 0.9;
                        open_trash(ui, pos2(right, cy), alpha * pin, enabled);
                        end -= 68.0;
                    }
                    paint_line(
                        painter,
                        pos2(x, origin.y + 0.5),
                        Align2::LEFT_TOP,
                        detail,
                        reg_font(12.0),
                        muted,
                        end - x,
                    );
                }
                Kind::Result(_) | Kind::Available => {
                    let cy = origin.y + 7.5;
                    let enabled = active && kind == next && t > 0.9;
                    if open_explore(ui, pos2(right, cy), alpha, enabled) {
                        launch_explorer = true;
                    }
                    let text_right = right - 78.0;
                    let available = format!(
                        "{} available",
                        format_gb(self.storage.display_free_f.round().max(0.0) as u64)
                    );
                    if let Kind::Result(complete) = kind {
                        if complete {
                            draw_check_icon(
                                painter,
                                origin + vec2(7.0, 7.5),
                                13.0,
                                SYSTEM_GREEN.gamma_multiply(alpha),
                            );
                            x += 20.0;
                        }
                        let (rect, clipped) = paint_line(
                            painter,
                            pos2(x, origin.y),
                            Align2::LEFT_TOP,
                            detail,
                            bold_font(12.5),
                            white,
                            (text_right - x - 142.0).max(40.0),
                        );
                        if kind == next && clipped {
                            ui.interact(rect, ui.id().with("cleanup_result"), Sense::hover())
                                .on_hover_text(detail.as_str());
                        }
                        x = rect.right() + 7.0;
                    }
                    painter.text(
                        pos2(x, origin.y),
                        Align2::LEFT_TOP,
                        available,
                        reg_font(12.5),
                        muted,
                    );
                }
            }
        }
        if launch_explorer {
            self.open_explorer(explorer::Scope::Drives, ui.ctx(), time);
        }
    }
}

fn open_explore(ui: &Ui, right: Pos2, alpha: f32, enabled: bool) -> bool {
    let bounds = Rect::from_center_size(right - vec2(36.0, 0.0), vec2(72.0, 22.0));
    let id = ui.id().with("open_explorer_btn");
    let response = ui.interact(
        bounds,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Explore storage")
    });
    let focus = enabled && response.has_focus();
    let hover = motion::control(
        ui.ctx(),
        id.with("hover"),
        enabled && (response.hovered() || focus),
    );
    let press = motion::control(
        ui.ctx(),
        id.with("press"),
        enabled && response.is_pointer_button_down_on(),
    );
    clean_button::paint_glass_pill(
        ui,
        bounds,
        Color32::from_rgb(0x23, 0x23, 0x26)
            .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover),
        0.78,
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        press,
        if focus {
            SYSTEM_BLUE
        } else {
            Color32::TRANSPARENT
        },
        CARD_BG,
        alpha,
    );
    let color = SECONDARY_LABEL
        .lerp_to_gamma(Color32::WHITE, hover)
        .gamma_multiply(alpha);
    ui.painter().text(
        bounds.left_center() + vec2(9.0, 0.0),
        Align2::LEFT_CENTER,
        "Explore",
        bold_font(11.0),
        color,
    );
    draw_open_arrow_icon(ui.painter(), right - vec2(11.0, 0.0), 9.5, color);
    enabled
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Browse drives, folders, and files")
            .clicked()
}

fn open_trash(ui: &Ui, right: Pos2, alpha: f32, enabled: bool) {
    let bounds = Rect::from_center_size(right - vec2(31.0, 0.0), vec2(62.0, 22.0));
    let id = ui.id().with("open_trash_btn");
    let response = ui.interact(
        bounds,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Open Recycle Bin")
    });
    let focus = enabled && response.has_focus();
    let hover = motion::control(
        ui.ctx(),
        id.with("hover"),
        enabled && (response.hovered() || focus),
    );
    let press = motion::control(
        ui.ctx(),
        id.with("press"),
        enabled && response.is_pointer_button_down_on(),
    );
    clean_button::paint_glass_pill(
        ui,
        bounds,
        Color32::from_rgb(0x23, 0x23, 0x26)
            .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover),
        0.78,
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        press,
        if focus {
            SYSTEM_BLUE
        } else {
            Color32::TRANSPARENT
        },
        CARD_BG,
        alpha,
    );
    let color = SECONDARY_LABEL
        .lerp_to_gamma(Color32::WHITE, hover)
        .gamma_multiply(alpha);
    ui.painter().text(
        bounds.left_center() + vec2(9.0, 0.0),
        Align2::LEFT_CENTER,
        "Open",
        bold_font(11.0),
        color,
    );
    draw_open_arrow_icon(ui.painter(), right - vec2(11.5, 0.0), 9.5, color);
    if enabled
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
        let _ = Command::new(crate::tweaks::windows_dir().join("explorer.exe"))
            .arg("shell:RecycleBinFolder")
            .spawn();
    }
}
