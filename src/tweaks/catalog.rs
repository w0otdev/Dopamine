//! Windows setting references and redistribution details are in docs/THIRD_PARTY.md.
use super::{
    ai, customize, experience, gputweaks, networktweaks, performance, power, privacy, services,
};
use super::{
    Binding,
    Group::{Privacy, Services},
    Machine, Preset,
    Risk::Safe,
    Row, Target, Value,
};

const CONTENT: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
pub(super) const EDGE: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Edge";

pub(super) fn dword(path: &str, name: &str, value: u32) -> Binding {
    Binding::registry(path, name, vec![Value::Number(value)])
}

pub(super) fn string(path: &str, name: &str, value: &str) -> Binding {
    Binding::registry(path, name, vec![Value::Text(value.to_owned())])
}

pub(super) fn disable(name: &'static str) -> Binding {
    Binding::new(Target::Service(name), vec![Value::Text("disabled".into())])
}

pub(super) fn manual(name: &'static str) -> Binding {
    Binding::new(Target::Service(name), vec![Value::Text("demand".into())])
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
    )
    .preset(Preset::Quick)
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
    )
    .preset(Preset::Quick)
}

pub(super) fn rows(machine: &Machine) -> Vec<Row> {
    let mut rows = Vec::new();
    performance::append(&mut rows, machine);
    networktweaks::append(&mut rows, machine);
    privacy::append(&mut rows, machine);
    gputweaks::append(&mut rows, machine);
    power::append(&mut rows, machine);
    services::append(&mut rows, machine);
    experience::append(&mut rows, machine);
    ai::append(&mut rows, machine);
    customize::append(&mut rows, machine);
    rows
}
