use super::files::regular_local;
use super::{local_path, valid_segment, App, Scope, Source};
use crate::registry::to_wide_null;
use crate::registry::SUBKEY_APP_PATHS;
use eframe::egui::ColorImage;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::UI::Shell::{
    SHGetFileInfoW, SHParseDisplayName, SHFILEINFOW, SHGFI_ICON, SHGFI_PIDL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::HICON;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DrawIconEx, PrivateExtractIconsW, DI_NORMAL,
};

const SIDE: i32 = 48;

// Resolve presentation data on demand. These paths must never become uninstall
// targets or change the ownership checks used by the cleaner.
pub(crate) fn load_icon(app: &App) -> Option<ColorImage> {
    if let Some((path, index)) = &app.icon {
        if let Some(image) = extract(path, *index) {
            return Some(image);
        }
        if *index != 0 {
            if let Some(image) = extract(path, 0) {
                return Some(image);
            }
        }
    }
    let scope = match &app.source {
        Source::Store { app_id, .. } => return store_icon(app_id.as_deref()?),
        Source::Desktop { scope, .. } => *scope,
    };
    let name = app.name.trim();
    let compact = name.split_whitespace().collect::<String>();
    let mut names = vec![name, compact.as_str()];
    if let Some((vendor, product)) = name.split_once(' ') {
        if app
            .publisher
            .split_whitespace()
            .next()
            .is_some_and(|p| p.eq_ignore_ascii_case(vendor))
        {
            names.push(product);
        }
    }
    names.dedup();
    for stem in names {
        if !valid_segment(stem) {
            continue;
        }
        let filename = format!("{stem}.exe");
        if let Some(folder) = &app.folder {
            if let Some(image) = extract(&folder.join(&filename), 0) {
                return Some(image);
            }
        }
        let key = format!(r"{SUBKEY_APP_PATHS}\{filename}");
        for view in std::iter::once(scope).chain(Scope::ALL.into_iter().filter(|v| *v != scope)) {
            let Ok(Some(record)) = view.open(&key) else {
                continue;
            };
            let Some(path) = local_path(&record.text("")) else {
                continue;
            };
            if path
                .file_name()
                .is_some_and(|file| file.eq_ignore_ascii_case(filename.as_str()))
            {
                if let Some(image) = extract(&path, 0) {
                    return Some(image);
                }
            }
        }
    }
    None
}

// Only validated package IDs from the Start menu reach this shell namespace.
fn store_icon(id: &str) -> Option<ColorImage> {
    let name = to_wide_null(&format!(r"shell:AppsFolder\{id}"));
    unsafe {
        if CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return None;
        }
        let mut item = null_mut();
        let mut info: SHFILEINFOW = zeroed();
        if SHParseDisplayName(name.as_ptr(), null_mut(), &mut item, 0, null_mut()) >= 0
            && !item.is_null()
        {
            SHGetFileInfoW(
                item.cast(),
                0,
                &mut info,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_PIDL | SHGFI_ICON,
            );
            CoTaskMemFree(item.cast());
        }
        CoUninitialize();
        if info.hIcon.is_null() {
            return None;
        }
        render(info.hIcon)
    }
}

fn extract(path: &Path, index: i32) -> Option<ColorImage> {
    if !regular_local(path, false) {
        return None;
    }
    let name = to_wide_null(path.to_str()?);
    unsafe {
        let mut icon = null_mut();
        if PrivateExtractIconsW(
            name.as_ptr(),
            index,
            SIDE,
            SIDE,
            &mut icon,
            null_mut(),
            1,
            0,
        ) != 1
            || icon.is_null()
        {
            return None;
        }
        render(icon)
    }
}

fn render(icon: HICON) -> Option<ColorImage> {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            DestroyIcon(icon);
            return None;
        }
        let mut bitmap: BITMAPINFO = zeroed();
        bitmap.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bitmap.bmiHeader.biWidth = SIDE;
        bitmap.bmiHeader.biHeight = -SIDE;
        bitmap.bmiHeader.biPlanes = 1;
        bitmap.bmiHeader.biBitCount = 32;
        bitmap.bmiHeader.biCompression = BI_RGB;
        let mut bits = null_mut();
        let dib = CreateDIBSection(dc, &bitmap, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut image = None;
        if !dib.is_null() && !bits.is_null() {
            let previous = SelectObject(dc, dib);
            let count = (SIDE * SIDE * 4) as usize;
            std::ptr::write_bytes(bits.cast::<u8>(), 0, count);
            if DrawIconEx(dc, 0, 0, icon, SIDE, SIDE, 0, null_mut(), DI_NORMAL) != 0 {
                GdiFlush();
                let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), count);
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
                if pixels.chunks_exact(4).any(|pixel| pixel[3] != 0) {
                    image = Some(ColorImage::from_rgba_premultiplied(
                        [SIDE as usize; 2],
                        pixels,
                    ));
                }
            }
            SelectObject(dc, previous);
        }
        if !dib.is_null() {
            DeleteObject(dib);
        }
        DeleteDC(dc);
        DestroyIcon(icon);
        image
    }
}
