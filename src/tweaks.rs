pub mod advanced;
mod catalog;
mod customize;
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
        let desired = match pick {
            Pick::Undo => &self.backup.as_ref()?.original,
            Pick::Set(index) => self.choices.get(index)?,
        };
        if desired == &self.current {
            return None;
        }
        Some(Edit::new(
            self.target.clone(),
            self.current.clone(),
            desired.clone(),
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

    pub fn admin(&self) -> bool {
        self.bindings.iter().any(|binding| binding.target.admin())
    }

    pub fn details(&self) -> String {
        let mut text = format!("{}\n{}", self.title, self.detail);
        if !self.restart.is_empty() {
            text.push_str(&format!("\nRequires: {}", self.restart));
        }
        if let Some(reason) = &self.blocked {
            text.push_str(&format!("\n{reason}"));
            return text;
        }
        for item in &self.bindings {
            let mut line = format!("\n{}  ·  {}", item.target.label(), item.current.display());
            let pick = self
                .selected
                .or_else(|| (self.options.len() == 1).then_some(Pick::Set(0)));
            if let Some(edit) = pick.and_then(|pick| item.edit(pick)) {
                line.push_str(&format!(" → {}", edit.desired.display()));
            }
            text.push_str(&line);
        }
        text
    }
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
