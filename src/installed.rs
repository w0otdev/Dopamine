//! On-demand application inventory. Only a Windows uninstall registration or
//! an exact per-user package identity can initiate an uninstall.

mod files;
mod icons;
mod leftovers;
mod registry;
mod store;
mod uninstall;

pub(crate) use icons::load_icon;
pub(crate) use leftovers::{cleanup, Leftover, Report};
pub(crate) use uninstall::{uninstall, Outcome};

use crate::registry::{expand_known_env_vars, SUBKEY_UNINSTALL};
use crate::tweaks::{debloat, windows_dir};
use registry::{Key, Scope};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use uninstall::Launch;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Desktop {
        scope: Scope,
        key: String,
        command: String,
        launch: Option<Launch>,
        visible: bool,
    },
    Store {
        package: debloat::App,
        family: String,
        app_id: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct App {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub folder: Option<PathBuf>,
    pub icon: Option<(PathBuf, i32)>,
    pub estimate: Option<u64>,
    source: Source,
}

impl App {
    pub fn identity(&self) -> &str {
        match &self.source {
            Source::Desktop { key, .. } => key,
            Source::Store { package, .. } => package.identity(),
        }
    }

    pub fn scope(&self) -> &'static str {
        match self.source {
            Source::Desktop {
                scope: Scope::User, ..
            } => "Current user",
            Source::Desktop {
                scope: Scope::Machine32,
                ..
            } => "All users · 32-bit",
            Source::Desktop {
                scope: Scope::Machine64,
                ..
            } => "All users",
            Source::Store { .. } => "Microsoft Store · Current user",
        }
    }

    pub fn can_remove(&self) -> bool {
        matches!(
            &self.source,
            Source::Store { .. }
                | Source::Desktop {
                    visible: true,
                    launch: Some(_),
                    ..
                }
        )
    }

    pub fn drive(&self) -> Option<&str> {
        self.folder.as_ref()?.to_str()?.get(..2)
    }

    pub fn uninstaller(&self) -> &str {
        match &self.source {
            Source::Desktop {
                launch: Some(Launch::Vendor { exe, .. }),
                ..
            } => exe,
            Source::Desktop { .. } => "Windows Installer",
            Source::Store { package, .. } => package.identity(),
        }
    }

    fn visible(&self) -> bool {
        !matches!(&self.source, Source::Desktop { visible: false, .. })
    }

    fn desktop(scope: Scope, key: &str, record: &Key) -> Option<Self> {
        let name = record.text("DisplayName");
        if name.is_empty()
            && record.text("InstallLocation").is_empty()
            && record.text("DisplayIcon").is_empty()
        {
            return None;
        }
        let command = record.text("UninstallString");
        let msi = record.number("WindowsInstaller") == Some(1);
        let launch = Launch::parse(key, &command, msi);
        let icon = display_icon(&record.text("DisplayIcon"));
        let location = local_path(&record.text("InstallLocation"));
        let folder = location.or_else(|| {
            let exe = icon
                .as_ref()
                .map(|(p, _)| p.as_path())
                .or_else(|| launch.as_ref()?.executable())?;
            let parent = exe.parent()?;
            let standard = within(parent, &windows_dir())
                || parent.ends_with("Installer")
                || parent.ends_with("Package Cache")
                || parent.ends_with("Common Files");
            (!standard && parent.file_name().is_some()).then(|| parent.to_owned())
        });
        let visible = !name.is_empty()
            && !name.chars().any(char::is_control)
            && (msi || !command.is_empty())
            && record.number("SystemComponent").unwrap_or(0) == 0
            && record.number("NoRemove").unwrap_or(0) == 0
            && record.text("ParentKeyName").is_empty()
            && !matches!(
                record.text("ReleaseType").to_ascii_lowercase().as_str(),
                "update" | "hotfix" | "security update" | "service pack"
            )
            && !name.eq_ignore_ascii_case(env!("CARGO_PKG_NAME"))
            && !folder
                .as_ref()
                .is_some_and(|dir| std::env::current_exe().is_ok_and(|exe| within(&exe, dir)));
        let estimate = record
            .number("EstimatedSize")
            .filter(|&n| n > 0)
            .map(|n| u64::from(n) * 1024);
        Some(Self {
            name,
            publisher: record.text("Publisher"),
            version: record.text("DisplayVersion"),
            folder,
            icon,
            estimate,
            source: Source::Desktop {
                scope,
                key: key.into(),
                command,
                launch,
                visible,
            },
        })
    }
}

fn display_icon(value: &str) -> Option<(PathBuf, i32)> {
    let (path, index) = value
        .rsplit_once(',')
        .and_then(|(p, n)| Some((p, n.trim().parse().ok()?)))
        .unwrap_or((value, 0));
    let path = local_path(path)?;
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "ico" | "exe" | "dll" => Some((path, index)),
        _ => None,
    }
}

fn valid_segment(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_lowercase();
    let reserved = matches!(
        stem.as_str(),
        "nul" | "con" | "prn" | "aux" | "conin$" | "conout$"
    ) || (stem.len() == 4
        && (stem.starts_with("com") || stem.starts_with("lpt"))
        && stem.as_bytes()[3].is_ascii_digit());
    !reserved
        && !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name.starts_with(' ')
        && !name.contains(['\\', '/', ':', '"', '<', '>', '|', '*', '?', '%'])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn local_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    let raw = if let Some(inner) = raw.strip_prefix('"') {
        inner.strip_suffix('"')?
    } else {
        raw
    };
    let path = expand_known_env_vars(raw).replace('/', "\\");
    let path = path.trim_end_matches('\\');
    if !path.as_bytes().first()?.is_ascii_alphabetic()
        || path.get(1..3)? != r":\"
        || !path[3..].split('\\').all(valid_segment)
    {
        return None;
    }
    Some(path.into())
}

fn within(path: &Path, root: &Path) -> bool {
    let mut parts = path.components();
    root.components().all(|r| {
        parts
            .next()
            .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(r.as_os_str()))
    })
}

fn registered(scope: Scope, key: &str) -> io::Result<Option<Key>> {
    scope.open(&format!(r"{SUBKEY_UNINSTALL}\{key}"))
}

// Keep hidden and non-removable registrations for the ownership cross-check.
// If the registry cannot be read completely, don't offer to delete leftovers.
fn desktop_apps() -> (Vec<App>, Option<io::Error>) {
    let mut apps = Vec::new();
    let mut error = None;
    for scope in Scope::ALL {
        let (parent, keys) = match scope.open(SUBKEY_UNINSTALL) {
            Ok(Some(parent)) => match parent.keys() {
                Ok(keys) => (parent, keys),
                Err(e) => {
                    error = Some(e);
                    continue;
                }
            },
            Ok(None) => continue,
            Err(e) => {
                error = Some(e);
                continue;
            }
        };
        for key in keys {
            match parent.child(&key) {
                Ok(Some(record)) => apps.extend(App::desktop(scope, &key, &record)),
                Ok(None) => {}
                Err(e) => error = Some(e),
            }
        }
    }
    (apps, error)
}

pub(crate) enum Inventory {
    Apps(Vec<Arc<App>>),
    Sizes(Vec<(usize, u64)>),
    Warning(String),
    Done,
}

/// Publish registry rows first, before starting the slower package lookup.
/// Measurements are batched and indexed against insertion order, not UI sort order.
pub(crate) fn inventory(cancel: &AtomicBool, send: impl Fn(Inventory)) {
    let (desktop, incomplete) = desktop_apps();
    let counts = files::folder_counts(&desktop);
    let mut apps: Vec<_> = desktop
        .into_iter()
        .filter(App::visible)
        .map(Arc::new)
        .collect();
    send(Inventory::Apps(apps.clone()));
    if let Some(e) = incomplete {
        send(Inventory::Warning(format!(
            "Some desktop registrations were inaccessible · {e}"
        )));
    }
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    match store::list() {
        Ok(rows) => {
            let added: Vec<_> = rows.into_iter().map(Arc::new).collect();
            apps.extend(added.iter().cloned());
            send(Inventory::Apps(added));
        }
        Err(e) => send(Inventory::Warning(format!(
            "Microsoft Store unavailable · {e}"
        ))),
    }
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let mut sizes = Vec::new();
    let mut last = std::time::Instant::now();
    for (index, app) in apps.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        if app.estimate.is_some() {
            continue;
        }
        let Some(folder) = &app.folder else { continue };
        if !files::measurable(app, &counts) {
            continue;
        }
        if let Some(bytes) = files::measure(folder, cancel) {
            sizes.push((index, bytes));
        }
        if !sizes.is_empty() && last.elapsed().as_millis() >= 120 {
            send(Inventory::Sizes(std::mem::take(&mut sizes)));
            last = std::time::Instant::now();
        }
    }
    if !sizes.is_empty() {
        send(Inventory::Sizes(sizes));
    }
    send(Inventory::Done);
}

#[cfg(test)]
pub(crate) fn fixture(name: &str, folder: &str, estimate: Option<u64>) -> App {
    let exe = format!(r"{folder}\uninstall.exe");
    let command = format!("\"{exe}\" /uninstall");
    App {
        name: name.into(),
        publisher: "Atlas Works".into(),
        version: "1.2.3".into(),
        folder: local_path(folder),
        icon: None,
        estimate,
        source: Source::Desktop {
            scope: Scope::Machine64,
            key: name.into(),
            launch: Launch::parse(name, &command, false),
            command,
            visible: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_paths_are_explicit_and_cannot_escape() {
        for path in [
            r"C:\",
            r"\\server\share\demo.exe",
            r"C:relative",
            r"\rooted",
            r"C:\Apps\..\Windows",
            r"C:\Apps\.\config",
            r"C:\Apps\file:other",
            r"C:\Apps\Bad.\ok",
            r"C:\Apps\\doubled",
            r"C:\Apps\*\file",
        ] {
            assert!(local_path(path).is_none(), "{path}");
        }
        assert_eq!(
            display_icon(r#""D:\App, Inc\Đồ họa.exe",-7"#),
            Some((PathBuf::from(r"D:\App, Inc\Đồ họa.exe"), -7))
        );
        assert!(within(
            Path::new(r"d:\apps\Editor\App.exe"),
            Path::new(r"D:\Apps\Editor")
        ));
        assert!(!within(
            Path::new(r"D:\Apps\Editor Pro\App.exe"),
            Path::new(r"D:\Apps\Editor")
        ));
    }
}
