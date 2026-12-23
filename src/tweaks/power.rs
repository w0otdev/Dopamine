use super::catalog::dword;
use super::system::PLAN;
use super::{Binding, Group::Power, Machine, Risk::*, Row, Target, Value};

const STANDBY: &str =
    r"HKLM\SOFTWARE\Policies\Microsoft\Power\PowerSettings\f15576e8-98b7-4186-b944-eafa664402d9";

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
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
}
