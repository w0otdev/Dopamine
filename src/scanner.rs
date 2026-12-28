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
#[cfg(test)]
use paths::filetime_now;
use paths::is_auth_or_session_segment_bytes;
use queue::WorkQueue;

pub(crate) use classify::classify_path_category;
pub use cleanup::spawn_clear_selected;
pub(crate) use deletion::{
    delete_path_checked, delete_reviewed_file_readonly, delete_reviewed_path, recycle_path,
};
pub(crate) use paths::{
    build_extended_file_path, build_extended_search_pattern, entry_name, file_size,
    is_directory_link, is_dot_entry, is_path_admin_protected, last_written, normalize_key,
    parse_recycle_metadata, query_disk_space, query_recycle_bin, set_child_name, visit_entries,
};
pub use paths::{
    contains_auth_or_session_path, is_process_elevated, is_reparse_or_cloud_only, launch_elevated,
    list_fixed_drives, relaunch_as_admin, trim_working_set,
};
pub use scan::spawn_scan;
