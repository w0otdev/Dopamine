use super::{
    presets, service_control, suggested_indices, ChangeGuard, Edit, Pick, Row, Target, Value,
};
use std::collections::HashMap;
use std::io;

pub struct Batch {
    edits: Vec<Edit>,
    quick: bool,
    pub restarts: Vec<&'static str>,
}

impl Batch {
    pub fn changes_devices_or_tasks(&self) -> bool {
        self.edits.iter().any(|edit| {
            matches!(
                edit.target,
                Target::Hub(_) | Target::Task(_) | Target::Adapter(_)
            )
        })
    }

    pub fn prepare(rows: &[Row]) -> io::Result<Self> {
        Self::from_picks(rows.iter().filter_map(|row| Some((row, row.selected?))))
    }

    pub fn suggestions(rows: &[Row], pick: Pick) -> io::Result<Self> {
        let candidates = presets::quick_rows(rows).filter(|row| match pick {
            Pick::Undo => row.restorable(),
            Pick::Set(_) => row.active().is_none(),
        });
        Self::from_picks(candidates.map(|row| (row, pick)))
    }

    pub fn extended(rows: &[Row], selected: &[usize]) -> io::Result<Self> {
        let available = suggested_indices(rows, true);
        if selected
            .iter()
            .any(|index| available.binary_search(index).is_err())
        {
            return Err(io::Error::other(
                "Settings changed. Review your choices again.",
            ));
        }
        let mut batch =
            Self::from_picks(selected.iter().map(|&index| (&rows[index], Pick::Set(0))))?;
        batch.quick = true;
        Ok(batch)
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
        Ok(Self {
            edits,
            restarts,
            quick: false,
        })
    }

    pub fn apply(mut self, mut progress: impl FnMut(usize, usize)) -> io::Result<Vec<String>> {
        let _guard = ChangeGuard::acquire()?;
        let disabling: Vec<_> = self
            .edits
            .iter()
            .filter_map(|edit| match (&edit.target, &edit.desired) {
                (Target::Service(name), Value::Text(mode)) if mode == "disabled" => Some(*name),
                _ => None,
            })
            .collect();
        let skipped = service_control::check_dependents(&disabling, self.quick)?;
        self.edits.retain(|edit| match &edit.target {
            Target::Service(name) => !skipped.iter().any(|skip| skip == *name),
            _ => true,
        });
        if self.edits.is_empty() {
            return Err(io::Error::other(format!(
                "No eligible services. Skipped: {}",
                skipped.join(", ")
            )));
        }
        for (index, edit) in self.edits.iter().enumerate() {
            progress(index, self.edits.len());
            if let Err(error) = edit.commit() {
                let mut failed = Vec::new();
                for previous in self.edits[..index].iter().rev() {
                    if previous.rollback().is_err() {
                        failed.push(previous.target.label());
                    }
                }
                let mut reason = edit.target.error_message(&error);
                if !failed.is_empty() {
                    reason = format!(
                        "Rollback incomplete. {reason}\nCould not restore {}",
                        failed.join(", ")
                    );
                }
                return Err(io::Error::other(reason));
            }
        }
        progress(self.edits.len(), self.edits.len());
        Ok(skipped)
    }
}
