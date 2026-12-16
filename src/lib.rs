#![doc = include_str!("../README.md")]
#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use std::{
    ptr,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicPtr, Ordering},
    },
};

/// The separators and the comment lines derived from the comment prefix.
#[derive(Clone)]
struct Config {
    line_separator: &'static str,
    line_break: &'static str,
    comment_prefix: &'static str,

    id_comment: String,
    name_comment: String,
    event_id_comment: String,
    event_name_comment: String,
    event_pos_comment: String,
    map_order_comment: String,
    map_display_name_comment_prefix: String,
    ignore_entry_comment: String,
    glob_entry_comment: String,
    script_comment: String,
}

impl Config {
    fn new(line_separator: &'static str, line_break: &'static str, comment_prefix: &'static str) -> Self {
        let with_prefix = |tail: &str| format!("{comment_prefix}{tail}");

        Self {
            line_separator,
            line_break,
            comment_prefix,
            id_comment: with_prefix("ID"),
            name_comment: with_prefix("NAME"),
            event_id_comment: with_prefix("EVENT ID"),
            event_name_comment: with_prefix("EVENT NAME"),
            event_pos_comment: with_prefix("EVENT POS"),
            map_order_comment: with_prefix("ORDER"),
            map_display_name_comment_prefix: with_prefix("IN-GAME DISPLAYED NAME: "),
            ignore_entry_comment: with_prefix("Ignore Entry"),
            glob_entry_comment: with_prefix("Glob"),
            script_comment: with_prefix("SCRIPT"),
        }
    }
}

static DEFAULT_CONFIG: LazyLock<Config> =
    LazyLock::new(|| Config::new(DEFAULT_LINE_SEPARATOR, DEFAULT_LINE_BREAK, DEFAULT_COMMENT_PREFIX));

/// Null until a setter runs, then the newest `Config`. Configs are published once and never freed or
/// mutated, so references to them (and to the strings inside) stay valid for the rest of the process.
static CONFIG: AtomicPtr<Config> = AtomicPtr::new(ptr::null_mut());

/// Serializes setters, so two of them cannot both start from the same old config and lose an update.
static CONFIG_WRITE: Mutex<()> = Mutex::new(());

fn config() -> &'static Config {
    let current = CONFIG.load(Ordering::Acquire);

    if current.is_null() {
        &DEFAULT_CONFIG
    } else {
        // SAFETY: the only non-null value ever stored in `CONFIG` is a `Box::leak`ed `Config` from
        // `update_config`, which is never freed or mutated afterwards.
        unsafe { &*current }
    }
}

/// Publishes a changed copy of the current config. Each call leaks one small `Config`: setters are
/// meant to run at startup, and leaking is what keeps `&'static str` results of earlier getter calls
/// valid.
fn update_config(change: impl FnOnce(&mut Config)) {
    let _guard = CONFIG_WRITE.lock().unwrap_or_else(PoisonError::into_inner);

    let mut next = config().clone();
    change(&mut next);

    CONFIG.store(Box::leak(Box::new(next)), Ordering::Release);
}

/// Whether `marker` can be told apart in a line of a `.txt` file.
fn is_valid_marker(marker: &str) -> bool {
    !marker.is_empty() && !marker.as_bytes().iter().any(|&byte| matches!(byte, b'\r' | b'\n'))
}

/// Sets the separator between a source and its translation in `.txt` files (default `<#>`).
///
/// Process-global: call it once at startup, before processing any file. See [`get_line_separator`].
///
/// # Panics
///
/// Panics if `sep` is empty or contains a line feed: every line would then split in the wrong place. Also panics if it
/// equals the line break marker.
pub fn set_line_separator(sep: &'static str) {
    assert!(
        is_valid_marker(sep),
        "the line separator must be non-empty and on one line"
    );
    // Checked against the config being replaced, under the setters' lock.
    update_config(|config| {
        assert!(
            sep != config.line_break,
            "the line separator and the line break marker must differ"
        );
        config.line_separator = sep;
    });
}

/// Sets the marker that stands in for a line break in `.txt` files (default `\#`).
///
/// Process-global: call it once at startup, before processing any file. See [`get_line_break`].
///
/// # Panics
///
/// Panics if `brk` is empty or contains a line feed: it could not stand in for one. Also panics if it equals the line
/// separator.
pub fn set_line_break(brk: &'static str) {
    assert!(
        is_valid_marker(brk),
        "the line break marker must be non-empty and on one line"
    );
    update_config(|config| {
        assert!(
            brk != config.line_separator,
            "the line separator and the line break marker must differ"
        );
        config.line_break = brk;
    });
}

/// Sets the prefix that starts comment lines in `.txt` files (default `<!>`). The metadata comments (`ID`, `NAME`, `ORDER`, and so on) are derived from it.
///
/// Process-global: call it once at startup, before processing any file. See [`get_comment_prefix`].
///
/// # Panics
///
/// Panics if `prefix` is empty or contains a line feed: every line would then read as a comment.
pub fn set_comment_prefix(prefix: &'static str) {
    assert!(
        is_valid_marker(prefix),
        "the comment prefix must be non-empty and on one line"
    );
    update_config(|config| *config = Config::new(config.line_separator, config.line_break, prefix));
}

/// Sets all three translation-file markers atomically, so swapping `--line-separator` and `--line-break` never fails
/// against the old values.
///
/// Process-global: call it once at startup, before processing any file.
///
/// # Panics
///
/// Panics if any marker is empty or contains a carriage return or line feed, or if `line_separator == line_break`.
pub fn set_markers(line_separator: &'static str, line_break: &'static str, comment_prefix: &'static str) {
    try_set_markers(line_separator, line_break, comment_prefix).unwrap();
}

/// Sets all three translation-file markers atomically, leaving them unchanged on error.
///
/// # Errors
///
/// Returns [`Error::InvalidMarker`] for empty or multiline markers or identical separator and line break.
pub fn try_set_markers(
    line_separator: &'static str,
    line_break: &'static str,
    comment_prefix: &'static str,
) -> Result<(), Error> {
    for (marker, message) in [
        (line_separator, "the line separator must be non-empty and on one line"),
        (line_break, "the line break marker must be non-empty and on one line"),
        (comment_prefix, "the comment prefix must be non-empty and on one line"),
    ] {
        if !is_valid_marker(marker) {
            return Err(Error::InvalidMarker(message));
        }
    }
    if line_separator == line_break {
        return Err(Error::InvalidMarker(
            "the line separator and the line break marker must differ",
        ));
    }
    update_config(|config| *config = Config::new(line_separator, line_break, comment_prefix));
    Ok(())
}

/// The current line separator. `<#>` unless [`set_line_separator`] was called.
#[must_use]
pub fn get_line_separator() -> &'static str {
    config().line_separator
}

/// The current line break marker. `\#` unless [`set_line_break`] was called.
#[must_use]
pub fn get_line_break() -> &'static str {
    config().line_break
}

/// The current comment prefix. `<!>` unless [`set_comment_prefix`] was called.
#[must_use]
pub fn get_comment_prefix() -> &'static str {
    config().comment_prefix
}

pub(crate) fn get_id_comment() -> &'static str {
    &config().id_comment
}

pub(crate) fn get_name_comment() -> &'static str {
    &config().name_comment
}

pub(crate) fn get_event_id_comment() -> &'static str {
    &config().event_id_comment
}

pub(crate) fn get_event_name_comment() -> &'static str {
    &config().event_name_comment
}

pub(crate) fn get_event_pos_comment() -> &'static str {
    &config().event_pos_comment
}

pub(crate) fn get_map_order_comment() -> &'static str {
    &config().map_order_comment
}

pub(crate) fn get_map_display_name_comment_prefix() -> &'static str {
    &config().map_display_name_comment_prefix
}

pub(crate) fn get_ignore_entry_comment() -> &'static str {
    &config().ignore_entry_comment
}

pub(crate) fn get_glob_entry_comment() -> &'static str {
    &config().glob_entry_comment
}

pub(crate) fn get_script_comment() -> &'static str {
    &config().script_comment
}

mod hasher;

pub mod constants;
pub mod core;
pub mod json;
pub(crate) mod json_doc;
pub(crate) mod marshal_compat;
pub mod processors;
pub mod save;
pub mod serde;
pub mod types;

pub use constants::{
    DEFAULT_COMMENT_PREFIX, DEFAULT_LINE_BREAK, DEFAULT_LINE_SEPARATOR, RVPACKER_IGNORE_FILE, RVPACKER_METADATA_FILE,
};
pub use core::{
    filter_maps, filter_other, find_ignoring_case, get_ini_title, get_ini_title_rm2k, get_system_title, parse_ignore,
};
pub use processors::{Processor, content_hash};
pub use types::*;
