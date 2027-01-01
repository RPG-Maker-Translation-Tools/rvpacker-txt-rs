//! Parse translation files and apply them on write.
//!
//! Its work shows through the `process_*` methods of [`Base`](crate::core::Base):
//!
//! ```
//! use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
//!
//! let items = br#"[null,{"id":1,"name":"Potion","description":"",  "note":""}]"#;
//! let mut base = Base::new(Mode::read(), EngineType::MVMZ);
//! let rows = base.process_other("Items.json", items, None)?.expect("one item");
//! let translation = std::str::from_utf8(rows.as_ref()).unwrap().replace("Potion<#>", "Potion<#>Elixir");
//!
//! base.mode = Mode::Write;
//! let file = base.process_other("Items.json", items, Some(&translation))?.expect("rebuilt file");
//! let file = std::str::from_utf8(file.as_ref()).unwrap();
//! assert!(file.contains("Elixir"));
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

use super::{
    Base, CustomReplace, DISPLAY_NAME_POS, LineSplitter, RM2K_GAME_TITLE_ID, SYSTEM_GAME_TITLE_ID, TranslationLine,
    push_entries, push_metadata,
};
use super::{
    base::{Accumulated, Ignore},
    text::{has_translation, without_blank_lines},
};
use crate::{
    BaseFlags, CommentPos, Comments, ProcessedData,
    constants::{AT_POSITION_MSG, COULD_NOT_SPLIT_LINE_MSG, IN_FILE_MSG},
    get_line_separator,
    types::{
        DuplicateMode, Error, FastBuildHasher, HashMap, HashSet, Lines, RPGMFileType, TranslationEntry, TranslationMap,
        is_marker_line,
    },
};
use crate::{
    get_comment_prefix, get_event_id_comment, get_event_name_comment, get_event_pos_comment, get_id_comment,
    get_map_display_name_comment_prefix, get_map_order_comment, get_name_comment,
};
use indexmap::map::Entry;
use log::warn;
use rayon::prelude::*;
use smallvec::{SmallVec, smallvec};
use std::{
    borrow::Cow,
    mem::{replace, take, transmute},
    ops::{ControlFlow, Range},
    sync::Arc,
};

type DedupLeftoverKeys = HashMap<u32, Vec<Cow<'static, str>>>;
type DedupAccumulatedMap = indexmap::IndexMap<Cow<'static, str>, (u32, TranslationEntry), FastBuildHasher>;
type SkippedDedup<'a> = Option<(&'a HashSet<Cow<'static, str>>, &'a DedupAccumulatedMap)>;

/// One section of a translation file, parsed by [`Base::parse_section`].
struct ParsedSection {
    id: u32,
    /// The comments above the first entry, and the positional metadata it took. [`None`] without entries.
    first: Option<(Vec<String>, Comments)>,
    /// The positional metadata, when no entry took it.
    pending: Comments,
    /// The comments above the section's first entry, when it has no entries to take them.
    top_level: Vec<String>,
    /// The comments after the section's last entry.
    trailing: Vec<String>,
    entries: TranslationMap,
    event_headers: HashMap<u32, Vec<String>>,
}

pub(super) fn has_translated_display_name(metadata: &[String]) -> bool {
    metadata.get(DISPLAY_NAME_POS).is_some_and(|name| {
        let name = name.strip_prefix(get_map_display_name_comment_prefix()).unwrap_or(name);
        // As on parse: any filled column counts, even when the last one is empty.
        name.split_once(get_line_separator())
            .is_some_and(|(_, fields)| has_translation(fields))
    })
}

pub(super) fn event_header_lines(
    id: impl std::fmt::Display,
    name: &str,
    x: impl std::fmt::Display,
    y: impl std::fmt::Display,
) -> Vec<String> {
    let separator = get_line_separator();
    vec![
        format!("{}{separator}{id}", get_event_id_comment()),
        format!("{}{separator}{name}", get_event_name_comment()),
        format!("{}{separator}{x},{y}", get_event_pos_comment()),
    ]
}

fn event_id(line: &str) -> Option<u32> {
    line.strip_prefix(get_event_id_comment())?
        .strip_prefix(get_line_separator())?
        .trim_end()
        .parse()
        .ok()
}

pub(super) fn event_key(id: u32, source: &str) -> String {
    let mut key = String::new();
    event_key_into(&mut key, id, source);
    key
}

/// [`event_key`] written into `key` after clearing it, so a caller looking up many lines reuses one allocation.
pub(super) fn event_key_into(key: &mut String, id: u32, source: &str) {
    use std::fmt::Write as _;

    key.clear();
    let _ = write!(key, "\0{id}\0{source}");
}

pub(super) fn map_source_key(source: Cow<'_, str>) -> Cow<'_, str> {
    if source.starts_with('\0') {
        Cow::Owned(format!("\0{source}"))
    } else {
        source
    }
}

fn unescape_map_source_key(key: &str) -> &str {
    key.strip_prefix("\0\0").map_or(key, |_| &key[1..])
}

fn legacy_dedup_key(source: &str, lines: &Lines, accumulated_map: &DedupAccumulatedMap) -> Option<String> {
    if accumulated_map.contains_key(source) {
        return None;
    }
    let old = without_blank_lines(source)?;
    (!lines.contains(old.as_str()) && accumulated_map.contains_key(old.as_str())).then_some(old)
}

fn scoped_source(key: &str) -> Option<(u32, &str)> {
    let (id, source) = key.strip_prefix('\0')?.split_once('\0')?;
    Some((id.parse().ok()?, source))
}

fn unscope_key<'a>(
    key: &'a str,
    headers: Option<&HashMap<u32, Vec<String>>>,
    event_scopes: bool,
) -> (Option<u32>, &'a str) {
    headers
        .and_then(|headers| scoped_source(key).filter(|(id, _)| headers.contains_key(id)))
        .map_or_else(
            || {
                (
                    None,
                    if event_scopes {
                        unescape_map_source_key(key)
                    } else {
                        key
                    },
                )
            },
            |(id, source)| (Some(id), source),
        )
}

fn push_scoped_entry(
    output: &mut Vec<u8>,
    key: &str,
    entry: &TranslationEntry,
    current_event: &mut Option<u32>,
    headers: Option<&HashMap<u32, Vec<String>>>,
    event_scopes: bool,
) {
    let (id, source) = unscope_key(key, headers, event_scopes);
    if id != *current_event {
        if let Some(lines) = id.and_then(|id| headers?.get(&id)) {
            for line in lines {
                output.extend_from_slice(line.as_bytes());
                output.push(b'\n');
            }
        } else {
            use std::io::Write as _;
            let _ = writeln!(output, "{}{}", get_event_id_comment(), get_line_separator());
        }
        *current_event = id;
    }

    push_entries(output, source, entry);
}

/// Writes the comments that followed a section's last entry.
fn push_trailing(output: &mut Vec<u8>, comments: Option<Vec<String>>) {
    for comment in comments.into_iter().flatten() {
        output.extend_from_slice(comment.as_bytes());
        output.push(b'\n');
    }
}

fn block_has_written_lines(flushed: &FlushedLines, lines: &Lines, skipped: SkippedDedup<'_>) -> bool {
    let Some((skipped_sources, accumulated_map)) = skipped else {
        return !flushed.is_empty();
    };

    (0..flushed.len()).any(|index| {
        let source = flushed.get(lines, index);
        !skipped_sources.contains(source)
            || accumulated_map
                .get(source)
                .is_some_and(|(_, entry)| has_translation(&entry.translation))
    })
}

fn push_event_header(
    output: &mut Vec<u8>,
    header: Vec<String>,
    (rest, lines, skipped): (&[Accumulated], &Lines, SkippedDedup<'_>),
    (current_event, written_event): (&mut Option<u32>, &mut Option<u32>),
) {
    *current_event = header.first().and_then(|line| event_id(line));
    if rest
        .first()
        .is_none_or(|next| block_has_written_lines(&next.lines, lines, skipped))
    {
        for line in header {
            output.extend_from_slice(line.as_bytes());
            output.push(b'\n');
        }
        *written_event = *current_event;
    }
}

/// Lines flushed for one accumulated entry.
///
/// The duplicate-removing path leaves its lines in [`Base::lines`] and records only
/// the range they occupy, so they are never copied; the duplicate-allowing path
/// drains them out and owns them.
pub enum FlushedLines {
    Owned(Vec<String>),
    Range(Range<usize>),
}

impl FlushedLines {
    pub(crate) const EMPTY: Self = Self::Range(0..0);

    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Owned(lines) => lines.len(),
            Self::Range(range) => range.len(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `store` must be the [`Base::lines`] these were flushed from.
    pub(crate) fn get<'a>(&'a self, store: &'a Lines, index: usize) -> &'a str {
        match self {
            Self::Owned(lines) => &lines[index],
            Self::Range(range) => &store[range.start + index],
        }
    }
}

impl Base {
    /// Initializes translation by filling `self.translation.maps` with parsed maps from `translation`.
    ///
    /// # Parameters
    ///
    /// - `translation` - translation file content to parse.
    ///
    pub(crate) fn initialize_translation(&mut self, translation: Option<&str>) -> Result<(), Error> {
        let result = self.parse_translation(translation);

        // A half-parsed file must not read as initialized, or the next call would skip it and proceed with no maps.
        if result.is_err() {
            self.translation.reset();
        }

        result
    }

    fn parse_translation(&mut self, translation: Option<&str>) -> Result<(), Error> {
        if self.mode.is_default() || self.translation.initialized {
            return Ok(());
        }

        let Some(translation) = translation else {
            return Err(Error::NoTranslation);
        };

        // Notepad saves a UTF-8 byte order mark. Left in, it hides the first section's id line from the parser below.
        let translation = crate::strip_bom(translation);

        self.translation.initialized = true;

        // Owning a copy here - once per translation file, not once per parsed line -
        // is what lets every `TranslationMap` entry below borrow a `&'static str`
        // slice of it instead of allocating a `String` per entry.
        //
        // SAFETY: `buf` is transmuted to `'static` so it can be stored alongside the
        // `TranslationMap`s that borrow from it, but it never actually outlives the
        // `Arc<str>` it points into: `Arc<str>` avoids `Unique` retags if `Base` is
        // moved while a translation is active, and `self.translation.buffer` is
        // replaced only by `Translation::reset`, which unconditionally clears
        // `maps`/`write_lookup` (every possible borrower, including
        // `Output::accumulated`'s entries, which are only ever populated from
        // `self.translation.maps`) in the same call, before the next
        // `initialize_translation` installs a new buffer. So no borrow derived from
        // `buf` is ever observed after its buffer is gone.
        self.translation.buffer = Some(Arc::from(translation));
        let buf: &str = self.translation.buffer.as_deref().unwrap();
        let translation: &'static str = unsafe { transmute::<&str, &'static str>(buf) };

        let id_comment = get_id_comment();
        let mut bounds = Vec::new();
        let mut seen = HashSet::default();
        let mut current: Option<(u32, usize, usize)> = None;
        let mut warned = false;

        // A section is an id line and the lines up to the next one. Lines before the first id line belong to none.
        for (i, line) in translation.lines().enumerate() {
            if !is_marker_line(line, id_comment) {
                if current.is_none() && !warned && !line.trim().is_empty() {
                    warn!("Line {} comes before the first section and is ignored.", i + 1);
                    warned = true;
                }

                continue;
            }

            let offset = line.as_ptr() as usize - translation.as_ptr() as usize;

            if let Some((id, first_line, start)) = current.take() {
                bounds.push((id, first_line, &translation[start..offset]));
            }

            let id = line
                .strip_prefix(id_comment)
                .and_then(|n| n.strip_prefix(get_line_separator()))
                .and_then(|n| n.trim_end().parse::<u32>().ok())
                .ok_or(Error::InvalidTranslation(i + 1))?;

            // A second section would silently replace the first one's entries.
            if !seen.insert(id) {
                return Err(Error::DuplicateSection { id, line: i + 1 });
            }

            let after = offset + line.len();
            let newline = if translation[after..].starts_with("\r\n") {
                2
            } else {
                usize::from(translation[after..].starts_with('\n'))
            };

            current = Some((id, i + 1, after + newline));
        }

        if let Some((id, first_line, start)) = current {
            bounds.push((id, first_line, &translation[start..]));
        }

        // Sections parse independently, so they parse in parallel; recording them stays in file order.
        let sections = {
            let this = &*self;

            bounds
                .into_par_iter()
                .map(|(id, first_line, text)| this.parse_section(&this.splitter, id, first_line, text))
                .collect::<Result<Vec<_>, Error>>()?
        };

        for section in sections {
            let ParsedSection {
                id,
                first,
                pending,
                top_level,
                trailing,
                entries,
                event_headers,
            } = section;

            if !event_headers.is_empty() {
                self.translation.event_headers.insert(id, event_headers);
            }

            if let Some((top_level_comments, metadata)) = first {
                self.translation.top_level_comments.insert(id, top_level_comments);
                self.translation.metadata.insert(id, metadata);
            }

            if !top_level.is_empty() {
                self.translation.top_level_comments.insert(id, top_level);
            }

            if !trailing.is_empty() {
                self.translation.trailing_comments.insert(id, trailing);
            }

            // A section without entries is kept for its metadata, unless writing and its display name has no
            // translation either.
            if entries.is_empty() {
                let metadata = self.translation.metadata.entry(id).or_insert(pending);

                if self.mode.is_write() && !has_translated_display_name(metadata) {
                    continue;
                }
            }

            self.translation.maps.insert(id, entries);
        }

        // Rows read without events would never match the file's per-event rows: every line would be added again,
        // untranslated, and its translation moved to the leftovers.
        self.auto_map_events =
            self.mode.is_append() && self.file_type.is_rpgm_map() && !self.translation.event_headers.is_empty();

        self.build_write_lookup();

        Ok(())
    }

    /// Parses one section's lines - everything after its id line - with `self` only borrowed, so sections parse in
    /// parallel. `first_line` is the index of its first line in the file, for error positions.
    // One loop over a section's lines; splitting it would scatter the state it threads through.
    #[allow(clippy::too_many_lines)]
    fn parse_section(
        &self,
        splitter: &LineSplitter,
        id: u32,
        first_line: usize,
        text: &'static str,
    ) -> Result<ParsedSection, Error> {
        let mut entries = TranslationMap::default();
        let mut top_level_comments: Vec<String> = Vec::new();
        let mut comments: Comments = smallvec![String::new(); 3];
        let mut first = None;
        let mut current_event = None;
        let mut event_headers: HashMap<u32, Vec<String>> = HashMap::default();
        let event_scopes = self.event_scopes();

        for (offset, line) in text.lines().enumerate() {
            let i = first_line + offset;

            if line.starts_with(get_comment_prefix()) {
                if event_scopes && is_marker_line(line, get_event_id_comment()) {
                    current_event = event_id(line);
                }
                let event_header = self.file_type.is_rpgm_map()
                    && [
                        get_event_id_comment(),
                        get_event_name_comment(),
                        get_event_pos_comment(),
                    ]
                    .into_iter()
                    .any(|c| is_marker_line(line, c));

                // Neither a purge nor a deduplicated append without `map_events` can generate them again, so keep them
                // as ordinary comments in those cases.
                if event_header
                    && (event_scopes || self.mode.is_write() || (self.mode.is_append() && self.effective_map_events()))
                {
                    if let Some(id) = current_event {
                        // One line of each kind, or a block repeated by leftovers would pile up on every append. The
                        // first one wins, as the game's current header comes before the leftovers.
                        let headers = event_headers.entry(id).or_default();
                        let prefix = get_comment_prefix();
                        let sep = get_line_separator();
                        let kind = line.strip_prefix(prefix).unwrap_or(line).split(sep).next();

                        if !headers
                            .iter()
                            .any(|header| header.strip_prefix(prefix).unwrap_or(header).split(sep).next() == kind)
                        {
                            headers.push(line.to_owned());
                        }
                    }
                    continue;
                }

                if first.is_none() {
                    let pos = CommentPos::from_str(line);

                    if pos == CommentPos::None {
                        top_level_comments.push(line.to_string());
                        continue;
                    }

                    if pos == CommentPos::DisplayName {
                        // With no closing marker the line past its prefix is
                        // already the stored form, `{source}{SEP}{translation}`.
                        comments[pos as usize] = line[get_map_display_name_comment_prefix().len()..].to_string();
                    } else {
                        let marker_len = if pos == CommentPos::Name {
                            get_name_comment().len()
                        } else {
                            get_map_order_comment().len()
                        };
                        let value = line[marker_len..]
                            .strip_prefix(get_line_separator())
                            .ok_or(Error::InvalidTranslation(i + 1))?;
                        comments[pos as usize] = value.to_string();
                    }
                } else {
                    comments.push(line.to_string());
                }

                continue;
            }

            let split = if self.mode.is_write() {
                splitter.split(line, true)
            } else {
                splitter.split_for_rewrite(line)
            };
            let (source, translation) = match split {
                TranslationLine::Split { source, translation } => (source, translation),
                TranslationLine::Untranslated => continue,
                TranslationLine::Malformed => {
                    warn!(
                        "{COULD_NOT_SPLIT_LINE_MSG}\n{AT_POSITION_MSG}: {i}\n{IN_FILE_MSG}: {file}",
                        i = i + 1,
                        file = self.file_type.txt_filename()
                    );

                    // Append and purge rewrite the file, so the line is kept like a comment, or it would be erased.
                    if !self.mode.is_write() && !line.trim().is_empty() {
                        if first.is_none() {
                            top_level_comments.push(line.to_owned());
                        } else {
                            comments.push(line.to_owned());
                        }
                    }
                    continue;
                }
            };

            // The first entry takes the section's positional metadata and the comments above it.
            if first.is_none() {
                first = Some((take(&mut top_level_comments), comments.drain(..).collect()));
            }

            let source = match current_event {
                Some(id) => Cow::Owned(event_key(id, &source)),
                None if event_scopes => map_source_key(source),
                None => source,
            };
            let entry = TranslationEntry {
                // The three leading slots are positional metadata
                // (name/order/display name) and are only ever filled for the
                // first entry of a section, which consumes them above. For
                // every other entry they are empty placeholders that
                // `push_entries` would skip anyway, so dropping them here
                // avoids allocating a Vec of empty strings per entry.
                comments: replace(&mut comments, smallvec![String::new(); 3])
                    .into_iter()
                    .filter(|comment| !comment.is_empty())
                    .map(Cow::Owned)
                    .collect(),
                translation,
            };

            match entries.entry(source) {
                Entry::Vacant(slot) => {
                    slot.insert(entry);
                }
                // A repeated line: the later copy wins unless it would replace a translation with nothing. Both keep
                // their comments.
                Entry::Occupied(mut slot) => {
                    let kept = slot.get_mut();
                    kept.comments.extend(entry.comments);

                    if has_translation(&entry.translation) || !has_translation(&kept.translation) {
                        kept.translation = entry.translation;
                    }
                }
            }
        }

        // Past the three positional slots, what is left is the comments no entry followed.
        let trailing = if first.is_some() {
            comments.drain(3..).collect()
        } else {
            Vec::new()
        };

        Ok(ParsedSection {
            id,
            first,
            pending: comments,
            top_level: top_level_comments,
            trailing,
            entries,
            event_headers,
        })
    }

    /// Flattens `self.translation.maps` into `self.translation.write_lookup`.
    ///
    /// Only relevant on write with [`DuplicateMode::Remove`], where [`Base::get_key`]
    /// has to resolve a key against *every* parsed map. Doing that by scanning is
    /// `O(maps)` per lookup, i.e. quadratic over the whole file set; flattening once
    /// makes it a single hash lookup.
    ///
    /// Entries are moved rather than cloned, so this costs no extra memory: with
    /// [`DuplicateMode::Remove`] the per-id maps are only consulted for presence on
    /// write, never for content.
    pub(super) fn build_write_lookup(&mut self) {
        if !self.mode.is_write() || !self.duplicate_mode.is_remove() || self.file_type.is_misc() {
            return;
        }

        let total: usize = self.translation.maps.values().map(TranslationMap::len).sum();

        self.translation.write_lookup = TranslationMap::with_capacity_and_hasher(total, FastBuildHasher::default());

        for map in self.translation.maps.values_mut() {
            // `or_insert` keeps the first occurrence. A write only parses translated lines, so that is the first
            // translated one, as on append.
            for (source, translation) in map.drain(..) {
                self.translation.write_lookup.entry(source).or_insert(translation);
            }
        }
    }

    /// Sets `self.translation_map` to the entry from `self.translation.maps`.
    ///
    /// If `self.mode` is [`Mode::Purge`], it will push entries from `self.translation_map` to `self.output.accumulated` and break.
    ///
    /// If `self.flags` contains any of ignore flags, it will also set `self.ignore_entry`.
    ///
    /// # Parameters
    ///
    /// - `id` - ID of the entry to get.
    ///
    /// # Returns
    ///
    /// - [`ControlFlow::Break`]
    ///     - If mode is [`Mode::Write`] and `id` is not in `self.translation.maps`, unless `id` is a map: a map can be
    ///       translated by a line it shares with another map, so it is walked and decided there.
    ///     - If `id` is skipped.
    ///     - If mode is [`Mode::Purge`].
    /// - [`ControlFlow::Continue`] - In other situations.
    ///
    pub(super) fn get_translation_map(&mut self, id: u32) -> ControlFlow<()> {
        let is_skipped = self.is_skipped_section(id);
        let entry = self.translation.maps.entry(id);
        let index = entry.index();

        // Select the map for `id`, creating it if we're not writing.
        match entry {
            Entry::Occupied(_) => {}
            Entry::Vacant(entry) => {
                if is_skipped {
                    if (self.mode.is_append() || self.mode.is_purge())
                        && (self.translation.metadata.contains_key(&id)
                            || self.translation.top_level_comments.contains_key(&id)
                            || self.translation.trailing_comments.contains_key(&id))
                    {
                        let metadata = self.get_metadata(id);
                        self.output.accumulated.push(Accumulated {
                            id,
                            metadata,
                            lines: FlushedLines::EMPTY,
                            map: TranslationMap::default(),
                            event_header: None,
                        });
                    }

                    self.output.total_length = self.output.lines.len();
                    return ControlFlow::Break(());
                }

                // With duplicates removed, a line of an entry with no section of its own may still be translated
                // through an earlier section, so the entry is processed. Its caller decides whether it's written.
                let shares_lines = !self.duplicate_mode.is_allow() && !self.file_type.is_misc();

                if self.mode.is_write() && !self.file_type.is_rpgm_map() && !shares_lines {
                    return ControlFlow::Break(());
                }

                entry.insert(TranslationMap::default());
            }
        }

        self.translation.map_index = index;

        if is_skipped {
            if self.mode.is_append() || self.mode.is_purge() {
                let metadata = self.get_metadata(id);

                let map = take(self.translation_map_mut());
                self.output.accumulated.push(Accumulated {
                    id,
                    metadata,
                    lines: FlushedLines::EMPTY,
                    map,
                    event_header: None,
                });
            }

            self.output.total_length = self.output.lines.len();
            return ControlFlow::Break(());
        }

        self.get_ignore_entry(id);

        if self.mode.is_purge() {
            self.flush_translation(id);
            return ControlFlow::Break(());
        }

        ControlFlow::Continue(())
    }

    pub(super) fn get_metadata(&mut self, id: u32) -> Comments {
        let Some(mut comments) = self.translation.metadata.remove(&id) else {
            return SmallVec::default();
        };

        comments
            .iter_mut()
            // Only the three positional slots get a prefix.
            .zip([CommentPos::Name, CommentPos::Order, CommentPos::DisplayName])
            .filter(|(x, _)| !x.is_empty())
            .for_each(|(x, pos)| {
                *x = match pos {
                    CommentPos::Name => {
                        format!(
                            "{comment}{sep}{x}",
                            comment = get_name_comment(),
                            sep = get_line_separator()
                        )
                    }

                    CommentPos::Order => {
                        format!(
                            "{comment}{sep}{x}",
                            comment = get_map_order_comment(),
                            sep = get_line_separator()
                        )
                    }

                    CommentPos::DisplayName => {
                        format!("{comment}{x}", comment = get_map_display_name_comment_prefix())
                    }

                    CommentPos::None => unreachable!(),
                }
            });

        comments
    }

    fn estimate_output_size(accumulated: &[Accumulated], lines: &Lines) -> usize {
        // Exact on a plain read; a floor once translations or comments are appended, and the vector grows from there.
        let separator_len = get_line_separator().len();
        accumulated
            .iter()
            .map(|entry| {
                let metadata: usize = entry.metadata.iter().map(|comment| comment.len() + 1).sum();
                let header: usize = entry.event_header.iter().flatten().map(|line| line.len() + 1).sum();
                let sources: usize = (0..entry.lines.len())
                    .map(|index| entry.lines.get(lines, index).len() + separator_len + 2)
                    .sum();
                let entries: usize = entry
                    .map
                    .iter()
                    .map(|(source, entry)| source.len() + entry.translation.len() + separator_len + 2)
                    .sum();

                metadata + header + sources + entries
            })
            .sum()
    }

    const fn event_scopes(&self) -> bool {
        self.file_type.is_rpgm_map() && self.duplicate_mode.is_allow()
    }

    pub(super) fn is_skipped_section(&self, id: u32) -> bool {
        self.skip_events
            .get(&self.file_type)
            .is_some_and(|ids| ids.contains(&id))
            || (self.file_type.is_any_map() && self.skip_maps.contains(&id))
    }

    fn push_skipped_section(
        &mut self,
        output: &mut Vec<u8>,
        id: u32,
        meta: &[String],
        map: &TranslationMap,
        written_event: &mut Option<u32>,
        last_of_id: bool,
    ) {
        push_metadata(
            output,
            id,
            meta,
            &self.translation.top_level_comments.remove(&id).unwrap_or_default(),
        );

        let event_scopes = self.event_scopes();
        for (source, translation) in map {
            push_scoped_entry(
                output,
                source,
                translation,
                written_event,
                self.translation.event_headers.get(&id),
                event_scopes,
            );
        }

        if last_of_id {
            push_trailing(output, self.translation.trailing_comments.remove(&id));
        }
    }

    fn flatten_dedup_maps(&mut self) -> (DedupLeftoverKeys, DedupAccumulatedMap) {
        // Each id's sources in file order, so its leftovers are found without scanning every entry of every id.
        let mut leftover_keys: DedupLeftoverKeys = HashMap::default();
        let len: usize = self.translation.maps.values().map(TranslationMap::len).sum();
        let mut accumulated_map: DedupAccumulatedMap =
            indexmap::IndexMap::with_capacity_and_hasher(len, FastBuildHasher::default());

        for (id, map) in self.translation.maps.drain(..) {
            let keys = leftover_keys.entry(id).or_default();

            for (key, value) in map {
                keys.push(key.clone());

                // The first translated copy wins, as on write: an empty copy must not replace it. The comments of both
                // are kept.
                match accumulated_map.entry(key) {
                    Entry::Vacant(slot) => {
                        slot.insert((id, value));
                    }
                    Entry::Occupied(mut slot) => {
                        let kept = slot.get_mut();

                        if has_translation(&kept.1.translation) {
                            kept.1.comments.extend(value.comments);
                        } else {
                            let mut comments = take(&mut kept.1.comments);
                            *kept = (id, value);
                            comments.append(&mut kept.1.comments);
                            kept.1.comments = comments;
                        }
                    }
                }
            }
        }

        (leftover_keys, accumulated_map)
    }

    fn finish_purge(&mut self) -> ProcessedData {
        let mut unvisited: Vec<u32> = self.translation.metadata.keys().copied().collect();
        unvisited.sort_unstable();
        for id in unvisited {
            let _ = self.get_translation_map(id);
        }

        let mut output = Vec::with_capacity(Self::estimate_output_size(&self.output.accumulated, &self.output.lines));
        let mut accumulated = take(&mut self.output.accumulated);
        let mut carry_id = None;
        let mut written_event = None;

        for i in 0..accumulated.len() {
            let (current, rest) = accumulated[i..].split_first_mut().unwrap();
            let Accumulated {
                id,
                metadata: meta,
                map,
                ..
            } = current;

            if Some(*id) != carry_id {
                carry_id = Some(*id);
                written_event = None;
            }

            let last_of_id = rest.first().is_none_or(|next| next.id != *id);
            let keep_unpurged = self.is_skipped_section(*id)
                || (self.file_type.is_system() && *id == SYSTEM_GAME_TITLE_ID)
                || (self.file_type == RPGMFileType::Rm2kTerms && *id == RM2K_GAME_TITLE_ID);

            if keep_unpurged {
                self.push_skipped_section(&mut output, *id, meta, map, &mut written_event, last_of_id);
                continue;
            }

            let has_display_name = has_translated_display_name(meta);
            if !has_display_name && let Some(slot) = meta.get_mut(DISPLAY_NAME_POS) {
                slot.clear();
            }

            let top_level = self.translation.top_level_comments.remove(id).unwrap_or_default();
            let trailing = last_of_id
                .then(|| self.translation.trailing_comments.remove(id))
                .flatten();
            let has_kept = has_display_name
                || !top_level.is_empty()
                || trailing.is_some()
                || map
                    .values()
                    .any(|entry| has_translation(&entry.translation) || entry.comments.iter().any(|c| !c.is_empty()));

            if !has_kept {
                for (source, _) in take(map) {
                    self.record_purged_ignore(*id, source);
                }
                continue;
            }

            push_metadata(&mut output, *id, meta, &top_level);

            // Parsing reads a comment as part of the next row, whatever header sits between them, so the comments of
            // a removed row wait for the next kept one and land under its header. Above the first kept row they are
            // the section's own, and stay there.
            let mut orphaned = Vec::new();
            let mut kept_row = false;

            for (source, mut translation) in take(map) {
                if has_translation(&translation) {
                    translation.comments.splice(0..0, take(&mut orphaned));
                    kept_row = true;
                    push_scoped_entry(
                        &mut output,
                        &source,
                        &translation,
                        &mut written_event,
                        self.translation.event_headers.get(id),
                        self.event_scopes(),
                    );
                    continue;
                }

                self.record_purged_ignore(*id, source);
                if kept_row {
                    orphaned.append(&mut translation.comments);
                } else {
                    push_entries(
                        &mut output,
                        "",
                        &TranslationEntry {
                            comments: translation.comments,
                            ..Default::default()
                        },
                    );
                }
            }

            push_entries(
                &mut output,
                "",
                &TranslationEntry {
                    comments: orphaned,
                    ..Default::default()
                },
            );

            push_trailing(&mut output, trailing);
        }

        output.pop();
        ProcessedData::TranslationData(output)
    }

    fn record_purged_ignore(&mut self, id: u32, source: Cow<'static, str>) {
        if !self.flags.contains(BaseFlags::CreateIgnore) {
            return;
        }

        let (_, unscoped) = unscope_key(&source, self.translation.event_headers.get(&id), self.event_scopes());
        let moved = if unscoped.len() == source.len() {
            source.into_owned()
        } else {
            unscoped.to_owned()
        };

        if !moved.is_empty() {
            // Keyed on the id being written, not on whichever one was selected last - every purged line used
            // to land in the final section, so nothing matched on the next read. Always per id, as
            // `parse_ignore` loads a purge's file: with duplicates removed this key would collapse, and the
            // loaded sections would be left next to a second one.
            self.ignore
                .entry_for(Ignore::key(self.file_type, id, self.flags, DuplicateMode::Allow))
                .insert(moved);
        }
    }

    fn maybe_push_section_header(
        &mut self,
        output: &mut Vec<u8>,
        (id, meta, flushed): (u32, &Comments, &FlushedLines),
        rest: &[Accumulated],
        lines: &Lines,
        skipped: SkippedDedup<'_>,
        has_leftovers: bool,
    ) {
        let has_display_name = meta.get(DISPLAY_NAME_POS).is_some_and(|c| !c.is_empty());

        // What the file holds that the game no longer has still needs its header, or it would be written
        // under the previous section's.
        let keeps_user_data = self.mode.is_append()
            && (self.translation.top_level_comments.contains_key(&id)
                || self.translation.trailing_comments.contains_key(&id));

        let same_id_has_lines = block_has_written_lines(flushed, lines, skipped)
            // An id's blocks are pushed back to back, so the lookahead stops at the next id.
            || rest
                .iter()
                .take_while(|next| next.id == id)
                .any(|next| block_has_written_lines(&next.lines, lines, skipped));

        let should_push_map =
            self.file_type.is_rpgm_map() && self.effective_map_events() && (same_id_has_lines || has_display_name);

        let should_push_other =
            block_has_written_lines(flushed, lines, skipped) || has_display_name || keeps_user_data || has_leftovers;

        if should_push_map || should_push_other {
            push_metadata(
                output,
                id,
                meta,
                &self.translation.top_level_comments.remove(&id).unwrap_or_default(),
            );
        }
    }

    fn has_section_leftovers(
        &self,
        id: u32,
        map: &TranslationMap,
        (leftover_keys, legacy_claimed): (&DedupLeftoverKeys, &HashSet<String>),
        accumulated_map: &DedupAccumulatedMap,
        (lines, allow_dup): (&Lines, bool),
    ) -> bool {
        if !self.mode.is_append() || self.flags.contains(BaseFlags::SkipObsolete) {
            return false;
        }
        if allow_dup {
            return !map.is_empty();
        }
        leftover_keys.get(&id).is_some_and(|keys| {
            keys.iter().any(|key| {
                !lines.contains(key.as_ref())
                    && !legacy_claimed.contains(key.as_ref())
                    && accumulated_map.get(key).is_some_and(|(owner, _)| *owner == id)
            })
        })
    }

    fn collect_skipped_sources(&self, allow_dup: bool) -> HashSet<Cow<'static, str>> {
        // With duplicates removed, a skipped id is written back with its own lines, which other ids must not repeat.
        let mut skipped_sources: HashSet<Cow<'static, str>> = HashSet::default();

        if !allow_dup && self.mode.is_append() {
            for entry in &self.output.accumulated {
                if self.is_skipped_section(entry.id) {
                    skipped_sources.extend(entry.map.keys().cloned());
                }
            }
        }

        skipped_sources
    }

    #[allow(clippy::too_many_arguments)]
    fn push_section_leftovers(
        &self,
        output: &mut Vec<u8>,
        id: u32,
        carried: &mut TranslationMap,
        used: &[bool],
        written_event: &mut Option<u32>,
        dedup: Option<(
            &mut DedupLeftoverKeys,
            &mut DedupAccumulatedMap,
            &Lines,
            &HashSet<String>,
        )>,
    ) {
        if let Some((leftover_keys, accumulated_map, lines, legacy_claimed)) = dedup {
            for key in leftover_keys.remove(&id).unwrap_or_default() {
                // Active lines (and their legacy no-blank-line fallbacks) belong to whichever active section emits them,
                // so an earlier section that dropped a line must not steal its translation as a leftover.
                if !lines.contains(key.as_ref())
                    && !legacy_claimed.contains(key.as_ref())
                    && accumulated_map.get(&key).is_some_and(|(i, _)| *i == id)
                    && let Some((_, translation)) = accumulated_map.swap_remove(&key)
                {
                    push_entries(output, &key, &translation);
                }
            }
            return;
        }

        let mut taken = used.iter();
        carried.retain(|_, _| !taken.next().is_some_and(|&taken| taken));

        // Grouped, each event's header is written once. The sort is stable.
        if self.translation.event_headers.contains_key(&id) {
            carried.sort_by_cached_key(|key, _| scoped_source(key).map(|(event, _)| event));
        }

        let event_scopes = self.event_scopes();
        for (source, translation) in carried.drain(..) {
            push_scoped_entry(
                output,
                &source,
                &translation,
                written_event,
                self.translation.event_headers.get(&id),
                event_scopes,
            );
        }
    }

    fn push_section_lines(
        output: &mut Vec<u8>,
        (flushed, lines): (&FlushedLines, &Lines),
        current_event: Option<u32>,
        (append, event_scopes): (bool, bool),
        (carried, used): (&TranslationMap, &mut [bool]),
        map_lines: Option<&HashSet<String>>,
        mut dedup: Option<(&HashSet<Cow<'static, str>>, &mut DedupAccumulatedMap)>,
    ) {
        let empty = TranslationEntry::default();
        let mut key_buf = String::new();
        let mut flushed_set: Option<HashSet<&str>> = None;

        for line_index in 0..flushed.len() {
            let mut source = flushed.get(lines, line_index);
            let deduplicated;
            let legacy;

            let translation = if !append {
                &empty
            } else if let Some((skipped_sources, accumulated_map)) = dedup.as_mut() {
                // The skipped id writes this line already, unless the translation of it sits here.
                if skipped_sources.contains(source)
                    && !accumulated_map
                        .get(source)
                        .is_some_and(|(_, entry)| has_translation(&entry.translation))
                {
                    accumulated_map.swap_remove(source);
                    continue;
                }

                // A dialogue translated before blank lines were kept keeps the row it has: a new one would leave it
                // behind, to be dropped with `SkipObsolete`.
                if let Some(old) = legacy_dedup_key(source, lines, accumulated_map) {
                    legacy = old;
                    source = &legacy;
                }

                deduplicated = accumulated_map.swap_remove(source).unzip().1.unwrap_or_default();
                &deduplicated
            } else {
                let mut find = |text: &str| {
                    current_event
                        .and_then(|id| {
                            event_key_into(&mut key_buf, id, text);
                            carried.get_index_of(key_buf.as_str()).map(|index| (index, true))
                        })
                        .or_else(|| {
                            let key = if event_scopes {
                                map_source_key(Cow::Borrowed(text))
                            } else {
                                Cow::Borrowed(text)
                            };
                            carried.get_index_of(key.as_ref()).map(|index| (index, false))
                        })
                };
                let mut found = find(source);

                // A dialogue translated before blank lines were kept keeps the row it has, as above.
                // When an unscoped map-level row matches with event scoping enabled, check every event block of the
                // map so one event cannot steal another event's active row.
                if found.is_none()
                    && let Some(old) = without_blank_lines(source)
                    && let Some((index, scoped)) = find(&old)
                    && !if !scoped && let Some(all_lines) = map_lines {
                        all_lines.contains(old.as_str())
                    } else {
                        flushed_set
                            .get_or_insert_with(|| (0..flushed.len()).map(|i| flushed.get(lines, i)).collect())
                            .contains(old.as_str())
                    }
                {
                    legacy = old;
                    source = &legacy;
                    found = Some((index, scoped));
                }

                found.map_or(&empty, |(index, _)| {
                    used[index] = true;
                    &carried[index]
                })
            };

            push_entries(output, source, translation);
        }
    }

    fn collect_legacy_claimed(
        &self,
        lines: &Lines,
        accumulated_map: &DedupAccumulatedMap,
        allow_dup: bool,
    ) -> HashSet<String> {
        let mut legacy_claimed = HashSet::default();
        if !allow_dup && self.mode.is_append() && !self.flags.contains(BaseFlags::SkipObsolete) {
            for line in lines {
                if let Some(old) = legacy_dedup_key(line, lines, accumulated_map) {
                    legacy_claimed.insert(old);
                }
            }
        }
        legacy_claimed
    }

    pub(crate) fn purge_translation(
        &mut self,
        file_type: RPGMFileType,
        translation: &str,
    ) -> Result<ProcessedData, Error> {
        self.reset();
        self.file_type = file_type;
        self.initialize_translation(Some(translation))?;
        Ok(self.finish_purge())
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn finish_translation(&mut self) -> ProcessedData {
        if self.mode.is_purge() {
            return self.finish_purge();
        }

        let allow_dup = self.duplicate_mode.is_allow() || self.file_type.is_misc();
        let (mut leftover_keys, mut accumulated_map) = if allow_dup {
            (HashMap::default(), indexmap::IndexMap::default())
        } else {
            self.flatten_dedup_maps()
        };

        let skipped_sources = self.collect_skipped_sources(allow_dup);

        let mut output = Vec::with_capacity(Self::estimate_output_size(&self.output.accumulated, &self.output.lines));
        let mut accumulated = take(&mut self.output.accumulated);
        let lines = take(&mut self.output.lines);
        let legacy_claimed = self.collect_legacy_claimed(&lines, &accumulated_map, allow_dup);

        let mut prev_id = None;

        // A map with events is flushed once per event, so only the first of an
        // id's blocks carries the translations parsed for that id. They are
        // carried across the whole run instead: appending a map with
        // `map_events` set used to resolve the first event's lines and leave
        // every later event untranslated.
        let mut carried = TranslationMap::default();
        // Which carried entries a line took. They stay in place, so the leftovers keep their file order, and legacy
        // map-wide entries can still supply multiple events.
        let mut used: Vec<bool> = Vec::new();
        let mut carry_id = None;
        let mut current_event = None;
        let mut written_event = None;
        let mut map_lines: Option<HashSet<String>> = None;

        for i in 0..accumulated.len() {
            // Splitting gives the current entry mutably and the lookahead
            // immutably at the same time.
            let (current, rest) = accumulated[i..].split_first_mut().unwrap();
            let id = current.id;
            let (meta, flushed, map, event_header) = (
                &current.metadata,
                &current.lines,
                &mut current.map,
                &mut current.event_header,
            );

            if Some(id) != carry_id {
                carried.clear();
                used.clear();
                carry_id = Some(id);
                current_event = None;
                written_event = None;
                map_lines = (self.mode.is_append()
                    && allow_dup
                    && self.event_scopes()
                    && rest.first().is_some_and(|next| next.id == id))
                .then(|| {
                    let mut set = HashSet::default();
                    for idx in 0..flushed.len() {
                        set.insert(flushed.get(&lines, idx).to_owned());
                    }
                    for next in rest.iter().take_while(|next| next.id == id) {
                        for idx in 0..next.lines.len() {
                            set.insert(next.lines.get(&lines, idx).to_owned());
                        }
                    }
                    set
                });
            }

            // Leftovers belong at the end of the id's run, not after each of
            // its blocks.
            let last_of_id = rest.first().is_none_or(|next| next.id != id);

            if self.is_skipped_section(id) {
                if self.mode.is_append() {
                    self.push_skipped_section(&mut output, id, meta, map, &mut written_event, last_of_id);
                }

                continue;
            }

            if Some(id) != prev_id {
                let has_leftovers = self.has_section_leftovers(
                    id,
                    map,
                    (&leftover_keys, &legacy_claimed),
                    &accumulated_map,
                    (&lines, allow_dup),
                );
                let skipped = (!allow_dup && self.mode.is_append()).then_some((&skipped_sources, &accumulated_map));
                self.maybe_push_section_header(&mut output, (id, meta, flushed), rest, &lines, skipped, has_leftovers);
                prev_id = Some(id);
            }

            if let Some(header) = event_header.take() {
                let skipped = (!allow_dup && self.mode.is_append()).then_some((&skipped_sources, &accumulated_map));
                push_event_header(
                    &mut output,
                    header,
                    (rest, &lines, skipped),
                    (&mut current_event, &mut written_event),
                );
            }

            if !map.is_empty() {
                carried = take(map);
                used.clear();
                used.resize(carried.len(), false);
            }

            Self::push_section_lines(
                &mut output,
                (flushed, &lines),
                current_event,
                (self.mode.is_append(), self.event_scopes()),
                (&carried, &mut used),
                map_lines.as_ref(),
                (!allow_dup).then_some((&skipped_sources, &mut accumulated_map)),
            );

            if last_of_id && self.mode.is_append() && !self.flags.contains(BaseFlags::SkipObsolete) {
                self.push_section_leftovers(
                    &mut output,
                    id,
                    &mut carried,
                    &used,
                    &mut written_event,
                    (!allow_dup).then_some((&mut leftover_keys, &mut accumulated_map, &lines, &legacy_claimed)),
                );
            }

            if last_of_id {
                push_trailing(&mut output, self.translation.trailing_comments.remove(&id));
            }
        }

        if self.mode.is_append() && !self.flags.contains(BaseFlags::SkipObsolete) {
            self.push_unvisited_sections(&mut output, allow_dup, &mut leftover_keys, &mut accumulated_map);
        }

        output.pop();
        ProcessedData::TranslationData(output)
    }

    /// The ids for the entries of a file whose entries have none of their own, such as `Scripts` and `plugins.js`, given
    /// their `names` in game order.
    ///
    /// An entry takes the id of the translation section with its name - the first such section for the first entry of
    /// that name, and so on - so an entry inserted into the game doesn't shift the translations after it. An entry
    /// with no such section gets a new id past all the others, except an unnamed one, which takes the nameless section
    /// at its position. Without a translation that is the position, from 1.
    pub(super) fn ids_by_name<'a>(&self, entries: impl IntoIterator<Item = (&'a str, bool)>) -> Vec<u32> {
        let translation = &self.translation;

        let mut known: Vec<(u32, &str)> = translation
            .metadata
            .iter()
            .filter_map(|(id, comments)| {
                comments
                    .get(CommentPos::Name as usize)
                    .filter(|name| !name.is_empty())
                    .map(|name| (*id, name.as_str()))
            })
            .collect();

        // Descending, so that popping gives the lowest id first.
        known.sort_unstable_by_key(|(id, _)| std::cmp::Reverse(*id));

        let mut by_name: HashMap<&str, Vec<u32>> = HashMap::default();

        for (id, name) in known {
            by_name.entry(name).or_default().push(id);
        }

        let mut last = translation
            .metadata
            .keys()
            .chain(translation.maps.keys())
            .copied()
            .max()
            .unwrap_or(0);

        entries
            .into_iter()
            .enumerate()
            .map(|(index, (name, active))| {
                if !active {
                    last += 1;
                    return last;
                }

                // Compared in the form `update_metadata` records them.
                let name = name.normalize();
                let position = (index + 1) as u32;

                if let Some(ids) = by_name.get_mut(name.as_ref()) {
                    if let Some(pos) = ids.iter().position(|&id| id == position) {
                        return ids.remove(pos);
                    }
                    if let Some(id) = ids.pop() {
                        return id;
                    }
                }

                // An unnamed entry has no name to match, so it takes the nameless section at its position.
                if name.is_empty()
                    && translation.maps.contains_key(&position)
                    && translation
                        .metadata
                        .get(&position)
                        .and_then(|comments| comments.get(CommentPos::Name as usize))
                        .is_none_or(String::is_empty)
                {
                    return position;
                }

                last += 1;
                last
            })
            .collect()
    }

    /// Writes the sections of the translation file that no entry of the game was processed for - an entry the game
    /// removed, a map it left without events - after the processed ones, by id. They are obsolete, but dropping a whole
    /// section would throw its translations away, which only [`BaseFlags::SkipObsolete`] asks for.
    fn push_unvisited_sections(
        &mut self,
        output: &mut Vec<u8>,
        allow_dup: bool,
        leftover_keys: &mut DedupLeftoverKeys,
        accumulated_map: &mut DedupAccumulatedMap,
    ) {
        let translation = &self.translation;
        let mut ids: Vec<u32> = translation
            .metadata
            .keys()
            .chain(translation.top_level_comments.keys())
            .chain(translation.trailing_comments.keys())
            .chain(
                translation
                    .maps
                    .iter()
                    .filter(|(_, map)| !map.is_empty())
                    .map(|(id, _)| id),
            )
            .chain(leftover_keys.keys())
            .copied()
            .collect();

        ids.sort_unstable();
        ids.dedup();

        for id in ids {
            let entries: Vec<(Cow<'static, str>, TranslationEntry)> = if allow_dup {
                self.translation
                    .maps
                    .get_mut(&id)
                    .map(|map| map.drain(..).collect())
                    .unwrap_or_default()
            } else {
                leftover_keys
                    .remove(&id)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|key| {
                        // A source repeated under a later id belongs to that id.
                        if accumulated_map.get(&key).is_some_and(|(owner, _)| *owner == id) {
                            accumulated_map
                                .swap_remove(&key)
                                .map(|(_, translation)| (key, translation))
                        } else {
                            None
                        }
                    })
                    .collect()
            };

            // The name and order alone are not worth a section: a processed id leaves them behind whenever it had
            // nothing to flush. A translated display name is.
            let display_name_translated = self
                .translation
                .metadata
                .get(&id)
                .is_some_and(|metadata| has_translated_display_name(metadata));

            let metadata = self.get_metadata(id);
            let top_level = self.translation.top_level_comments.remove(&id).unwrap_or_default();
            let trailing = self.translation.trailing_comments.remove(&id);

            if entries.is_empty() && top_level.is_empty() && trailing.is_none() && !display_name_translated {
                continue;
            }

            push_metadata(output, id, &metadata, &top_level);

            let mut current_event = None;
            let event_scopes = self.event_scopes();
            for (source, translation) in &entries {
                push_scoped_entry(
                    output,
                    source,
                    translation,
                    &mut current_event,
                    self.translation.event_headers.get(&id),
                    event_scopes,
                );
            }

            push_trailing(output, trailing);
        }
    }

    /// Flushes current `self.translation_map` and `self.output.lines` to `self.output.accumulated` along with metadata and id.
    ///
    /// It's necessary to call [`Base::finish_translation`] once we've finished flushing entries.
    ///
    /// # Parameters
    ///
    /// - `id` - ID of the entry to flush.
    ///
    pub(super) fn flush_translation(&mut self, id: u32) {
        let mut metadata = self.get_metadata(id);

        if self.mode.is_purge() {
            let display_name_translated = has_translated_display_name(&metadata);
            if !display_name_translated && let Some(slot) = metadata.get_mut(DISPLAY_NAME_POS) {
                slot.clear();
            }

            if !self.translation_map().is_empty()
                || display_name_translated
                || self.translation.top_level_comments.contains_key(&id)
                || self.translation.trailing_comments.contains_key(&id)
            {
                let map = take(self.translation_map_mut());
                self.output.accumulated.push(Accumulated {
                    id,
                    metadata,
                    lines: FlushedLines::EMPTY,
                    map,
                    event_header: None,
                });
            }
        } else if self.duplicate_mode.is_allow() || self.file_type.is_misc() {
            let lines = FlushedLines::Owned(self.output.lines.drain(..).collect());

            let map = take(self.translation_map_mut());
            self.output.accumulated.push(Accumulated {
                id,
                metadata,
                lines,
                map,
                event_header: None,
            });
        } else {
            let total_length = self.output.total_length;
            let current_length = self.output.lines.len() - total_length;

            // Left in `self.output.lines`; only the range is recorded, so nothing is copied.
            let lines = FlushedLines::Range(total_length..total_length + current_length);

            self.output.accumulated.push(Accumulated {
                id,
                metadata,
                lines,
                map: TranslationMap::default(),
                event_header: None,
            });

            self.output.total_length += current_length;
        }
    }

    pub(super) fn update_metadata(&mut self, id: u32, metadata_vec: &[(CommentPos, &str)]) {
        let metadata = self
            .translation
            .metadata
            .entry(id)
            .or_insert_with(|| smallvec![String::new(); 3]);

        for &(entry_id, entry) in metadata_vec {
            if entry.is_empty() {
                metadata[entry_id as usize].clear();
                continue;
            }
            if entry_id == CommentPos::DisplayName {
                if self.mode.is_append() {
                    let Some((source, mut translation)) = metadata[entry_id as usize].split_once(get_line_separator())
                    else {
                        metadata[entry_id as usize] = format!("{entry}{sep}", sep = get_line_separator());
                        continue;
                    };

                    if source != entry {
                        translation = "";
                    }

                    metadata[entry_id as usize] = format!("{entry}{sep}{translation}", sep = get_line_separator());
                } else {
                    metadata[entry_id as usize] = format!("{entry}{sep}", sep = get_line_separator());
                }

                continue;
            }

            // Written as a one-line comment, so a line break in a name is stored as the marker.
            metadata[entry_id as usize] = entry.normalize().into_owned();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EngineType, Mode};

    #[test]
    fn initialize_translation_is_idempotent_when_already_initialized() {
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.initialize_translation(Some("<!>ID<#>1\nHello<#>Hola\n")).unwrap();
        // A second call (even with None) is a no-op once initialized.
        base.initialize_translation(None).unwrap();
        assert!(base.translation.initialized);
        assert_eq!(
            base.translation
                .maps
                .get(&1)
                .and_then(|map| map.get("Hello"))
                .map(|entry| entry.translation.as_ref()),
            Some("Hola")
        );
    }
}
