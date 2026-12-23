use super::catalog::{dword, string};
use super::{Group::Experience, Machine, Preset, Risk::*, Row};

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
    let win10 = (10240..22000).contains(&machine.build);
    rows.push(Row::new(
        Experience,
        "Remove app startup delay",
        "Launch sign-in apps without waiting for Explorer to become idle.",
        Safe,
        "Sign out",
        vec![
            dword(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize",
                "StartupDelayInMSec",
                0,
            ),
            dword(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize",
                "WaitForIdleState",
                0,
            ),
        ],
    ));
    rows.push(
        Row::new(
            Experience,
            "Instant menus",
            "Remove the delay before submenus appear on hover.",
            Safe,
            "Sign out",
            vec![string(r"HKCU\Control Panel\Desktop", "MenuShowDelay", "0")],
        )
        .preset(Preset::Manual),
    );
    rows.push(
        Row::new(
            Experience,
            "Hide Start recommendations",
            "Hide the Recommended section on compatible Windows editions.",
            Safe,
            "Restart Explorer",
            vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Explorer",
                    "HideRecommendedSection",
                    1,
                ),
                dword(
                    r"HKCU\SOFTWARE\Policies\Microsoft\Windows\Explorer",
                    "HideRecommendedSection",
                    1,
                ),
            ],
        )
        .requires(machine.build >= 22621, "Requires Windows 11 22H2 or later."),
    );
    rows.push(Row::new(
        Experience,
        "Hide Microsoft 365 promotions",
        "Remove account-related promotional content from Settings.",
        Safe,
        "",
        vec![dword(
            r"HKLM\SOFTWARE\Policies\Microsoft\Windows\CloudContent",
            "DisableConsumerAccountStateContent",
            1,
        )],
    ));
    rows.push(
        Row::new(
            Experience,
            "Reduce visual effects",
            "Turn off taskbar animation, shadows, transparency and Aero Peek.",
            Safe,
            "Restart Explorer",
            vec![
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\VisualEffects",
                    "VisualFXSetting",
                    3,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                    "TaskbarAnimations",
                    0,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                    "ListviewShadow",
                    0,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                    "EnableTransparency",
                    0,
                ),
                dword(r"HKCU\Software\Microsoft\Windows\DWM", "EnableAeroPeek", 0),
            ],
        )
        .preset(Preset::Manual),
    );
    rows.push(Row::new(
        Experience,
        "Disable Start web results",
        "Keep Start searches local using the policy for this Windows build.",
        Safe,
        "Restart Explorer",
        if machine.build >= 26300 {
            vec![dword(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\SearchSettings",
                "IsGlobalWebSearchProviderToggleEnabled",
                0,
            )]
        } else {
            let mut items = vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                    "ConnectedSearchUseWeb",
                    0,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                    "DisableWebSearch",
                    1,
                ),
            ];
            if win10 {
                items.push(dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Search",
                    "BingSearchEnabled",
                    0,
                ));
            }
            items
        },
    ));
    rows.push(Row::new(
        Experience,
        "Hide Explorer search history",
        "Stop showing past search queries in File Explorer.",
        Safe,
        "Restart Explorer",
        vec![dword(
            r"HKCU\Software\Policies\Microsoft\Windows\Explorer",
            "DisableSearchBoxSuggestions",
            1,
        )],
    ));
    rows.push(Row::new(
        Experience,
        "Hide Store in Open with",
        "Remove the Store option from the app picker.",
        Safe,
        "Restart Explorer",
        vec![
            dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Explorer",
                "NoUseStoreOpenWith",
                1,
            ),
            dword(
                r"HKCU\SOFTWARE\Policies\Microsoft\Windows\Explorer",
                "NoUseStoreOpenWith",
                1,
            ),
        ],
    ));
    rows.push(Row::new(
        Experience,
        "Extend update pause limit",
        "Allow pauses up to 3,640 days. Long pauses delay security updates.",
        Moderate,
        "",
        vec![dword(
            r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings",
            "FlightSettingsMaxPauseDays",
            3640,
        )],
    ));
}
