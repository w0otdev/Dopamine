use super::{local_path, valid_segment, within, App, Source};
use crate::registry::to_wide_null;
use crate::scanner::{
    contains_auth_or_session_path, delete_reviewed_path, is_reparse_or_cloud_only,
};
use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_OFFLINE};

fn regular(meta: &Metadata) -> bool {
    !is_reparse_or_cloud_only(meta.file_attributes())
        && meta.file_attributes() & FILE_ATTRIBUTE_OFFLINE == 0
}

/// Validate the drive and every ancestor before enumerating a folder or
/// opening an image from registry metadata. Never traverse a directory link.
pub(super) fn regular_local(path: &Path, directory: bool) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    if local_path(raw).as_deref() != Some(path) {
        return false;
    }
    let Some(root) = raw.get(..3) else {
        return false;
    };
    if unsafe { GetDriveTypeW(to_wide_null(root).as_ptr()) } != 3 {
        return false;
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if !current.is_absolute() {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return false;
        };
        if !regular(&meta) || meta.is_dir() != (current != path || directory) {
            return false;
        }
    }
    true
}

// Index every installation once, including hidden components. A directory
// with a second owner anywhere below it is not an individual app size.
pub(super) fn folder_counts(catalog: &[App]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for folder in catalog.iter().filter_map(|app| app.folder.as_deref()) {
        for name in folder.ancestors().filter_map(Path::to_str) {
            *counts.entry(name.to_lowercase()).or_default() += 1;
        }
    }
    counts
}

pub(super) fn measurable(app: &App, counts: &HashMap<String, usize>) -> bool {
    let Some(root) = app.folder.as_deref() else {
        return false;
    };
    if let Source::Store { package, .. } = &app.source {
        return root
            .file_name()
            .is_some_and(|dir| dir.eq_ignore_ascii_case(package.identity()));
    }
    let Some(name) = root.file_name().and_then(|p| p.to_str()) else {
        return false;
    };
    if !super::leftovers::specific(name)
        || root.components().count() < 4
        || within(root, &crate::tweaks::windows_dir())
    {
        return false;
    }
    root.to_str()
        .is_some_and(|p| counts.get(&p.to_lowercase()) == Some(&1))
}

pub(super) fn measure(root: &Path, cancel: &AtomicBool) -> Option<u64> {
    if !regular_local(root, true) {
        return None;
    }
    let mut pending = vec![root.to_owned()];
    let mut bytes = 0u64;
    while let Some(folder) = pending.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        for entry in fs::read_dir(folder).ok()? {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let entry = entry.ok()?;
            let meta = entry.metadata().ok()?;
            if !regular(&meta) {
                continue;
            }
            if meta.is_dir() {
                pending.push(entry.path());
            } else {
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    Some(bytes)
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    path: PathBuf,
    created: u64,
    written: u64,
    size: u64,
    directory: bool,
}

impl Entry {
    fn new(path: PathBuf, meta: &Metadata) -> Self {
        Self {
            path,
            created: meta.creation_time(),
            written: meta.last_write_time(),
            size: meta.file_size(),
            directory: meta.is_dir(),
        }
    }

    fn remove(&self) -> bool {
        delete_reviewed_path(&self.path, |meta| {
            // Removing the reviewed children changes their directory's mtime.
            // Windows only permits deletion of a directory once it is empty.
            regular(meta)
                && meta.is_dir() == self.directory
                && meta.creation_time() == self.created
                && (self.directory
                    || (meta.last_write_time() == self.written && meta.file_size() == self.size))
        })
    }
}

fn protected(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    if !valid_segment(name) || contains_auth_or_session_path(path) {
        return true;
    }
    matches!(
        name.to_ascii_lowercase().as_str(),
        "documents"
            | "desktop"
            | "downloads"
            | "pictures"
            | "music"
            | "videos"
            | "saves"
            | "savegames"
            | "saved games"
            | "projects"
            | "backups"
            | "userdata"
            | "user data"
            | "profiles"
            | "passwords"
            | "private"
            | ".ssh"
            | ".git"
    ) || path.extension().is_some_and(|ext| {
        matches!(
            ext.to_ascii_lowercase().to_str(),
            Some(
                "doc"
                    | "docx"
                    | "xlsx"
                    | "xls"
                    | "ppt"
                    | "pptx"
                    | "pdf"
                    | "pst"
                    | "kdbx"
                    | "sav"
                    | "key"
                    | "pfx"
                    | "pem"
                    | "sqlite"
                    | "bak"
                    | "psd"
                    | "blend"
            )
        )
    })
}

/// The review owns a bounded manifest. A new or replaced file invalidates
/// the selection. No recursive remove-by-name or wildcard deletion.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Folder {
    pub root: PathBuf,
    pub bytes: u64,
    entries: Vec<Entry>,
}

impl Folder {
    pub fn read(root: &Path) -> Option<Self> {
        if !regular_local(root, true) || protected(root) {
            return None;
        }
        let mut entries = vec![Entry::new(
            root.to_owned(),
            &fs::symlink_metadata(root).ok()?,
        )];
        let mut bytes = 0u64;
        let mut next = 0;
        while next < entries.len() {
            let entry = &entries[next];
            next += 1;
            if !entry.directory {
                continue;
            }
            for child in fs::read_dir(&entry.path).ok()? {
                if entries.len() >= 100_000 {
                    return None;
                }
                let child = child.ok()?;
                let path = child.path();
                let meta = child.metadata().ok()?;
                if !regular(&meta) || protected(&path) {
                    continue;
                }
                if !meta.is_dir() {
                    bytes = bytes.saturating_add(meta.file_size());
                }
                entries.push(Entry::new(path, &meta));
            }
        }
        entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Some(Self {
            root: root.to_owned(),
            bytes,
            entries,
        })
    }

    pub fn remove(&self) -> bool {
        if Self::read(&self.root).as_ref() != Some(self) {
            return false;
        }
        let mut complete = true;
        for entry in self.entries.iter().rev() {
            complete &= entry.remove();
        }
        complete
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installed::fixture;

    #[test]
    fn protected_user_content_and_shared_locations_are_excluded() {
        for name in [
            "Saves",
            "Login Data",
            "credentials",
            "report.docx",
            "vault.kdbx",
            "backup.bak",
        ] {
            assert!(protected(&Path::new(r"D:\Apps\Demo").join(name)));
        }
        assert!(!protected(Path::new(r"D:\Apps\Demo\Cache\blob.dat")));
        let apps = [
            fixture("Demo", r"D:\Apps\Demo", None),
            fixture("Other", r"d:\apps\demo\Extra", None),
            fixture("Suite", r"D:\Program Files", None),
        ];
        assert!(measurable(&apps[0], &folder_counts(&apps[..1])));
        let counts = folder_counts(&apps);
        assert!(!measurable(&apps[0], &counts));
        assert!(measurable(&apps[1], &counts));
        assert!(!measurable(&apps[2], &counts));
    }

    #[test]
    fn measures_only_the_mock_install_and_rechecks_reviewed_files() {
        let root = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("apps-fixture-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let cache = root.join("cache.bin");
        let saves = root.join("Saves");
        let saved = saves.join("user.sav");
        fs::create_dir(&saves).unwrap();
        fs::write(&cache, [1; 256]).unwrap();
        fs::write(&saved, [2; 512]).unwrap();
        let size = measure(&root, &AtomicBool::new(false));
        let canceled = measure(&root, &AtomicBool::new(true));
        let proposed = Folder::read(&root);
        fs::write(&cache, [3; 128]).unwrap();
        let after_change = Folder::read(&root);
        // Remove only this test's four fixture objects, never run the cleaner.
        fs::remove_file(saved).unwrap();
        fs::remove_file(cache).unwrap();
        fs::remove_dir(saves).unwrap();
        fs::remove_dir(root).unwrap();
        assert_eq!(size, Some(768));
        assert!(canceled.is_none());
        let proposed = proposed.unwrap();
        assert_eq!(proposed.bytes, 256);
        assert_eq!(proposed.entries.len(), 2);
        assert_ne!(proposed, after_change.unwrap());
    }
}
