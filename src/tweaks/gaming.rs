use super::customize::{numbers, preference, TOGGLE};
use super::{Binding, Group::Gaming, Row, Value};

const GAME: &str = r"HKCU\System\GameConfigStore";
const BAR: &str = r"HKCU\Software\Microsoft\GameBar";

pub(super) fn append(rows: &mut Vec<Row>) {
    rows.push(preference(
        Gaming,
        "Game Mode",
        "Prioritize gameplay when Windows detects a game.",
        TOGGLE,
        vec![
            numbers(BAR, "AllowAutoGameMode", &[0, 1], 1),
            numbers(BAR, "AutoGameModeEnabled", &[0, 1], 1),
        ],
    ));
    rows.push(preference(
        Gaming,
        "Game Bar",
        "Use the Xbox overlay, startup panel and controller shortcut.",
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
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
        TOGGLE,
        vec![
            numbers(GAME, "GameDVR_DXGIHonorFSEWindowsCompatible", &[1, 0], 1),
            numbers(GAME, "GameDVR_FSEBehavior", &[2, 0], 1),
            numbers(GAME, "GameDVR_FSEBehaviorMode", &[2, 0], 1),
            numbers(GAME, "GameDVR_HonorUserFSEBehaviorMode", &[1, 0], 1),
        ],
    ));
}
