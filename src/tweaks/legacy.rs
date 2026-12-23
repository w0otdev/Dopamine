//! Restore-only access to settings retired from Tweak PC and the previous FPS page.
use super::windows::{Location, Value};
use super::{Backup, Binding, Group, Machine, Risk, Row, Target};
use crate::registry::{enum_reg_values_hkcu, SUBKEY_COMPAT_LAYERS};
use windows_sys::Win32::System::SystemServices::GUID_MIN_POWER_SAVINGS;

const WINDOWS_BACKUPS: &str = r"Software\Dopamine\TweakPC\Windows";
const GPU_BACKUPS: &str = r"Software\Dopamine\TweakPC\GPU";
const FULLSCREEN_BACKUPS: &str = r"Software\Dopamine\TweakPC\Fullscreen";
const FULLSCREEN_FLAG: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";

pub(super) fn backups(machine: &Machine) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut feeds = Row::new(
        Group::Legacy,
        "News and interests display mode",
        "Restore the Windows 10 taskbar view saved by an earlier version of Dopamine.",
        Risk::Preference,
        "Restart Explorer",
        vec![Binding::registry(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Feeds",
            "ShellFeedsTaskbarViewMode",
            Vec::new(),
        )],
    );
    feeds.load(machine);
    if feeds.restorable() {
        rows.push(feeds);
    }

    let mut add = |label: String,
                   target: Target,
                   key: &'static str,
                   name: &str,
                   original: Value,
                   expected: Value| {
        if original == expected || target.read(None).ok().flatten().as_ref() != Some(&expected) {
            return;
        }
        let mut binding = Binding::new(target, Vec::new());
        binding.current = expected;
        binding.backup = Some(Backup {
            original: original.clone(),
            record: original,
            legacy: Some((key, name.into())),
        });
        rows.push(Row::new(
            Group::Legacy,
            &label,
            "Restore the saved value from the previous version of Tweak PC.",
            Risk::Preference,
            "",
            vec![binding],
        ));
    };

    for (name, path, setting, expected) in [
        (
            "GameMode",
            r"HKCU\Software\Microsoft\GameBar",
            "AutoGameModeEnabled",
            1,
        ),
        (
            "Recording",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR",
            "HistoricalCaptureEnabled",
            0,
        ),
    ] {
        if let Ok(Some(original @ (Value::Number(_) | Value::Absent))) =
            Location::Registry(WINDOWS_BACKUPS, name).read()
        {
            add(
                name.into(),
                Target::Registry(path.into(), setting.into()),
                WINDOWS_BACKUPS,
                name,
                original,
                Value::Number(expected),
            );
        }
    }
    if let Ok(Some(original @ Value::Plan(_))) =
        Location::Registry(WINDOWS_BACKUPS, "PowerPlan").read()
    {
        add(
            "Power plan".into(),
            Target::PowerPlan,
            WINDOWS_BACKUPS,
            "PowerPlan",
            original,
            Value::Plan(super::windows::guid_id(GUID_MIN_POWER_SAVINGS)),
        );
    }
    for key in [GPU_BACKUPS, FULLSCREEN_BACKUPS] {
        for (game, _, _) in enum_reg_values_hkcu(key) {
            if !is_executable(&game) {
                continue;
            }
            let Ok(Some(original)) = Location::Registry(key, &game).read() else {
                continue;
            };
            let value = match &original {
                Value::Absent => "",
                Value::Text(s) => s,
                _ => continue,
            };
            let (label, path, expected) = if key == GPU_BACKUPS {
                (
                    "GPU",
                    r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences".into(),
                    prefer_fast_gpu(value),
                )
            } else {
                let flags = if value.trim().is_empty() { "~" } else { value };
                (
                    "Fullscreen",
                    format!(r"HKCU\{SUBKEY_COMPAT_LAYERS}"),
                    format!("{flags} {FULLSCREEN_FLAG}"),
                )
            };
            add(
                format!("{label} · {game}"),
                Target::Registry(path, game.clone()),
                key,
                &game,
                original,
                Value::Text(expected),
            );
        }
    }
    rows
}

fn prefer_fast_gpu(text: &str) -> String {
    // Windows stores multiple independent graphics options in this one value.
    let mut options: Vec<&str> = text.split(';').collect();
    let mut found = false;
    for option in &mut options {
        if let Some((key, value)) = option.split_once('=') {
            if key.trim().eq_ignore_ascii_case("GpuPreference") {
                if value.trim() != "2" {
                    *option = "GpuPreference=2";
                }
                found = true;
            }
        }
    }
    if !found {
        options.insert(0, "GpuPreference=2");
    }
    options.join(";")
}

fn is_executable(path: &str) -> bool {
    let path = std::path::Path::new(path);
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}
