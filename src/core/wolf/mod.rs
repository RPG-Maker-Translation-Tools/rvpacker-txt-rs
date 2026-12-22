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
//!
//! ```no_run
//! use rvpacker_txt_rs_lib::{EngineType, Mode, Processor};
//!
//! let mut project = Processor::new(Mode::read());
//! project.process(EngineType::Wolf, "Game/Data", "Game/translation", None)?;
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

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
pub const WOLF_DATABASES: [&str; 3] = ["DataBase", "CDataBase", "SysDatabase"];

/// The kind of a database field that is filled by picking a file.
const FILE_FIELD: u8 = 1;

/// Section ids of one database start at a multiple of this.
const TYPES_PER_DATABASE: u32 = 10_000;

/// Ids of the maps the system database doesn't list, counted from here by their place among the maps.
const FIRST_UNLISTED_MAP: u32 = 30_000;

/// A game file: its path relative to the data directory, with `/` separators, and its content.
pub type WolfSource = (String, Vec<u8>);

/// What one translation file's pass produced: translation data on read and purge, and on write the new content of
/// each source that changed, by its index.
pub type WolfOutput = (Option<ProcessedData>, Vec<(usize, Vec<u8>)>);

/// The codepages the caller asked for, which only apply to the files of Wolf 2.x: later ones say they are UTF-8.
#[derive(Clone, Copy)]
pub struct WolfEncodings {
    pub read: Option<&'static Encoding>,
    pub write: Option<&'static Encoding>,
}

/// Whether `text` names a file of the game, which a database keeps next to its text.
fn is_asset_path(text: &str) -> bool {
    const EXTENSIONS: [&str; 13] = [
        "png", "jpg", "jpeg", "bmp", "ogg", "wav", "mid", "midi", "mp3", "mps", "dat", "txt", "sav",
    ];
    const SENTENCE_PUNCT: [char; 13] = ['。', '、', '！', '？', '「', '」', '（', '）', '!', '?', ',', ';', '"'];

    if text.contains(char::is_whitespace) || text.contains(SENTENCE_PUNCT) || text.contains('\'') {
        return false;
    }

    let Some((stem, extension)) = text.rsplit_once('.') else {
        return false;
    };
    if !EXTENSIONS.iter().any(|known| extension.eq_ignore_ascii_case(known)) {
        return false;
    }

    // Bare non-ASCII strings ending with an ASCII word (e.g. Japanese prose like "設定はconfig.txt") are text, not paths.
    if !stem.contains(['/', '\\']) && !stem.is_ascii() && stem.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
    {
        return false;
    }

    true
}

/// Whether the value of a file field names a file. Its first line does, with the volume and pitch of a sound on the
/// ones after it. Some games type display text into such a field.
fn picks_file(value: &[u8], read_encoding: Option<&'static Encoding>) -> bool {
    let first = value
        .split(|byte| matches!(byte, b'\r' | b'\n'))
        .next()
        .unwrap_or_default();

    let decoded = read_encoding
        .unwrap_or(encoding_rs::UTF_8)
        .decode_without_bom_handling(first)
        .0;
    is_asset_path(decoded.trim_end())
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

#[derive(Clone, Copy)]
enum SectionName<'a> {
    Utf8(&'a str),
    Raw(&'a [u8]),
}

/// Puts the layers `decoded` had back on `payload`.
fn encode(decoded: &Decoded<'_>, payload: Vec<u8>) -> Result<Vec<u8>, WolfError> {
    let mut file = DataFile::from_decoded(decoded);
    file.set_payload(payload);
    file.finish()
}

impl Base {
    /// [`Base::process_wolf_files`] for the Wolf fuzz target, with one codepage for both directions.
    #[cfg(any(test, fuzzing, feature = "fuzzing"))]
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
    pub(crate) fn process_wolf_files(
        &mut self,
        file_type: RPGMFileType,
        sources: &[WolfSource],
        translation: Option<&str>,
        encodings: WolfEncodings,
    ) -> Result<WolfOutput, Error> {
        let prev_encodings = (self.read_encoding, self.write_encoding);
        let result = self.process_wolf_files_inner(file_type, sources, translation, encodings);
        self.read_encoding = prev_encodings.0;
        self.write_encoding = prev_encodings.1;
        result
    }

    #[allow(clippy::too_many_lines)]
    fn process_wolf_files_inner(
        &mut self,
        file_type: RPGMFileType,
        sources: &[WolfSource],
        translation: Option<&str>,
        encodings: WolfEncodings,
    ) -> Result<WolfOutput, Error> {
        self.reset();
        self.file_type = file_type;
        self.initialize_translation(translation)?;

        if self.mode.is_purge() {
            return Ok((Some(self.finish_translation()), Vec::new()));
        }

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
                        let listed = ids.get(&path.replace('\\', "/").to_ascii_lowercase()).copied();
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
                    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);

                    processed |= self.process_wolf_section(id, SectionName::Utf8(name), shown_strings(commands), false);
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

                    let hits = self.write_hits;

                    for event in &mut common.events {
                        processed |= self.process_wolf_section(
                            event.id,
                            SectionName::Raw(&event.name),
                            shown_strings(event.commands.iter_mut()),
                            false,
                        );
                    }

                    Self::take_decode_error().map_err(|error| error.in_file(path))?;

                    if self.write_hits > hits {
                        common.validate().map_err(in_file)?;
                        written.push((index, encode(&decoded, common.dump()).map_err(in_file)?));
                    }
                }
            }

            RPGMFileType::WolfDatabase => {
                for (pair, sources) in sources.as_chunks::<2>().0.iter().enumerate() {
                    let (path, content) = &sources[0];
                    let (project_path, project_bytes) = &sources[1];
                    let in_file = |error: WolfError| Error::from(error).in_file(path);
                    self.with_wolf_database(
                        path,
                        content,
                        project_path,
                        project_bytes,
                        encodings,
                        |this, dat, database| {
                            let read_encoding = this.read_encoding;

                            // By name, so that a database the game doesn't have doesn't renumber the ones after it
                            let number = WOLF_DATABASES
                                .iter()
                                .position(|name| {
                                    path.rsplit(['/', '\\'])
                                        .next()
                                        .and_then(|file| file.split('.').next())
                                        .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
                                })
                                .unwrap_or(pair) as u32;

                            let hits = this.write_hits;

                            for (index, kind) in database.types.iter_mut().enumerate() {
                                let str_count = kind.rows.iter().map(|row| row.string_values.len()).max().unwrap_or(0);
                                let mut file_slots = Vec::new();
                                for field in &kind.fields {
                                    if field.kind == FILE_FIELD
                                        && let Slot::Str(slot) = field.slot()
                                        && slot < str_count
                                    {
                                        if slot >= file_slots.len() {
                                            file_slots.resize(slot + 1, false);
                                        }
                                        file_slots[slot] = true;
                                    }
                                }
                                let strings = kind.rows.iter_mut().flat_map(|row| {
                                    row.string_values
                                        .iter_mut()
                                        .enumerate()
                                        .filter(|(slot, value)| {
                                            !(file_slots.get(*slot).copied().unwrap_or(false)
                                                && picks_file(value, read_encoding))
                                        })
                                        .map(|(_, value)| value)
                                });

                                processed |= this.process_wolf_section(
                                    number * TYPES_PER_DATABASE + index as u32,
                                    SectionName::Raw(&kind.name),
                                    strings,
                                    true,
                                );
                            }

                            Self::take_decode_error().map_err(|error| error.in_file(path))?;

                            if this.write_hits > hits {
                                database.validate().map_err(in_file)?;
                                written.push((
                                    pair * 2,
                                    encode(dat, database.dump_dat(dat.was_encrypted())).map_err(in_file)?,
                                ));
                            }
                            Ok(())
                        },
                    )?;
                }
            }

            RPGMFileType::WolfSystem => {
                for (index, (path, content)) in sources.iter().enumerate() {
                    let in_file = |error: WolfError| Error::from(error).in_file(path);
                    let decoded = Decoded::load(content, FileType::GameDat, None).map_err(in_file)?;
                    let mut game = GameDat::parse(&mut decoded.cursor(), decoded.was_encrypted()).map_err(in_file)?;
                    self.set_wolf_encoding(game.is_utf8, encodings)?;

                    let hits = self.write_hits;
                    let strings = std::iter::once(Some(&mut game.title))
                        .chain([
                            game.title_plus.as_mut(),
                            game.start_up_msg.as_mut(),
                            game.title_msg.as_mut(),
                        ])
                        .flatten();

                    processed |= self.process_wolf_section(1, SectionName::Utf8("Game.dat"), strings, true);
                    Self::take_decode_error().map_err(|error| error.in_file(path))?;

                    if self.write_hits > hits {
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

        let data = (!self.mode.is_write() && (processed || !self.mode.is_default())).then(|| self.finish_translation());

        Ok((data, written))
    }

    /// The id of each map, by its lowercased path. Map files have none of their own: the game knows a map by its row
    /// in the first type of the system database, which names the file.
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    fn with_wolf_database<T>(
        &mut self,
        path: &str,
        content: &[u8],
        project_path: &str,
        project_bytes: &[u8],
        encodings: WolfEncodings,
        f: impl FnOnce(&mut Self, &Decoded<'_>, &mut Database<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let in_file = |error: WolfError| Error::from(error).in_file(path);
        let in_project = |error: WolfError| Error::from(error).in_file(project_path);
        let dat = Decoded::load(content, FileType::DataBase, None).map_err(in_file)?;
        let project = Decoded::load(project_bytes, FileType::Project, dat.proj_key()).map_err(in_project)?;
        let mut database = Database::parse(&mut dat.cursor(), &mut project.cursor(), dat.was_encrypted())
            .map_err(|error| Error::from(error).in_file(&format!("{path} / {project_path}")))?;
        self.set_wolf_encoding(database.is_utf8, encodings)?;
        f(self, &dat, &mut database)
    }

    fn wolf_map_ids(
        &mut self,
        database: &[WolfSource],
        encodings: WolfEncodings,
    ) -> Result<HashMap<String, u32>, Error> {
        let [(path, dat), (project_path, project)] = database else {
            return Ok(HashMap::default());
        };

        self.with_wolf_database(path, dat, project_path, project, encodings, |this, _, database| {
            let mut ids = HashMap::default();

            if let Some(settings) = database.types.first() {
                for (row, values) in settings.rows.iter().enumerate() {
                    for value in &values.string_values {
                        // Only decode map path columns; unrelated columns in type 0 may hold arbitrary bytes.
                        if value.len() < 4 || !value[value.len() - 4..].eq_ignore_ascii_case(b".mps") {
                            continue;
                        }
                        let file = this.decode_text(value).replace('\\', "/").to_ascii_lowercase();
                        ids.entry(file).or_insert(row as u32);
                    }
                }
            }

            Self::take_decode_error().map_err(|error| error.in_file(path))?;

            Ok(ids)
        })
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
        name: SectionName<'_>,
        strings: impl Iterator<Item = &'s mut Bytes<'a>>,
        skip_asset_paths: bool,
    ) -> bool {
        let mut strings = strings.peekable();

        // Most events and database types have no text at all, and need no section
        if strings.peek().is_none() && !self.is_skipped_section(id) {
            return false;
        }

        if self.get_translation_map(id).is_break() {
            return self.mode.is_purge();
        }

        if self.mode.is_read() {
            let name: Cow<'_, str> = match name {
                SectionName::Utf8(name) => Cow::Borrowed(name),
                SectionName::Raw(bytes) => Cow::Owned(self.decode_text(bytes)),
            };
            self.update_metadata(id, &[(CommentPos::Name, &name)]);
        }

        for field in strings {
            self.process_wolf_string(field, skip_asset_paths);
        }

        if !self.mode.is_write() {
            self.flush_translation(id);
        }

        true
    }

    fn process_wolf_string(&mut self, field: &mut Bytes<'_>, skip_asset_paths: bool) {
        if field.is_empty() {
            return;
        }

        let text = self.decode_text(field);
        let trimmed = text.trim();

        if trimmed.is_empty() || string_is_only_symbols(trimmed) || (skip_asset_paths && is_asset_path(trimmed)) {
            return;
        }

        if !self.mode.is_write() {
            self.insert_string(Cow::Owned(text));
            return;
        }

        if let Some(translated) = self.get_key(&text) {
            // A translation that says what the source says keeps the game's own bytes: the source may break its lines
            // in ways a translation file doesn't tell apart, such as a lone `\r`
            let canonical = canonical_newlines(&translated.translation);
            if self.read_encoding != self.write_encoding || canonical != canonical_newlines(&text) {
                let bytes = if text.contains("\r\n") {
                    self.encode_text(&canonical.replace('\n', "\r\n"))
                } else if text.contains('\r') {
                    self.encode_text(&canonical.replace('\n', "\r"))
                } else {
                    self.encode_text(&canonical)
                };

                *field = Bytes::owned(bytes);
                self.write_hits += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests;
