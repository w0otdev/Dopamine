use crate::model::{Category, CleanItem, CleanTarget};
use std::collections::HashSet;
use std::path::Path;
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
    RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

const SUBKEY_MUICACHE: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
const SUBKEY_COMPAT_STORE: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store";
pub(crate) const SUBKEY_COMPAT_LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const SUBKEY_RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const SUBKEY_APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
const SUBKEY_UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const SUBKEY_CLASSES_APPS: &str = r"Software\Classes\Applications";
const SUBKEY_COMPAT_PERSISTED: &str =
    r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Persisted";
const SUBKEY_FEATURE_SWITCHED: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FeatureUsage\AppSwitched";
const SUBKEY_FEATURE_BADGE: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FeatureUsage\AppBadgeUpdated";
const SUBKEY_FEATURE_JUMP: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FeatureUsage\ShowJumpView";

struct RegKeyHandle(HKEY);

impl Drop for RegKeyHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

pub(crate) fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn expand_known_env_vars(input: &str) -> String {
    let vars = [
        ("USERPROFILE", std::env::var("USERPROFILE").ok()),
        ("LOCALAPPDATA", std::env::var("LOCALAPPDATA").ok()),
        ("APPDATA", std::env::var("APPDATA").ok()),
        ("PROGRAMFILES(X86)", std::env::var("ProgramFiles(x86)").ok()),
        ("PROGRAMFILES", std::env::var("ProgramFiles").ok()),
        ("PROGRAMDATA", std::env::var("ProgramData").ok()),
        ("SYSTEMROOT", std::env::var("SystemRoot").ok()),
        ("WINDIR", std::env::var("windir").ok()),
    ];

    let mut out = input.to_string();
    for (name, val_opt) in vars {
        let Some(val) = val_opt else {
            continue;
        };
        let token = format!("%{name}%");
        loop {
            let lower = out.to_ascii_lowercase();
            let token_lower = token.to_ascii_lowercase();
            let Some(pos) = lower.find(&token_lower) else {
                break;
            };
            out.replace_range(pos..pos + token.len(), &val);
        }
    }
    out
}

pub fn extract_executable_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('@') {
        return None;
    }

    let candidate = if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        rest[..end].trim()
    } else {
        let lower = trimmed.to_ascii_lowercase();
        if let Some(pos) = lower.find(".exe") {
            let end = pos + 4;
            if end == trimmed.len()
                || matches!(trimmed.as_bytes()[end], b' ' | b'\t' | b',' | b'"')
            {
                trimmed[..end].trim()
            } else {
                return None;
            }
        } else {
            trimmed.split(',').next().unwrap_or(trimmed).trim()
        }
    };

    if candidate.is_empty() {
        return None;
    }
    Some(candidate.to_string())
}

pub fn is_safe_abandoned_local_path(raw_path: &str, mounted_fixed_drives: &[String]) -> bool {
    let expanded = expand_known_env_vars(raw_path.trim().trim_matches('"'));
    if expanded.is_empty() || expanded.contains('%') {
        return false;
    }
    let bytes = expanded.as_bytes();
    if bytes.len() < 4 || bytes[1] != b':' || (bytes[2] != b'\\' && bytes[2] != b'/') {
        return false;
    }
    let drv_letter = (bytes[0] as char).to_ascii_uppercase();
    let drive_mounted = mounted_fixed_drives.iter().any(|d| {
        d.as_bytes()
            .first()
            .map(|&b| (b as char).to_ascii_uppercase() == drv_letter)
            .unwrap_or(false)
    });
    if !drive_mounted {
        return false;
    }

    let lower = expanded.replace('/', "\\").to_ascii_lowercase();
    for blocked in [
        "\\windows\\",
        "\\system32\\",
        "\\syswow64\\",
        "\\winsxs\\",
        "msiexec",
        "rundll32",
        "cmd.exe",
        "powershell",
        "pwsh",
        "explorer.exe",
        "svchost",
        "conhost",
        "wscript",
        "cscript",
        "regsvr32",
    ] {
        if lower.contains(blocked) {
            return false;
        }
    }

    !Path::new(&expanded).exists()
}

fn open_hkcu_key(subkey: &str, access: u32) -> Option<RegKeyHandle> {
    let w = to_wide_null(subkey);
    let mut hkey: HKEY = std::ptr::null_mut();
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, w.as_ptr(), 0, access, &mut hkey) };
    if status == ERROR_SUCCESS && !hkey.is_null() {
        Some(RegKeyHandle(hkey))
    } else {
        None
    }
}

fn decode_utf16_z(slice: &[u16]) -> String {
    let end = slice.iter().position(|&w| w == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

pub(crate) fn enum_reg_values_hkcu(subkey: &str) -> Vec<(String, u32, String)> {
    let Some(h) = open_hkcu_key(subkey, KEY_READ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut name_buf = vec![0u16; 1024];
    let mut data_buf = vec![0u8; 4096];
    let mut idx: u32 = 0;

    loop {
        let mut name_len = name_buf.len() as u32;
        let mut data_len = data_buf.len() as u32;
        let mut reg_type: u32 = 0;
        let status = unsafe {
            RegEnumValueW(
                h.0,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                &mut reg_type,
                data_buf.as_mut_ptr(),
                &mut data_len,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        idx += 1;
        if status != ERROR_SUCCESS {
            continue;
        }
        let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let val_str = if reg_type == 1 || reg_type == 2 {
            let words: Vec<u16> = data_buf[..(data_len as usize).min(data_buf.len())]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            decode_utf16_z(&words)
        } else {
            String::new()
        };
        out.push((name, reg_type, val_str));
    }
    out
}

fn enum_reg_subkeys_hkcu(subkey: &str) -> Vec<String> {
    let Some(h) = open_hkcu_key(subkey, KEY_READ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut name_buf = vec![0u16; 512];
    let mut idx: u32 = 0;

    loop {
        let mut name_len = name_buf.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                h.0,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        idx += 1;
        if status != ERROR_SUCCESS {
            continue;
        }
        out.push(String::from_utf16_lossy(&name_buf[..name_len as usize]));
    }
    out
}

fn read_reg_string_hkcu(subkey: &str, value_name: Option<&str>) -> Option<String> {
    let h = open_hkcu_key(subkey, KEY_READ)?;
    let val_w = value_name.map(to_wide_null);
    let val_ptr = val_w.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
    let mut buf = vec![0u8; 4096];
    let mut len = buf.len() as u32;
    let mut reg_type: u32 = 0;
    let status = unsafe {
        RegQueryValueExW(
            h.0,
            val_ptr,
            std::ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    if status != ERROR_SUCCESS || (reg_type != 1 && reg_type != 2) {
        return None;
    }
    let words: Vec<u16> = buf[..(len as usize).min(buf.len())]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(decode_utf16_z(&words))
}

fn strip_muicache_suffix(name: &str) -> &str {
    name.strip_suffix(".FriendlyAppName")
        .or_else(|| name.strip_suffix(".ApplicationCompany"))
        .unwrap_or(name)
}

pub fn is_deep_abandoned_feature_usage_value(val_name: &str, mounted_fixed_drives: &[String]) -> bool {
    let trimmed = val_name.trim().trim_matches('"');
    if !trimmed.to_ascii_lowercase().ends_with(".exe") {
        return false;
    }
    is_safe_abandoned_local_path(trimmed, mounted_fixed_drives)
}

fn push_abandoned_reg_value(
    items: &mut Vec<CleanItem>,
    seen_ids: &mut HashSet<String>,
    subkey: &str,
    val_name: String,
) {
    let id = format!(
        "regval:{}::{}",
        subkey.to_ascii_lowercase(),
        val_name.to_ascii_lowercase()
    );
    if seen_ids.insert(id.clone()) {
        items.push(CleanItem {
            id,
            category: Category::Caches,
            bytes: 0,
            requires_admin: false,
            target: CleanTarget::RegistryValue {
                subkey: subkey.to_string(),
                value_name: val_name,
            },
        });
    }
}

pub fn scan_abandoned_registry(mounted_fixed_drives: &[String], deep_mode: bool) -> Vec<CleanItem> {
    if mounted_fixed_drives.is_empty() {
        return Vec::new();
    }

    let mut items = Vec::new();
    let mut seen_ids = HashSet::new();

    // 1. MuiCache
    for (val_name, _, _) in enum_reg_values_hkcu(SUBKEY_MUICACHE) {
        if val_name.eq_ignore_ascii_case("LangID") {
            continue;
        }
        let exe_path = strip_muicache_suffix(&val_name);
        if is_safe_abandoned_local_path(exe_path, mounted_fixed_drives) {
            push_abandoned_reg_value(&mut items, &mut seen_ids, SUBKEY_MUICACHE, val_name);
        }
    }

    // 2. Compatibility Assistant Store & 3. AppCompatFlags\Layers
    for subkey in [SUBKEY_COMPAT_STORE, SUBKEY_COMPAT_LAYERS] {
        for (val_name, _, _) in enum_reg_values_hkcu(subkey) {
            if is_safe_abandoned_local_path(&val_name, mounted_fixed_drives) {
                push_abandoned_reg_value(&mut items, &mut seen_ids, subkey, val_name);
            }
        }
    }

    // 4. HKCU Run (dead startup entries pointing to deleted exes)
    for (val_name, _, val_data) in enum_reg_values_hkcu(SUBKEY_RUN) {
        if let Some(exe) = extract_executable_path(&val_data) {
            if is_safe_abandoned_local_path(&exe, mounted_fixed_drives) {
                push_abandoned_reg_value(&mut items, &mut seen_ids, SUBKEY_RUN, val_name);
            }
        }
    }

    // 5. HKCU App Paths
    for sub_name in enum_reg_subkeys_hkcu(SUBKEY_APP_PATHS) {
        let full = format!(r"{SUBKEY_APP_PATHS}\{sub_name}");
        if let Some(def) = read_reg_string_hkcu(&full, None) {
            let candidate = extract_executable_path(&def).unwrap_or(def);
            if is_safe_abandoned_local_path(&candidate, mounted_fixed_drives) {
                let id = format!("regkey:{}::{}", SUBKEY_APP_PATHS.to_ascii_lowercase(), sub_name.to_ascii_lowercase());
                if seen_ids.insert(id.clone()) {
                    items.push(CleanItem {
                        id,
                        category: Category::Caches,
                        bytes: 0,
                        requires_admin: false,
                        target: CleanTarget::RegistrySubkey {
                            parent_subkey: SUBKEY_APP_PATHS.to_string(),
                            subkey_name: sub_name,
                        },
                    });
                }
            }
        }
    }

    // 6. HKCU Uninstall (non-MSI entries with all referenced paths missing)
    for sub_name in enum_reg_subkeys_hkcu(SUBKEY_UNINSTALL) {
        if sub_name.starts_with('{') {
            continue;
        }
        let full = format!(r"{SUBKEY_UNINSTALL}\{sub_name}");
        let install_loc = read_reg_string_hkcu(&full, Some("InstallLocation"));
        let uninstall_str = read_reg_string_hkcu(&full, Some("UninstallString"));
        if let Some(ref ust) = uninstall_str {
            if ust.to_ascii_lowercase().contains("msiexec") {
                continue;
            }
        }
        let mut refs = Vec::new();
        if let Some(loc) = install_loc {
            let trimmed = loc.trim().trim_matches('"').to_string();
            if !trimmed.is_empty() {
                refs.push(trimmed);
            }
        }
        if let Some(ust) = uninstall_str {
            if let Some(exe) = extract_executable_path(&ust) {
                refs.push(exe);
            }
        }
        if !refs.is_empty()
            && refs
                .iter()
                .all(|p| is_safe_abandoned_local_path(p, mounted_fixed_drives))
        {
            let id = format!("regkey:{}::{}", SUBKEY_UNINSTALL.to_ascii_lowercase(), sub_name.to_ascii_lowercase());
            if seen_ids.insert(id.clone()) {
                items.push(CleanItem {
                    id,
                    category: Category::Caches,
                    bytes: 0,
                    requires_admin: false,
                    target: CleanTarget::RegistrySubkey {
                        parent_subkey: SUBKEY_UNINSTALL.to_string(),
                        subkey_name: sub_name,
                    },
                });
            }
        }
    }

    // 7. HKCU Classes\Applications
    for sub_name in enum_reg_subkeys_hkcu(SUBKEY_CLASSES_APPS) {
        let cmd_sub = format!(r"{SUBKEY_CLASSES_APPS}\{sub_name}\shell\open\command");
        if let Some(cmd) = read_reg_string_hkcu(&cmd_sub, None) {
            if let Some(exe) = extract_executable_path(&cmd) {
                if is_safe_abandoned_local_path(&exe, mounted_fixed_drives) {
                    let id = format!("regkey:{}::{}", SUBKEY_CLASSES_APPS.to_ascii_lowercase(), sub_name.to_ascii_lowercase());
                    if seen_ids.insert(id.clone()) {
                        items.push(CleanItem {
                            id,
                            category: Category::Caches,
                            bytes: 0,
                            requires_admin: false,
                            target: CleanTarget::RegistrySubkey {
                                parent_subkey: SUBKEY_CLASSES_APPS.to_string(),
                                subkey_name: sub_name,
                            },
                        });
                    }
                }
            }
        }
    }

    if deep_mode {
        // 8. Compatibility Assistant Persisted
        for (val_name, _, _) in enum_reg_values_hkcu(SUBKEY_COMPAT_PERSISTED) {
            if is_safe_abandoned_local_path(&val_name, mounted_fixed_drives) {
                push_abandoned_reg_value(&mut items, &mut seen_ids, SUBKEY_COMPAT_PERSISTED, val_name);
            }
        }

        // 9. Explorer FeatureUsage entries pointing to deleted local .exe paths
        for subkey in [
            SUBKEY_FEATURE_SWITCHED,
            SUBKEY_FEATURE_BADGE,
            SUBKEY_FEATURE_JUMP,
        ] {
            for (val_name, _, _) in enum_reg_values_hkcu(subkey) {
                if is_deep_abandoned_feature_usage_value(&val_name, mounted_fixed_drives) {
                    push_abandoned_reg_value(&mut items, &mut seen_ids, subkey, val_name);
                }
            }
        }
    }

    let _ = REG_SZ;
    items
}

pub fn delete_registry_value_hkcu(subkey: &str, value_name: &str) -> bool {
    let Some(h) = open_hkcu_key(subkey, KEY_SET_VALUE) else {
        return false;
    };
    let val_w = to_wide_null(value_name);
    unsafe { RegDeleteValueW(h.0, val_w.as_ptr()) == ERROR_SUCCESS }
}

pub fn delete_registry_subkey_hkcu(parent_subkey: &str, subkey_name: &str) -> bool {
    let Some(h) = open_hkcu_key(parent_subkey, KEY_ALL_ACCESS) else {
        return false;
    };
    let sub_w = to_wide_null(subkey_name);
    unsafe { RegDeleteTreeW(h.0, sub_w.as_ptr()) == ERROR_SUCCESS }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::{RegCreateKeyW, RegSetValueExW};

    #[test]
    fn extract_exe_handles_quotes_args_and_icon_index() {
        assert_eq!(
            extract_executable_path(r#""C:\Program Files\Foo\foo.exe" --minimized"#).as_deref(),
            Some(r"C:\Program Files\Foo\foo.exe")
        );
        assert_eq!(
            extract_executable_path(r"C:\Tools\bar.exe /tray").as_deref(),
            Some(r"C:\Tools\bar.exe")
        );
        assert_eq!(
            extract_executable_path(r"C:\Tools\bar.exe,0").as_deref(),
            Some(r"C:\Tools\bar.exe")
        );
        assert_eq!(extract_executable_path(r"@shell32.dll,-1234"), None);
        assert_eq!(extract_executable_path(""), None);
    }

    #[test]
    fn abandoned_path_guard_protects_windows_unmounted_and_existing_paths() {
        let mounted = vec!["C:\\".to_string()];
        assert!(!is_safe_abandoned_local_path(
            r"C:\Windows\System32\missing_test_binary.exe",
            &mounted
        ));
        assert!(!is_safe_abandoned_local_path(
            r"Z:\Portable\missing_app.exe",
            &mounted
        ));
        assert!(!is_safe_abandoned_local_path(
            r"\\server\share\missing.exe",
            &mounted
        ));
        assert!(!is_safe_abandoned_local_path(
            r"C:\Windows\explorer.exe",
            &mounted
        ));
        assert!(is_safe_abandoned_local_path(
            r"C:\DefinitelyMissingDopamineDir_998877\ghost.exe",
            &mounted
        ));
    }

    #[test]
    fn hkcu_value_and_subkey_delete_roundtrip() {
        let root_name = format!(r"Software\DopamineRegTest_{}", std::process::id());
        let root_w = to_wide_null(&root_name);
        let mut hroot: HKEY = std::ptr::null_mut();
        let rc = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, root_w.as_ptr(), &mut hroot) };
        assert_eq!(rc, ERROR_SUCCESS);
        let _guard = RegKeyHandle(hroot);

        let val_w = to_wide_null("OrphanValue");
        let data_w = to_wide_null(r"C:\Missing\app.exe");
        let set_rc = unsafe {
            RegSetValueExW(
                hroot,
                val_w.as_ptr(),
                0,
                REG_SZ,
                data_w.as_ptr().cast(),
                (data_w.len() * 2) as u32,
            )
        };
        assert_eq!(set_rc, ERROR_SUCCESS);

        let child_w = to_wide_null("ChildKey");
        let mut hchild: HKEY = std::ptr::null_mut();
        let child_rc = unsafe { RegCreateKeyW(hroot, child_w.as_ptr(), &mut hchild) };
        assert_eq!(child_rc, ERROR_SUCCESS);
        unsafe { RegCloseKey(hchild); }

        assert!(delete_registry_value_hkcu(&root_name, "OrphanValue"));
        assert!(!delete_registry_value_hkcu(&root_name, "OrphanValue"));
        assert!(delete_registry_subkey_hkcu(&root_name, "ChildKey"));
        assert!(delete_registry_subkey_hkcu(
            "Software",
            &format!("DopamineRegTest_{}", std::process::id())
        ));
    }

    #[test]
    fn deep_feature_usage_guard_only_flags_missing_local_exes() {
        let mounted = vec!["C:\\".to_string()];
        assert!(!is_deep_abandoned_feature_usage_value(
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe",
            &mounted
        ));
        assert!(!is_deep_abandoned_feature_usage_value(
            "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
            &mounted
        ));
        assert!(!is_deep_abandoned_feature_usage_value("*", &mounted));
        assert!(!is_deep_abandoned_feature_usage_value(
            r"C:\Windows\System32\missing_test_binary.exe",
            &mounted
        ));
        assert!(!is_deep_abandoned_feature_usage_value(
            r"C:\DefinitelyMissingDopamineDir_998877\readme.txt",
            &mounted
        ));
        assert!(is_deep_abandoned_feature_usage_value(
            r"C:\DefinitelyMissingDopamineDir_998877\ghost.exe",
            &mounted
        ));
    }
}
