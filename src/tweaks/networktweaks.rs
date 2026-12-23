//! Only standardized NDIS properties already exposed by a physical adapter are eligible.
use super::catalog::dword;
use super::customize::{numbers, preference, TOGGLE};
use super::windows::Location;
use super::{
    Binding,
    Group::{Performance, Privacy, System},
    Machine, Preset,
    Risk::*,
    Row, Target, Value,
};
mod adapter;
pub(super) use adapter::{Adapter, Property};

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
    adapter_settings(rows, machine);
    transfer_settings(rows, machine);
}

fn adapter_settings(rows: &mut Vec<Row>, machine: &Machine) {
    let offloads_enabled = matches!(
        Location::Registry(
            r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters",
            "DisableTaskOffload"
        )
        .read(),
        Ok(None | Some(Value::Number(0)))
    );
    let mut add =
        |title: &str, detail: &'static str, keywords: &[&'static str], desired: u32, risk| {
            let mut bindings = Vec::new();
            let mut automatic = risk == Safe && (offloads_enabled || keywords == ["*RSS"]);
            for adapter in &machine.adapters {
                for &keyword in keywords {
                    let property = Property {
                        adapter: adapter.clone(),
                        keyword,
                        desired,
                    };
                    // Only include existing, typed switches. The binding rechecks the
                    // device and its current value before saving or restoring it.
                    let Ok(Some(current)) = property.read() else {
                        continue;
                    };
                    automatic = automatic && property.recommended();
                    let desired_value = property.desired_value(&current);
                    bindings.push(Binding::new(Target::Adapter(property), vec![desired_value]));
                }
            }
            let mut row = Row::new(
                Performance,
                title,
                detail,
                if automatic { Safe } else { Moderate },
                "Restart Windows",
                bindings,
            );
            row = row.preset(if automatic {
                Preset::Quick
            } else {
                Preset::Manual
            });
            if let Some(error) = machine.errors.get("nic") {
                row.blocked = Some(error.clone());
            }
            rows.push(row);
        };

    add(
        "Network · Enable receive side scaling",
        "Spread receive processing across CPU cores on supported adapters.",
        &["*RSS"],
        1,
        Safe,
    );
    add(
        "Network · IPv4 checksum offload",
        "Let the adapter compute and verify IPv4 header checksums.",
        &["*IPChecksumOffloadIPv4"],
        3,
        Safe,
    );
    add(
        "Network · TCP checksum offload",
        "Use hardware checksums when sending and receiving TCP traffic over IPv4 or IPv6.",
        &["*TCPChecksumOffloadIPv4", "*TCPChecksumOffloadIPv6"],
        3,
        Safe,
    );
    add(
        "Network · UDP checksum offload",
        "Use hardware checksums when sending and receiving UDP traffic over IPv4 or IPv6.",
        &["*UDPChecksumOffloadIPv4", "*UDPChecksumOffloadIPv6"],
        3,
        Safe,
    );
    add(
        "Network · Combined TCP and UDP checksum offload",
        "Enable send and receive checksums on adapters with a combined TCP and UDP switch.",
        &["*TCPUDPChecksumOffloadIPv4", "*TCPUDPChecksumOffloadIPv6"],
        3,
        Safe,
    );
    add(
        "Network · Large send offload v2",
        "Let the adapter split TCP sends into packets. Throughput depends on the driver.",
        &["*LsoV2IPv4", "*LsoV2IPv6"],
        1,
        Safe,
    );
    if machine.build >= 19041 {
        add(
            "Network · UDP segmentation offload",
            "Let the adapter split large UDP datagrams to reduce CPU work.",
            &["*UsoIPv4", "*UsoIPv6"],
            1,
            Safe,
        );
    }
    add(
        "Network · Receive segment coalescing",
        "Combine incoming TCP segments to reduce CPU work. May increase latency.",
        &["*RscIPv4", "*RscIPv6"],
        1,
        Moderate,
    );
    add(
        "Network · Disable interrupt moderation",
        "Process packets sooner on supported adapters. May increase CPU usage and reduce throughput.",
        &["*InterruptModeration"], 0, Moderate,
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
                .map(|adapter| dword(&adapter.path, "PnPCapabilities", 24))
                .collect(),
        )
        .requires(
            !machine.adapters.is_empty(),
            "No physical network adapter found.",
        ),
    );
}

fn transfer_settings(rows: &mut Vec<Row>, machine: &Machine) {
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
    let supported_edition = matches!(
        Location::Registry(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "EditionID").read(),
        Ok(Some(Value::Text(edition))) if ["Professional", "Enterprise", "Education", "IoTEnterprise"]
            .iter().any(|prefix| edition.starts_with(*prefix))
    );
    for (name, title, detail) in [
        (
            "DOPercentageMaxBackgroundBandwidth",
            "Network · Background update bandwidth",
            "Limit background Delivery Optimization downloads to a share of available bandwidth. LAN peers are exempt.",
        ),
        (
            "DOPercentageMaxForegroundBandwidth",
            "Network · Foreground update bandwidth",
            "Limit Delivery Optimization downloads you start, including Store apps and Windows updates. LAN peers are exempt.",
        ),
    ] {
        let mut bandwidth = Row::new(
            Performance, title, detail, Preference, "",
            vec![numbers(
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization",
                name, &[0, 10, 25, 50, 75], 0,
            )],
        );
        bandwidth.options = &["Automatic", "10%", "25%", "50%", "75%"];
    rows.push(bandwidth.requires(
        machine.build >= 17134 && supported_edition,
        "Requires Windows 10 1803 or later, Pro, Enterprise or Education.",
    ));
    }
}

pub(super) fn name_resolution(rows: &mut Vec<Row>) {
    rows.push(preference(
        System,
        "Disable smart name resolution",
        "Restrict parallel name lookups across network interfaces.",
        TOGGLE,
        vec![numbers(
            r"HKLM\SOFTWARE\Policies\Microsoft\Windows NT\DNSClient",
            "DisableSmartNameResolution",
            &[0, 1],
            0,
        )],
    ));
}
