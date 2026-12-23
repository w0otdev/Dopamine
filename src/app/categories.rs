use super::{
    apps, bold_font, category_input, category_rect, matrix_rect, motion, paint_immutable_badge,
    reg_font, DopamineApp, SECONDARY_LABEL, SELECTED_INK,
};
use crate::icons::{category_color, draw_category_icon, draw_category_icon_tinted};
use crate::model::{format_gb, Category};
use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, Rect};

impl DopamineApp {
    pub(super) fn storage_categories(
        &mut self,
        ui: &egui::Ui,
        card: Rect,
        time: f64,
        tabs: motion::CategoryFrame,
        can_switch: bool,
    ) -> bool {
        let ctx = ui.ctx();
        let painter = ui.painter();
        let bar_rect = matrix_rect(card);
        let (hbar, cbar) = self.storage.bar.paint(
            ui,
            bar_rect,
            self.storage.snapshot.total_bytes,
            self.storage.display_used_f,
            self.storage.is_scanning,
            self.storage.clearing_bar_cat(),
            time,
        );
        self.storage.hovered_bar = hbar.filter(|_| can_switch);
        let legend_rect = |idx: usize| category_rect(bar_rect, idx);
        let col_w = legend_rect(0).width() - 16.0;
        let (hovered, clicked) = category_input(
            ui,
            bar_rect,
            cbar,
            self.storage.is_scanning,
            can_switch && self.storage.pending_auto_clear.is_none(),
        );
        self.storage.hovered_legend = hovered;
        if let Some(category) = clicked {
            if category == Category::Apps {
                self.storage.hovered_bar = None;
                self.storage.hovered_legend = None;
                self.storage.pinned_cat = None;
                self.apps_page = Some(apps::Page::new(&self.storage.selected_drive, ctx));
                self.page_slide.position(ctx, time, 1);
            } else {
                self.storage.pinned_cat =
                    (self.storage.pinned_cat != Some(category)).then_some(category);
            }
        }
        let can_switch = can_switch && self.apps_page.is_none();
        let hovered = self.storage.hovered_category();
        if self
            .category_tabs
            .retarget(time, tabs, hovered, self.storage.pinned_cat)
        {
            ctx.request_repaint();
        }

        self.show_subtitle(ui, card, time, can_switch, &tabs);

        // Keep the ink and the opaque selection on the same moving edge.
        for (idx, cat) in Category::ALL.into_iter().enumerate() {
            let hit_rect = legend_rect(idx);
            let x = hit_rect.left() + 8.0;
            let center_y = hit_rect.center().y;
            let icon_r = Rect::from_min_size(pos2(x, center_y - 7.5), vec2(15.0, 15.0));
            let focus = self.storage.bar.focus(cat);
            let highlight = tabs.highlight[cat.index()];
            let name_col = Color32::from_rgb(0xEB, 0xEB, 0xF5)
                .lerp_to_gamma(Color32::WHITE, highlight)
                .gamma_multiply(focus);
            let size_col = SECONDARY_LABEL
                .lerp_to_gamma(Color32::WHITE, highlight)
                .gamma_multiply(focus)
                .blend(category_color(cat).gamma_multiply(self.storage.bar.release_strength(cat)));
            let name =
                painter.layout_no_wrap(cat.label().to_owned(), bold_font(12.2), Color32::WHITE);
            let size = painter.layout_no_wrap(
                format_gb(self.storage.bar.visible_bytes(cat).round().max(0.0) as u64),
                reg_font(12.0),
                Color32::WHITE,
            );
            let name_pos = pos2(x + 22.0, center_y - name.size().y * 0.5);
            let size_pos = pos2(x + col_w - size.size().x, center_y - size.size().y * 0.5);
            let name_end = name_pos.x + name.size().x;
            let draw_row = |p: &egui::Painter, solid: bool| {
                if solid {
                    draw_category_icon_tinted(p, icon_r, cat, SELECTED_INK);
                    p.galley_with_override_text_color(name_pos, name.clone(), SELECTED_INK);
                    p.galley_with_override_text_color(size_pos, size.clone(), SELECTED_INK);
                } else {
                    draw_category_icon(p, icon_r, cat, focus);
                    p.galley_with_override_text_color(name_pos, name.clone(), name_col);
                    p.galley_with_override_text_color(size_pos, size.clone(), size_col);
                }
                if cat == Category::SystemData && size_pos.x - name_end >= 56.0 {
                    paint_immutable_badge(p, pos2(name_end + 6.0, center_y), focus, 8.8, solid);
                }
            };
            paint_category(painter, hit_rect, cat, &tabs, draw_row);
        }
        can_switch
    }
}

fn paint_category(
    painter: &egui::Painter,
    rect: Rect,
    slot: Category,
    tabs: &motion::CategoryFrame,
    draw: impl Fn(&egui::Painter, bool),
) {
    let amount = tabs.fill[slot.index()];
    let edge = rect.left() + rect.width() * amount;
    let pill_r = CornerRadius::same(10);
    if amount < 1.0 {
        let hover_wash = tabs.highlight[slot.index()] * (1.0 - amount);
        if hover_wash > 0.01 {
            painter.rect_filled(
                rect,
                pill_r,
                Color32::from_white_alpha((15.0 * hover_wash) as u8),
            );
        }
        draw(&painter.with_clip_rect(rect.with_min_x(edge)), false);
    }
    if amount > 0.0 {
        let tint = 0.18 * (1.0 - tabs.pinned[slot.index()]);
        let revealed = rect.with_max_x(edge);
        painter.rect_filled(
            revealed,
            pill_r,
            category_color(slot).lerp_to_gamma(Color32::WHITE, tint),
        );
        draw(&painter.with_clip_rect(revealed), true);
    }
}
