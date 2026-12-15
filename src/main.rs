#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod bar;
mod icons;
mod model;
mod registry;
mod scanner;
mod tweaks;

use app::{apply_native_rounded_frame, DopamineApp, CARD_H, CARD_W};
use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;

fn find_font_bytes(names: &[&str]) -> Option<Vec<u8>> {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        dirs.push(std::path::Path::new(&local_app).join(r"Microsoft\Windows\Fonts"));
    }
    dirs.push(std::path::PathBuf::from(r"C:\Windows\Fonts"));
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let dl = std::path::Path::new(&profile).join("Downloads");
        dirs.push(dl.join("SF-Pro-Rounded"));
        dirs.push(dl);
    }

    for name in names {
        for dir in &dirs {
            let path = dir.join(name);
            if let Ok(bytes) = std::fs::read(&path) {
                return Some(bytes);
            }
        }
    }
    None
}

fn load_system_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let has_heavy = if let Some(heavy_bytes) =
        find_font_bytes(&["SF-Pro-Rounded-Heavy.otf", "SF-Pro-Rounded-Bold.otf", "segoeuib.ttf"])
    {
        fonts
            .font_data
            .insert("sf_heavy".to_owned(), Arc::new(FontData::from_owned(heavy_bytes)));
        true
    } else {
        false
    };

    let has_bold = if let Some(bold_bytes) =
        find_font_bytes(&["SF-Pro-Rounded-Bold.otf", "SF-Pro-Rounded-Heavy.otf", "segoeuib.ttf"])
    {
        fonts
            .font_data
            .insert("sf_bold".to_owned(), Arc::new(FontData::from_owned(bold_bytes)));
        true
    } else {
        false
    };

    let has_semi = if let Some(semi_bytes) =
        find_font_bytes(&["SF-Pro-Rounded-Semibold.otf", "SF-Pro-Rounded-Medium.otf", "segoeui.ttf"])
    {
        fonts
            .font_data
            .insert("sf_semi".to_owned(), Arc::new(FontData::from_owned(semi_bytes)));
        true
    } else {
        false
    };

    {
        let prop = fonts.families.entry(FontFamily::Proportional).or_default();
        let mut idx = 0;
        if has_semi {
            prop.insert(idx, "sf_semi".to_owned());
            idx += 1;
        }
        if has_heavy {
            prop.insert(idx, "sf_heavy".to_owned());
        }
    }

    if has_heavy {
        fonts
            .families
            .insert(FontFamily::Name("bold".into()), vec!["sf_heavy".to_owned()]);
        fonts
            .families
            .insert(FontFamily::Name("sf_symbols".into()), vec!["sf_heavy".to_owned()]);
    } else {
        let fallback = fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        fonts
            .families
            .insert(FontFamily::Name("bold".into()), fallback.clone());
        fonts
            .families
            .insert(FontFamily::Name("sf_symbols".into()), fallback);
    }

    if has_bold {
        fonts
            .families
            .insert(FontFamily::Name("sub_bold".into()), vec!["sf_bold".to_owned()]);
    } else {
        let fallback = fonts
            .families
            .get(&FontFamily::Name("bold".into()))
            .or_else(|| fonts.families.get(&FontFamily::Proportional))
            .cloned()
            .unwrap_or_default();
        fonts
            .families
            .insert(FontFamily::Name("sub_bold".into()), fallback);
    }

    ctx.set_fonts(fonts);
}

fn load_app_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/icon_64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch = app::parse_launch_args(&args);
    if !scanner::is_process_elevated() {
        // Ask once before starting the UI or any scan. A cancelled request ends this launch.
        if args.first().map(String::as_str) != Some("--elevation-requested") {
            scanner::launch_elevated(std::ptr::null_mut(), &launch.elevation_args());
        }
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([CARD_W, CARD_H])
            .with_decorations(false)
            .with_transparent(false)
            .with_resizable(false)
            .with_title("Dopamine")
            .with_icon(load_app_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Dopamine",
        options,
        Box::new(|cc| {
            load_system_fonts(&cc.egui_ctx);
            let hwnd = cc
                .window_handle()
                .ok()
                .and_then(|h| match h.as_raw() {
                    RawWindowHandle::Win32(w) => Some(w.hwnd.get() as windows_sys::Win32::Foundation::HWND),
                    _ => None,
                })
                .unwrap_or(std::ptr::null_mut());
            let ppp = cc.egui_ctx.pixels_per_point();
            apply_native_rounded_frame(hwnd, 16.0, ppp);
            Ok(Box::new(DopamineApp::new(hwnd, launch)))
        }),
    )
}
