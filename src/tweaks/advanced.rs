use super::windows::{active_scheme, check, guid_id, power_schemes, ChangeGuard, Location, Value};
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::core::GUID;
use windows_sys::Win32::System::Power::{
    PowerReadACValueIndex, PowerReadDCValueIndex, PowerReadFriendlyName, PowerWriteACValueIndex,
    PowerWriteDCValueIndex,
};
use windows_sys::Win32::System::SystemServices::{
    GUID_PCIEXPRESS_ASPM_POLICY, GUID_PCIEXPRESS_SETTINGS_SUBGROUP,
    GUID_PROCESSOR_CORE_PARKING_MAX_CORES, GUID_PROCESSOR_CORE_PARKING_MIN_CORES,
    GUID_PROCESSOR_LATENCY_HINT_MIN_UNPARK, GUID_PROCESSOR_PERF_BOOST_MODE,
    GUID_PROCESSOR_PERF_ENERGY_PERFORMANCE_PREFERENCE, GUID_PROCESSOR_PERF_LATENCY_HINT_PERF,
    GUID_PROCESSOR_SETTINGS_SUBGROUP, GUID_PROCESSOR_THROTTLE_MAXIMUM,
    GUID_PROCESSOR_THROTTLE_MINIMUM, GUID_SYSTEM_COOLING_POLICY,
};

pub struct Plan {
    pub name: String,
    pub active: bool,
    pub id: u128,
}

pub fn plans() -> io::Result<Vec<Plan>> {
    let current = active_scheme()?;
    let mut plans = Vec::new();
    for id in power_schemes()? {
        let mut name = [0u16; 512];
        let mut bytes = std::mem::size_of_val(&name) as u32;
        let code = unsafe {
            PowerReadFriendlyName(
                null_mut(),
                &GUID::from_u128(id),
                null(),
                null(),
                name.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        let length = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let name = if code == 0 && length > 0 {
            String::from_utf16_lossy(&name[..length])
        } else {
            format!("Plan {:08x}", id >> 96)
        };
        plans.push(Plan {
            id,
            name,
            active: id == current,
        });
    }
    if !plans.iter().any(|plan| plan.active) {
        return Err(io::Error::other(
            "Could not find the active power plan. Refresh and retry.",
        ));
    }
    plans.sort_by_key(|plan| !plan.active);
    Ok(plans)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    PluggedIn,
    Battery,
}

#[derive(Clone, Copy)]
pub struct Setting {
    pub label: &'static str,
    pub detail: &'static str,
    pub choices: &'static [&'static str],
    subgroup: GUID,
    id: GUID,
}

impl Setting {
    pub fn display(self, index: u32) -> String {
        match self.choices.get(index as usize) {
            Some(label) => (*label).to_owned(),
            None => format!("{index}%"),
        }
    }

    fn accepts(self, value: u32) -> bool {
        if self.choices.is_empty() {
            value <= 100
        } else {
            (value as usize) < self.choices.len()
        }
    }
}

const fn processor(id: GUID, label: &'static str, detail: &'static str) -> Setting {
    Setting {
        id,
        subgroup: GUID_PROCESSOR_SETTINGS_SUBGROUP,
        label,
        detail,
        choices: &[],
    }
}

const CPU: [Setting; 4] = [
    processor(
        GUID_PROCESSOR_THROTTLE_MINIMUM,
        "Minimum CPU state",
        "A higher floor keeps clocks up and increases idle power.",
    ),
    processor(
        GUID_PROCESSOR_THROTTLE_MAXIMUM,
        "Maximum CPU state",
        "A lower ceiling can reduce heat and peak performance.",
    ),
    Setting {
        choices: &[
            "Disabled",
            "Enabled",
            "Aggressive",
            "Efficient enabled",
            "Efficient aggressive",
            "Aggressive at guaranteed",
            "Efficient aggressive at guaranteed",
        ],
        ..processor(
            GUID_PROCESSOR_PERF_BOOST_MODE,
            "CPU boost mode",
            "Controls how readily the processor boosts above base speed.",
        )
    },
    processor(
        GUID_PROCESSOR_PERF_ENERGY_PERFORMANCE_PREFERENCE,
        "Energy performance preference",
        "Lower values favor speed. Higher values favor efficiency.",
    ),
];

const CORES: [Setting; 4] = [
    processor(
        GUID_PROCESSOR_CORE_PARKING_MIN_CORES,
        "Minimum unparked cores",
        "At 100%, Windows keeps all cores in this class available.",
    ),
    processor(
        GUID_PROCESSOR_CORE_PARKING_MAX_CORES,
        "Maximum unparked cores",
        "Limits how many cores Windows can bring online under load.",
    ),
    processor(
        GUID_PROCESSOR_PERF_LATENCY_HINT_PERF,
        "Latency hint · CPU state",
        "CPU performance requested during latency-sensitive work.",
    ),
    processor(
        GUID_PROCESSOR_LATENCY_HINT_MIN_UNPARK,
        "Latency hint · unparked cores",
        "Core availability requested when Windows receives a hint.",
    ),
];

// USB and Wi-Fi powercfg GUIDs are not in windows-sys 0.59 SystemServices.
const DEVICES: [Setting; 4] = [
    Setting {
        choices: &["Passive", "Active"],
        ..processor(
            GUID_SYSTEM_COOLING_POLICY,
            "System cooling policy",
            "Active cooling favors fan speed before slowing the CPU.",
        )
    },
    Setting {
        subgroup: GUID_PCIEXPRESS_SETTINGS_SUBGROUP,
        id: GUID_PCIEXPRESS_ASPM_POLICY,
        label: "PCI Express link state",
        detail: "Lower savings reduce link wake delays and use more power.",
        choices: &["Off", "Moderate savings", "Maximum savings"],
    },
    Setting {
        subgroup: GUID::from_u128(0x2a737441_1930_4402_8d77_b2bebba308a3),
        id: GUID::from_u128(0x48e6b7a6_50f5_4782_a5d4_53bb8f07e226),
        label: "USB selective suspend",
        detail: "Allow Windows to put idle USB devices to sleep.",
        choices: &["Disabled", "Enabled"],
    },
    Setting {
        subgroup: GUID::from_u128(0x19cbb8fa_5279_450e_9fac_8a3d5fedd0c1),
        id: GUID::from_u128(0x12bbebe6_58d6_4636_95bb_3217ef867c1a),
        label: "Wi-Fi power mode",
        detail: "Maximum performance reduces adapter power saving.",
        choices: &[
            "Maximum performance",
            "Low savings",
            "Medium savings",
            "Maximum savings",
        ],
    },
];

#[derive(Clone, Copy)]
struct Target {
    plan: u128,
    source: Source,
}

impl Target {
    fn read(self, setting: Setting) -> io::Result<u32> {
        let read = match self.source {
            Source::PluggedIn => PowerReadACValueIndex,
            Source::Battery => PowerReadDCValueIndex,
        };
        let mut index = 0;
        check(unsafe {
            read(
                null_mut(),
                &GUID::from_u128(self.plan),
                &setting.subgroup,
                &setting.id,
                &mut index,
            )
        })?;
        if !setting.accepts(index) {
            return Err(io::Error::other(
                "This plan uses an unsupported setting value.",
            ));
        }
        Ok(index)
    }

    fn write(self, setting: Setting, value: u32) -> io::Result<()> {
        let write = match self.source {
            Source::PluggedIn => PowerWriteACValueIndex,
            Source::Battery => PowerWriteDCValueIndex,
        };
        check(unsafe {
            write(
                null_mut(),
                &GUID::from_u128(self.plan),
                &setting.subgroup,
                &setting.id,
                value,
            )
        })?;
        if self.read(setting)? != value {
            return Err(io::Error::other(
                "Windows did not keep the requested value.",
            ));
        }
        Ok(())
    }

    fn backup_name(self, setting: Setting) -> String {
        let source = match self.source {
            Source::PluggedIn => "AC",
            Source::Battery => "DC",
        };
        format!("{:032x}-{source}-{:032x}", self.plan, guid_id(setting.id))
    }
}

const BACKUPS: &str = r"Software\Dopamine\TweakPC\Power";

#[derive(Clone)]
pub struct Values {
    pub original: u32,
    pub current: u32,
    pub draft: u32,
    backup: Option<Value>,
}

impl Values {
    fn load(target: Target, setting: Setting) -> io::Result<Self> {
        let current = target.read(setting)?;
        let name = target.backup_name(setting);
        let backup = Location::Registry(BACKUPS, &name).read()?;
        let original = match &backup {
            None => current,
            Some(Value::Text(record)) => {
                // A pending record recognizes either side of an interrupted write.
                let values = record
                    .split(',')
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(io::Error::other)?;
                if !(2..=3).contains(&values.len()) || !values.iter().all(|&v| setting.accepts(v)) {
                    return Err(io::Error::other("Invalid restore record."));
                }
                if values[1..].contains(&current) {
                    values[0]
                } else {
                    current
                }
            }
            _ => return Err(io::Error::other("Invalid restore record.")),
        };
        Ok(Self {
            original,
            current,
            draft: current,
            backup,
        })
    }

    pub fn changed(&self) -> bool {
        self.current != self.draft
    }
}

#[derive(Clone)]
pub struct Row {
    pub setting: Setting,
    pub values: Result<Values, String>,
}

#[derive(Clone)]
pub struct Group {
    pub label: &'static str,
    pub rows: [Row; 4],
    // The first two sliders in the CPU and core groups form a lower/upper bound.
    paired: bool,
}

impl Group {
    pub fn changed(&self) -> bool {
        self.rows
            .iter()
            .any(|row| row.values.as_ref().is_ok_and(Values::changed))
    }

    pub fn validate(&self) -> io::Result<()> {
        if !self.bounds_changed() {
            return Ok(());
        }
        let [low, high, ..] = &self.rows;
        let (Ok(low), Ok(high)) = (&low.values, &high.values) else {
            return Err(io::Error::other("Both bounds must be available."));
        };
        if low.draft > high.draft {
            return Err(io::Error::other(format!(
                "{} minimum exceeds maximum.",
                self.label
            )));
        }
        Ok(())
    }

    fn bounds_changed(&self) -> bool {
        self.paired
            && self.rows[..2]
                .iter()
                .any(|row| row.values.as_ref().is_ok_and(Values::changed))
    }
}

#[derive(Clone)]
pub struct Profile {
    target: Target,
    active: bool,
    pub groups: [Group; 3],
}

impl Profile {
    pub fn load(plan: &Plan, source: Source) -> Self {
        let target = Target {
            plan: plan.id,
            source,
        };
        let groups = [
            ("Processor", CPU, true),
            ("Cores & latency", CORES, true),
            ("Devices", DEVICES, false),
        ]
        .map(|(label, settings, paired)| Group {
            label,
            paired,
            rows: settings.map(|setting| Row {
                setting,
                values: Values::load(target, setting).map_err(|e| e.to_string()),
            }),
        });
        Self {
            target,
            active: plan.active,
            groups,
        }
    }

    pub fn values(&self) -> impl Iterator<Item = &Values> {
        self.groups
            .iter()
            .flat_map(|g| &g.rows)
            .filter_map(|r| r.values.as_ref().ok())
    }

    pub fn restore(&mut self) {
        for row in self.groups.iter_mut().flat_map(|g| &mut g.rows) {
            if let Ok(values) = &mut row.values {
                values.draft = values.original;
            }
        }
    }

    fn check_plan(&self) -> io::Result<()> {
        if (active_scheme()? == self.target.plan) != self.active {
            return Err(io::Error::other(
                "The active plan changed. Refresh before applying.",
            ));
        }
        Ok(())
    }

    fn activate_if_current(&self) -> io::Result<()> {
        self.check_plan()?;
        if self.active {
            Location::PowerPlan.write(Some(&Value::Plan(self.target.plan)))?;
        }
        Ok(())
    }

    pub fn apply(&self) -> io::Result<()> {
        let _guard = ChangeGuard::acquire()?;
        self.check_plan()?;
        let mut changes = Vec::new();
        for group in &self.groups {
            group.validate()?;
            let check_bounds = group.bounds_changed();
            for (index, row) in group.rows.iter().enumerate() {
                let Ok(values) = &row.values else { continue };
                if !values.changed() && !(index < 2 && check_bounds) {
                    continue;
                }
                let live = Values::load(self.target, row.setting)?;
                if live.current != values.current || live.backup != values.backup {
                    return Err(io::Error::other(format!(
                        "{} changed outside Dopamine. Refresh first.",
                        row.setting.label
                    )));
                }
                if !values.changed() {
                    continue;
                }
                if !row.setting.accepts(values.draft) {
                    return Err(io::Error::other("Value outside the supported range."));
                }
                changes.push(Edit {
                    target: self.target,
                    setting: row.setting,
                    values,
                });
            }
        }
        if changes.is_empty() {
            return Ok(());
        }
        // Raise ceilings before floors, and lower floors before ceilings.
        changes.sort_by_key(|edit| {
            let upper = guid_id(edit.setting.id) == guid_id(GUID_PROCESSOR_THROTTLE_MAXIMUM)
                || guid_id(edit.setting.id) == guid_id(GUID_PROCESSOR_CORE_PARKING_MAX_CORES);
            !(upper && edit.values.draft > edit.values.current)
        });
        let mut attempted = 0;
        let result = changes
            .iter()
            .try_for_each(|edit| {
                attempted += 1;
                edit.write()
                    .map_err(|err| io::Error::other(format!("{} — {err}", edit.setting.label)))
            })
            .and_then(|_| self.activate_if_current());
        if let Err(err) = result {
            let mut complete = true;
            for edit in changes[..attempted].iter().rev() {
                complete &= edit.rollback().is_ok();
            }
            if self.active {
                complete &= self.activate_if_current().is_ok();
            }
            if !complete {
                return Err(io::Error::other(format!(
                    "Rollback incomplete. Review current values. {err}"
                )));
            }
            return Err(err);
        }
        // Finish every record even if one backup could not be finalized.
        changes
            .iter()
            .fold(Ok(()), |result, edit| result.and(edit.finish()))
    }
}

struct Edit<'a> {
    target: Target,
    setting: Setting,
    values: &'a Values,
}

impl Edit<'_> {
    fn write(&self) -> io::Result<()> {
        let name = self.target.backup_name(self.setting);
        let backup = Location::Registry(BACKUPS, &name);
        let v = self.values;
        let pending = Value::Text(format!("{},{},{}", v.original, v.current, v.draft));
        backup.write(Some(&pending))?;
        if backup.read()?.as_ref() != Some(&pending) {
            return Err(io::Error::other("Could not verify the restore record."));
        }
        self.target.write(self.setting, v.draft)
    }

    fn rollback(&self) -> io::Result<()> {
        let v = self.values;
        let current = self.target.read(self.setting)?;
        if current == v.draft {
            self.target.write(self.setting, v.current)?;
        } else if current != v.current {
            return Err(io::Error::other("Setting changed during rollback."));
        }
        let name = self.target.backup_name(self.setting);
        Location::Registry(BACKUPS, &name).write(v.backup.as_ref())
    }

    fn finish(&self) -> io::Result<()> {
        let name = self.target.backup_name(self.setting);
        let v = self.values;
        let record =
            (v.original != v.draft).then(|| Value::Text(format!("{},{}", v.original, v.draft)));
        Location::Registry(BACKUPS, &name)
            .write(record.as_ref())
            .map_err(|err| {
                io::Error::other(format!("Plan saved. Restore record cleanup failed. {err}"))
            })
    }
}
