pub mod advanced;
mod ai;
mod batch;
mod catalog;
mod customize;
pub mod debloat;
mod experience;
mod gaming;
mod gputweaks;
mod inventory;
mod legacy;
mod networktweaks;
mod performance;
mod power;
mod presets;
mod privacy;
mod restore;
mod service_control;
mod services;
mod system;
mod windows;

pub use batch::Batch;
pub use inventory::DeviceCache;
use inventory::Machine;
pub use presets::{suggested_indices, suggestion_action};
use restore::{Backup, Edit};
use std::io;
use system::Target;
pub(crate) use system::{run as run_system, system_command, system_dir, windows_dir, POWERSHELL};
pub(crate) use windows::ChangeGuard;
use windows::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Performance,
    Privacy,
    Graphics,
    Power,
    Services,
    Experience,
    Ai,
    Desktop,
    Preferences,
    Gaming,
    System,
    Legacy,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Performance => "Performance",
            Self::Privacy => "Privacy",
            Self::Graphics => "Graphics",
            Self::Power => "Power",
            Self::Services => "Services",
            Self::Experience => "Experience",
            Self::Ai => "AI features",
            Self::Desktop => "Desktop",
            Self::Preferences => "Preferences",
            Self::Gaming => "Gaming",
            Self::System => "System",
            Self::Legacy => "Legacy backups",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    Safe,
    Moderate,
    High,
    Preference,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Set(usize),
    Undo,
}

struct Binding {
    target: Target,
    choices: Vec<Value>,
    default: Option<usize>,
    secondary: bool,
    current: Value,
    backup: Option<Backup>,
}

impl Binding {
    fn new(target: Target, choices: Vec<Value>) -> Self {
        Self {
            target,
            choices,
            default: None,
            secondary: false,
            current: Value::Absent,
            backup: None,
        }
    }

    fn registry(path: &str, name: &str, choices: Vec<Value>) -> Self {
        Self::new(Target::Registry(path.into(), name.into()), choices)
    }

    fn default_at(mut self, index: usize) -> Self {
        self.default = Some(index);
        self
    }

    fn secondary(mut self) -> Self {
        self.secondary = true;
        self
    }

    fn observe(&mut self, machine: &Machine) -> io::Result<bool> {
        let Some(value) = self.target.read(Some(machine))? else {
            return Ok(false);
        };
        self.current = value;
        self.backup = Backup::read(&self.target, &self.current)?;
        // A manual startup choice must never enable a user-disabled service.
        if matches!(self.target, Target::Service(_))
            && self.current == Value::Text("disabled".into())
        {
            self.choices[0] = self.current.clone();
        }
        if let Target::Registry(_, name) = &self.target {
            if name == "InitialKeyboardIndicators" {
                let flags = match &self.current {
                    Value::Absent => 0,
                    Value::Text(s) => s.parse::<u64>().map_err(io::Error::other)?,
                    Value::Number(n) => *n as u64,
                    _ => return Err(io::Error::other("Cannot read Num Lock flags.")),
                };
                self.choices = vec![
                    Value::Text((flags & !2).to_string()),
                    Value::Text((flags | 2).to_string()),
                ];
                self.default = Some(usize::from(flags & 2 != 0));
            }
            if name == "SvcHostSplitThresholdInKB"
                && matches!(self.current, Value::Number(v) if v >= machine.ram_kb)
            {
                self.choices[0] = self.current.clone();
            }
        }
        Ok(true)
    }

    fn active(&self) -> Option<usize> {
        if let Target::Registry(_, name) = &self.target {
            if name == "OverlayTestMode" && self.current == Value::Number(0) {
                return Some(1);
            }
            if name == "InitialKeyboardIndicators" {
                return self.default;
            }
        }
        if self.current == Value::Absent && self.default.is_some() {
            return self.default;
        }
        self.choices.iter().position(|v| v == &self.current)
    }

    fn edit(&self, pick: Pick) -> Option<Edit> {
        let desired = match (pick, &self.backup, &self.target) {
            (Pick::Undo, Some(backup), _) => backup.original.clone(),
            // Set outside Dopamine, so no saved original: fall back to the Windows
            // default (value removed / task enabled). The edit itself saves a backup.
            (Pick::Undo, None, Target::Registry(path, _)) if !is_policy(path) => Value::Absent,
            (Pick::Undo, None, Target::Task(_)) => Value::Number(1),
            (Pick::Undo, None, _) => return None,
            (Pick::Set(index), ..) => self.choices.get(index)?.clone(),
        };
        if desired == self.current {
            return None;
        }
        Some(Edit::new(
            self.target.clone(),
            self.current.clone(),
            desired,
            self.backup.clone(),
        ))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Preset {
    Quick,
    Extended,
    Manual,
}

pub struct Row {
    preset: Preset,
    pub group: Group,
    pub title: String,
    pub detail: &'static str,
    pub risk: Risk,
    pub restart: &'static str,
    pub options: &'static [&'static str],
    pub blocked: Option<String>,
    pub selected: Option<Pick>,
    bindings: Vec<Binding>,
}

impl Row {
    fn new(
        group: Group,
        title: &str,
        detail: &'static str,
        risk: Risk,
        restart: &'static str,
        bindings: Vec<Binding>,
    ) -> Self {
        // Decide before discovery removes absent services from mixed rows.
        let preset = if bindings
            .iter()
            .any(|b| matches!(b.target, Target::Service(_)))
        {
            Preset::Manual
        } else {
            Preset::Extended
        };
        Self {
            group,
            preset,
            title: title.into(),
            detail,
            risk,
            restart,
            options: &["Apply"],
            blocked: None,
            selected: None,
            bindings,
        }
    }

    fn preset(mut self, preset: Preset) -> Self {
        self.preset = preset;
        self
    }

    fn requires(mut self, supported: bool, reason: &str) -> Self {
        if !supported {
            self.blocked = Some(reason.into());
        }
        self
    }

    fn load(&mut self, machine: &Machine) {
        if self.blocked.is_some() {
            return;
        }
        self.bindings
            .retain_mut(|binding| match binding.observe(machine) {
                Ok(present) => present,
                Err(error) => {
                    self.blocked = Some(binding.target.error_message(&error));
                    false
                }
            });
        if self.bindings.is_empty() && self.blocked.is_none() {
            self.blocked = Some("This feature or device is not installed.".into());
        }
    }

    pub fn active(&self) -> Option<usize> {
        if self.blocked.is_some() {
            return None;
        }
        let mut main = self.bindings.iter().filter(|binding| !binding.secondary);
        let first = main.next()?.active()?;
        main.all(|binding| binding.active() == Some(first))
            .then_some(first)
    }

    pub fn restorable(&self) -> bool {
        self.blocked.is_none() && self.bindings.iter().any(|binding| binding.backup.is_some())
    }

    /// Can be switched back off: every target has a saved original or a known Windows default.
    pub fn revertible(&self) -> bool {
        self.blocked.is_none()
            && self.bindings.iter().all(|binding| {
                binding.backup.is_some()
                    || matches!(&binding.target, Target::Registry(path, _) if !is_policy(path))
                    || matches!(binding.target, Target::Task(_))
            })
    }

    pub fn admin(&self) -> bool {
        self.bindings.iter().any(|binding| binding.target.admin())
    }

    fn edits(&self, pick: Pick) -> impl Iterator<Item = Edit> + '_ {
        // A partially changed row can contain values originally set by the
        // user. Restore only recorded values when a backup exists.
        let saved_only = pick == Pick::Undo && self.restorable();
        self.bindings
            .iter()
            .filter(move |binding| !saved_only || binding.backup.is_some())
            .filter_map(move |binding| binding.edit(pick))
    }

    pub fn details(&self) -> String {
        use std::fmt::Write;
        let mut text = format!("{}\n{}", self.title, self.detail);
        if !self.restart.is_empty() {
            let _ = write!(text, "\nRequires: {}", self.restart);
        }
        if let Some(reason) = &self.blocked {
            let _ = write!(text, "\n{reason}");
            return text;
        }
        let default_pick = (self.options.len() == 1).then_some(Pick::Set(0));
        let saved_only = self.selected == Some(Pick::Undo) && self.restorable();
        for item in &self.bindings {
            let _ = write!(
                text,
                "\n{}  ·  {}",
                item.target.label(),
                item.current.display()
            );
            if saved_only && item.backup.is_none() {
                continue;
            }
            let pick = self.selected.or(default_pick);
            if let Some(edit) = pick.and_then(|pick| item.edit(pick)) {
                let _ = write!(text, " → {}", edit.desired.display());
            }
        }
        text
    }
}

/// A policy value Dopamine did not write may come from Group Policy or an IT admin, so
/// "undo" must not delete it.
fn is_policy(path: &str) -> bool {
    path.to_ascii_lowercase().contains(r"\policies\")
}

pub enum RestorePoint {
    // Windows can accept the request using a recent point.
    Accepted,
    Disabled,
    Warning(String),
}

pub fn create_restore_point() -> io::Result<RestorePoint> {
    let status = system::run(system::system_command(POWERSHELL).args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        include_str!("tweaks/checkpoint.ps1"),
    ]))?;
    match status.as_str() {
        "accepted" => Ok(RestorePoint::Accepted),
        "disabled" => Ok(RestorePoint::Disabled),
        "" => Err(io::Error::other("Windows returned no restore point status.")),
        _ => Ok(RestorePoint::Warning(status)),
    }
}

#[cfg(test)]
fn select_quick(rows: &mut [Row], keep_bing: bool) -> usize {
    let indices = suggested_indices(rows, keep_bing);
    for &index in &indices {
        rows[index].selected = Some(Pick::Set(0));
    }
    indices.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(group: Group, risk: Risk, key: &str, value: u32) -> Row {
        Row::new(
            group,
            key,
            "",
            risk,
            "",
            vec![Binding::registry(
                r"HKCU\Test",
                key,
                vec![Value::Number(value)],
            )],
        )
    }

    #[test]
    fn quick_selects_low_risk_and_skips_clashes_and_bing() {
        let mut rows = vec![
            row(Group::Privacy, Risk::Safe, "A", 1),
            row(Group::Privacy, Risk::Safe, "A", 2), // same target, other value
            row(Group::Performance, Risk::Moderate, "B", 1),
            row(Group::Privacy, Risk::Moderate, "C", 1),
            row(Group::Privacy, Risk::High, "D", 1),
            row(Group::Experience, Risk::Safe, "BingSearchEnabled", 0),
        ];
        assert_eq!(select_quick(&mut rows, true), 2);
        let picked: Vec<bool> = rows.iter().map(|r| r.selected.is_some()).collect();
        assert_eq!(picked, [true, false, false, true, false, false]);
        assert_eq!(select_quick(&mut rows, false), 1);
        assert!(rows[5].selected.is_some());
    }

    #[test]
    fn registry_tweak_without_backup_reverts_to_windows_default() {
        let mut binding = Binding::registry(r"HKCU\Test", "X", vec![Value::Number(1)]);
        binding.current = Value::Number(1);
        assert_eq!(
            binding.edit(Pick::Undo).map(|e| e.desired),
            Some(Value::Absent)
        );
        binding.target = Target::Service("svc");
        assert!(binding.edit(Pick::Undo).is_none());
    }

    #[test]
    fn policy_value_set_outside_dopamine_is_not_deleted_on_undo() {
        let mut binding = Binding::registry(
            r"HKLM\SOFTWARE\Policies\Microsoft\Test",
            "X",
            vec![Value::Number(1)],
        );
        binding.current = Value::Number(1);
        assert!(binding.edit(Pick::Undo).is_none());
    }
}
