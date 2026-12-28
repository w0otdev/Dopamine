use super::{advanced, AMBER, GREEN};
use crate::tweaks::{self, debloat, Batch, DeviceCache, RestorePoint, Row};
use eframe::egui::Color32;
use std::sync::mpsc::Sender;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Work {
    Reading,
    ReadingPlan,
    SavingPlan,
    Preparing,
    Saving(usize, usize),
    Removing,
}

impl Work {
    pub(super) fn label(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Reading => "Reading Windows settings…".into(),
            Self::ReadingPlan => "Reading power settings…".into(),
            Self::SavingPlan => "Saving power settings…".into(),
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
    Power(advanced::Request),
    Apply(Batch),
    Remove(Vec<debloat::App>),
}

pub(super) enum Update {
    Progress(Work),
    Power(std::io::Result<Box<advanced::Loaded>>),
    Ready {
        rows: Option<Vec<Row>>,
        notice: Option<(String, Color32)>,
    },
}

impl Job {
    pub(super) fn stage(&self) -> Work {
        match self {
            Self::Read | Self::Refresh => Work::Reading,
            Self::Power(request) if request.saving() => Work::SavingPlan,
            Self::Power(_) => Work::ReadingPlan,
            _ => Work::Preparing,
        }
    }

    pub(super) fn run(self, devices: DeviceCache, sender: Sender<Update>) {
        let removing_apps = matches!(&self, Self::Remove(_));
        let checkpoint = (self.stage() == Work::Preparing).then(tweaks::create_restore_point);
        let (rows, mut notice) = match self {
            Self::Read => (Some(devices.load(false)), None),
            Self::Refresh => (Some(devices.load(true)), None),
            Self::Power(request) => {
                let _ = sender.send(Update::Power(request.run()));
                return;
            }
            Self::Apply(batch) => {
                let refresh = batch.changes_devices_or_tasks();
                let result = apply(batch, &sender);
                (Some(devices.load(refresh)), Some(result))
            }
            Self::Remove(apps) => {
                let _ = sender.send(Update::Progress(Work::Removing));
                let result = match debloat::remove(&apps) {
                    Ok(1) => ("Removed one app from this account.".into(), GREEN),
                    Ok(count) => (format!("Removed {count} apps from this account."), GREEN),
                    Err(error) => (error.to_string(), AMBER),
                };
                // App inventory is independent of the Windows settings catalog.
                (None, Some(result))
            }
        };
        if let (Some(checkpoint), Some((text, color))) = (checkpoint, &mut notice) {
            match checkpoint {
                Ok(RestorePoint::Accepted) => {}
                Ok(RestorePoint::Disabled) => {
                    text.push_str("\nNo restore point created. System Restore is disabled by policy or service.");
                    // Dopamine backs up individual settings, but cannot undo app removal.
                    if removing_apps {
                        *color = AMBER;
                    }
                }
                Ok(RestorePoint::Warning(message)) => {
                    text.push_str(&format!("\nSystem Restore · {message}"));
                    *color = AMBER;
                }
                Err(error) => {
                    text.push_str(&format!("\nRestore point failed · {error}"));
                    *color = AMBER;
                }
            }
        }
        let _ = sender.send(Update::Ready { rows, notice });
    }
}

fn apply(batch: Batch, sender: &Sender<Update>) -> (String, Color32) {
    let restarts = batch.restarts.join(" · ");
    match batch.apply(|done, total| {
        let _ = sender.send(Update::Progress(Work::Saving(done, total)));
    }) {
        Ok(skipped) => {
            let mut message = "Changes saved.".to_owned();
            if !skipped.is_empty() {
                message.push_str(&format!(" Skipped services: {}.", skipped.join(", ")));
            }
            if !restarts.is_empty() {
                message.push_str(&format!(" {restarts}"));
            }
            (message, GREEN)
        }
        Err(error) => (error.to_string(), AMBER),
    }
}
