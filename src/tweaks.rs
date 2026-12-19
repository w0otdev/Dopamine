pub mod advanced;
mod catalog;
mod customize;
pub mod debloat;
mod legacy;
mod restore;
mod system;
mod windows;

use restore::{Backup, Edit};
use std::collections::HashMap;
use std::io;
use system::{Machine, Target};
use windows::{ChangeGuard, Value};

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
        // An already disabled service must stay disabled when a preset only
        // requests manual startup.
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

pub struct Row {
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
        Self {
            group,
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
                    self.blocked = Some(format!("{}: {error}", binding.target.label()));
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
        for item in &self.bindings {
            let _ = write!(text, "\n{}  ·  {}", item.target.label(), item.current.display());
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

/// Asks System Restore for a checkpoint before Windows settings change. Fails when
/// System Restore is off; Windows silently skips it if one was made in the last 24 h.
pub fn create_restore_point() -> io::Result<String> {
    system::run(system::system_command(r"WindowsPowerShell\v1.0\powershell.exe").args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Checkpoint-Computer -Description 'Dopamine' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop",
    ]))
}

pub fn load() -> Vec<Row> {
    let machine = Machine::scan(catalog::TASKS);
    let mut rows = catalog::optimize(&machine);
    rows.extend(customize::preferences(&machine));
    for row in &mut rows {
        row.load(&machine);
    }
    rows.extend(legacy::backups());
    rows
}

/// Quick Dopamine: selects every low-risk tweak that is not on yet (Moderate only for
/// privacy and AI), skipping rows whose targets overlap an earlier pick. With
/// `keep_bing`, rows that turn off Bing web search are left alone.
pub fn select_quick(rows: &mut [Row], keep_bing: bool) -> usize {
    let mut targets: HashMap<String, Value> = HashMap::new();
    for row in rows.iter() {
        let Some(pick) = row.selected else { continue };
        for edit in row.bindings.iter().filter_map(|binding| binding.edit(pick)) {
            targets.insert(edit.target.label().to_lowercase(), edit.desired);
        }
    }
    let mut added = 0;
    for row in rows.iter_mut() {
        let low_risk = match row.risk {
            Risk::Safe => true,
            Risk::Moderate => matches!(row.group, Group::Privacy | Group::Ai),
            Risk::High | Risk::Preference => false,
        };
        let bing = row.bindings.iter().any(|binding| {
            let label = binding.target.label();
            label.contains("Bing")
                || label.contains("WebSearch")
                || label.contains("SearchUseWeb")
                || label.contains("DisableSearchBoxSuggestions")
        });
        if !low_risk
            || row.selected.is_some()
            || row.blocked.is_some()
            || row.group == Group::Legacy
            || row.options.len() != 1
            || row.active().is_some()
            || (keep_bing && bing)
        {
            continue;
        }
        let edits: Vec<Edit> = row.bindings.iter().filter_map(|b| b.edit(Pick::Set(0))).collect();
        let clash = edits.iter().any(|edit| {
            targets
                .get(&edit.target.label().to_lowercase())
                .is_some_and(|value| *value != edit.desired)
        });
        if edits.is_empty() || clash {
            continue;
        }
        for edit in edits {
            targets.insert(edit.target.label().to_lowercase(), edit.desired);
        }
        row.selected = Some(Pick::Set(0));
        added += 1;
    }
    added
}

pub struct Batch {
    edits: Vec<Edit>,
    pub restarts: Vec<&'static str>,
}

impl Batch {
    pub fn prepare(rows: &[Row]) -> io::Result<Self> {
        let mut edits = Vec::new();
        let mut targets = HashMap::new();
        let mut restarts = Vec::new();
        for row in rows {
            let Some(pick) = row.selected else { continue };
            if let Some(reason) = &row.blocked {
                return Err(io::Error::other(reason.clone()));
            }
            for edit in row.bindings.iter().filter_map(|binding| binding.edit(pick)) {
                if let Some(previous) =
                    targets.insert(edit.target.label().to_lowercase(), edit.desired.clone())
                {
                    if previous == edit.desired {
                        continue;
                    }
                    return Err(io::Error::other(format!(
                        "{} overlaps another selection. Apply separately.",
                        row.title
                    )));
                }
                edits.push(edit);
            }
            if !row.restart.is_empty() && !restarts.contains(&row.restart) {
                restarts.push(row.restart);
            }
        }
        if edits.is_empty() {
            return Err(io::Error::other("No changes to apply."));
        }
        Ok(Self { edits, restarts })
    }

    pub fn apply(self, mut progress: impl FnMut(usize, usize)) -> io::Result<()> {
        let _guard = ChangeGuard::acquire()?;
        for (index, edit) in self.edits.iter().enumerate() {
            progress(index, self.edits.len());
            if let Err(error) = edit.commit() {
                let mut failed = Vec::new();
                for previous in self.edits[..index].iter().rev() {
                    if previous.rollback().is_err() {
                        failed.push(previous.target.label());
                    }
                }
                let mut reason = format!("{}: {error}", edit.target.label());
                if !failed.is_empty() {
                    reason.push_str(&format!("\nRollback incomplete: {}", failed.join(", ")));
                }
                return Err(io::Error::other(reason));
            }
        }
        progress(self.edits.len(), self.edits.len());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(group: Group, risk: Risk, key: &str, value: u32) -> Row {
        Row::new(group, key, "", risk, "", vec![Binding::registry(r"HKCU\Test", key, vec![Value::Number(value)])])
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
        assert_eq!(binding.edit(Pick::Undo).map(|e| e.desired), Some(Value::Absent));
        binding.target = Target::Service("svc");
        assert!(binding.edit(Pick::Undo).is_none());
    }

    #[test]
    fn policy_value_set_outside_dopamine_is_not_deleted_on_undo() {
        let mut binding = Binding::registry(r"HKLM\SOFTWARE\Policies\Microsoft\Test", "X", vec![Value::Number(1)]);
        binding.current = Value::Number(1);
        assert!(binding.edit(Pick::Undo).is_none());
    }
}