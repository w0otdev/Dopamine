use super::*;
use crate::app::{CARD_H, CARD_W, FOOTER_BG};
use crate::installed::fixture;
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

fn mock_page() -> Page {
    let mut page = Page {
        drive: "D:".into(),
        ..Default::default()
    };
    let catalog = [
        ("Mock Studio", r"D:\Apps\Mock Studio", Some(4_750_000_000)),
        ("Paper Plane", r"D:\Apps\Paper Plane", Some(1_845_350_400)),
        ("Notebook", r"C:\Apps\Notebook", Some(8_500_000_000)),
        ("Music Player", r"D:\Apps\Music Player", Some(480_000_000)),
        ("Kite", r"D:\Apps\Kite", Some(150_000_000)),
        ("Typewriter", r"d:\Programs\Typewriter", Some(32_300_000)),
        ("Pixel Paint", r"D:\Apps\Pixel Paint", None),
        ("Extra App", r"D:\Apps\Extra App", None),
        ("Unknown Drive", "", None),
    ];
    page.catalog.rows = catalog
        .into_iter()
        .map(|(name, path, bytes)| Row::new(Arc::new(fixture(name, path, bytes))))
        .collect();
    page.filter(true);
    page
}

#[test]
fn sizes_search_and_sort_use_stable_catalog_indices() {
    let mut page = mock_page();
    assert_eq!(page.visible, [0, 1, 3, 4, 5, 7, 6]);
    let ctx = egui::Context::default();
    page.catalog.apply(
        Update::Inventory(Inventory::Sizes(vec![(6, 6_000_000_000)])),
        &ctx,
    );
    page.filter(false);
    assert_eq!(page.visible[0], 6);
    assert_eq!(page.catalog.rows[6].size_label(), "5.6 GB");
    assert_eq!(page.catalog.rows[0].size_label(), "~4.4 GB");
    assert_eq!(page.catalog.rows[5].size_label(), "~31 MB");
    assert_eq!(page.catalog.rows[7].size_label(), "Unknown");
    page.all_drives = true;
    page.sort = Sort::Smallest;
    page.filter(true);
    assert_eq!(page.visible, [5, 4, 3, 1, 0, 6, 2, 7, 8]);
    page.query = "  PlAnE  ".into();
    page.filter(true);
    assert_eq!(page.visible, [1]);
    assert!(!page.back());
    assert!(page.query.is_empty());
    assert!(page.back());
    assert_eq!(size_label(12_288), "12 KB");
}

#[test]
fn action_keeps_the_exact_row_when_inventory_changes() {
    let mut page = mock_page();
    let mut prompt = Prompt::uninstall(&page.catalog.rows[1]);
    page.catalog.rows.reverse();
    let Action::Uninstall(target) = prompt.accept() else {
        panic!()
    };
    assert_eq!(target.name, "Paper Plane");
    assert_eq!(target.drive(), Some("D:"));
    let mut prompt = Prompt::leftovers(
        target,
        vec![Leftover::fixture("Keep"), Leftover::fixture("Remove")],
    );
    let Prompt::Leftovers { entries, .. } = &mut prompt else {
        panic!()
    };
    entries[0].1 = false;
    let Action::Cleanup(target, selected) = prompt.accept() else {
        panic!()
    };
    assert_eq!(target.name, "Paper Plane");
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].label, "Remove");
}

#[test]
fn busy_and_stale_read_guards() {
    let mut page = mock_page();
    let (send, result) = mpsc::channel();
    page.work = Some(Work {
        message: "Uninstalling".into(),
        result,
    });
    assert!(page.writing());
    assert!(!page.back());
    let ctx = egui::Context::default();
    let app = page.catalog.rows[0].app.clone();
    send.send(Ok(Completed::Uninstalled(
        app,
        Outcome {
            leftovers: vec![Leftover::fixture("Mock Studio")],
            message: "Removed".into(),
        },
    )))
    .unwrap();
    assert!(!page.poll(&ctx));
    assert!(page.modal());
    assert!(!page.writing());
    assert!(!page.back());
    let canceled = page.catalog.cancel.clone();
    drop(page);
    assert!(canceled.load(Ordering::Relaxed));
}

// Drive the real egui widgets with pointer input. Capture actions before they
// reach the system worker, so the test cannot touch Windows installations.
struct Preview {
    ctx: egui::Context,
    page: Page,
    time: f64,
    output: egui::FullOutput,
    actions: Vec<Action>,
    back: bool,
}

impl Preview {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app_fonts());
        let mut state = Self {
            ctx,
            page: mock_page(),
            time: 0.,
            output: Default::default(),
            actions: Vec::new(),
            back: false,
        };
        state.settle();
        state
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1. / 60.;
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(CARD_W, CARD_H));
        let input = RawInput {
            screen_rect: Some(screen),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let output = self.ctx.run(input, |ctx| {
            motion::begin_frame(self.time);
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    let footer = screen.with_min_y(CARD_H - 64.);
                    ui.painter().rect_filled(screen, 16., Color32::BLACK);
                    ui.painter().rect_filled(footer, 0., FOOTER_BG);
                    if self.page.show(ui, screen, footer, true) {
                        self.back = true;
                    }
                });
            if let Some(action) = self.page.decision(ctx) {
                self.actions.push(action);
            }
        });
        self.output.append(output);
    }

    fn settle(&mut self) {
        for _ in 0..32 {
            self.frame(vec![]);
        }
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::default(),
            }]);
        }
    }

    fn text(&self, label: &str) -> Pos2 {
        self.output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    if text.galley.text() == label {
                        return Some(text.pos + text.galley.size() * 0.5);
                    }
                }
                None
            })
            .unwrap_or_else(|| panic!("Missing label {label}"))
    }

    fn review(&mut self) {
        let app = self.page.catalog.rows[0].app.clone();
        let entries = ["Mock Studio", "Preferences", "Launch settings"].map(Leftover::fixture);
        self.page
            .sheet
            .present(Prompt::leftovers(app, entries.into()));
        self.settle();
    }
}

#[test]
fn row_click_cancel_and_confirm_are_distinct() {
    let mut preview = Preview::new();
    preview.click(pos2(644., 120.));
    assert!(preview.page.modal());
    preview.settle();
    assert!(preview.actions.is_empty());
    preview.click(preview.text("Cancel"));
    preview.settle();
    assert!(preview.actions.is_empty());
    assert!(!preview.page.modal());
    preview.click(pos2(644., 170.));
    preview.settle();
    preview.click(preview.text("Uninstall"));
    preview.settle();
    assert!(matches!(&preview.actions[..], [Action::Uninstall(app)] if app.name == "Paper Plane"));
}

#[test]
fn leftovers_can_be_skipped_or_checked_individually() {
    let mut preview = Preview::new();
    preview.review();
    preview.click(preview.text("Keep leftovers"));
    preview.settle();
    assert!(!preview.page.modal());
    assert!(preview.actions.is_empty());
    preview.review();
    preview.click(preview.text("Select all"));
    preview.settle();
    preview.click(preview.text("Delete selected"));
    assert!(preview.actions.is_empty());
    preview.click(preview.text("Launch settings"));
    preview.settle();
    preview.click(preview.text("Delete selected"));
    preview.settle();
    assert!(
        matches!(&preview.actions[..], [Action::Cleanup(_, selected)] if selected.len() == 1 && selected[0].label == "Launch settings")
    );
}

#[test]
fn search_filter_sort_and_return_use_live_widgets() {
    let mut preview = Preview::new();
    preview.click(preview.text("All drives"));
    assert_eq!(preview.page.visible.len(), 9);
    preview.click(preview.text("Name"));
    assert_eq!(preview.page.sort as usize, Sort::Name as usize);
    preview.click(pos2(304., 35.));
    preview.frame(vec![Event::Text("kite".into())]);
    assert_eq!(preview.page.visible, [4]);
    preview.click(preview.text("Storage"));
    assert!(preview.back);
    assert!(preview.actions.is_empty());
}

#[test]
fn matrix_and_legend_send_the_same_apps_click() {
    use crate::app::{category_input, category_rect, matrix_rect};
    use crate::bar::StorageBarState;
    use crate::model::Category;
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(CARD_W, CARD_H));
    let rect = matrix_rect(screen);
    let apps = category_rect(rect, Category::Apps.index()).center();
    let matrix = rect.left_center() + vec2(32., 0.);
    let click = |pos: Pos2, scanning: bool, enabled: bool| {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app_fonts());
        let mut bar = StorageBarState::default();
        bar.display_bytes[Category::Apps.index()] = 300.;
        let mut result = None;
        for frame in 0..3 {
            let events = match frame {
                0 => vec![Event::PointerMoved(pos)],
                _ => vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: frame == 1,
                    modifiers: Modifiers::default(),
                }],
            };
            let input = RawInput {
                screen_rect: Some(screen),
                time: Some(frame as f64 / 60.),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let (_, hit) =
                            bar.paint(ui, rect, 1000, 300., scanning, None, frame as f64 / 60.);
                        let (_, clicked) = category_input(ui, rect, hit, scanning, enabled);
                        result = result.or(clicked);
                    });
            });
        }
        result
    };
    assert_eq!(click(apps, false, true), Some(Category::Apps));
    assert_eq!(click(matrix, false, true), Some(Category::Apps));
    assert_eq!(click(apps, true, true), Some(Category::Apps));
    assert_eq!(click(matrix, false, false), None);
    assert_eq!(click(apps, false, false), None);
    let media = category_rect(rect, Category::Media.index()).center();
    assert_eq!(click(media, false, true), Some(Category::Media));
}

#[test]
fn escape_dismisses_each_prompt_without_any_action() {
    let mut preview = Preview::new();
    for leftovers in [false, true] {
        if leftovers {
            preview.review();
        } else {
            preview.click(pos2(646., 119.));
            preview.settle();
        }
        assert!(preview.page.modal());
        preview.frame(vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
        }]);
        preview.frame(vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::default(),
        }]);
        preview.settle();
        assert!(!preview.page.modal());
        assert!(preview.actions.is_empty());
    }
}
