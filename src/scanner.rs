mod browser;
mod cache;
mod classify;
mod cleanup;
mod deletion;
mod discovery;
mod duplicates;
mod paths;
mod prune;
mod queue;
mod scan;
#[cfg(test)]
mod tests;

use cache::{is_file_in_use, is_universal_cache_dirname};
use deletion::delete_path_checked;
#[cfg(test)]
use paths::filetime_now;
use paths::{
    build_extended_search_pattern, entry_name, file_size, is_auth_or_session_segment_bytes,
    is_dot_entry, normalize_key, set_child_name, visit_entries,
};
use queue::WorkQueue;

pub use cleanup::spawn_clear_selected;
pub(crate) use deletion::delete_reviewed_path;
pub use paths::{
    contains_auth_or_session_path, is_process_elevated, is_reparse_or_cloud_only, launch_elevated,
    list_fixed_drives, relaunch_as_admin, trim_working_set,
};
pub use scan::spawn_scan;
