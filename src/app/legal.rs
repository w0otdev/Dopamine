use super::{bold_font, reg_font, sub_bold_font, PAD_X};
use eframe::egui::{self, pos2, vec2, Color32, Rect, RichText, Sense, Stroke};

const COPYRIGHT: &str = concat!("© 2026 ", env!("CARGO_PKG_AUTHORS"));
const LINK: Color32 = Color32::from_rgb(122, 185, 255);

#[derive(Clone, Copy, Hash)]
pub(super) enum Page {
    Privacy,
    Terms,
}

pub(super) fn links(ui: &egui::Ui, footer: Rect, open: &mut Option<Page>) {
    let painter = ui.painter();
    let origin = pos2(footer.left() + PAD_X, footer.center().y + 11.0);
    let credit = painter.text(
        origin,
        egui::Align2::LEFT_CENTER,
        COPYRIGHT,
        reg_font(11.5),
        Color32::from_gray(165),
    );
    let mut left = credit.right() + 16.0;
    for page in [Page::Privacy, Page::Terms] {
        let title = page.title();
        let label = painter.layout_no_wrap(title.into(), sub_bold_font(11.5), LINK);
        let pos = pos2(left, origin.y - label.size().y * 0.5);
        let bounds = Rect::from_min_size(pos, label.size()).expand2(vec2(5.0, 3.0));
        let response = ui
            .interact(bounds, ui.id().with(page), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
        let color = if response.hovered() || response.has_focus() {
            Color32::WHITE
        } else {
            LINK
        };
        painter.galley_with_override_text_color(pos, label, color);
        if response.clicked() {
            *open = Some(page);
        }
        left = bounds.right() + 11.0;
    }
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Privacy => "Privacy Policy",
            Self::Terms => "Terms of Service",
        }
    }

    pub(super) fn show(self, ctx: &egui::Context) -> bool {
        let frame = egui::Frame::new()
            .fill(Color32::from_rgb(29, 29, 32))
            .stroke(Stroke::new(1.0_f32, Color32::from_gray(65)))
            .corner_radius(16)
            .inner_margin(22);
        let dialog = egui::Modal::new(egui::Id::new(self.title()))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(170))
            .show(ctx, |ui| {
                ui.set_width(500.0);
                let done = ui
                    .horizontal(|ui| {
                        ui.label(
                            RichText::new(self.title())
                                .font(bold_font(19.0))
                                .color(Color32::WHITE),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.button(RichText::new("Done").font(sub_bold_font(13.0)).color(LINK))
                                .clicked()
                        })
                        .inner
                    })
                    .inner;
                ui.label(
                    RichText::new(format!(
                        "Dopamine {}   ·   {COPYRIGHT}",
                        env!("CARGO_PKG_VERSION")
                    ))
                    .font(reg_font(12.0))
                    .color(Color32::from_gray(170)),
                );
                ui.add_space(10.0);
                egui::ScrollArea::vertical()
                    .max_height(290.0)
                    .show(ui, |ui| {
                        for &(heading, text) in self.sections() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(heading)
                                    .font(sub_bold_font(14.0))
                                    .color(Color32::WHITE),
                            );
                            ui.label(
                                RichText::new(text)
                                    .font(reg_font(13.0))
                                    .color(Color32::from_gray(209)),
                            );
                        }
                        if matches!(self, Self::Terms) {
                            ui.add_space(8.0);
                            ui.collapsing("Apache License 2.0", |ui| {
                                ui.label(include_str!("../../LICENSE"));
                            });
                            ui.collapsing("optimizerDuck · GNU GPL v3", |ui| {
                                ui.label(include_str!("../../assets/optimizerDuck/LICENSE"));
                            });
                        }
                    });
                done
            });
        dialog.inner || dialog.should_close()
    }

    fn sections(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Privacy => &[
                ("What Dopamine reads",
                 "Dopamine scans the selected drive on your PC. It reads paths, names, sizes and timestamps to group files. To find duplicates, it reads candidate files and compares their contents using hashes."),
                ("Windows settings",
                 "Deep scan can inspect registry entries. Tweak PC reads hardware details, installed apps, services and Windows settings to show which changes are available."),
                ("What stays on your PC",
                 "Dopamine processes scans locally and sends no files, scan results or analytics to w0otdev. Closing the app clears the scan results from memory. Tweak PC saves original settings in the Windows registry under Software\\Dopamine\\TweakPC so it can restore supported changes. These records can persist after you exit."),
            ],
            Self::Terms => &[
                ("Authorized use",
                 "Dopamine runs with administrator privileges. Use it only on devices and data you have permission to manage. You are responsible for the cleanup actions and settings you select."),
                ("Cleanup and system changes",
                 "Review the selected categories and back up important files before cleaning. Clear all can permanently delete files and empty the Recycle Bin. Tweak PC can remove apps and change services, power plans and registry settings. Some changes are permanent."),
                ("Results and licenses",
                 "Space estimates and duplicate detection can be imperfect. Dopamine is provided as is, subject to the applicable licenses and rights under local law. The Tweak PC catalog includes work from optimizerDuck by fatDuck (itsfatduck), © 2025–2026."),
            ],
        }
    }
}
