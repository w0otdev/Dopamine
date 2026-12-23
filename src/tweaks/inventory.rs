use super::networktweaks::Adapter;
use super::system::{devices, power, windows_dir};
use super::windows::{Location, Value};
use super::{catalog, legacy, privacy, Row};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CLASS: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Class";

#[derive(Default)]
pub(super) struct Machine {
    pub build: u32,
    pub ram_kb: u32,
    pub laptop: bool,
    pub integrity: Option<bool>,
    pub recall: bool,
    pub graphics: Vec<(String, String)>,
    pub adapters: Vec<Adapter>,
    pub hubs: HashMap<String, u32>,
    pub tasks: HashMap<String, u32>,
    pub errors: HashMap<String, String>,
}

impl Machine {
    pub fn scan(tasks: &[&str]) -> Self {
        let mut machine = Self::default();
        if let Ok(Some(Value::Text(build))) = Location::Registry(
            r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "CurrentBuildNumber",
        )
        .read()
        {
            machine.build = build.parse().unwrap_or_default();
        }
        machine.laptop = power().is_ok_and(|p| p.LidPresent != 0 || p.SystemBatteriesPresent != 0);
        let dir = windows_dir();
        machine.recall = dir.join(r"System32\CoreAISpeech").is_dir()
            || dir
                .join(r"SystemApps\MicrosoftWindows.Client.CoreAI_cw5n1h2txyewy")
                .is_dir();

        let output = match devices("scan", &tasks.join("|"), "") {
            Ok(output) => output,
            Err(error) => {
                for kind in ["gpu", "nic", "usb", "task", "integrity"] {
                    machine.errors.insert(kind.into(), error.to_string());
                }
                return machine;
            }
        };
        for line in output.lines() {
            let mut fields = line.splitn(3, '\t');
            let (Some(kind), Some(key), Some(value)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            match (kind, key) {
                ("os", "build") => machine.build = value.parse().unwrap_or(machine.build),
                ("os", "memory") => machine.ram_kb = value.parse().unwrap_or_default(),
                ("os", "integrity") => machine.integrity = Some(value == "1"),
                ("gpu", _) => {
                    let path = format!(r"{CLASS}\{value}");
                    if !machine.graphics.iter().any(|(_, p)| p == &path) {
                        machine.graphics.push((key.to_owned(), path));
                    }
                }
                ("nic", id)
                    if value.len() == 4 && value.bytes().all(|byte| byte.is_ascii_digit()) =>
                {
                    machine.adapters.push(Adapter {
                        path: format!(r"{CLASS}\{{4d36e972-e325-11ce-bfc1-08002be10318}}\{value}"),
                        id: id.to_owned(),
                    });
                }
                ("usb" | "task", _) if matches!(value, "0" | "1") => {
                    let map = if kind == "usb" {
                        &mut machine.hubs
                    } else {
                        &mut machine.tasks
                    };
                    map.insert(key.to_owned(), u32::from(value == "1"));
                }
                ("error", _) => {
                    machine.errors.insert(key.to_owned(), value.to_owned());
                }
                _ => {}
            }
        }
        machine
    }
}

/// Share the expensive Windows device inventory between nearby visits. The
/// worker holds the lock during discovery so a fast Back → Tweak PC cannot
/// spawn two concurrent PowerShell scans. UI code only clones the Arc.
#[derive(Clone, Default)]
pub struct DeviceCache {
    latest: Arc<Mutex<Option<(Instant, Arc<Machine>)>>>,
}

impl DeviceCache {
    fn machine(&self, refresh: bool) -> Arc<Machine> {
        let mut latest = self
            .latest
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if !refresh {
            if let Some((created, machine)) = &*latest {
                if created.elapsed() < Duration::from_secs(30) {
                    return Arc::clone(machine);
                }
            }
        }

        let machine = Arc::new(Machine::scan(privacy::TASKS));
        *latest = machine
            .errors
            .is_empty()
            .then(|| (Instant::now(), Arc::clone(&machine)));
        machine
    }

    pub fn load(&self, refresh: bool) -> Vec<Row> {
        let machine = self.machine(refresh);
        let mut rows = catalog::rows(&machine);
        // Always read live registry values, power settings and saved originals.
        for row in &mut rows {
            row.load(&machine);
        }
        rows.extend(legacy::backups(&machine));
        rows
    }
}
