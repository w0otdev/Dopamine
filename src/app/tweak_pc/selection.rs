use super::{overview, View, SECTIONS};
use crate::tweaks::{Batch, Group, Pick, Row};
use std::collections::HashMap;

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let needle = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

impl View {
    fn includes(self, row: &Row, query: &str) -> bool {
        if self == Self::Backups {
            if !row.restorable() {
                return false;
            }
        } else if row.group == Group::Legacy {
            return false;
        }
        if !query.is_empty() {
            return contains_ignore_ascii_case(&row.title, query)
                || contains_ignore_ascii_case(row.detail, query)
                || contains_ignore_ascii_case(row.group.label(), query)
                || SECTIONS.iter().any(|section| {
                    section.groups.contains(&row.group)
                        && contains_ignore_ascii_case(section.label, query)
                });
        }
        match self {
            Self::Home => false,
            Self::Section(i) => SECTIONS[i].groups.contains(&row.group),
            Self::Backups => true,
        }
    }
}

#[derive(Default)]
pub(super) struct FilteredRows {
    view: Option<View>,
    query: String,
    pub indices: Vec<usize>,
}

impl FilteredRows {
    pub fn matching(&mut self, rows: &[Row], view: View, query: &str) -> &[usize] {
        if self.view != Some(view) || self.query != query {
            self.view = Some(view);
            query.clone_into(&mut self.query);
            self.indices.clear();
            self.indices.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(index, row)| view.includes(row, query).then_some(index)),
            );
        }
        &self.indices
    }
}

#[derive(Default)]
pub(super) struct Selection {
    pub rows: Vec<Row>,
    pub filtered: [FilteredRows; 2],
    pub counts: overview::Counts,
    pub prepared: Option<std::io::Result<Batch>>,
    pending: String,
}

impl Selection {
    pub fn new(pending: String) -> Self {
        Self {
            pending,
            ..Self::default()
        }
    }

    pub fn remember(&mut self) {
        self.pending = self.selection();
    }

    pub fn replace(&mut self, mut rows: Vec<Row>) -> bool {
        rows.sort_by_key(|row| row.blocked.is_some());
        self.rows = rows;
        self.filtered = Default::default();
        let complete = self.pending.is_empty() || self.restore_selection();
        self.selection_changed();
        complete
    }

    pub fn selection_changed(&mut self) {
        self.counts = overview::Counts::from_rows(&self.rows);
        self.prepared = None;
    }

    // Reconnect pending choices to fresh rows after a refresh or power plan edit.
    fn selection_id(row: &Row) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        row.group.hash(&mut hash);
        row.title.hash(&mut hash);
        hash.finish()
    }

    fn selection(&self) -> String {
        self.rows
            .iter()
            .filter_map(|row| {
                let value = match row.selected? {
                    Pick::Undo => "u".to_owned(),
                    Pick::Set(n) => n.to_string(),
                };
                Some(format!("{:x}-{value}", Self::selection_id(row)))
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn restore_selection(&mut self) -> bool {
        let pending = std::mem::take(&mut self.pending);
        let mut indices = HashMap::with_capacity(self.rows.len());
        for (index, row) in self.rows.iter().enumerate() {
            indices.entry(Self::selection_id(row)).or_insert(index);
        }
        for item in pending.split(',') {
            let Some((index, value)) = item.split_once('-') else {
                continue;
            };
            let Ok(key) = u64::from_str_radix(index, 16) else {
                continue;
            };
            let Some(&index) = indices.get(&key) else {
                continue;
            };
            let row = &mut self.rows[index];
            if row.blocked.is_some() {
                continue;
            }
            if value == "u" && (row.restorable() || row.revertible()) {
                row.selected = Some(Pick::Undo);
            } else if let Ok(n) = value.parse::<usize>() {
                if n < row.options.len() && row.active() != Some(n) && row.group != Group::Legacy {
                    row.selected = Some(Pick::Set(n));
                }
            }
        }
        self.selection() == pending
    }
}

#[cfg(test)]
mod tests {
    use super::contains_ignore_ascii_case;

    #[test]
    fn ascii_case_insensitive_search_matches() {
        assert!(contains_ignore_ascii_case("Disable Telemetry", ""));
        assert!(contains_ignore_ascii_case("Disable Telemetry", "tele"));
        assert!(contains_ignore_ascii_case("Disable Telemetry", "DISABLE"));
        assert!(contains_ignore_ascii_case("GPU Scheduling", "gpu sched"));
        assert!(!contains_ignore_ascii_case("GPU", "gpu scheduling"));
        assert!(!contains_ignore_ascii_case("Dark Mode", "light"));
    }
}
