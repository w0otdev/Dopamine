use super::catalog::{dword, string};
use super::{Group::Performance, Machine, Risk::*, Row};

const INTEGRITY: &str =
    r"HKLM\SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity";
const SEARCH_FEATURE: &str =
    r"HKLM\SYSTEM\CurrentControlSet\Control\FeatureManagement\Overrides\8\1694661260";
const FOLDER_TEMPLATE: &str =
    r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\Bags\AllFolders\Shell";
const MEDIA: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile";
const GAMES: &str =
    r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games";

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
    let win10 = (10240..22000).contains(&machine.build);
    rows.push(Row::new(
        Performance,
        "Restrict background apps",
        "Stop Store apps from running in the background. Notifications may arrive late.",
        Moderate,
        "",
        {
            let mut items = vec![
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications",
                    "GlobalUserDisabled",
                    1,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\AppPrivacy",
                    "LetAppsRunInBackground",
                    2,
                ),
            ];
            if win10 {
                items.extend([dword(
                    r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Search",
                    "BackgroundAppGlobalToggle",
                    0,
                )]);
            }
            items
        },
    ));
    rows.push(
        Row::new(
            Performance,
            "Group service hosts",
            "Use installed RAM as the service split threshold. Services share failures too.",
            Moderate,
            "Restart Windows",
            vec![dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control",
                "SvcHostSplitThresholdInKB",
                machine.ram_kb,
            )],
        )
        .requires(
            machine.ram_kb > 0 && machine.ram_kb <= 12_800 * 1024,
            "Requires up to 12 GB of installed RAM.",
        ),
    );
    rows.push(Row::new(
        Performance,
        "Prioritize foreground apps",
        "Give the active window a higher CPU scheduling boost.",
        Safe,
        "",
        vec![dword(
            r"HKLM\SYSTEM\CurrentControlSet\Control\PriorityControl",
            "Win32PrioritySeparation",
            38,
        )],
    ));
    rows.push(Row::new(
        Performance,
        "Tune multimedia scheduling",
        "Adjust game, audio and network priorities. May increase power use.",
        Moderate,
        "Restart Windows",
        vec![
            dword(MEDIA, "NoLazyMode", 1),
            dword(MEDIA, "AlwaysOn", 1),
            dword(MEDIA, "NetworkThrottlingIndex", u32::MAX),
            dword(MEDIA, "SystemResponsiveness", 10),
            dword(GAMES, "Priority", 2),
            string(GAMES, "Scheduling Category", "High"),
            string(GAMES, "SFIO Priority", "High"),
            dword(GAMES, "GPU Priority", 8),
        ],
    ));
    rows.push(Row::new(
        Performance,
        "Faster key repeat",
        "Use the shortest keyboard delay and fastest repeat rate.",
        Moderate,
        "Sign out",
        vec![
            string(r"HKCU\Control Panel\Keyboard", "KeyboardDelay", "0"),
            string(r"HKCU\Control Panel\Keyboard", "KeyboardSpeed", "31"),
        ],
    ));
    rows.push(Row::new(
        Performance,
        "Turn off accessibility shortcuts",
        "Disable the hotkeys for Sticky, Filter and Toggle Keys. Also turns those features off.",
        Moderate,
        "Sign out",
        vec![
            string(
                r"HKCU\Control Panel\Accessibility\StickyKeys",
                "Flags",
                "26",
            ),
            string(
                r"HKCU\Control Panel\Accessibility\Keyboard Response",
                "Flags",
                "2",
            ),
            string(
                r"HKCU\Control Panel\Accessibility\ToggleKeys",
                "Flags",
                "34",
            ),
        ],
    ));
    rows.push(Row::new(
        Performance,
        "Skip folder type detection",
        "Use the general folder template instead of inspecting files.",
        Safe,
        "Restart Explorer",
        vec![string(FOLDER_TEMPLATE, "FolderType", "NotSpecified")],
    ));
    rows.push(
        Row::new(
            Performance,
            "Disable WebView2 in Search",
            "Use the alternate Windows Search interface on supported builds.",
            Moderate,
            "Restart Windows",
            vec![
                dword(SEARCH_FEATURE, "EnabledState", 1),
                dword(SEARCH_FEATURE, "EnabledStateOptions", 0),
            ],
        )
        .requires(machine.build >= 26100, "Requires Windows 11 24H2 or later."),
    );
    rows.push(
        Row::new(
            Performance,
            "Disable memory integrity",
            "Turns off HVCI kernel protection. Reduces system security.",
            High,
            "Restart Windows",
            {
                let mut setting = dword(INTEGRITY, "Enabled", 0);
                if machine.integrity == Some(false) {
                    setting = setting.default_at(0);
                }
                vec![setting]
            },
        )
        .requires(
            machine.integrity.is_some(),
            "Memory integrity status is unavailable.",
        ),
    );
}
