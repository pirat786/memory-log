pub mod junk;
pub mod lock_watch;
pub mod win;

pub use junk::{clean_junk, scan_junk, CleanResult, JunkCategory};
pub use lock_watch::spawn_lock_watch;
#[cfg(test)]
pub use win::{fix_keyboard_layout, fix_keyboard_layout_with_target, validate_http_url};
pub use win::{fix_selection_or_word_layout, open_url, pick_paths, reveal_in_explorer};
