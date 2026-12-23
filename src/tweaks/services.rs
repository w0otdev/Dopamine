use super::catalog::{disable, dword, manual, suggested_apps, EDGE};
use super::{
    Group::{Ai, Services},
    Machine, Preset,
    Risk::*,
    Row,
};

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
    let win11 = machine.build >= 22000;
    rows.push(suggested_apps());
    rows.push(
        Row::new(
            Services,
            "Disable Windows experience monitoring",
            "Stops Windows Health and Optimized Experiences monitoring after restart.",
            Safe,
            "Restart Windows",
            vec![disable("whesvc")],
        )
        .preset(Preset::Extended)
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(
        Row::new(
            Ai,
            "Disable the Windows AI components host",
            "Apps and Windows features using local AI components may stop working after restart.",
            Safe,
            "Restart Windows",
            vec![disable("WSAIFabricSvc")],
        )
        .preset(Preset::Extended)
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(Row::new(
        Services,
        "Disable AutoPlay hardware detection",
        "Quick optimization requires AutoPlay to be off. Device insertion notifications may stop.",
        Safe,
        "Restart Windows",
        vec![disable("ShellHWDetection")],
    ).preset(Preset::Extended));
    rows.push(Row::new(
        Services,
        "Disable the print spooler on PCs without printers",
        "Quick optimization skips installed printers, including PDF. Restore before adding a printer.",
        Safe,
        "Restart Windows",
        vec![disable("Spooler")],
    ).preset(Preset::Extended));
    rows.push(
        Row::new(
            Services,
            "Disable offline map access",
            "Apps will lose access to downloaded Windows maps after restart.",
            Safe,
            "Restart Windows",
            vec![disable("MapsBroker")],
        )
        .preset(Preset::Extended),
    );
    rows.push(Row::new(
        Services,
        "Disable cross-device experiences",
        "Nearby sharing and connections between Windows and other devices may stop working after restart.",
        Safe,
        "Restart Windows",
        vec![disable("CDPSvc")],
    ).preset(Preset::Extended));
    rows.push(Row::new(
        Services,
        "Disable automatic NTFS link tracking",
        "On non-domain PCs, links to moved NTFS files may stop resolving. Applies after restart.",
        Safe,
        "Restart Windows",
        vec![disable("TrkWks")],
    ).preset(Preset::Extended));
    rows.push(Row::new(
        Services,
        "Disable automatic diagnostic telemetry",
        "On non-domain PCs, reduce diagnostic reporting and connected experiences after restart.",
        Safe,
        "Restart Windows",
        vec![disable("DiagTrack")],
    ).preset(Preset::Extended));
    rows.push(Row::new(
        Services,
        "Disable fax, retail and kiosk services",
        "Covers Fax, Remote Registry, Retail Demo, AllJoyn, Shared PC, kiosk, dialog filtering and UE-V.",
        Safe,
        "Restart Windows",
        vec![
            disable("Fax"),
            disable("RemoteRegistry"),
            disable("RetailDemo"),
            disable("AJRouter"),
            disable("shpamsvc"),
            disable("AssignedAccessManagerSvc"),
            disable("DialogBlockingService"),
            disable("UevAgentService"),
        ],
    ).preset(Preset::Extended));
    rows.push(
        Row::new(
            Services,
            "Disable enterprise networking and virtual apps",
            "Disable App-V, TCP port sharing, routing, BranchCache and SNMP trap reception.",
            Safe,
            "Restart Windows",
            vec![
                disable("AppVClient"),
                disable("NetTcpPortSharing"),
                disable("RemoteAccess"),
                disable("PeerDistSvc"),
                disable("SNMPTRAP"),
            ],
        )
        .preset(Preset::Extended),
    );
    rows.push(Row::new(
        Services,
        "Disable legacy peer networking",
        "Disable peer name publication, resolution, identity and grouping used by older peer-to-peer apps.",
        Safe,
        "Restart Windows",
        vec![
            disable("PNRPAutoReg"),
            disable("PNRPsvc"),
            disable("p2psvc"),
            disable("p2pimsvc"),
        ],
    ).preset(Preset::Extended));
    rows.push(Row::new(
        Services,
        "Disable legacy installers and simulation tools",
        "Disable ActiveX installation, the legacy RPC Locator and Windows Perception Simulation.",
        Safe,
        "Restart Windows",
        vec![
            disable("AxInstSV"),
            disable("RpcLocator"),
            disable("perceptionsimulation"),
        ],
    ).preset(Preset::Extended));
    rows.push(Row::new(
        Services,
        "Set Offline Files to manual",
        "Start the Offline Files service on demand.",
        Moderate,
        "Restart Windows",
        vec![manual("CscService")],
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
        "Disable startup boost and background mode.",
        Safe,
        "Restart Windows",
        vec![
            dword(EDGE, "StartupBoostEnabled", 0),
            dword(EDGE, "BackgroundModeEnabled", 0),
        ],
    ));
    rows.push(Row::new(
        Services,
        "Set Edge updater services to manual",
        "Start Edge update services on demand. Automatic updates may be delayed.",
        Moderate,
        "Restart Windows",
        vec![manual("edgeupdate"), manual("edgeupdatem")],
    ));
}
