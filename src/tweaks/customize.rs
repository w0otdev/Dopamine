use super::{Binding, Group, Group::*, Machine, Risk, Row, Value};

const MENU: &str =
    r"HKCU\SOFTWARE\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32";
const TASKBAR_DEV: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings";
const ICONS: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel";
const EXPLORER: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const SEARCH: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Search";

pub(super) fn numbers(path: &str, name: &str, values: &[u32], default: usize) -> Binding {
    Binding::registry(
        path,
        name,
        values.iter().copied().map(Value::Number).collect(),
    )
    .default_at(default)
}

pub(super) fn preference(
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

pub(super) const TOGGLE: &[&str] = &["Off", "On"];

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
    desktop(rows);
    taskbar(rows, machine);
    explorer(rows, machine);
    super::gaming::append(rows);
    super::gputweaks::preferences(rows, machine);
    system(rows, machine);
}

fn desktop(rows: &mut Vec<Row>) {
    rows.push(preference(
        Desktop,
        "This PC",
        "Show the computer icon on your desktop.",
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
        vec![numbers(EXPLORER, "HideIcons", &[1, 0], 1)],
    ));
    rows.push(preference(
        Desktop,
        "Shortcut arrows",
        "Show the small arrow overlay on shortcut icons.",
        TOGGLE,
        vec![Binding::registry(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons",
            "29",
            vec![
                Value::Text(r"%windir%\System32\shell32.dll,-50".into()),
                Value::Absent,
            ],
        )],
    ));
}

fn taskbar(rows: &mut Vec<Row>, machine: &Machine) {
    let win11 = machine.build >= 22000;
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
            TOGGLE,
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
        TOGGLE,
        vec![numbers(EXPLORER, "ShowTaskViewButton", &[0, 1], 1)],
    ));
    rows.push(
        preference(
            Preferences,
            "End task shortcut",
            "End a process from the taskbar context menu.",
            TOGGLE,
            vec![numbers(TASKBAR_DEV, "TaskbarEndTask", &[0, 1], 0)],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(preference(
        Preferences,
        "Dark mode",
        "Use dark colors for Windows and apps.",
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
        vec![numbers(EXPLORER, "TaskbarAnimations", &[0, 1], 1)],
    ));
    rows.push(preference(
        Preferences,
        "Explorer sync notifications",
        "Show notices from cloud storage providers.",
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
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
}

fn explorer(rows: &mut Vec<Row>, machine: &Machine) {
    let win11 = machine.build >= 22000;
    let search_modes: &'static [&'static str] = if win11 {
        &["Hidden", "Icon", "Icon + label", "Search box"]
    } else {
        &["Hidden", "Icon", "Search box"]
    };
    rows.push(
        preference(
            Preferences,
            "Compact view",
            "Reduce space between items in File Explorer.",
            TOGGLE,
            vec![numbers(EXPLORER, "UseCompactMode", &[0, 1], 0)],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(
        preference(
            Preferences,
            "Snap layouts",
            "Show the layout picker over the maximize button.",
            TOGGLE,
            vec![numbers(EXPLORER, "EnableSnapAssistFlyout", &[0, 1], 1)],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(preference(
        Preferences,
        "Item checkboxes",
        "Select files and folders using checkboxes.",
        TOGGLE,
        vec![numbers(EXPLORER, "AutoCheckSelect", &[0, 1], 0)],
    ));
    rows.push(preference(
        Preferences,
        "File extensions",
        "Display the suffix of known file types.",
        TOGGLE,
        vec![numbers(EXPLORER, "HideFileExt", &[1, 0], 0)],
    ));
    rows.push(preference(
        Preferences,
        "Hidden files",
        "Show hidden files and folders in Explorer.",
        TOGGLE,
        vec![numbers(EXPLORER, "Hidden", &[2, 1], 0)],
    ));
    rows.push(preference(
        Preferences,
        "Clipboard history",
        "Keep recent copied items available through Win + V.",
        TOGGLE,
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
        TOGGLE,
        vec![numbers(EXPLORER, "DisallowShaking", &[1, 0], 1)],
    ));
    rows.push(preference(
        Preferences,
        "Clock seconds",
        "Display seconds on the taskbar clock.",
        TOGGLE,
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
        TOGGLE,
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
            TOGGLE,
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
        TOGGLE,
        vec![numbers(EXPLORER, "LastActiveClick", &[0, 1], 0)],
    ));
}

fn system(rows: &mut Vec<Row>, machine: &Machine) {
    let win11 = machine.build >= 22000;
    rows.push(preference(
        System,
        "Num Lock at startup",
        "Set the Num Lock bit for sign-in and your profile.",
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
        vec![numbers(
            r"HKLM\SYSTEM\CurrentControlSet\Control\TimeZoneInformation",
            "RealTimeIsUniversal",
            &[0, 1],
            0,
        )],
    ));
    super::networktweaks::name_resolution(rows);
    rows.push(preference(
        System,
        "Developer Mode",
        "Allow development and debugging of local apps.",
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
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
            TOGGLE,
            vec![numbers(EXPLORER, "IsBatteryPercentageEnabled", &[0, 1], 0)],
        )
        .requires(win11, "Requires Windows 11."),
    );
}
