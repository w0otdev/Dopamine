use super::windows::{check, power_schemes, Location, Value};
use super::{networktweaks::Property, service_control, Machine};
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{ERROR_DIRECTORY, MAX_PATH};
use windows_sys::Win32::System::Power::{
    GetPwrCapabilities, PowerDeleteScheme, SYSTEM_POWER_CAPABILITIES,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub(super) const PLAN: u128 = 0x8ae61178_2c55_43f2_afb2_f83725823657;
pub(crate) const POWERSHELL: &str = r"WindowsPowerShell\v1.0\powershell.exe";

// Use the same OS path for the executable and its working directory, even
// when the parent process inherited a stale SystemRoot.
pub(crate) fn system_dir() -> &'static Path {
    static DIRECTORY: LazyLock<PathBuf> = LazyLock::new(|| {
        let mut buffer = [0; MAX_PATH as usize + 1];
        let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if len > 0 && len < buffer.len() {
            return PathBuf::from(OsString::from_wide(&buffer[..len]));
        }
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("System32")
    });
    &DIRECTORY
}

pub(crate) fn windows_dir() -> PathBuf {
    let mut root = system_dir().to_owned();
    root.pop();
    root
}

pub(crate) fn system_command(name: &str) -> Command {
    let directory = system_dir();
    let mut command = Command::new(directory.join(name));
    command
        .current_dir(directory)
        .creation_flags(CREATE_NO_WINDOW);
    command
}

pub(crate) fn run(command: &mut Command) -> io::Result<String> {
    // Only retry a failed spawn. A package command may already have removed
    // the app by the time we collect its output or its exit code.
    let started = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let child = match started {
        Err(error)
            if error.raw_os_error() == Some(ERROR_DIRECTORY as i32)
                && command.get_program() == system_dir().join(POWERSHELL) =>
        {
            let mut directory = system_dir().join(POWERSHELL);
            directory.pop();
            command.current_dir(directory).spawn()?
        }
        result => result?,
    };
    let output = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reason = if stderr.trim().is_empty() {
        stdout.as_str()
    } else {
        stderr.trim()
    };
    Err(io::Error::other(format!(
        "{} ({})",
        reason.lines().next().unwrap_or("Windows operation failed"),
        output.status
    )))
}

pub(super) fn devices(action: &str, target: &str, value: &str) -> io::Result<String> {
    run(system_command(POWERSHELL)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("devices.ps1"),
        ])
        .env("DOPAMINE_ACTION", action)
        .env("DOPAMINE_TARGET", target)
        .env("DOPAMINE_VALUE", value))
}

pub(super) fn power() -> io::Result<SYSTEM_POWER_CAPABILITIES> {
    let mut caps = unsafe { std::mem::zeroed() };
    if unsafe { GetPwrCapabilities(&mut caps) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(caps)
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum Target {
    Registry(String, String),
    Adapter(Property),
    Service(&'static str),
    Task(&'static str),
    Hub(String),
    Hibernate,
    PowerPlan,
}

impl Target {
    pub fn admin(&self) -> bool {
        !matches!(self, Self::Registry(key, _) if key.starts_with("HKCU\\"))
    }

    pub fn label(&self) -> String {
        match self {
            Self::Registry(key, name) => format!(r"{key}\{name}"),
            Self::Adapter(property) => format!(r"{}\{}", property.adapter.path, property.keyword),
            Self::Service(name) => format!("Service startup: {name}"),
            Self::Task(path) => format!("Scheduled task: {path}"),
            Self::Hub(id) => format!("USB power saving: {id}"),
            Self::Hibernate => "Hibernation file".into(),
            Self::PowerPlan => "Active power scheme".into(),
        }
    }

    pub fn error_message(&self, error: &io::Error) -> String {
        match self {
            Self::Registry(key, name) if !name.is_empty() => format!("{error} · {name}\n{key}"),
            Self::Adapter(property) => {
                format!("{error} · {}\n{}", property.keyword, property.adapter.path)
            }
            _ => format!("{error} · {}", self.label()),
        }
    }

    // None means this device/service is absent. A missing registry value is a
    // valid, restorable state, distinct from a target that does not exist.
    pub fn read(&self, machine: Option<&Machine>) -> io::Result<Option<Value>> {
        match self {
            Self::Registry(path, name) => Ok(Some(
                Location::Registry(path, name)
                    .read()?
                    .unwrap_or(Value::Absent),
            )),
            Self::Adapter(property) => property.read(),
            Self::Service(name) => service_control::read(name),
            Self::Hibernate => {
                let caps = power()?;
                let state = if caps.HiberFilePresent == 0 {
                    0
                } else if caps.HiberFileType == 1 {
                    1
                } else {
                    2
                };
                Ok(Some(Value::Number(state)))
            }
            Self::PowerPlan => Location::PowerPlan.read(),
            Self::Task(name) => {
                if let Some(machine) = machine {
                    if let Some(reason) = machine
                        .errors
                        .get(*name)
                        .or_else(|| machine.errors.get("task"))
                    {
                        return Err(io::Error::other(reason.clone()));
                    }
                    return Ok(machine.tasks.get(*name).copied().map(Value::Number));
                }
                device_value("task", name, "").map(Some)
            }
            Self::Hub(id) => {
                if let Some(machine) = machine {
                    return Ok(machine.hubs.get(id).copied().map(Value::Number));
                }
                device_value("usb", id, "").map(Some)
            }
        }
    }

    pub fn write(&self, value: &Value) -> io::Result<()> {
        match (self, value) {
            (Self::Registry(key, name), _) => {
                Location::Registry(key, name).write((*value != Value::Absent).then_some(value))?;
            }
            (Self::Adapter(property), value) => property.write(value)?,
            (Self::Service(name), value) => service_control::write(name, value)?,
            (Self::Hibernate, Value::Number(mode @ 0..=2)) => {
                run(system_command("powercfg.exe")
                    .args(["/hibernate", if *mode == 0 { "off" } else { "on" }]))?;
                if *mode > 0 {
                    run(system_command("powercfg.exe").args([
                        "/hibernate",
                        "/type",
                        if *mode == 1 { "reduced" } else { "full" },
                    ]))?;
                }
            }
            (Self::PowerPlan, Value::Plan(id)) => activate(*id)?,
            (Self::Task(name), Value::Number(n @ 0..=1)) => {
                if device_value("task", name, &n.to_string())? == *value {
                    return Ok(());
                }
                return Err(io::Error::other("Task state did not change."));
            }
            (Self::Hub(name), Value::Number(n @ 0..=1)) => {
                if device_value("usb", name, &n.to_string())? == *value {
                    return Ok(());
                }
                return Err(io::Error::other("Hub state did not change."));
            }
            _ => return Err(io::Error::other("Incompatible target value.")),
        }
        if self.read(None)?.as_ref() != Some(value) {
            return Err(io::Error::other("Windows did not retain the setting."));
        }
        Ok(())
    }
}

fn device_value(action: &str, target: &str, value: &str) -> io::Result<Value> {
    match devices(action, target, value)?.as_str() {
        "0" => Ok(Value::Number(0)),
        "1" => Ok(Value::Number(1)),
        _ => Err(io::Error::other("Could not verify device or task.")),
    }
}

fn activate(id: u128) -> io::Result<()> {
    let install = id == PLAN && !power_schemes()?.contains(&PLAN);
    if install {
        let path = std::env::temp_dir().join(format!("Dopamine-{}.pow", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(1)
            .open(&path)?;
        let written = file.write_all(include_bytes!(
            "../../assets/optimizerDuck/optimizerDuck.pow"
        ));
        drop(file);
        let result = written.and_then(|()| {
            let _guard = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&path)?;
            if std::fs::read(&path)?.as_slice()
                != include_bytes!("../../assets/optimizerDuck/optimizerDuck.pow")
            {
                return Err(io::Error::other("Power scheme data changed before import."));
            }
            run(system_command("powercfg.exe")
                .arg("/import")
                .arg(&path)
                .arg("8ae61178-2c55-43f2-afb2-f83725823657"))
        });
        let _ = std::fs::remove_file(path);
        result?;
    }
    if let Err(error) = Location::PowerPlan.write(Some(&Value::Plan(id))) {
        if install {
            check(unsafe { PowerDeleteScheme(std::ptr::null_mut(), &GUID::from_u128(id)) })?;
        }
        return Err(error);
    }
    Ok(())
}
