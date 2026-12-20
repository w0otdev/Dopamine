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
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
pub(crate) use system::{run as run_system, system_command, system_dir, windows_dir, POWERSHELL};
use system::{Machine, Target};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Preset {
    Suggestions,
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
        Self {
            group,
            preset: Preset::Extended,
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
            let _ = write!(text, "\n{}  ·  {}", item.target.label(), item.current.display());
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

/// Asks System Restore for a checkpoint before Windows settings change. Fails when
/// System Restore is off; Windows silently skips it if one was made in the last 24 h.
pub fn create_restore_point() -> io::Result<String> {
    system::run(system::system_command(POWERSHELL).args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Checkpoint-Computer -Description 'Dopamine' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop",
    ]))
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
        let mut latest = self.latest.lock().unwrap_or_else(|error| error.into_inner());
        if !refresh {
            if let Some((created, machine)) = &*latest {
                if created.elapsed() < Duration::from_secs(30) {
                    return Arc::clone(machine);
                }
            }
        }

        let machine = Arc::new(Machine::scan(catalog::TASKS));
        *latest = machine.errors.is_empty().then(|| (Instant::now(), Arc::clone(&machine)));
        machine
    }

    pub fn load(&self, refresh: bool) -> Vec<Row> {
        let machine = self.machine(refresh);
        let mut rows = catalog::optimize(&machine);
        rows.extend(customize::preferences(&machine));
        // Always read live registry values, power settings and saved originals.
        for row in &mut rows {
            row.load(&machine);
        }
        rows.extend(legacy::backups());
        rows
    }
}

/// These rows depend solely on the current user's registry values. Re-read
/// them after the quick action without another hardware and scheduled-task scan.
pub fn load_suggestions() -> Vec<Row> {
    let machine = Machine::default();
    let mut rows = vec![catalog::promoted_content(), catalog::suggested_apps()];
    for row in &mut rows {
        row.load(&machine);
    }
    rows
}

/// The one-click action only uses the two per-user suggestion settings. Its
/// inverse is available when Dopamine has matching, verified originals.
pub fn suggestion_action(rows: &[Row]) -> Option<Pick> {
    let mut restore = false;
    for row in rows.iter().filter(|row| row.preset == Preset::Suggestions) {
        if row.blocked.is_some() || row.selected.is_some() || row.admin() {
            continue;
        }
        if row.active().is_none() {
            return Some(Pick::Set(0));
        }
        restore |= row.restorable();
    }
    restore.then_some(Pick::Undo)
}

/// Manual selections reserve their targets without joining the suggested
/// changes. Discovery only inspects bindings; build actual edits on confirmation.
pub fn suggested_indices(rows: &[Row], keep_bing: bool) -> Vec<usize> {
    let mut reserved = std::collections::HashSet::new();
    for row in rows.iter().filter(|row| row.selected.is_some()) {
        reserved.extend(row.bindings.iter().map(|binding| binding.target.label().to_lowercase()));
    }
    let mut indices = Vec::new();
    let mut keys = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let low_risk = match row.risk {
            Risk::Safe => true,
            Risk::Moderate => matches!(row.group, Group::Privacy | Group::Ai),
            Risk::High | Risk::Preference => false,
        };
        if !low_risk
            || row.preset == Preset::Manual
            || row.selected.is_some()
            || row.blocked.is_some()
            || row.group == Group::Legacy
            || row.options.len() != 1
            || row.active().is_some()
        {
            continue;
        }
        keys.clear();
        let overlaps = row.bindings.iter().any(|binding| {
            let key = binding.target.label().to_lowercase();
            if reserved.contains(&key)
                || (keep_bing && ["bing", "websearch", "searchuseweb", "disablesearchboxsuggestions"]
                    .iter().any(|keyword| key.contains(*keyword)))
            {
                return true;
            }
            if binding.choices.first().is_some_and(|value| *value != binding.current) {
                keys.push(key);
            }
            false
        });
        if !overlaps && !keys.is_empty() {
            reserved.extend(keys.drain(..));
            indices.push(index);
        }
    }
    indices
}

#[cfg(test)]
fn select_quick(rows: &mut [Row], keep_bing: bool) -> usize {
    let indices = suggested_indices(rows, keep_bing);
    for &index in &indices {
        rows[index].selected = Some(Pick::Set(0));
    }
    indices.len()
}

pub struct Batch {
    edits: Vec<Edit>,
    pub restarts: Vec<&'static str>,
}

impl Batch {
    pub fn changes_devices_or_tasks(&self) -> bool {
        self.edits.iter().any(|edit| matches!(edit.target, Target::Hub(_) | Target::Task(_)))
    }

    pub fn prepare(rows: &[Row]) -> io::Result<Self> {
        Self::from_picks(rows.iter().filter_map(|row| Some((row, row.selected?))))
    }

    pub fn suggestions(rows: &[Row], pick: Pick) -> io::Result<Self> {
        let candidates = rows.iter().filter(|row| {
            row.preset == Preset::Suggestions
                && row.selected.is_none()
                && row.blocked.is_none()
                && !row.admin()
                && match pick {
                    Pick::Undo => row.restorable(),
                    Pick::Set(_) => row.active().is_none(),
                }
        });
        Self::from_picks(candidates.map(|row| (row, pick)))
    }

    pub fn extended(rows: &[Row], selected: &[usize]) -> io::Result<Self> {
        let available = suggested_indices(rows, true);
        if selected.iter().any(|index| available.binary_search(index).is_err()) {
            return Err(io::Error::other("Settings changed. Review your choices again."));
        }
        Self::from_picks(selected.iter().map(|&index| (&rows[index], Pick::Set(0))))
    }

    fn from_picks<'a>(picks: impl IntoIterator<Item = (&'a Row, Pick)>) -> io::Result<Self> {
        let mut edits = Vec::new();
        let mut targets = HashMap::new();
        let mut restarts = Vec::new();
        for (row, pick) in picks {
            if let Some(reason) = &row.blocked {
                return Err(io::Error::other(reason.clone()));
            }
            for edit in row.edits(pick) {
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
