//! The proposal contains only app-specific locations. Rebuild it after the
//! second confirmation so a reinstall, a new owner or a changed value wins.

use super::files::Folder;
use super::registry::{Node, Scope, Value};
use super::{desktop_apps, local_path, registered, store, valid_segment, within, App, Source};
use crate::registry::{
    extract_executable_path, SUBKEY_APP_PATHS, SUBKEY_CLASSES_APPS, SUBKEY_COMPAT_LAYERS,
    SUBKEY_COMPAT_PERSISTED, SUBKEY_COMPAT_STORE, SUBKEY_FEATURE_BADGE, SUBKEY_FEATURE_JUMP,
    SUBKEY_FEATURE_SWITCHED, SUBKEY_MUICACHE, SUBKEY_RUN,
};
use crate::tweaks::ChangeGuard;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
enum Target {
    Folder(Folder),
    Tree {
        scope: Scope,
        path: String,
        nodes: Vec<Node>,
    },
    Value {
        scope: Scope,
        path: String,
        name: String,
        value: Value,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Leftover {
    pub label: String,
    pub location: String,
    pub bytes: Option<u64>,
    target: Target,
}

impl Leftover {
    fn folder(folder: Folder) -> Self {
        Self {
            label: folder
                .root
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            location: folder.root.display().to_string(),
            bytes: Some(folder.bytes),
            target: Target::Folder(folder),
        }
    }

    fn tree(scope: Scope, path: String) -> Option<Self> {
        let nodes = scope.open(&path).ok()??.snapshot().ok()?;
        Some(Self {
            label: path.rsplit('\\').next()?.to_owned(),
            location: format!(r"{}\{path}", scope.label()),
            bytes: None,
            target: Target::Tree { scope, path, nodes },
        })
    }

    fn value(scope: Scope, path: &str, name: String, value: Value) -> Self {
        Self {
            label: name.clone(),
            location: format!(r"{}\{path}", scope.label()),
            bytes: None,
            target: Target::Value {
                scope,
                path: path.into(),
                name,
                value,
            },
        }
    }

    fn remove(&self) -> io::Result<bool> {
        match &self.target {
            Target::Folder(folder) => Ok(folder.remove()),
            Target::Tree { scope, path, nodes } => scope.delete_tree(path, nodes),
            Target::Value {
                scope,
                path,
                name,
                value,
            } => scope.delete_value(path, name, value),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(name: &str) -> Self {
        let path = format!(r"Software\Atlas Works\{name}");
        Self {
            label: name.into(),
            location: format!(r"HKCU\{path}"),
            bytes: None,
            target: Target::Tree {
                scope: Scope::User,
                path,
                nodes: Vec::new(),
            },
        }
    }
}

pub(crate) struct Report {
    pub removed: usize,
    pub skipped: usize,
}

fn same_product(a: &str, b: &str) -> bool {
    let normalized = |s: &str| {
        s.chars()
            .filter(|c| !matches!(c, ' ' | '-' | '_' | '.'))
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    normalized(a) == normalized(b)
}

pub(super) fn specific(name: &str) -> bool {
    valid_segment(name)
        && name.chars().filter(|c| c.is_alphanumeric()).count() >= 3
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "app"
                | "application"
                | "apps"
                | "applications"
                | "appdata"
                | "app paths"
                | "bin"
                | "cache"
                | "caches"
                | "classes"
                | "clients"
                | "common"
                | "common files"
                | "computer"
                | "config"
                | "currentversion"
                | "data"
                | "default"
                | "desktop"
                | "documents"
                | "downloads"
                | "drivers"
                | "environment"
                | "explorer"
                | "fonts"
                | "games"
                | "google"
                | "installer"
                | "installers"
                | "intel"
                | "local"
                | "locallow"
                | "logs"
                | "microsoft"
                | "mozilla"
                | "network"
                | "nvidia"
                | "onedrive"
                | "packages"
                | "package cache"
                | "policies"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "programs"
                | "public"
                | "registeredapplications"
                | "roaming"
                | "run"
                | "runonce"
                | "security"
                | "services"
                | "settings"
                | "shared"
                | "shell"
                | "software"
                | "startup"
                | "system"
                | "system32"
                | "temp"
                | "tmp"
                | "tools"
                | "uninstall"
                | "update"
                | "updates"
                | "user"
                | "users"
                | "windows"
                | "windows nt"
                | "windowsapps"
                | "wow6432node"
        )
}

fn product_name(app: &App) -> &str {
    let mut name = app.name.as_str();
    for suffix in [" (x64)", " (x86)", " (64-bit)", " (32-bit)", " (User)"] {
        name = name.strip_suffix(suffix).unwrap_or(name);
    }
    if !app.version.is_empty() {
        if let Some(prefix) = name
            .strip_suffix(&app.version)
            .and_then(|p| p.strip_suffix(' '))
        {
            name = prefix.strip_suffix(" version").unwrap_or(prefix);
        }
    }
    name
}

fn distinct(root: &Path, others: &[App]) -> bool {
    !others.iter().any(|other| {
        other
            .folder
            .as_ref()
            .is_some_and(|folder| within(folder, root) || within(root, folder))
            || other
                .icon
                .as_ref()
                .is_some_and(|(exe, _)| within(exe, root))
            || matches!(&other.source, Source::Desktop { launch: Some(launch), .. }
                if launch.executable().is_some_and(|exe| within(exe, root)))
    })
}

fn publisher_name(publisher: &str) -> &str {
    for suffix in [
        " Corporation",
        " LLC",
        ", Inc.",
        " Inc.",
        " Co., Ltd.",
        " Ltd.",
    ] {
        if let Some(name) = publisher.strip_suffix(suffix) {
            return name.trim_end_matches([',', ' ']);
        }
    }
    publisher
}

fn private_install<'a>(app: &'a App, others: &[App]) -> Option<&'a Path> {
    let mut root = app.folder.as_deref()?;
    let mut leaf = root.file_name()?.to_str()?;
    let name = product_name(app);
    // Squirrel and Chromium often register a versioned or Application
    // subdirectory. Only widen by one level when the parent proves ownership.
    if matches!(
        leaf.to_ascii_lowercase().as_str(),
        "application" | "bin" | "current"
    ) || leaf
        .strip_prefix("app-")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
    {
        root = root.parent()?;
        leaf = root.file_name()?.to_str()?;
    }
    let vendor = publisher_name(&app.publisher);
    let vendor_product = root
        .parent()?
        .file_name()?
        .to_str()?
        .eq_ignore_ascii_case(vendor)
        && !vendor.is_empty()
        && same_product(name, &format!("{vendor} {leaf}"));
    if !specific(leaf)
        || !specific(name)
        || (!same_product(leaf, name) && !vendor_product)
        || root.components().count() < 4
        || !distinct(root, others)
        || others.iter().any(|other| {
            same_product(name, product_name(other))
                || same_product(leaf, product_name(other))
                || same_product(leaf, publisher_name(&other.publisher))
        })
    {
        return None;
    }
    Some(root)
}

fn env_path(variable: &str) -> Option<PathBuf> {
    local_path(&std::env::var(variable).ok()?)
}

fn install_allowed(root: &Path, machine: bool) -> bool {
    if root.components().any(|part| {
        matches!(
            part.as_os_str().to_ascii_lowercase().to_str(),
            Some(
                "windowsapps"
                    | "windows"
                    | "packages"
                    | "package cache"
                    | "installer"
                    | "common files"
                    | "system32"
                    | "syswow64"
                    | "microsoft.net"
                    | "system volume information"
                    | "shared"
            )
        )
    }) {
        return false;
    }
    if ["LOCALAPPDATA", "APPDATA"]
        .into_iter()
        .filter_map(env_path)
        .any(|p| within(root, &p) && p != root)
    {
        return true;
    }
    if !machine {
        return false;
    }
    let Some(first) = root
        .components()
        .nth(2)
        .and_then(|c| c.as_os_str().to_str())
    else {
        return false;
    };
    matches!(
        first.to_ascii_lowercase().as_str(),
        "program files"
            | "program files (x86)"
            | "apps"
            | "applications"
            | "games"
            | "programs"
            | "steamlibrary"
    )
}

fn owned_executable(root: &Path, raw: &str) -> Option<PathBuf> {
    if !raw.to_ascii_lowercase().contains(".exe") {
        return None;
    }
    let exe = local_path(&extract_executable_path(raw)?)?;
    if !exe.extension()?.eq_ignore_ascii_case("exe") || !within(&exe, root) || exe == root {
        return None;
    }
    Some(exe)
}

fn value_refers_to(root: &Path, branch: &str, name: &str, data: Option<&str>) -> bool {
    if branch == SUBKEY_RUN {
        return data.is_some_and(|s| owned_executable(root, s).is_some());
    }
    let path = if branch == SUBKEY_MUICACHE {
        let Some((path, suffix)) = name.rsplit_once('.') else {
            return false;
        };
        if !matches!(suffix, "FriendlyAppName" | "ApplicationCompany") {
            return false;
        }
        path
    } else {
        name
    };
    local_path(path).is_some_and(|exe| {
        within(&exe, root)
            && exe
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    })
}

fn path_entries(items: &mut Vec<Leftover>, scope: Scope, root: &Path) {
    let user_only = [
        SUBKEY_MUICACHE,
        SUBKEY_COMPAT_STORE,
        SUBKEY_COMPAT_PERSISTED,
        SUBKEY_FEATURE_SWITCHED,
        SUBKEY_FEATURE_BADGE,
        SUBKEY_FEATURE_JUMP,
    ];
    for branch in [SUBKEY_RUN, SUBKEY_COMPAT_LAYERS]
        .into_iter()
        .chain(user_only.into_iter().filter(|_| scope == Scope::User))
    {
        let Ok(Some(key)) = scope.open(branch) else {
            continue;
        };
        let Ok(names) = key.values() else { continue };
        for name in names {
            if branch != SUBKEY_RUN && !value_refers_to(root, branch, &name, None) {
                continue;
            }
            let Ok(Some(value)) = key.value(&name) else {
                continue;
            };
            if branch == SUBKEY_RUN
                && !value_refers_to(root, branch, &name, value.text().as_deref())
            {
                continue;
            }
            items.push(Leftover::value(scope, branch, name, value));
        }
    }
    for branch in [SUBKEY_APP_PATHS, SUBKEY_CLASSES_APPS] {
        // HKLM\Software\Classes\Applications is shared between views.
        if branch == SUBKEY_CLASSES_APPS && scope == Scope::Machine32 {
            continue;
        }
        let Ok(Some(key)) = scope.open(branch) else {
            continue;
        };
        let Ok(names) = key.keys() else { continue };
        for name in names {
            if !name.to_ascii_lowercase().ends_with(".exe") {
                continue;
            }
            let path = format!(r"{branch}\{name}");
            let Ok(Some(app_key)) = key.child(&name) else {
                continue;
            };
            let record = if branch == SUBKEY_CLASSES_APPS {
                // Another product can add verbs to a shared executable name.
                // Never sweep those up just because the Open command matches.
                let Ok(Some(shell)) = app_key.child("shell") else {
                    continue;
                };
                let Ok(verbs) = shell.keys() else { continue };
                if verbs.len() != 1 || !verbs[0].eq_ignore_ascii_case("open") {
                    continue;
                }
                let Ok(Some(command)) = shell.descendant(r"open\command") else {
                    continue;
                };
                command
            } else {
                app_key
            };
            let Some(exe) = owned_executable(root, &record.text("")) else {
                continue;
            };
            if exe
                .file_name()
                .is_some_and(|file| file.eq_ignore_ascii_case(&name))
            {
                items.extend(Leftover::tree(scope, path));
            }
        }
    }
}

pub(super) fn find(app: &App) -> io::Result<Vec<Leftover>> {
    let mut items = Vec::new();
    let (scope, key) = match &app.source {
        Source::Store { family, .. } => {
            // Package installation and registry state are managed by Windows.
            // Only a leftover folder of this exact current-user family qualifies.
            if let Some(local) = env_path("LOCALAPPDATA") {
                items.extend(
                    Folder::read(&local.join("Packages").join(family)).map(Leftover::folder),
                );
            }
            return Ok(items);
        }
        Source::Desktop { scope, key, .. } => (*scope, key),
    };
    if registered(scope, key)?.is_some() {
        return Err(io::Error::other("App registration changed."));
    }
    let (others, incomplete) = desktop_apps();
    if let Some(error) = incomplete {
        return Err(error);
    }
    let Some(root) = private_install(app, &others) else {
        return Ok(items);
    };
    let machine = scope != Scope::User;
    if !install_allowed(root, machine) {
        return Ok(items);
    }

    let name = product_name(app);
    let Some(leaf) = root.file_name().and_then(|p| p.to_str()) else {
        return Ok(items);
    };
    // A vendor-qualified name such as "Google Chrome" supports a nested
    // Google\Chrome location, never a bare "Chrome" key based on the suffix.
    let mut products = vec![name];
    if same_product(leaf, name) && !leaf.eq_ignore_ascii_case(name) {
        products.push(leaf);
    }
    let mut relative = Vec::new();
    let short_vendor = publisher_name(&app.publisher);
    for &part in &products {
        if !same_product(part, short_vendor) {
            relative.push(PathBuf::from(part));
        }
    }
    for vendor in [app.publisher.as_str(), short_vendor] {
        if !(specific(vendor) || matches!(vendor, "Microsoft" | "Google" | "Mozilla")) {
            continue;
        }
        for &part in products.iter().chain(std::iter::once(&leaf)) {
            if same_product(part, vendor) {
                continue;
            }
            let nested = Path::new(vendor).join(part);
            if !relative.contains(&nested) {
                relative.push(nested);
            }
        }
    }
    let mut folders = vec![root.to_owned()];
    for parent in ["LOCALAPPDATA", "APPDATA", "ProgramData"] {
        if !machine && parent == "ProgramData" {
            continue;
        }
        let Some(base) = env_path(parent) else {
            continue;
        };
        folders.extend(relative.iter().map(|suffix| base.join(suffix)));
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for dir in folders {
        if !distinct(&dir, &others) || unique.iter().any(|p| within(&dir, p) || within(p, &dir)) {
            continue;
        }
        if let Some(folder) = Folder::read(&dir) {
            unique.push(dir);
            items.push(Leftover::folder(folder));
        }
    }
    for view in Scope::ALL {
        if !machine && view != Scope::User {
            continue;
        }
        for suffix in &relative {
            items.extend(Leftover::tree(
                view,
                format!(r"Software\{}", suffix.display()),
            ));
        }
        path_entries(&mut items, view, root);
    }
    Ok(items)
}

fn apply_review(
    selected: &[Arc<Leftover>],
    current: &[Leftover],
    mut remove: impl FnMut(&Leftover) -> io::Result<bool>,
) -> Report {
    let mut remaining: std::collections::HashMap<_, _> = current
        .iter()
        .map(|item| ((&item.location, &item.label), item))
        .collect();
    let mut removed = 0;
    for item in selected {
        let current = remaining.remove(&(&item.location, &item.label));
        if current == Some(item.as_ref()) && remove(item).unwrap_or(false) {
            removed += 1;
        }
    }
    Report {
        removed,
        skipped: selected.len() - removed,
    }
}

pub(crate) fn cleanup(app: &App, selected: &[Arc<Leftover>]) -> io::Result<Report> {
    let _guard = ChangeGuard::acquire()?;
    if let Source::Store { family, .. } = &app.source {
        if store::present(family)? {
            return Err(io::Error::other(
                "Package installed again. Cleanup stopped.",
            ));
        }
    }
    let current = find(app)?;
    Ok(apply_review(selected, &current, Leftover::remove))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installed::fixture;

    #[test]
    fn owned_folder_requires_exact_product_and_no_other_registrations() {
        let app = fixture("Mock Studio 1.2.3 (x64)", r"D:\Apps\MockStudio", None);
        assert!(private_install(&app, &[]).is_some());
        for (name, path) in [
            ("Mock Studio", r"C:\Other\Mock Studio"),
            ("Addon", r"D:\Apps\MockStudio\Addon"),
            ("Suite", r"d:\apps"),
            ("Other", r"d:\APPS\mockstudio"),
        ] {
            assert!(private_install(&app, &[fixture(name, path, None)]).is_none());
        }
        for (name, path) in [
            ("Mock", r"D:\Apps\MockStudio"),
            ("Windows", r"D:\Apps\Windows"),
            ("Classes", r"D:\Apps\Classes"),
            ("MockStudio", r"D:\MockStudio"),
        ] {
            assert!(private_install(&fixture(name, path, None), &[]).is_none());
        }
        assert!(!install_allowed(
            Path::new(r"C:\Users\Public\Documents\MockStudio"),
            true
        ));
        assert!(!install_allowed(Path::new(r"D:\Apps\MockStudio"), false));
    }

    #[test]
    fn vendor_qualification_and_shared_windows_locations() {
        let mut app = fixture("Atlas Paint", r"D:\Apps\Atlas\Paint\Application", None);
        app.publisher = "Atlas LLC".into();
        assert_eq!(
            private_install(&app, &[]),
            Some(Path::new(r"D:\Apps\Atlas\Paint"))
        );
        app.publisher = "Other LLC".into();
        assert!(private_install(&app, &[]).is_none());
        for path in [
            r"D:\Program Files\WindowsApps\Atlas",
            r"C:\Apps\Shared\Atlas",
            r"C:\Program Files\Common Files\Atlas",
            r"C:\Program Files\Windows\Atlas",
        ] {
            assert!(!install_allowed(Path::new(path), true));
        }
    }

    #[test]
    fn registry_evidence_uses_the_full_executable_path_not_substrings() {
        let root = Path::new(r"D:\Apps\Mock Studio");
        assert!(value_refers_to(
            root,
            SUBKEY_RUN,
            "startup",
            Some(r#""d:\apps\Mock Studio\gui.exe" /startup"#)
        ));
        assert!(value_refers_to(
            root,
            SUBKEY_COMPAT_STORE,
            r"D:\Apps\Mock Studio\gui.exe",
            None
        ));
        assert!(value_refers_to(
            root,
            SUBKEY_MUICACHE,
            r"D:\Apps\Mock Studio\gui.exe.FriendlyAppName",
            None
        ));
        assert!(!value_refers_to(
            root,
            SUBKEY_RUN,
            "Mock Studio",
            Some(r"D:\Apps\Other\gui.exe")
        ));
        assert!(!value_refers_to(
            root,
            SUBKEY_RUN,
            "Test",
            Some(r#"D:\Apps\Other\gui.exe "D:\\Apps\Mock Studio\gui.exe""#)
        ));
        for path in [
            r"D:\Apps\Mock Studio Pro\gui.exe",
            r"D:\Apps\Mock Studio\..\Other\gui.exe",
            r"E:\Apps\Mock Studio\gui.exe",
            r"D:\Apps\Mock Studio\gui.exe.injected",
        ] {
            assert!(!value_refers_to(root, SUBKEY_COMPAT_LAYERS, path, None));
        }
    }

    #[test]
    fn second_review_only_removes_selected_items_with_unchanged_snapshots() {
        let selected =
            ["Approved", "Changed", "Gone", "Locked"].map(|name| Arc::new(Leftover::fixture(name)));
        let mut current = ["Approved", "Changed", "Unchecked", "Locked"].map(Leftover::fixture);
        current[1].location.push_str(" replacement");
        let mut attempted = vec![];
        let report = apply_review(&selected, &current, |item| {
            attempted.push(item.label.clone());
            Ok(item.label != "Locked")
        });
        assert_eq!(attempted, ["Approved", "Locked"]);
        assert_eq!((report.removed, report.skipped), (1, 3));
        assert_eq!(apply_review(&[], &current, |_| panic!()).removed, 0);
    }
}
