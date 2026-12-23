use super::{
    bold_font, clean_button, dropdown, last_toolbar_action, motion, refresh_action, reg_font,
    tweak_pc, DopamineApp, CARD_BG, PAD_X, SECONDARY_LABEL,
};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::model::{format_capacity, format_gb};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Rect, Sense};

impl DopamineApp {
    pub(super) fn storage_header(
        &mut self,
        ui: &egui::Ui,
        card: Rect,
        time: f64,
        storage_active: bool,
    ) -> bool {
        let ctx = ui.ctx();
        let painter = ui.painter();
        let left_x = card.left() + PAD_X;
        let used_text = format_gb(self.storage.display_used_f.round().max(0.0) as u64);
        let cap_text = format!(
            " of {} used",
            format_capacity(self.storage.snapshot.total_bytes)
        );
        let used_font = bold_font(24.0);
        let stable_used_w = ui.fonts(|f| {
            let digit_w = ('0'..='9')
                .map(|c| f.glyph_width(&used_font, c))
                .fold(0.0_f32, f32::max);
            used_text.chars().fold(0.0_f32, |acc, ch| {
                acc + if ch.is_ascii_digit() {
                    digit_w
                } else {
                    f.glyph_width(&used_font, ch)
                }
            })
        });

        let used_galley = ui.fonts(|f| f.layout_no_wrap(used_text, used_font, Color32::WHITE));
        let used_w = stable_used_w.max(used_galley.size().x);
        painter.galley(pos2(left_x, card.top() + 20.0), used_galley, Color32::WHITE);

        let cap_galley = ui.fonts(|f| f.layout_no_wrap(cap_text, reg_font(13.0), SECONDARY_LABEL));
        let cap_w = cap_galley.size().x;
        painter.galley(
            pos2(left_x + used_w + 3.0, card.top() + 30.5),
            cap_galley,
            Color32::WHITE,
        );

        // Keep the action row fixed while disk usage animates.
        let tweak_rect = last_toolbar_action(card, 96.0);
        let rescan_rect =
            Rect::from_min_size(tweak_rect.left_top() - vec2(92.0, 0.0), vec2(82.0, 28.0));
        let deep_rect =
            Rect::from_min_size(rescan_rect.left_top() - vec2(118.0, 0.0), vec2(108.0, 28.0));
        let can_open = storage_active
            && self.storage.clearing.is_none()
            && self.storage.pending_auto_clear.is_none()
            && self.page_slide.returning();
        if tweak_pc::open_button(ui, tweak_rect, can_open) {
            self.storage.hovered_bar = None;
            self.storage.hovered_legend = None;
            self.tweak_page.get_or_insert_with(|| {
                tweak_pc::Page::new(String::new(), self.devices.clone(), ctx)
            });
            self.page_slide.position(ctx, time, 1);
        }

        let count = self.storage.drives.len();
        let drive_right = deep_rect.left() - 12.0;
        let track_pad = 3.0;
        let seg_w = 26.0;
        let seg_gap = 2.0;
        let track_w =
            count as f32 * seg_w + count.saturating_sub(1) as f32 * seg_gap + track_pad * 2.0;
        let drive_left = drive_right - track_w;
        let can_switch =
            storage_active && self.tweak_page.is_none() && self.storage.clearing.is_none();
        if count > 1 && (count > 4 || drive_left < left_x + used_w + cap_w + 15.0) {
            let rect = Rect::from_center_size(
                pos2(drive_right - 31.0, deep_rect.center().y),
                vec2(62.0, 28.0),
            );
            if let Some(drive) = drive_menu(
                ui,
                rect,
                &self.storage.drives,
                &self.storage.selected_drive,
                can_switch,
            ) {
                self.storage.switch_drive(drive);
            }
        } else if count > 1 {
            let track_rect = Rect::from_min_size(
                pos2(drive_left, deep_rect.center().y - 14.0),
                vec2(track_w, 28.0),
            );
            clean_button::paint_glass_pill(
                ui,
                track_rect,
                Color32::from_rgb(0x1B, 0x1B, 0x1E),
                0.88,
                Color32::from_white_alpha(45),
                0.0,
                0.0,
                Color32::TRANSPARENT,
                CARD_BG,
                1.0,
            );
            let origin = track_rect.min + vec2(track_pad, track_pad);
            let tab_rect = |i: f32| {
                Rect::from_min_size(origin + vec2(i * (seg_w + seg_gap), 0.0), vec2(seg_w, 22.0))
            };
            let mut selected = self
                .storage
                .drives
                .iter()
                .position(|d| d.eq_ignore_ascii_case(&self.storage.selected_drive))
                .unwrap_or(0);
            let mut drive_hover = [0.0; 4];
            for (index, hover) in drive_hover.iter_mut().take(count).enumerate() {
                let response = ui.interact(
                    tab_rect(index as f32),
                    ui.id().with(("drv_pill", index)),
                    if can_switch {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                let enabled = can_switch && index != selected;
                let hot = enabled && (response.hovered() || response.has_focus());
                *hover = motion::control(ctx, response.id.with("hover"), hot);
                if hot {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if enabled && response.clicked() {
                    selected = index;
                    self.storage
                        .switch_drive(self.storage.drives[index].clone());
                }
                if *hover > 0.0 {
                    painter.rect_filled(
                        tab_rect(index as f32),
                        CornerRadius::same(11),
                        Color32::from_white_alpha((14.0 * *hover) as u8),
                    );
                }
            }
            let position = self.drive_tabs.position(ctx, time, selected);
            if position < count as f32 {
                let thumb_rect = tab_rect(position);
                paint_glass(
                    ui,
                    thumb_rect,
                    GlassSpec {
                        mode: GlassMode::SegmentedThumb,
                        corner_radius: thumb_rect.height() * 0.5,
                        bevel: 4.0,
                        dispersion: 0.9,
                        press: 0.0,
                        hover: 0.20,
                        tint: Color32::from_rgb(0x34, 0x34, 0x38),
                        tint_opacity: 0.78,
                        rim: Color32::from_white_alpha(150),
                        backdrop_a: Color32::from_rgb(0x1E, 0x1E, 0x22),
                        backdrop_b: Color32::from_rgb(0x46, 0x46, 0x4C),
                        backdrop_split: 0.5,
                        focus: Color32::TRANSPARENT,
                        alpha: 1.0,
                    },
                );
            }
            for (index, drive) in self.storage.drives.iter().enumerate() {
                let base = SECONDARY_LABEL
                    .lerp_to_gamma(Color32::from_rgb(0xD8, 0xDA, 0xDF), drive_hover[index]);
                let proximity = (1.0 - (position - index as f32).abs()).max(0.0);
                let color = base.lerp_to_gamma(Color32::WHITE, proximity);
                painter.text(
                    tab_rect(index as f32).center(),
                    Align2::CENTER_CENTER,
                    drive.trim_end_matches('\\'),
                    bold_font(11.0),
                    color,
                );
            }
        }
        if clean_button::toggle(
            ui,
            deep_rect,
            self.storage.deep_mode,
            self.storage.is_scanning,
            can_switch,
        ) {
            self.storage.deep_mode = !self.storage.deep_mode;
            self.storage.start_rescan();
        }

        if refresh_action(
            ui,
            rescan_rect,
            "Rescan",
            can_switch,
            self.storage.rescan_angle,
        ) {
            self.storage.start_rescan();
        }
        can_switch
    }
}

fn drive_menu(
    ui: &egui::Ui,
    rect: Rect,
    drives: &[String],
    selected: &str,
    enabled: bool,
) -> Option<String> {
    let labels: Vec<&str> = drives.iter().map(|d| d.trim_end_matches('\\')).collect();
    let current = drives.iter().position(|d| d.eq_ignore_ascii_case(selected));
    dropdown::dropdown(
        ui,
        rect,
        ui.id().with("drive_menu"),
        selected.trim_end_matches('\\'),
        &labels,
        current,
        enabled,
        None,
    )
    .map(|index| drives[index].clone())
}
