//! Windows setting references and redistribution details are in docs/THIRD_PARTY.md.
use super::system::PLAN;
use super::{Binding, Group::*, Machine, Preset, Risk::*, Row, Target, Value};

const SENSOR: &str = r"HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Sensor\Permissions\{BFA794E4-F964-4FDB-90F6-51056BFE4B44}";
const DEVICE_LOCATION: &str =
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";
const USER_LOCATION: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";
const INTEGRITY: &str =
    r"HKLM\SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity";
const SEARCH_FEATURE: &str =
    r"HKLM\SYSTEM\CurrentControlSet\Control\FeatureManagement\Overrides\8\1694661260";
const FOLDER_TEMPLATE: &str =
    r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\Bags\AllFolders\Shell";
const CONTENT: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const EDGE: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Edge";
const PAINT: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Paint";
const STANDBY: &str =
    r"HKLM\SOFTWARE\Policies\Microsoft\Power\PowerSettings\f15576e8-98b7-4186-b944-eafa664402d9";
const MEDIA: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile";
const GAMES: &str =
    r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games";

pub(super) const TASKS: &[&str] = &[
    r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser",
    r"\Microsoft\Windows\Application Experience\ProgramDataUpdater",
    r"\Microsoft\Windows\Application Experience\MareBackup",
    r"\Microsoft\Windows\Application Experience\StartupAppTask",
    r"\Microsoft\Windows\Application Experience\PcaPatchDbTask",
    r"\Microsoft\Windows\Autochk\Proxy",
    r"\Microsoft\Windows\Customer Experience Improvement Program\Consolidator",
    r"\Microsoft\Windows\Customer Experience Improvement Program\UsbCeip",
    r"\Microsoft\Windows\Feedback\Siuf\DmClient",
    r"\Microsoft\Windows\Feedback\Siuf\DmClientOnScenarioDownload",
    r"\Microsoft\Windows\Windows Error Reporting\QueueReporting",
    r"\Microsoft\Windows\DiskDiagnostic\Microsoft-Windows-DiskDiagnosticDataCollector",
    r"\Microsoft\Windows\DiskDiagnostic\Microsoft-Windows-DiskDiagnosticResolver",
    r"\Microsoft\Windows\Diagnosis\Scheduled",
    r"\Microsoft\Windows\Maps\MapsUpdateTask",
];

fn dword(path: &str, name: &str, value: u32) -> Binding {
    Binding::registry(path, name, vec![Value::Number(value)])
}

fn string(path: &str, name: &str, value: &str) -> Binding {
    Binding::registry(path, name, vec![Value::Text(value.to_owned())])
}

fn disable(name: &'static str) -> Binding {
    Binding::new(Target::Service(name), vec![Value::Text("disabled".into())])
}

fn manual(name: &'static str) -> Binding {
    Binding::new(Target::Service(name), vec![Value::Text("demand".into())])
}

fn task(path: &'static str) -> Binding {
    Binding::new(Target::Task(path), vec![Value::Number(0)])
}

fn drivers(machine: &Machine, vendor: &str, values: &[(&str, u32)]) -> Vec<Binding> {
    let mut items = Vec::new();
    for (id, path) in &machine.graphics {
        if id == vendor {
            items.extend(values.iter().map(|(name, value)| dword(path, name, *value)));
        }
    }
    items
}

pub(super) fn promoted_content() -> Row {
    Row::new(
        Privacy,
        "Disable promoted content",
        "Stop sponsored suggestions and Windows tips in the shell.",
        Safe,
        "",
        vec![
            dword(CONTENT, "ContentDeliveryAllowed", 0),
            dword(CONTENT, "SoftLandingEnabled", 0),
            dword(CONTENT, "SubscribedContent-310093Enabled", 0),
            dword(CONTENT, "SubscribedContent-338387Enabled", 0),
            dword(CONTENT, "SubscribedContent-338388Enabled", 0),
            dword(CONTENT, "SubscribedContent-338389Enabled", 0),
            dword(CONTENT, "SubscribedContent-338393Enabled", 0),
            dword(CONTENT, "SubscribedContent-353694Enabled", 0),
            dword(CONTENT, "SubscribedContent-353696Enabled", 0),
            dword(CONTENT, "SubscribedContent-353698Enabled", 0),
        ],
    ).preset(Preset::Suggestions)
}

pub(super) fn suggested_apps() -> Row {
    Row::new(
        Services,
        "Block suggested app installs",
        "Disable silent Store and OEM app installation suggestions.",
        Safe,
        "",
        vec![
            dword(CONTENT, "PreInstalledAppsEnabled", 0),
            dword(CONTENT, "PreInstalledAppsEverEnabled", 0),
            dword(CONTENT, "OemPreInstalledAppsEnabled", 0),
            dword(CONTENT, "SilentInstalledAppsEnabled", 0),
        ],
    ).preset(Preset::Suggestions)
}

pub(super) fn optimize(machine: &Machine) -> Vec<Row> {
    let win11 = machine.build >= 22000;
    let win10 = (10240..22000).contains(&machine.build);
    let mut rows = Vec::new();

    // Performance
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
        "Raise WebDAV transfer limit",
        "Allow Windows WebClient transfers up to 4 GiB minus one byte.",
        Safe,
        "Restart Windows",
        vec![dword(
            r"HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters",
            "FileSizeLimitInBytes",
            u32::MAX,
        )],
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
    rows.push(
        Row::new(
            Performance,
            "Keep network adapters awake",
            "Disable power saving for physical adapters. Uses more battery.",
            Moderate,
            "Restart Windows",
            machine
                .adapters
                .iter()
                .map(|path| dword(path, "PnPCapabilities", 24))
                .collect(),
        )
        .requires(
            !machine.adapters.is_empty(),
            "No physical network adapter found.",
        ),
    );

    // Privacy
    rows.push(Row::new(
        Privacy,
        "Limit Windows telemetry",
        "Reduce diagnostic submissions, feedback prompts and data collection tasks.",
        Moderate,
        "Restart Windows",
        {
            let mut items = vec![
                dword(
                    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection",
                    "AllowTelemetry",
                    0,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                    "AllowTelemetry",
                    0,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                    "DoNotShowFeedbackNotifications",
                    1,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                    "AllowCommercialDataPipeline",
                    0,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                    "AllowDeviceNameInTelemetry",
                    0,
                ),
                dword(
                    r"HKCU\SOFTWARE\Microsoft\Siuf\Rules",
                    "NumberOfSIUFInPeriod",
                    0,
                ),
                dword(
                    r"HKCU\Software\Policies\Microsoft\Windows\EdgeUI",
                    "DisableMFUTracking",
                    1,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\AppCompat",
                    "DisableInventory",
                    1,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\AppCompat",
                    "AITEnable",
                    0,
                ),
                dword(
                    r"HKCU\SOFTWARE\Policies\Microsoft\Assistance\Client\1.0",
                    "NoExplicitFeedback",
                    1,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Assistance\Client\1.0",
                    "NoActiveHelp",
                    1,
                ),
                dword(
                    r"HKCU\SOFTWARE\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy",
                    "HasAccepted",
                    0,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                    "Start_TrackProgs",
                    0,
                ),
                Binding::registry(
                    r"HKCU\SOFTWARE\Microsoft\Siuf\Rules",
                    "PeriodInNanoSeconds",
                    vec![Value::Absent],
                ),
                disable("DiagTrack"),
                // dmwappushservice stays: Intune/MDM push depends on it.
                disable("DcpSvc"),
                disable("diagnosticshub.standardcollector.service"),
                task(TASKS[0]),
                task(TASKS[1]),
                task(TASKS[2]),
                task(TASKS[3]),
                task(TASKS[4]),
                task(TASKS[5]),
                task(TASKS[6]),
                task(TASKS[7]),
                task(TASKS[8]),
                task(TASKS[9]),
            ];
            if win10 {
                items.extend([dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                    "MicrosoftEdgeDataOptIn",
                    0,
                )]);
            }
            items
        },
    ));
    rows.push(Row::new(
        Privacy,
        "Disable error reporting",
        "Stop automatic crash reports and scheduled diagnostics.",
        Moderate,
        "Restart Windows",
        vec![
            dword(
                r"HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting",
                "Disabled",
                1,
            ),
            dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\HandwritingErrorReports",
                "PreventHandwritingErrorReports",
                1,
            ),
            disable("WerSvc"),
            disable("wercplsupport"),
            task(TASKS[10]),
            task(TASKS[11]),
            task(TASKS[12]),
            task(TASKS[13]),
        ],
    ));
    rows.push(Row::new(
        Privacy,
        "Disable compatibility assistant",
        "Older programs will lose automatic compatibility suggestions.",
        Moderate,
        "Restart Windows",
        vec![disable("PcaSvc")],
    ));
    rows.push(Row::new(
        Privacy,
        "Limit ad personalization",
        "Disable the advertising ID, tailored recommendations and setup suggestions.",
        Safe,
        "",
        vec![
            dword(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
                "Enabled",
                0,
            ),
            dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\AdvertisingInfo",
                "DisabledByGroupPolicy",
                1,
            ),
            dword(
                r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Privacy",
                "TailoredExperiencesWithDiagnosticDataEnabled",
                0,
            ),
            dword(
                r"HKCU\Software\Policies\Microsoft\Windows\CloudContent",
                "DisableTailoredExperiencesWithDiagnosticData",
                1,
            ),
            dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\CloudContent",
                "DisableWindowsConsumerFeatures",
                1,
            ),
            dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\CloudContent",
                "DisableSoftLanding",
                1,
            ),
            dword(
                r"HKCU\Software\Policies\Microsoft\Windows\CloudContent",
                "DisableThirdPartySuggestions",
                1,
            ),
            dword(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement",
                "ScoobeSystemSettingEnabled",
                0,
            ),
        ],
    ));
    rows.push(Row::new(
        Privacy,
        "Stop typing and ink learning",
        "Restrict personalized handwriting and typing data collection.",
        Safe,
        "",
        vec![
            dword(
                r"HKCU\SOFTWARE\Microsoft\InputPersonalization",
                "RestrictImplicitInkCollection",
                1,
            ),
            dword(
                r"HKCU\SOFTWARE\Microsoft\InputPersonalization",
                "RestrictImplicitTextCollection",
                1,
            ),
            dword(
                r"HKCU\SOFTWARE\Microsoft\InputPersonalization\TrainedDataStore",
                "HarvestContacts",
                0,
            ),
            dword(
                r"HKCU\Control Panel\International\User Profile",
                "HttpAcceptLanguageOptOut",
                1,
            ),
        ],
    ));
    rows.push(Row::new(
        Privacy,
        "Hide news and interests",
        "Turn off the taskbar news feed or the Windows 11 Widgets policy.",
        Safe,
        "Restart Explorer",
        if win11 {
            vec![dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Dsh",
                "AllowNewsAndInterests",
                0,
            )]
        } else {
            vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Feeds",
                    "EnableFeeds",
                    0,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Feeds",
                    "ShellFeedsTaskbarViewMode",
                    2,
                ),
            ]
        },
    ));
    rows.push(
        Row::new(
            Privacy,
            "Hide Meet Now",
            "Remove the meeting shortcut from the notification area.",
            Safe,
            "Restart Explorer",
            vec![dword(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer",
                "HideSCAMeetNow",
                1,
            )],
        )
        .requires(win10, "Windows 10 only."),
    );
    rows.push(Row::new(
        Privacy,
        "Stop activity history sharing",
        "Prevent Windows from publishing or uploading user activities.",
        Safe,
        "",
        vec![
            dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\System",
                "PublishUserActivities",
                0,
            ),
            dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\System",
                "UploadUserActivities",
                0,
            ),
        ],
    ));
    rows.push(Row::new(
        Privacy,
        "Disable location tracking",
        "Block location access, map downloads and automatic map updates.",
        High,
        "Restart Windows",
        {
            let mut items = vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\LocationAndSensors",
                    "DisableLocation",
                    1,
                ),
                dword(r"HKLM\SYSTEM\Maps", "AutoUpdateEnabled", 0),
                string(USER_LOCATION, "Value", "Deny"),
                string(DEVICE_LOCATION, "Value", "Deny"),
                disable("lfsvc"),
                manual("MapsBroker"),
                task(TASKS[14]),
            ];
            if machine.build < 17134 {
                items.extend([
                    dword(SENSOR, "SensorPermissionState", 0),
                    dword(
                        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Geolocation",
                        "Status",
                        0,
                    ),
                    dword(
                        r"HKLM\SYSTEM\CurrentControlSet\Services\lfsvc\Service\Configuration",
                        "Status",
                        0,
                    ),
                ]);
            }
            items
        },
    ));
    rows.push(Row::new(
        Privacy,
        "Disable sensor services",
        "Stops sensor access, including auto-rotation and ambient light detection.",
        High,
        "Restart Windows",
        vec![
            dword(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\LocationAndSensors",
                "DisableSensors",
                1,
            ),
            disable("SensorDataService"),
            disable("SensorService"),
            disable("SensrSvc"),
        ],
    ));
    rows.push(Row::new(
        Privacy,
        "Reduce background traces",
        "Stop eight optional Windows telemetry and connectivity trace sessions at boot.",
        Moderate,
        "Restart Windows",
        vec![
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\AppModel",
                "Start",
                0,
            ),
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\Cellcore",
                "Start",
                0,
            ),
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\CloudExperienceHostOobe",
                "Start",
                0,
            ),
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\DataMarket",
                "Start",
                0,
            ),
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\Diagtrack-Listener",
                "Start",
                0,
            ),
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\LwtNetLog",
                "Start",
                0,
            ),
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\SQMLogger",
                "Start",
                0,
            ),
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\WiFiSession",
                "Start",
                0,
            ),
        ],
    ));
    rows.push(Row::new(
        Privacy,
        "Reduce diagnostic traces",
        "Disable the DiagLog and WdiContextLog diagnostic sessions.",
        Moderate,
        "Restart Windows",
        vec![
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\DiagLog",
                "Start",
                0,
            ),
            dword(
                r"HKLM\SYSTEM\CurrentControlSet\Control\WMI\Autologger\WdiContextLog",
                "Start",
                0,
            ),
        ],
    ));
    rows.push(
        Row::new(
            Privacy,
            "Turn off Cortana",
            "Restrict Cortana, location queries and cloud search.",
            Safe,
            "Sign out",
            vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                    "AllowCortana",
                    0,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                    "AllowCloudSearch",
                    0,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                    "AllowCortanaAboveLock",
                    0,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                    "AllowSearchToUseLocation",
                    0,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                    "ConnectedSearchUseWeb",
                    0,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Search",
                    "CortanaConsent",
                    0,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Search",
                    "CortanaConsent2",
                    0,
                ),
            ],
        )
        .requires(win10, "Windows 10 only."),
    );
    rows.push(promoted_content());
    rows.push(Row::new(
        Privacy,
        "Turn off Find my device",
        "Removes the ability to locate a lost device through your account.",
        High,
        "",
        vec![dword(
            r"HKLM\SOFTWARE\Policies\Microsoft\FindMyDevice",
            "AllowFindMyDevice",
            0,
        )],
    ));
    rows.push(Row::new(
        Privacy,
        "Disable peer update delivery",
        "Download Windows updates directly, without sharing with peers.",
        Safe,
        "",
        vec![dword(
            r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization",
            "DODownloadMode",
            0,
        )],
    ));
    rows.push(Row::new(
        Privacy,
        "Prevent automatic encryption",
        "Skip automatic device encryption on setup. Existing drives stay encrypted.",
        High,
        "",
        vec![dword(
            r"HKLM\SYSTEM\CurrentControlSet\Control\BitLocker",
            "PreventDeviceEncryption",
            1,
        )],
    ));

    // Graphics
    rows.push(
        Row::new(
            Graphics,
            "AMD · Disable ULPS",
            "Keep secondary GPUs awake. Idle power use may increase.",
            Moderate,
            "Restart Windows",
            drivers(machine, "1002", &[("EnableULPS", 0)]),
        )
        .requires(
            machine.graphics.iter().any(|(id, _)| id == "1002"),
            machine
                .errors
                .get("gpu")
                .map_or("No matching AMD graphics adapter.", String::as_str),
        ),
    );
    rows.push(
        Row::new(
            Graphics,
            "AMD · Disable power gating",
            "Keep GPU blocks powered. Higher heat and idle consumption are possible.",
            High,
            "Restart Windows",
            drivers(
                machine,
                "1002",
                &[
                    ("DisablePowerGating", 1),
                    ("PP_GPUPowerDownEnabled", 0),
                    ("DisableDynamicPstate", 1),
                ],
            ),
        )
        .requires(
            machine.graphics.iter().any(|(id, _)| id == "1002"),
            machine
                .errors
                .get("gpu")
                .map_or("No matching AMD graphics adapter.", String::as_str),
        ),
    );
    rows.push(
        Row::new(
            Graphics,
            "AMD · Disable video clock gating",
            "Keep video encode and decode clocks active.",
            Moderate,
            "Restart Windows",
            drivers(
                machine,
                "1002",
                &[
                    ("DisableVCEPowerGating", 1),
                    ("DisableVceClockGating", 1),
                    ("EnableUvdClockGating", 0),
                    ("EnableVceSwClockGating", 0),
                ],
            ),
        )
        .requires(
            machine.graphics.iter().any(|(id, _)| id == "1002"),
            machine
                .errors
                .get("gpu")
                .map_or("No matching AMD graphics adapter.", String::as_str),
        ),
    );
    rows.push(
        Row::new(
            Graphics,
            "AMD · Disable PCIe ASPM",
            "Prevent the graphics link from entering low-power states.",
            Moderate,
            "Restart Windows",
            drivers(
                machine,
                "1002",
                &[("EnableAspmL0s", 0), ("EnableAspmL1", 0)],
            ),
        )
        .requires(
            machine.graphics.iter().any(|(id, _)| id == "1002"),
            machine
                .errors
                .get("gpu")
                .map_or("No matching AMD graphics adapter.", String::as_str),
        ),
    );
    rows.push(
        Row::new(
            Graphics,
            "NVIDIA · Disable dynamic P-states",
            "Keep performance states steady. Can increase heat and power draw.",
            High,
            "Restart Windows",
            drivers(machine, "10DE", &[("DisableDynamicPstate", 1)]),
        )
        .requires(
            machine.graphics.iter().any(|(id, _)| id == "10DE"),
            machine
                .errors
                .get("gpu")
                .map_or("No matching NVIDIA graphics adapter.", String::as_str),
        ),
    );
    rows.push(
        Row::new(
            Graphics,
            "NVIDIA · Disable async P-states",
            "Restrict asynchronous performance state changes.",
            Moderate,
            "Restart Windows",
            drivers(machine, "10DE", &[("DisableASyncPstates", 1)]),
        )
        .requires(
            machine.graphics.iter().any(|(id, _)| id == "10DE"),
            machine
                .errors
                .get("gpu")
                .map_or("No matching NVIDIA graphics adapter.", String::as_str),
        ),
    );
    rows.push(
        Row::new(
            Graphics,
            "Intel · Disable async flips",
            "Change the first display's presentation timing. May cause tearing.",
            Moderate,
            "Restart Windows",
            drivers(machine, "8086", &[("Display1_DisableAsyncFlips", 1)]),
        )
        .requires(
            machine.graphics.iter().any(|(id, _)| id == "8086"),
            machine
                .errors
                .get("gpu")
                .map_or("No matching Intel graphics adapter.", String::as_str),
        ),
    );
    rows.push(
        Row::new(
            Graphics,
            "Intel · Disable adaptive VSync",
            "Disable adaptive synchronization. May cause tearing.",
            Moderate,
            "Restart Windows",
            drivers(machine, "8086", &[("AdaptiveVsyncEnable", 0)]),
        )
        .requires(
            machine.graphics.iter().any(|(id, _)| id == "8086"),
            machine
                .errors
                .get("gpu")
                .map_or("No matching Intel graphics adapter.", String::as_str),
        ),
    );

    // Power
    rows.push(Row::new(
        Power,
        "Disable Fast Startup",
        "Use a full boot while retaining hibernation.",
        Moderate,
        "Restart Windows",
        vec![dword(
            r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power",
            "HiberbootEnabled",
            0,
        )],
    ));
    rows.push(Row::new(
        Power,
        "Disable hibernation",
        "Remove the hibernation file. This also turns off Fast Startup.",
        Moderate,
        "Restart Windows",
        vec![Binding::new(Target::Hibernate, vec![Value::Number(0)])],
    ));
    rows.push(
        Row::new(
            Power,
            "Disconnect during standby",
            "Turn off Modern Standby networking on AC and battery power.",
            Safe,
            "",
            vec![
                dword(STANDBY, "ACSettingIndex", 0),
                dword(STANDBY, "DCSettingIndex", 0),
            ],
        )
        .requires(
            machine.laptop && machine.build >= 19041,
            "Requires a laptop running Windows 10 2004 or later.",
        ),
    );
    rows.push(
        Row::new(
            Power,
            "Keep USB hubs awake",
            "Prevent Windows from suspending connected root hubs.",
            Moderate,
            "",
            machine
                .hubs
                .keys()
                .map(|id| Binding::new(Target::Hub(id.clone()), vec![Value::Number(0)]))
                .collect(),
        )
        .requires(
            !machine.hubs.is_empty() && !machine.errors.contains_key("usb"),
            machine
                .errors
                .get("usb")
                .map_or("No supported USB hubs.", String::as_str),
        ),
    );
    rows.push(Row::new(
        Power,
        "optimizerDuck power plan",
        "Import and activate the performance plan. Undo selects the previous plan.",
        Moderate,
        "",
        vec![Binding::new(Target::PowerPlan, vec![Value::Plan(PLAN)])],
    ));
    rows.push(Row::new(
        Power,
        "Disable power throttling",
        "Let background processes use more CPU time and energy.",
        Moderate,
        "Restart Windows",
        vec![dword(
            r"HKLM\SYSTEM\CurrentControlSet\Control\Power\PowerThrottling",
            "PowerThrottlingOff",
            1,
        )],
    ));

    // Services
    rows.push(suggested_apps());
    rows.push(Row::new(
        Services,
        "Disable legacy services",
        "Restrict Fax, Retail Demo, Remote Registry and other legacy components.",
        Moderate,
        "Restart Windows",
        vec![
            disable("Fax"),
            disable("RemoteRegistry"),
            disable("RetailDemo"),
            disable("AJRouter"),
            disable("shpamsvc"),
            disable("AppVClient"),
            disable("AssignedAccessManagerSvc"),
            disable("DialogBlockingService"),
            disable("UevAgentService"),
            disable("NetTcpPortSharing"),
            disable("RemoteAccess"),
            manual("CscService"),
        ],
    ));
    rows.push(Row::new(
        Services,
        "Disable printing",
        "Stops the print spooler and printer notifications.",
        Moderate,
        "Restart Windows",
        vec![disable("Spooler"), disable("PrintNotify")],
    ));
    rows.push(Row::new(
        Services,
        "Disable Bluetooth",
        "Bluetooth audio and paired devices may disconnect.",
        Moderate,
        "Restart Windows",
        vec![
            disable("bthserv"),
            disable("BthAvctpSvc"),
            disable("BTAGService"),
            disable("BthHFSrv"),
        ],
    ));
    rows.push(Row::new(
        Services,
        "Disable Xbox services",
        "Disables Xbox sign-in, cloud saves and controller services.",
        Moderate,
        "Restart Windows",
        vec![
            disable("XblAuthManager"),
            disable("XblGameSave"),
            disable("XboxGipSvc"),
            disable("XboxNetApiSvc"),
        ],
    ));
    rows.push(Row::new(
        Services,
        "Disable LAN sharing",
        "Stops file sharing and local device discovery.",
        Moderate,
        "Restart Windows",
        vec![
            disable("LanmanServer"),
            disable("FDResPub"),
            disable("fdPHost"),
            disable("SSDPSRV"),
            disable("upnphost"),
            disable("WMPNetworkSvc"),
        ],
    ));
    rows.push(Row::new(
        Services,
        "Disable biometrics",
        "Disables fingerprint and facial recognition services.",
        Moderate,
        "Restart Windows",
        vec![disable("WbioSrvc")],
    ));
    rows.push(Row::new(
        Services,
        "Disable Remote Desktop",
        "Stops incoming Remote Desktop sessions and redirection.",
        Moderate,
        "Restart Windows",
        vec![
            disable("TermService"),
            disable("UmRdpService"),
            disable("SessionEnv"),
        ],
    ));
    rows.push(Row::new(
        Services,
        "Disable search indexing",
        "Stop the Windows Search service. File and mail searches may slow down.",
        Moderate,
        "Restart Windows",
        vec![disable("WSearch")],
    ));
    rows.push(Row::new(
        Services,
        "Stop Edge background startup",
        "Disable startup boost and background mode. Use manual updater startup.",
        Safe,
        "Restart Windows",
        vec![
            dword(EDGE, "StartupBoostEnabled", 0),
            dword(EDGE, "BackgroundModeEnabled", 0),
            manual("edgeupdate"),
            manual("edgeupdatem"),
        ],
    ));

    // Experience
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
    rows.push(Row::new(
        Experience,
        "Instant menus",
        "Remove the delay before submenus appear on hover.",
        Safe,
        "Sign out",
        vec![string(r"HKCU\Control Panel\Desktop", "MenuShowDelay", "0")],
    ).preset(Preset::Manual));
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
    rows.push(Row::new(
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
    ).preset(Preset::Manual));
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

    // Ai
    rows.push(
        Row::new(
            Ai,
            "Disable Recall",
            "Prevent Windows from capturing and analyzing screen snapshots.",
            Moderate,
            "Restart Windows",
            vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                    "DisableAIDataAnalysis",
                    1,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                    "AllowRecallEnablement",
                    0,
                ),
                dword(
                    r"HKCU\Software\Policies\Microsoft\Windows\WindowsAI",
                    "DisableAIDataAnalysis",
                    1,
                ),
            ],
        )
        .requires(
            machine.recall && machine.build >= 26100,
            "Recall components are unavailable.",
        ),
    );
    rows.push(
        Row::new(
            Ai,
            "Turn off Click to Do",
            "Disable contextual actions for on-screen content.",
            Safe,
            "",
            vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                    "DisableClickToDo",
                    1,
                ),
                dword(
                    r"HKCU\Software\Policies\Microsoft\Windows\WindowsAI",
                    "DisableClickToDo",
                    1,
                ),
            ],
        )
        .requires(machine.build >= 26100, "Requires Windows 11 24H2 or later."),
    );
    rows.push(
        Row::new(
            Ai,
            "Disable Windows Copilot",
            "Hide the taskbar button and disable the Copilot shell integration.",
            Safe,
            "Sign out",
            vec![
                dword(
                    r"HKCU\Software\Policies\Microsoft\Windows\WindowsCopilot",
                    "TurnOffWindowsCopilot",
                    1,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                    "ShowCopilotButton",
                    0,
                ),
                string(
                    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked",
                    "{CB3B0003-8088-4EDE-8769-8B354AB2FF8C}",
                    "",
                ),
            ],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(Row::new(
        Ai,
        "Start AI Fabric manually",
        "Change the Windows AI Fabric service to on-demand startup.",
        Safe,
        "Restart Windows",
        vec![manual("WSAIFabricSvc")],
    ));
    rows.push(Row::new(
        Ai,
        "Disable AI features in Edge",
        "Limit Copilot, AI search, Compose and generative browser features.",
        Safe,
        "",
        vec![
            dword(EDGE, "CopilotCDPPageContext", 0),
            dword(EDGE, "CopilotPageContext", 0),
            dword(EDGE, "HubsSidebarEnabled", 0),
            dword(EDGE, "Microsoft365CopilotChatIconEnabled", 0),
            dword(EDGE, "EdgeEntraCopilotPageContext", 0),
            dword(EDGE, "EdgeHistoryAISearchEnabled", 0),
            dword(EDGE, "ComposeInlineEnabled", 0),
            dword(EDGE, "GenAILocalFoundationalModelSettings", 1),
            dword(EDGE, "NewTabPageBingChatEnabled", 0),
            dword(EDGE, "AIGenThemesEnabled", 0),
        ],
    ));
    rows.push(
        Row::new(
            Ai,
            "Disable AI tools in Paint",
            "Turn off image generation, generative fill, erase and background removal.",
            Safe,
            "",
            vec![
                dword(PAINT, "DisableCocreator", 1),
                dword(PAINT, "DisableGenerativeFill", 1),
                dword(PAINT, "DisableImageCreator", 1),
                dword(PAINT, "DisableGenerativeErase", 1),
                dword(PAINT, "DisableRemoveBackground", 1),
            ],
        )
        .requires(machine.build >= 22621, "Requires Windows 11 22H2 or later."),
    );
    rows.push(
        Row::new(
            Ai,
            "Disable AI in Notepad",
            "Remove generative writing features in supported versions.",
            Safe,
            "",
            vec![dword(
                r"HKLM\SOFTWARE\Policies\WindowsNotepad",
                "DisableAIFeatures",
                1,
            )],
        )
        .requires(machine.build >= 22621, "Requires Windows 11 22H2 or later."),
    );
    rows
}
