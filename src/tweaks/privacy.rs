use super::catalog::{disable, dword, manual, promoted_content, string};
use super::{Binding, Group::Privacy, Machine, Risk::*, Row, Target, Value};

const SENSOR: &str = r"HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Sensor\Permissions\{BFA794E4-F964-4FDB-90F6-51056BFE4B44}";
const DEVICE_LOCATION: &str =
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";
const USER_LOCATION: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";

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

fn task(path: &'static str) -> Binding {
    Binding::new(Target::Task(path), vec![Value::Number(0)])
}

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
    diagnostics(rows, machine);
    personalization(rows, machine);
    location_and_sensors(rows, machine);
    tracing(rows);
    device_privacy(rows, machine);
}

fn diagnostics(rows: &mut Vec<Row>, machine: &Machine) {
    let win10 = (10240..22000).contains(&machine.build);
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
}

fn personalization(rows: &mut Vec<Row>, machine: &Machine) {
    let win11 = machine.build >= 22000;
    let win10 = (10240..22000).contains(&machine.build);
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
}

fn location_and_sensors(rows: &mut Vec<Row>, machine: &Machine) {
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
}

fn tracing(rows: &mut Vec<Row>) {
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
}

fn device_privacy(rows: &mut Vec<Row>, machine: &Machine) {
    let win10 = (10240..22000).contains(&machine.build);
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
}
