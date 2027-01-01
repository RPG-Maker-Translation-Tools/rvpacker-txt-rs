//! Find and filter game files, and read titles and ignore files.
//!
//! [`get_ini_title`] returns the raw title bytes of `Game.ini`, [`parse_ignore`] reads `.rvpacker-ignore`.
//!
//! ```
//! use rvpacker_txt_rs_lib::core::get_ini_title;
//!
//! assert_eq!(get_ini_title(b"[Game]\nTitle=Quest\n")?, b"Quest");
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

use super::Base;
use crate::{
    get_ignore_entry_comment, get_line_separator,
    types::{DuplicateMode, Error, IgnoreMap, RPGMFileType, is_marker_line},
};
use serde_json::{Value as SerdeValue, from_str};
use std::{
    fs::DirEntry,
    path::{Path, PathBuf},
};
use strum::IntoEnumIterator;

/// Whether `entry` is a file, or a link to one.
pub fn is_file(entry: &DirEntry) -> bool {
    // Only a link costs a lookup of its target.
    entry
        .file_type()
        .is_ok_and(|kind| kind.is_file() || kind.is_symlink() && entry.path().is_file())
}

/// Filters entries of [`std::fs::ReadDir`] and returns iterator of only `Map` entries.
///
/// # Parameters
///
/// - `entries` - Entries read with [`std::fs::read_dir`].
/// - `engine_extension` - [`&str`] corresponding to the extension of read entries.
///
/// # Returns
///
/// Filtered iterator containing only `Map` entries.
///
fn match_map_id(filename: &str, expected_ext: &str, exact_digits: Option<usize>) -> Option<u32> {
    let (stem, extension) = filename.rsplit_once('.')?;
    let (prefix, digits) = stem.split_at_checked(3)?;
    (prefix.eq_ignore_ascii_case("Map")
        && extension.eq_ignore_ascii_case(expected_ext)
        && exact_digits.is_none_or(|len| digits.len() == len)
        && digits.bytes().all(|b| b.is_ascii_digit()))
    .then(|| digits.parse::<u32>().ok())?
}

pub fn filter_maps<'a>(
    entries: impl Iterator<Item = &'a DirEntry>,
    engine_extension: &'a str,
) -> impl Iterator<Item = &'a DirEntry> {
    filter_map_entries(entries, |filename| {
        match_map_id(filename, engine_extension, None).map(|_| ())
    })
}

fn filter_map_entries<'a>(
    entries: impl Iterator<Item = &'a DirEntry>,
    matches: impl Fn(&str) -> Option<()>,
) -> impl Iterator<Item = &'a DirEntry> {
    let mut result: Vec<&'a DirEntry> = entries
        .filter_map(|entry| {
            if !is_file(entry) {
                return None;
            }

            let filename = entry.file_name();
            matches(filename.to_str()?).map(|()| entry)
        })
        .collect();

    // Cached: `file_name()` allocates, and a comparator would call it twice per comparison.
    result.sort_by_cached_key(|entry| entry.file_name().to_str().map_or(0, Base::parse_map_id));

    result.into_iter()
}

/// Filters entries of [`std::fs::ReadDir`] and returns iterator of only other entries.
///
/// # Parameters
///
/// - `entries` - Entries read with [`std::fs::read_dir`].
/// - `engine_extension` - [`&str`] corresponding to the extension of read entries.
///
/// # Returns
///
/// Filtered iterator containing only other entries.
///
pub fn filter_other<'a>(
    entries: impl Iterator<Item = &'a DirEntry>,
    engine_extension: &'a str,
) -> impl Iterator<Item = &'a DirEntry> {
    let mut result: Vec<&'a DirEntry> = entries
        .filter_map(move |entry| {
            if !is_file(entry) {
                return None;
            }
            let filename = entry.file_name();
            let filename_path = Path::new(&filename);
            let basename = filename_path.file_stem().and_then(|basename| basename.to_str())?;
            let extension = filename_path.extension()?;
            // The whole stem, not a prefix: `Items_backup` or `Statistics` are not game data.
            if extension
                .to_str()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(engine_extension))
                && is_other_stem(basename)
            {
                return Some(entry);
            }
            None
        })
        .collect();

    result.sort_by_key(|entry| entry.file_name());
    result.into_iter()
}

const OTHER_STEMS: [&str; 10] = [
    "actors",
    "armors",
    "classes",
    "commonevents",
    "enemies",
    "items",
    "skills",
    "states",
    "troops",
    "weapons",
];

fn is_other_stem(stem: &str) -> bool {
    OTHER_STEMS.iter().any(|name| stem.eq_ignore_ascii_case(name))
}

/// Filters entries of [`std::fs::ReadDir`] and returns an iterator of only `MapNNNN.lmu`
/// entries, sorted by numeric id.
///
/// Rm2k projects keep every map at the project root rather than in a `Data`
/// subdirectory, and don't share [`filter_maps`]'s extension-driven filter -
/// the extension is always `lmu`, and the numeric id is four digits rather
/// than the variable-width id MV/VX uses.
///
/// # Parameters
///
/// - `entries` - Entries read with [`std::fs::read_dir`].
///
/// # Returns
///
/// Filtered iterator containing only `MapNNNN.lmu` entries, matched case-insensitively.
pub fn filter_rm2k_maps<'a>(entries: impl Iterator<Item = &'a DirEntry>) -> impl Iterator<Item = &'a DirEntry> {
    filter_map_entries(entries, |filename| rm2k_map_id(filename).map(|_| ()))
}

pub fn rm2k_map_id(filename: &str) -> Option<u32> {
    match_map_id(filename, "lmu", Some(4))
}

/// `directory/name`, or the file there whose name differs only in case: these games come from Windows, which doesn't
/// tell them apart. Returns `directory/name` when neither exists, for the caller to report.
#[must_use]
pub fn find_ignoring_case(directory: &Path, name: &str) -> PathBuf {
    let path = directory.join(name);

    if path.exists() {
        return path;
    }

    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .find(|entry| entry.file_name().eq_ignore_ascii_case(name))
        .map_or(path, |entry| entry.path())
}

/// Parses ignore file contents into a map from section header to [`IgnoreEntry`](super::IgnoreEntry).
///
/// # Parameters
///
/// - `ignore_file_content` - Content of the `.rvpacker-ignore` file.
/// - `duplicate_mode` - [`DuplicateMode`], which was used during read.
/// - `read` - Parse for reading or purging.
///
/// # Returns
///
/// The parsed sections, keyed by their header line.
///
#[must_use]
pub fn parse_ignore(ignore_file_content: &str, duplicate_mode: DuplicateMode, read: bool) -> IgnoreMap {
    /// Canonical key for a section header.
    ///
    /// With duplicates removed every section of a file shares one entry, so the
    /// `: id` suffix is dropped and the whole file keys on its name. This has to
    /// produce exactly what `Base::get_ignore_entry` builds, including the
    /// comment prefix - previously the first header in a file kept its prefix
    /// while every later one lost it, so only the first section ever matched.
    fn section_key(line: &str, duplicate_mode: DuplicateMode, read: bool) -> String {
        let Some(rest) = line.strip_prefix(get_ignore_entry_comment()) else {
            return line.to_owned();
        };

        let Some(name) = rest.strip_prefix(get_line_separator()) else {
            return line.to_owned();
        };

        // Single-section kinds (`is_misc`) have nothing to collapse. Their names are the header's text, so
        // this is the same test `Ignore::key` makes.
        let collapse = read
            && duplicate_mode.is_remove()
            && !RPGMFileType::iter()
                .filter(|kind| kind.is_misc())
                .any(|kind| name.starts_with(<&'static str>::from(kind)));

        if !collapse {
            return line.to_owned();
        }

        // Split after the separator, which may hold a `:` itself. A hand-written file may leave the id off entirely.
        let name = name.split_once(':').map_or(name, |(name, _)| name);
        format!(
            "{comment}{sep}{name}",
            comment = get_ignore_entry_comment(),
            sep = get_line_separator()
        )
    }

    let mut ignore_map = IgnoreMap::default();

    let mut current: Option<usize> = None;

    // Left in, a byte order mark hides the first header, and a purge would rewrite the file without its section.
    let content = crate::strip_bom(ignore_file_content);

    for line in content.lines().filter(|line| !line.is_empty()) {
        if is_marker_line(line, get_ignore_entry_comment()) {
            let entry = ignore_map.entry(section_key(line, duplicate_mode, read));

            current = Some(entry.index());
            entry.or_default();
        } else if let Some(index) = current {
            // Lines before the first header belong to no section, so they are
            // dropped rather than inventing one.
            if let Some((_, entry)) = ignore_map.get_index_mut(index) {
                entry.insert_line(line);
            }
        }
    }

    ignore_map
}

/// Extracts the game title from a `Game.ini` file's content.
///
/// Doubles as a practical way to guess an XP/VX project's [`Base::set_read_encoding`](super::Base::set_read_encoding)
/// (see the "Text encoding" section of the crate documentation for the underlying
/// problem): every other `Game.ini` entry is ASCII, so the title is the one place
/// non-ASCII bytes can turn up at all, and when it does contain them, it was RPG
/// Maker's own editor - running on the original developer's machine - that wrote
/// them, in whatever codepage that machine's locale used at the time (Shift-JIS
/// for a Japanese developer, Windows-1251 for a Russian one, and so on). Feeding
/// the returned bytes to each codepage `encoding_rs` supports and keeping whichever
/// one decodes without errors (ideally with a human sanity-check of the result, or
/// falling back to a language-specific heuristic when more than one decodes
/// cleanly) recovers that same codepage - not with certainty, since a purely-ASCII
/// title gives no signal either way, but it is the same trick used in practice.
///
/// # Parameters
///
/// - `ini_file_content` - raw byte content of the INI file to parse.
///
/// # Returns
///
/// - [`Vec<u8>`] - vector of extracted title's bytes on success. Title may not be UTF-8.
/// - [`Error`] - otherwise.
///
/// # Errors
///
/// - [`Error::NoTitle`] - if no "Title" entry is found in the INI file.
///
/// # Example
///
/// ```no_run
/// use rvpacker_txt_rs_lib::{get_ini_title, Error};
/// use std::fs::read;
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let ini_content = read("C:/Game/Game.ini")?;
///     let title = get_ini_title(&ini_content)?;
///     Ok(())
/// }
/// ```
pub fn get_ini_title(ini_file_content: &[u8]) -> Result<Vec<u8>, Error> {
    find_ini_value(ini_file_content, b"title").ok_or(Error::NoTitle)
}

/// Extracts the game title from an RM2K/2003 `RPG_RT.ini` file's content
/// (the `GameTitle` key).
///
/// See [`get_ini_title`]'s docs for why the title is returned as raw bytes
/// rather than a decoded [`String`] - the same reasoning applies here.
///
/// # Parameters
///
/// - `ini_file_content` - raw byte content of the INI file to parse.
///
/// # Returns
///
/// - [`Vec<u8>`] - vector of extracted title's bytes on success. Title may not be UTF-8.
/// - [`Error`] - otherwise.
///
/// # Errors
///
/// - [`Error::NoTitle`] - if no "`GameTitle`" entry is found in the INI file.
///
/// # Example
///
/// ```no_run
/// use rvpacker_txt_rs_lib::{get_ini_title_rm2k, Error};
/// use std::fs::read;
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let ini_content = read("C:/Game/RPG_RT.ini")?;
///     let title = get_ini_title_rm2k(&ini_content)?;
///     Ok(())
/// }
/// ```
pub fn get_ini_title_rm2k(ini_file_content: &[u8]) -> Result<Vec<u8>, Error> {
    find_ini_value(ini_file_content, b"gametitle").ok_or(Error::NoTitle)
}

/// Finds `key`'s value in an INI file's content. The whole key must match, ignoring case and the spaces around it,
/// so `Title` doesn't pick up a `TitleFont=` line.
fn find_ini_value(ini_file_content: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let content = ini_file_content
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(ini_file_content);
    // Empty pieces from a `\r\n` have no `=`, so they never match.
    content.split(|&b| b == b'\n' || b == b'\r').find_map(|line| {
        let separator = line.iter().position(|&b| b == b'=')?;

        line[..separator]
            .trim_ascii()
            .eq_ignore_ascii_case(key)
            .then(|| line[separator + 1..].trim_ascii().to_vec())
    })
}

/// Extracts the game title from a `System.json` file's content.
///
/// # Parameters
///
/// - `system_file_content` - JSON string content of the system file
///
/// # Returns
///
/// - [`String`] game title extracted from the "gameTitle" field if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::JsonParse`] - if parsing `system_file_content` failed.
/// - [`Error::NoTitle`] - if the parsed JSON doesn't contain "gameTitle" key.
///
/// # Example
///
/// ```no_run
/// use rvpacker_txt_rs_lib::{get_system_title, Error};
/// use std::fs::read_to_string;
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let system_file_content = read_to_string("C:/Game/www/data/System.json")?;
///     let title = get_system_title(&system_file_content)?;
///     Ok(())
/// }
/// ```
pub fn get_system_title(system_file_content: &str) -> Result<String, Error> {
    // MZ includes Byte Order Mark in files.
    let system_file_content = crate::strip_bom(system_file_content);

    let system_file_value: SerdeValue = from_str(system_file_content)?;

    system_file_value["gameTitle"]
        .as_str()
        .map(Into::into)
        .ok_or(Error::NoTitle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ignore_keeps_header_without_separator_verbatim() {
        let marker = get_ignore_entry_comment();
        let raw = format!("{marker}\nignored line\n");
        let map = parse_ignore(&raw, DuplicateMode::Remove, true);
        let entry = map.get(marker).expect("header without separator kept verbatim");
        assert!(entry.contains("ignored line"));
    }

    #[test]
    fn filter_maps_and_rm2k_maps_skip_wrong_extension_and_digit_length() {
        let dir = std::env::temp_dir().join(format!("rvpacker_file_filter_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Map001.json"), b"{}").unwrap();
        std::fs::write(dir.join("Map001.txt"), b"").unwrap();
        std::fs::write(dir.join("Map01.lmu"), b"").unwrap();
        std::fs::write(dir.join("Map0001.lmu"), b"").unwrap();

        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().map(Result::unwrap).collect();
        let mvmz: Vec<_> = filter_maps(entries.iter(), "json")
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(mvmz, vec!["Map001.json"]);

        let rm2k: Vec<_> = filter_rm2k_maps(entries.iter())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(rm2k, vec!["Map0001.lmu"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
