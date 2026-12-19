use super::{AMBER, GREEN};
use crate::tweaks::{self, debloat, Batch, DeviceCache, Row};
use eframe::egui::Color32;
use std::sync::mpsc::Sender;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Work {
    Reading,
    Preparing,
    Saving(usize, usize),
    Removing,
}

impl Work {
    pub(super) fn label(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Reading => "Reading Windows settings…".into(),
            Self::Preparing => "Creating a restore point…".into(),
            Self::Removing => "Removing selected apps…".into(),
            Self::Saving(done, total) if done < total => {
                format!("Saving settings  ·  {done} of {total}").into()
            }
            Self::Saving(..) => "Verifying settings…".into(),
        }
    }
}

pub(super) enum Job {
    Read,
    Refresh,
    Apply(Batch),
    Suggestions(Batch),
    Remove(Vec<debloat::App>),
}

pub(super) enum Update {
    Progress(Work),
    Ready {
        rows: Vec<Row>,
        changed_only: bool,
        notice: Option<(String, Color32)>,
    },
}

impl Job {
    pub(super) fn reading(&self) -> bool {
        matches!(self, Self::Read | Self::Refresh)
    }

    pub(super) fn run(self, devices: DeviceCache, sender: Sender<Update>) {
        // Each edit is backed up and verified even when System Restore is off.
        let checkpoint_failed = !self.reading() && tweaks::create_restore_point().is_err();
        let (rows, changed_only, mut notice) = match self {
            Self::Read => (devices.load(false), false, None),
            Self::Refresh => (devices.load(true), false, None),
            Self::Apply(batch) => {
                let refresh = batch.changes_devices_or_tasks();
                let result = apply(batch, &sender);
                (devices.load(refresh), false, Some(result))
            }
            Self::Suggestions(batch) => {
                // These two HKCU rows need no hardware or scheduled task scan.
                let result = apply(batch, &sender);
                (tweaks::load_suggestions(), true, Some(result))
            }
            Self::Remove(apps) => {
                let _ = sender.send(Update::Progress(Work::Removing));
                let result = match debloat::remove(&apps) {
                    Ok(1) => ("Removed one app from this account.".into(), GREEN),
                    Ok(count) => (format!("Removed {count} apps from this account."), GREEN),
                    Err(error) => (error.to_string(), AMBER),
                };
                // App inventory is independent of the Windows settings catalog.
                (Vec::new(), true, Some(result))
            }
        };
        if checkpoint_failed {
            if let Some((text, color)) = &mut notice {
                text.push_str(" Windows could not create a restore point.");
                *color = AMBER;
            }
        }
        let _ = sender.send(Update::Ready { rows, changed_only, notice });
    }
}

fn apply(batch: Batch, sender: &Sender<Update>) -> (String, Color32) {
    let restarts = batch.restarts.join(" · ");
    match batch.apply(|done, total| {
        let _ = sender.send(Update::Progress(Work::Saving(done, total)));
    }) {
        Ok(()) if restarts.is_empty() => ("Changes saved.".into(), GREEN),
        Ok(()) => (format!("Changes saved. {restarts}"), GREEN),
        Err(error) => (error.to_string(), AMBER),
    }
}
