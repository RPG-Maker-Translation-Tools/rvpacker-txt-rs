//! Wolf RPG Editor support, via `fenriir`.
//!
//! Like [`rm2000`](super::rm2000), this works on typed structs and reuses what is engine-agnostic on [`Base`]. One
//! translation file covers one or several game files:
//!
//! - `maps.txt` - every `.mps` map, a section per map, numbered as the system database numbers the maps.
//! - `commonevents.txt` - `BasicData/CommonEvent.dat`, a section per common event.
//! - `database.txt` - the three databases of `BasicData`, a section per database type.
//! - `system.txt` - the strings of `BasicData/Game.dat`.
//!
//! Only text that is shown to the player is taken from events: messages, choices and text pictures. String variables,
//! string conditions and calls by name are left out, since translating them can break the game's logic.

#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "These names use the canonical case-sensitive format extensions."
)]
#![allow(
    clippy::chunks_exact_to_as_chunks,
    reason = "The iterator intentionally processes complete records."
)]
#![allow(
    clippy::redundant_pub_crate,
    reason = "Explicit crate visibility documents the intended module boundary."
)]
#![allow(
    clippy::too_many_lines,
    reason = "Keep the complete format operation or test scenario together."
)]
use super::{Base, string_is_only_symbols, text::canonical_newlines};
use crate::{
    CommentPos, ProcessedData,
    types::{Error, HashMap, RPGMFileType},
};
use encoding_rs::{Encoding, SHIFT_JIS, UTF_8};
use fenriir::{
    error::WolfError,
    rpg::{
        bytes::Bytes,
        coder::{Decoded, FileType},
        command::{Command, CommandKind},
        common_events::CommonEvents,
        database::{Database, Slot},
        encoder::DataFile,
        game_dat::GameDat,
        map::Map,
    },
};
use std::borrow::Cow;

/// The databases of `BasicData`, in the order their sections are numbered.
pub(crate) const WOLF_DATABASES: [&str; 3] = ["DataBase", "CDataBase", "SysDatabase"];

/// The kind of a database field that is filled by picking a file.
const FILE_FIELD: u8 = 1;

/// Section ids of one database start at a multiple of this.
const TYPES_PER_DATABASE: u32 = 10_000;

/// Ids of the maps the system database doesn't list, counted from here by their place among the maps.
const FIRST_UNLISTED_MAP: u32 = 30_000;

/// A game file: its path relative to the data directory, with `/` separators, and its content.
pub(crate) type WolfSource = (String, Vec<u8>);

/// What one translation file's pass produced: translation data on read and purge, and on write the new content of
/// each source that changed, by its index.
pub(crate) type WolfOutput = (Option<ProcessedData>, Vec<(usize, Vec<u8>)>);

/// The codepages the caller asked for, which only apply to the files of Wolf 2.x: later ones say they are UTF-8.
#[derive(Clone, Copy)]
pub(crate) struct WolfEncodings {
    pub read: Option<&'static Encoding>,
    pub write: Option<&'static Encoding>,
}

/// Whether `text` names a file of the game, which a database keeps next to its text.
fn is_asset_path(text: &str) -> bool {
    const EXTENSIONS: [&str; 13] = [
        "png", "jpg", "jpeg", "bmp", "ogg", "wav", "mid", "midi", "mp3", "mps", "dat", "txt", "sav",
    ];

    text.rsplit_once('.')
        .is_some_and(|(_, extension)| EXTENSIONS.iter().any(|known| extension.eq_ignore_ascii_case(known)))
}

/// Whether the value of a file field names a file. Its first line does, with the volume and pitch of a sound on the
/// ones after it. Some games type display text into such a field.
fn picks_file(value: &[u8]) -> bool {
    let first = value
        .split(|byte| matches!(byte, b'\r' | b'\n'))
        .next()
        .unwrap_or_default();

    is_asset_path(String::from_utf8_lossy(first).trim_end())
}

/// The strings of `commands` that the player sees.
fn shown_strings<'c, 'a: 'c>(
    commands: impl Iterator<Item = &'c mut Command<'a>>,
) -> impl Iterator<Item = &'c mut Bytes<'a>> {
    commands
        .filter(|command| {
            matches!(
                command.kind,
                CommandKind::Message | CommandKind::Choices | CommandKind::Picture
            )
        })
        .flat_map(Command::displayed_text_mut)
}

/// Puts the layers `decoded` had back on `payload`.
fn encode(decoded: &Decoded<'_>, payload: Vec<u8>) -> Result<Vec<u8>, WolfError> {
    let mut file = DataFile::from_decoded(decoded);
    file.set_payload(payload);
    file.finish()
}

impl Base {
    /// [`Base::process_wolf_files`] for the Wolf fuzz target, with one codepage for both directions.
    #[cfg(any(fuzzing, feature = "fuzzing"))]
    #[doc(hidden)]
    pub fn fuzz_wolf_files(
        &mut self,
        file_type: RPGMFileType,
        sources: &[(String, Vec<u8>)],
        translation: Option<&str>,
        encoding: Option<&'static Encoding>,
    ) -> Result<WolfOutput, Error> {
        let encodings = WolfEncodings {
            read: encoding,
            write: encoding,
        };
        self.process_wolf_files(file_type, sources, translation, encodings)
    }

    /// Runs the current mode over the sources of one translation file.
    #[allow(
        clippy::iter_on_single_items,
        reason = "Keep the existing explicit API and format-oriented organization."
    )]
    pub(crate) fn process_wolf_files(
        &mut self,
        file_type: RPGMFileType,
        sources: &[WolfSource],
        translation: Option<&str>,
        encodings: WolfEncodings,
    ) -> Result<WolfOutput, Error> {
        self.reset();
        self.file_type = file_type;
        self.initialize_translation(translation)?;

        let mut processed = false;
        let mut written = Vec::new();

        match file_type {
            RPGMFileType::WolfMap => {
                // The maps, then the two halves of the system database if the game has it
                let split = sources
                    .iter()
                    .position(|(path, _)| !path.to_ascii_lowercase().ends_with(".mps"))
                    .unwrap_or(sources.len());
                let (maps, database) = sources.split_at(split);
                let ids = self.wolf_map_ids(database, encodings)?;

                let mut ordered: Vec<(u32, usize)> = maps
                    .iter()
                    .enumerate()
                    .map(|(index, (path, _))| {
                        let listed = ids.get(&path.to_ascii_lowercase()).copied();
                        (listed.unwrap_or(FIRST_UNLISTED_MAP + index as u32), index)
                    })
                    .collect();
                ordered.sort_unstable();

                for (id, index) in ordered {
                    let (path, content) = &maps[index];
                    let in_file = |error: WolfError| Error::from(error).in_file(path);
                    let decoded = Decoded::load(content, FileType::Map, None).map_err(in_file)?;
                    let mut map = Map::parse(&mut decoded.cursor()).map_err(in_file)?;
                    self.set_wolf_encoding(map.is_utf8, encodings)?;

                    let hits = self.write_hits;
                    let commands = map
                        .events
                        .iter_mut()
                        .flat_map(|event| &mut event.pages)
                        .flat_map(|page| &mut page.commands);
                    let name = path.rsplit('/').next().unwrap_or(path);

                    processed |= self.process_wolf_section(id, name, shown_strings(commands));
                    Self::take_decode_error().map_err(|error| error.in_file(path))?;

                    if self.write_hits > hits {
                        map.validate().map_err(in_file)?;
                        written.push((index, encode(&decoded, map.dump()).map_err(in_file)?));
                    }
                }
            }

            RPGMFileType::WolfCommonEvents => {
                for (index, (path, content)) in sources.iter().enumerate() {
                    let in_file = |error: WolfError| Error::from(error).in_file(path);
                    let decoded = Decoded::load(content, FileType::CommonEvent, None).map_err(in_file)?;
                    let mut common = CommonEvents::parse(&mut decoded.cursor()).map_err(in_file)?;
                    self.set_wolf_encoding(common.is_utf8, encodings)?;

                    for event in &mut common.events {
                        let name = self.decode_text(&event.name);
                        processed |=
                            self.process_wolf_section(event.id, &name, shown_strings(event.commands.iter_mut()));
                    }

                    Self::take_decode_error().map_err(|error| error.in_file(path))?;

                    if self.write_hits > 0 {
                        common.validate().map_err(in_file)?;
                        written.push((index, encode(&decoded, common.dump()).map_err(in_file)?));
                    }
                }
            }

            RPGMFileType::WolfDatabase => {
                // A `.dat` and its `.project`, one after the other
                for (pair, sources) in sources.chunks_exact(2).enumerate() {
                    let (path, content) = &sources[0];
                    let in_file = |error: WolfError| Error::from(error).in_file(path);
                    let dat = Decoded::load(content, FileType::DataBase, None).map_err(in_file)?;
                    let project = Decoded::load(&sources[1].1, FileType::Project, dat.proj_key()).map_err(in_file)?;
                    let mut database = Database::parse(&mut dat.cursor(), &mut project.cursor(), dat.was_encrypted())
                        .map_err(in_file)?;
                    self.set_wolf_encoding(database.is_utf8, encodings)?;

                    // By name, so that a database the game doesn't have doesn't renumber the ones after it
                    let number = WOLF_DATABASES
                        .iter()
                        .position(|name| {
                            path.rsplit('/')
                                .next()
                                .and_then(|file| file.split('.').next())
                                .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
                        })
                        .unwrap_or(pair) as u32;

                    let hits = self.write_hits;

                    for (index, kind) in database.types.iter_mut().enumerate() {
                        let name = self.decode_text(&kind.name);
                        let file_slots: Vec<usize> = kind
                            .fields
                            .iter()
                            .filter(|field| field.kind == FILE_FIELD)
                            .filter_map(|field| match field.slot() {
                                Slot::Str(slot) => Some(slot),
                                _ => None,
                            })
                            .collect();
                        let strings = kind.rows.iter_mut().flat_map(|row| {
                            row.string_values
                                .iter_mut()
                                .enumerate()
                                .filter(|(slot, value)| !(file_slots.contains(slot) && picks_file(value)))
                                .map(|(_, value)| value)
                        });

                        processed |=
                            self.process_wolf_section(number * TYPES_PER_DATABASE + index as u32, &name, strings);
                    }

                    Self::take_decode_error().map_err(|error| error.in_file(path))?;

                    if self.write_hits > hits {
                        database.validate().map_err(in_file)?;
                        written.push((
                            pair * 2,
                            encode(&dat, database.dump_dat(dat.was_encrypted())).map_err(in_file)?,
                        ));
                    }
                }
            }

            RPGMFileType::WolfSystem => {
                for (index, (path, content)) in sources.iter().enumerate() {
                    let in_file = |error: WolfError| Error::from(error).in_file(path);
                    let decoded = Decoded::load(content, FileType::GameDat, None).map_err(in_file)?;
                    let mut game = GameDat::parse(&mut decoded.cursor(), decoded.was_encrypted()).map_err(in_file)?;
                    self.set_wolf_encoding(game.is_utf8, encodings)?;

                    let strings = [Some(&mut game.title)]
                        .into_iter()
                        .chain([
                            game.title_plus.as_mut(),
                            game.start_up_msg.as_mut(),
                            game.title_msg.as_mut(),
                        ])
                        .flatten();

                    processed |= self.process_wolf_section(1, "Game.dat", strings);
                    Self::take_decode_error().map_err(|error| error.in_file(path))?;

                    if self.write_hits > 0 {
                        // The file records its own size, which the new strings changed
                        game.fix_up(decoded.was_encrypted());
                        written.push((
                            index,
                            encode(&decoded, game.dump(decoded.was_encrypted())).map_err(in_file)?,
                        ));
                    }
                }
            }

            _ => unreachable!("not a Wolf file type"),
        }

        let data = (!self.mode.is_write() && (processed || self.mode.is_purge())).then(|| self.finish_translation());

        Ok((data, written))
    }

    /// The id of each map, by its lowercased path. Map files have none of their own: the game knows a map by its row
    /// in the first type of the system database, which names the file.
    fn wolf_map_ids(
        &mut self,
        database: &[WolfSource],
        encodings: WolfEncodings,
    ) -> Result<HashMap<String, u32>, Error> {
        let [(path, dat), (_, project)] = database else {
            return Ok(HashMap::default());
        };

        let in_file = |error: WolfError| Error::from(error).in_file(path);
        let dat = Decoded::load(dat, FileType::DataBase, None).map_err(in_file)?;
        let project = Decoded::load(project, FileType::Project, dat.proj_key()).map_err(in_file)?;
        let database =
            Database::parse(&mut dat.cursor(), &mut project.cursor(), dat.was_encrypted()).map_err(in_file)?;
        self.set_wolf_encoding(database.is_utf8, encodings)?;

        let mut ids = HashMap::default();

        if let Some(settings) = database.types.first() {
            for (row, values) in settings.rows.iter().enumerate() {
                for value in &values.string_values {
                    let file = self.decode_text(value).replace('\\', "/").to_ascii_lowercase();

                    if file.ends_with(".mps") {
                        ids.entry(file).or_insert(row as u32);
                    }
                }
            }
        }

        Self::take_decode_error().map_err(|error| error.in_file(path))?;

        Ok(ids)
    }

    /// Selects the codepage of the file about to be processed.
    fn set_wolf_encoding(&mut self, is_utf8: bool, encodings: WolfEncodings) -> Result<(), Error> {
        if is_utf8 {
            self.set_read_encoding(None);
            self.set_write_encoding(None)
        } else {
            // UTF-8 is what callers pass when nothing was chosen, and a Wolf 2.x game can't read it
            let legacy = |chosen: Option<&'static Encoding>| chosen.filter(|&e| e != UTF_8).unwrap_or(SHIFT_JIS);

            self.set_read_encoding(Some(legacy(encodings.read)));
            self.set_write_encoding(Some(legacy(encodings.write)))
        }
    }

    /// Reads, writes or purges one section. Returns whether it had anything to record.
    fn process_wolf_section<'s, 'a: 's>(
        &mut self,
        id: u32,
        name: &str,
        strings: impl Iterator<Item = &'s mut Bytes<'a>>,
    ) -> bool {
        let mut strings = strings.peekable();

        // Most events and database types have no text at all, and need no section
        if strings.peek().is_none() {
            return false;
        }

        if self.get_translation_map(id).is_break() {
            return self.mode.is_purge();
        }

        if self.mode.is_read() {
            self.update_metadata(id, &[(CommentPos::Name, name)]);
        }

        for field in strings {
            self.process_wolf_string(field);
        }

        if !self.mode.is_write() {
            self.flush_translation(id);
        }

        true
    }

    fn process_wolf_string(&mut self, field: &mut Bytes<'_>) {
        if field.is_empty() {
            return;
        }

        let text = self.decode_text(field);
        let trimmed = text.trim();

        if trimmed.is_empty() || string_is_only_symbols(trimmed) || is_asset_path(trimmed) {
            return;
        }

        if !self.mode.is_write() {
            self.insert_string(Cow::Owned(text));
            return;
        }

        if let Some(translated) = self.get_key(&text) {
            // A translation that says what the source says keeps the game's own bytes: the source may break its lines
            // in ways a translation file doesn't tell apart, such as a lone `\r`
            if canonical_newlines(&translated.translation) != canonical_newlines(&text) {
                let bytes = if text.contains("\r\n") {
                    self.encode_text(&translated.translation.replace('\n', "\r\n"))
                } else {
                    self.encode_text(&translated.translation)
                };

                *field = Bytes::owned(bytes);
            }

            self.write_hits += 1;
        }
    }
}

#[cfg(test)]
#[path = "wolf_tests.rs"]
mod tests;
