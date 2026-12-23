use super::catalog::dword;
use super::customize::{numbers, preference, TOGGLE};
use super::{
    Binding,
    Group::{Gaming, Graphics},
    Machine,
    Risk::{High, Moderate},
    Row, Value,
};

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
    let mut add =
        |vendor: &str, title: &str, detail: &'static str, risk, settings: &[(&str, u32)]| {
            let mut bindings = Vec::new();
            for (id, path) in &machine.graphics {
                if id == vendor {
                    bindings.extend(
                        settings
                            .iter()
                            .map(|(name, value)| dword(path, name, *value)),
                    );
                }
            }
            let supported = !bindings.is_empty();
            let reason = machine
                .errors
                .get("gpu")
                .map_or("No matching graphics adapter.", String::as_str);
            rows.push(
                Row::new(Graphics, title, detail, risk, "Restart Windows", bindings)
                    .requires(supported, reason),
            );
        };

    add(
        "1002",
        "AMD · Disable ULPS",
        "Keep secondary GPUs awake. Idle power use may increase.",
        Moderate,
        &[("EnableULPS", 0)],
    );
    add(
        "1002",
        "AMD · Disable power gating",
        "Keep GPU blocks powered. Higher heat and idle consumption are possible.",
        High,
        &[
            ("DisablePowerGating", 1),
            ("PP_GPUPowerDownEnabled", 0),
            ("DisableDynamicPstate", 1),
        ],
    );
    add(
        "1002",
        "AMD · Disable video clock gating",
        "Keep video encode and decode clocks active.",
        Moderate,
        &[
            ("DisableVCEPowerGating", 1),
            ("DisableVceClockGating", 1),
            ("EnableUvdClockGating", 0),
            ("EnableVceSwClockGating", 0),
        ],
    );
    add(
        "1002",
        "AMD · Disable PCIe ASPM",
        "Prevent the graphics link from entering low-power states.",
        Moderate,
        &[("EnableAspmL0s", 0), ("EnableAspmL1", 0)],
    );
    add(
        "10DE",
        "NVIDIA · Disable dynamic P-states",
        "Keep performance states steady. Can increase heat and power draw.",
        High,
        &[("DisableDynamicPstate", 1)],
    );
    add(
        "10DE",
        "NVIDIA · Disable async P-states",
        "Restrict asynchronous performance state changes.",
        Moderate,
        &[("DisableASyncPstates", 1)],
    );
    add(
        "8086",
        "Intel · Disable async flips",
        "Change the first display's presentation timing. May cause tearing.",
        Moderate,
        &[("Display1_DisableAsyncFlips", 1)],
    );
    add(
        "8086",
        "Intel · Disable adaptive VSync",
        "Disable adaptive synchronization. May cause tearing.",
        Moderate,
        &[("AdaptiveVsyncEnable", 0)],
    );
}

pub(super) fn preferences(rows: &mut Vec<Row>, machine: &Machine) {
    rows.push(preference(
        Gaming,
        "Hardware GPU scheduling",
        "Let a supported GPU schedule its own work.",
        TOGGLE,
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
        TOGGLE,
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
}
