use super::system::{run, system_command, POWERSHELL};
use super::windows::{Location, Value};
use std::io;

// Only these optional services can be configured. New services, including
// hardware drivers and security software, are protected by default.
fn configurable_service(name: &str) -> bool {
    matches!(
        name,
        "AJRouter"
            | "AppVClient"
            | "AssignedAccessManagerSvc"
            | "AxInstSV"
            | "BTAGService"
            | "BthAvctpSvc"
            | "BthHFSrv"
            | "CDPSvc"
            | "CscService"
            | "DcpSvc"
            | "DiagTrack"
            | "DialogBlockingService"
            | "FDResPub"
            | "Fax"
            | "LanmanServer"
            | "MapsBroker"
            | "NetTcpPortSharing"
            | "PNRPAutoReg"
            | "PNRPsvc"
            | "PcaSvc"
            | "PeerDistSvc"
            | "PrintNotify"
            | "RemoteAccess"
            | "RemoteRegistry"
            | "RetailDemo"
            | "RpcLocator"
            | "SNMPTRAP"
            | "SSDPSRV"
            | "SensorDataService"
            | "SensorService"
            | "SensrSvc"
            | "SessionEnv"
            | "ShellHWDetection"
            | "Spooler"
            | "TermService"
            | "TrkWks"
            | "UevAgentService"
            | "UmRdpService"
            | "WMPNetworkSvc"
            | "WSAIFabricSvc"
            | "WSearch"
            | "WbioSrvc"
            | "WerSvc"
            | "XblAuthManager"
            | "XblGameSave"
            | "XboxGipSvc"
            | "XboxNetApiSvc"
            | "bthserv"
            | "diagnosticshub.standardcollector.service"
            | "edgeupdate"
            | "edgeupdatem"
            | "fdPHost"
            | "lfsvc"
            | "p2pimsvc"
            | "p2psvc"
            | "perceptionsimulation"
            | "shpamsvc"
            | "upnphost"
            | "wercplsupport"
            | "whesvc"
    )
}

pub(super) fn check_dependents(names: &[&str], quick: bool) -> io::Result<Vec<String>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mode = if quick { "quick" } else { "manual" };
    let output = run(system_command(POWERSHELL)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("services.ps1"),
        ])
        .env("DOPAMINE_TARGET", names.join(","))
        .env("DOPAMINE_VALUE", mode))?;
    Ok(output.lines().map(str::to_owned).collect())
}

pub(super) fn read(name: &str) -> io::Result<Option<Value>> {
    if !configurable_service(name) {
        return Ok(None);
    }
    let key = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{name}");
    let Some(Value::Number(start)) = Location::Registry(&key, "Start").read()? else {
        return Ok(None);
    };
    let mode = match start {
        2 if Location::Registry(&key, "DelayedAutoStart").read()? == Some(Value::Number(1)) => {
            "delayed-auto"
        }
        2 => "auto",
        3 => "demand",
        4 => "disabled",
        _ => return Err(io::Error::other("Unsupported service startup type.")),
    };
    Ok(Some(Value::Text(mode.into())))
}

pub(super) fn write(name: &str, value: &Value) -> io::Result<()> {
    if !configurable_service(name) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("Protected service: {name}"),
        ));
    }
    let Value::Text(mode) = value else {
        return Err(io::Error::other("Invalid startup type."));
    };
    if !matches!(
        mode.as_str(),
        "auto" | "delayed-auto" | "demand" | "disabled"
    ) {
        return Err(io::Error::other("Invalid startup type."));
    }
    run(system_command("sc.exe").args(["config", name, "start=", mode.as_str()]))?;
    Ok(())
}
