use super::{Binding, Group, Group::*, Machine, Risk, Row, Value};

const MENU: &str =
    r"HKCU\SOFTWARE\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32";
const TASKBAR_DEV: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings";
const ICONS: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel";
const EXPLORER: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const GAME: &str = r"HKCU\System\GameConfigStore";
const BAR: &str = r"HKCU\Software\Microsoft\GameBar";
const SEARCH: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Search";

fn numbers(path: &str, name: &str, values: &[u32], default: usize) -> Binding {
    Binding::registry(
        path,
        name,
        values.iter().copied().map(Value::Number).collect(),
    )
    .default_at(default)
}

fn preference(
    group: Group,
    title: &str,
    detail: &'static str,
    options: &'static [&'static str],
    settings: Vec<Binding>,
) -> Row {
    let restart = match group {
        Desktop | Preferences => "Restart Explorer",
        Gaming | System => "Restart Windows",
        _ => "",
    };
    let mut row = Row::new(group, title, detail, Risk::Preference, restart, settings);
    row.options = options;
    row
}

pub(super) fn preferences(machine: &Machine) -> Vec<Row> {
    let win11 = machine.build >= 22000;
    let toggle: &'static [&'static str] = &["Off", "On"];
    let search_modes: &'static [&'static str] = if win11 {
        &["Hidden", "Icon", "Icon + label", "Search box"]
    } else {
        &["Hidden", "Icon", "Search box"]
    };
    let mut rows = Vec::new();
    rows.push(preference(
        Desktop,
        "This PC",
        "Show the computer icon on your desktop.",
        toggle,
        vec![numbers(
            ICONS,
            "{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            &[1, 0],
            0,
        )],
    ));
    rows.push(preference(
        Desktop,
        "Recycle Bin",
        "Show the Recycle Bin on your desktop.",
        toggle,
        vec![numbers(
            ICONS,
            "{645FF040-5081-101B-9F08-00AA002F954E}",
            &[1, 0],
            1,
        )],
    ));
    rows.push(preference(
        Desktop,
        "User files",
        "Show your personal folder on the desktop.",
        toggle,
        vec![numbers(
            ICONS,
            "{59031a47-3f72-44a7-89c5-5595fe6b30ee}",
            &[1, 0],
            0,
        )],
    ));
    rows.push(preference(
        Desktop,
        "Network",
        "Show network locations on your desktop.",
        toggle,
        vec![numbers(
            ICONS,
            "{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}",
            &[1, 0],
            0,
        )],
    ));
    rows.push(preference(
        Desktop,
        "Control Panel",
        "Add the Control Panel icon to the desktop.",
        toggle,
        vec![numbers(
            ICONS,
            "{5399E694-6CE5-4D6C-8FCE-1D8870FDCBA0}",
            &[1, 0],
            0,
        )],
    ));
    rows.push(preference(
        Desktop,
        "Desktop icons",
        "Show all desktop icons, including files and shortcuts.",
        toggle,
        vec![numbers(EXPLORER, "HideIcons", &[1, 0], 1)],
    ));
    rows.push(preference(
        Desktop,
        "Shortcut arrows",
        "Show the small arrow overlay on shortcut icons.",
        toggle,
        vec![Binding::registry(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons",
            "29",
            vec![
                Value::Text(r"%windir%\System32\shell32.dll,-50".into()),
                Value::Absent,
            ],
        )],
    ));
    rows.push(
        preference(
            Preferences,
            "Taskbar alignment",
            "Position the Start button and pinned apps.",
            &["Center", "Left"],
            vec![numbers(EXPLORER, "TaskbarAl", &[1, 0], 0)],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(preference(
        Preferences,
        "Combine taskbar buttons",
        "Group windows from the same app on all displays.",
        &["Always", "When full", "Never"],
        vec![
            numbers(EXPLORER, "TaskbarGlomLevel", &[0, 1, 2], 0),
            numbers(EXPLORER, "MMTaskbarGlomLevel", &[0, 1, 2], 0),
        ],
    ));
    rows.push(
        preference(
            Preferences,
            "Widgets",
            "Show the Widgets button and allow the Windows news feed.",
            toggle,
            vec![
                numbers(EXPLORER, "TaskbarDa", &[0, 1], 1),
                numbers(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Dsh",
                    "AllowNewsAndInterests",
                    &[0, 1],
                    1,
                )
                .secondary(),
            ],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(preference(
        Preferences,
        "Task View",
        "Show Task View on the taskbar.",
        toggle,
        vec![numbers(EXPLORER, "ShowTaskViewButton", &[0, 1], 1)],
    ));
    rows.push(
        preference(
            Preferences,
            "End task shortcut",
            "End a process from the taskbar context menu.",
            toggle,
            vec![numbers(TASKBAR_DEV, "TaskbarEndTask", &[0, 1], 0)],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(preference(
        Preferences,
        "Dark mode",
        "Use dark colors for Windows and apps.",
        toggle,
        vec![
            numbers(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "AppsUseLightTheme",
                &[1, 0],
                0,
            ),
            numbers(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "SystemUsesLightTheme",
                &[1, 0],
                0,
            ),
        ],
    ));
    rows.push(preference(
        Preferences,
        "Transparency",
        "Let the desktop show through translucent surfaces.",
        toggle,
        vec![numbers(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "EnableTransparency",
            &[0, 1],
            1,
        )],
    ));
    rows.push(preference(
        Preferences,
        "Taskbar animations",
        "Animate taskbar buttons and transitions.",
        toggle,
        vec![numbers(EXPLORER, "TaskbarAnimations", &[0, 1], 1)],
    ));
    rows.push(preference(
        Preferences,
        "Explorer sync notifications",
        "Show notices from cloud storage providers.",
        toggle,
        vec![numbers(
            EXPLORER,
            "ShowSyncProviderNotifications",
            &[0, 1],
            1,
        )],
    ));
    rows.push(preference(
        Preferences,
        "System suggestions",
        "Allow Windows to suggest apps and features.",
        toggle,
        vec![numbers(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
            "SystemPaneSuggestionsEnabled",
            &[0, 1],
            1,
        )],
    ));
    rows.push(preference(
        Preferences,
        "Toast notifications",
        "Show notification banners, including on the lock screen.",
        toggle,
        vec![
            numbers(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\PushNotifications",
                "ToastEnabled",
                &[0, 1],
                1,
            ),
            numbers(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\PushNotifications",
                "LockScreenToastEnabled",
                &[0, 1],
                1,
            )
            .secondary(),
        ],
    ));
    rows.push(
        preference(
            Preferences,
            "Compact view",
            "Reduce space between items in File Explorer.",
            toggle,
            vec![numbers(EXPLORER, "UseCompactMode", &[0, 1], 0)],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(
        preference(
            Preferences,
            "Snap layouts",
            "Show the layout picker over the maximize button.",
            toggle,
            vec![numbers(EXPLORER, "EnableSnapAssistFlyout", &[0, 1], 1)],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(preference(
        Preferences,
        "Item checkboxes",
        "Select files and folders using checkboxes.",
        toggle,
        vec![numbers(EXPLORER, "AutoCheckSelect", &[0, 1], 0)],
    ));
    rows.push(preference(
        Preferences,
        "File extensions",
        "Display the suffix of known file types.",
        toggle,
        vec![numbers(EXPLORER, "HideFileExt", &[1, 0], 0)],
    ));
    rows.push(preference(
        Preferences,
        "Hidden files",
        "Show hidden files and folders in Explorer.",
        toggle,
        vec![numbers(EXPLORER, "Hidden", &[2, 1], 0)],
    ));
    rows.push(preference(
        Preferences,
        "Clipboard history",
        "Keep recent copied items available through Win + V.",
        toggle,
        vec![numbers(
            r"HKCU\Software\Microsoft\Clipboard",
            "EnableClipboardHistory",
            &[0, 1],
            0,
        )],
    ));
    rows.push(preference(
        Preferences,
        "Title bar shake",
        "Shake the active window to minimize other windows.",
        toggle,
        vec![numbers(EXPLORER, "DisallowShaking", &[1, 0], 1)],
    ));
    rows.push(preference(
        Preferences,
        "Clock seconds",
        "Display seconds on the taskbar clock.",
        toggle,
        vec![numbers(EXPLORER, "ShowSecondsInSystemClock", &[0, 1], 0)],
    ));
    rows.push(preference(
        Preferences,
        "Open Explorer to",
        "Choose the home location for new Explorer windows.",
        &["This PC", "Quick access"],
        vec![numbers(EXPLORER, "LaunchTo", &[1, 2], 1)],
    ));
    rows.push(preference(
        Preferences,
        "Bing search suggestions",
        "Include online suggestions in Windows search.",
        toggle,
        {
            let policy = numbers(
                r"HKCU\Software\Policies\Microsoft\Windows\Explorer",
                "DisableSearchBoxSuggestions",
                &[1, 0],
                1,
            );
            let legacy = numbers(SEARCH, "BingSearchEnabled", &[0, 1], 1);
            if win11 {
                vec![policy]
            } else if machine.build >= 19041 {
                vec![policy, legacy.secondary()]
            } else {
                vec![legacy, policy.secondary()]
            }
        },
    ));
    rows.push(
        preference(
            Preferences,
            "Classic context menu",
            "Show the full right-click menu in Windows 11.",
            toggle,
            vec![Binding::registry(
                MENU,
                "",
                vec![Value::Absent, Value::Text(String::new())],
            )],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(preference(
        Preferences,
        "Taskbar search",
        "Choose how Windows Search appears on the taskbar.",
        search_modes,
        vec![numbers(
            SEARCH,
            "SearchboxTaskbarMode",
            // Windows 11 stores icon + label as 3 and the search box as 2.
            if win11 { &[0, 1, 3, 2] } else { &[0, 1, 2] },
            if win11 { 3 } else { 2 },
        )],
    ));
    rows.push(preference(
        Preferences,
        "Last active window",
        "Click a grouped app to return to its most recent window.",
        toggle,
        vec![numbers(EXPLORER, "LastActiveClick", &[0, 1], 0)],
    ));
    rows.push(preference(
        Gaming,
        "Game Mode",
        "Prioritize gameplay when Windows detects a game.",
        toggle,
        vec![
            numbers(BAR, "AllowAutoGameMode", &[0, 1], 1),
            numbers(BAR, "AutoGameModeEnabled", &[0, 1], 1),
        ],
    ));
    rows.push(preference(
        Gaming,
        "Game Bar",
        "Use the Xbox overlay, startup panel and controller shortcut.",
        toggle,
        vec![
            numbers(GAME, "GameBarEnabled", &[0, 1], 1),
            numbers(BAR, "ShowStartupPanel", &[0, 1], 1).secondary(),
            numbers(BAR, "UseNexusForGameBarEnabled", &[0, 1], 1).secondary(),
            numbers(BAR, "GamePanelStartupTipIndex", &[0, 3], 1).secondary(),
        ],
    ));
    rows.push(preference(
        Gaming,
        "Background recording",
        "Allow Game DVR and capture recent gameplay.",
        toggle,
        vec![
            numbers(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR",
                "AppCaptureEnabled",
                &[0, 1],
                1,
            ),
            numbers(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR",
                "HistoricalCaptureEnabled",
                &[0, 1],
                0,
            )
            .secondary(),
            numbers(GAME, "GameDVR_Enabled", &[0, 1], 1),
            numbers(GAME, "GameDVR_HistoricalCaptureEnabled", &[0, 1], 0).secondary(),
            numbers(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\GameDVR",
                "AllowGameDVR",
                &[0, 1],
                1,
            ),
        ],
    ));
    rows.push(preference(
        Gaming,
        "Mouse acceleration",
        "Change pointer speed with mouse movement velocity.",
        toggle,
        vec![
            Binding::registry(
                r"HKCU\Control Panel\Mouse",
                "MouseSpeed",
                vec![Value::Text("0".into()), Value::Text("1".into())],
            )
            .default_at(0),
            Binding::registry(
                r"HKCU\Control Panel\Mouse",
                "MouseThreshold1",
                vec![Value::Text("0".into()), Value::Text("6".into())],
            )
            .default_at(0),
            Binding::registry(
                r"HKCU\Control Panel\Mouse",
                "MouseThreshold2",
                vec![Value::Text("0".into()), Value::Text("10".into())],
            )
            .default_at(0),
        ],
    ));
    rows.push(preference(
        Gaming,
        "Fullscreen optimizations",
        "Allow Windows to optimize fullscreen presentation.",
        toggle,
        vec![
            numbers(GAME, "GameDVR_DXGIHonorFSEWindowsCompatible", &[1, 0], 1),
            numbers(GAME, "GameDVR_FSEBehavior", &[2, 0], 1),
            numbers(GAME, "GameDVR_FSEBehaviorMode", &[2, 0], 1),
            numbers(GAME, "GameDVR_HonorUserFSEBehaviorMode", &[1, 0], 1),
        ],
    ));
    rows.push(preference(
        Gaming,
        "Hardware GPU scheduling",
        "Let a supported GPU schedule its own work.",
        toggle,
        vec![numbers(
            r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers",
            "HwSchMode",
            &[1, 2],
            0,
        )],
    ));
    rows.push(preference(
        Gaming,
        "Multi-Plane Overlay",
        "Allow hardware composition of multiple display surfaces.",
        toggle,
        vec![Binding::registry(
            r"HKLM\SOFTWARE\Microsoft\Windows\Dwm",
            "OverlayTestMode",
            vec![Value::Number(5), Value::Absent],
        )
        .default_at(1)],
    ));
    rows.push(
        preference(
            Gaming,
            "NVIDIA DLSS indicator",
            "Choose which DLSS builds show an on-screen indicator.",
            &["Off", "Debug", "All versions"],
            vec![numbers(
                r"HKLM\SOFTWARE\NVIDIA Corporation\Global\NGXCore",
                "ShowDlssIndicator",
                &[0, 1, 1024],
                0,
            )],
        )
        .requires(
            machine.graphics.iter().any(|(vendor, _)| vendor == "10DE"),
            "Requires NVIDIA graphics.",
        ),
    );
    rows.push(preference(
        System,
        "Num Lock at startup",
        "Set the Num Lock bit for sign-in and your profile.",
        toggle,
        vec![
            Binding::registry(
                r"HKCU\Control Panel\Keyboard",
                "InitialKeyboardIndicators",
                Vec::new(),
            ),
            Binding::registry(
                r"HKU\.DEFAULT\Control Panel\Keyboard",
                "InitialKeyboardIndicators",
                Vec::new(),
            ),
        ],
    ));
    rows.push(preference(
        System,
        "Verbose status",
        "Show detailed startup and shutdown messages.",
        toggle,
        vec![numbers(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
            "VerboseStatus",
            &[0, 1],
            0,
        )],
    ));
    rows.push(preference(
        System,
        "UTC hardware clock",
        "Interpret the hardware clock as UTC for dual boot.",
        toggle,
        vec![numbers(
            r"HKLM\SYSTEM\CurrentControlSet\Control\TimeZoneInformation",
            "RealTimeIsUniversal",
            &[0, 1],
            0,
        )],
    ));
    rows.push(preference(
        System,
        "Disable smart name resolution",
        "Restrict parallel name lookups across network interfaces.",
        toggle,
        vec![numbers(
            r"HKLM\SOFTWARE\Policies\Microsoft\Windows NT\DNSClient",
            "DisableSmartNameResolution",
            &[0, 1],
            0,
        )],
    ));
    rows.push(preference(
        System,
        "Developer Mode",
        "Allow development and debugging of local apps.",
        toggle,
        vec![numbers(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock",
            "AllowDevelopmentWithoutDevLicense",
            &[0, 1],
            0,
        )],
    ));
    rows.push(preference(
        System,
        "Sideload trusted apps",
        "Allow installation of trusted application packages.",
        toggle,
        vec![numbers(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock",
            "AllowAllTrustedApps",
            &[0, 1],
            0,
        )],
    ));
    rows.push(preference(
        System,
        "Long paths",
        "Enable long paths for compatible Win32 applications.",
        toggle,
        vec![numbers(
            r"HKLM\SYSTEM\CurrentControlSet\Control\FileSystem",
            "LongPathsEnabled",
            &[0, 1],
            0,
        )],
    ));
    rows.push(
        preference(
            System,
            "Battery percentage",
            "Show the battery level beside the system tray icon.",
            toggle,
            vec![numbers(EXPLORER, "IsBatteryPercentageEnabled", &[0, 1], 0)],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows
}
