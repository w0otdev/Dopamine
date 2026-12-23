use super::{Group, Pick, Preset, Risk, Row, Target};

/// Only explicitly opted-in entries participate in the one-click action.
/// Manual selections reserve every target, including matches in other groups.
pub(super) fn quick_rows(rows: &[Row]) -> impl Iterator<Item = &Row> {
    let reserved = reserved_targets(rows);
    rows.iter().filter(move |row| {
        row.preset == Preset::Quick
            && row.risk == Risk::Safe
            && row.blocked.is_none()
            && row.selected.is_none()
            && row.bindings.iter().all(|binding| {
                (!binding.target.admin() || matches!(binding.target, Target::Adapter(_)))
                    && !reserved.contains(&binding.target.label().to_lowercase())
            })
    })
}

pub fn suggestion_action(rows: &[Row]) -> Option<Pick> {
    let mut restore = false;
    for row in quick_rows(rows) {
        if row.active().is_none() {
            return Some(Pick::Set(0));
        }
        restore |= row.restorable();
    }
    restore.then_some(Pick::Undo)
}

fn reserved_targets(rows: &[Row]) -> std::collections::HashSet<String> {
    let mut reserved = std::collections::HashSet::new();
    for row in rows.iter().filter(|row| row.selected.is_some()) {
        reserved.extend(
            row.bindings
                .iter()
                .map(|binding| binding.target.label().to_lowercase()),
        );
    }
    reserved
}

/// Manual selections reserve their targets without joining the suggested
/// changes. Discovery only inspects bindings; build actual edits on confirmation.
pub fn suggested_indices(rows: &[Row], keep_bing: bool) -> Vec<usize> {
    let mut reserved = reserved_targets(rows);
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
                || (keep_bing
                    && [
                        "bing",
                        "websearch",
                        "searchuseweb",
                        "disablesearchboxsuggestions",
                    ]
                    .iter()
                    .any(|keyword| key.contains(*keyword)))
            {
                return true;
            }
            if binding
                .choices
                .first()
                .is_some_and(|value| *value != binding.current)
            {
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
