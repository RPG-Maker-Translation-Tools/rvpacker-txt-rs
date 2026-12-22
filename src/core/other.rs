//! Database files: actors, items, common events and the rest.
//!
//! [`Base::process_other`] returns translation rows on read and purge, and the rebuilt file on write.
//!
//! ```
//! use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
//!
//! let items = br#"[null,{"id":1,"name":"Potion","description":"","note":""}]"#;
//! let mut base = Base::new(Mode::read(), EngineType::MVMZ);
//! let rows = base.process_other("Items.json", items, None)?.expect("one item");
//! assert!(std::str::from_utf8(rows.as_ref()).unwrap().contains("Potion<#>"));
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

use super::{Base, parse_rpgm_file, string_is_only_symbols};
use crate::{
    CommentPos, ProcessedData,
    marshal_compat::{RpgmData, Value},
    types::{Error, RPGMFileType},
};
use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

static IS_INVALID_MULTILINE_VARIABLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#? ?<.*>.?$|^[a-z]\d$").expect("valid regex"));
static IS_INVALID_VARIABLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[+-]?$|^///|^---|---$|restrict eval").expect("valid regex"));

/// See [`super::fuzz_warm_up`].
#[cfg(any(fuzzing, feature = "fuzzing"))]
pub(super) fn warm_up() {
    for regex in [&*IS_INVALID_MULTILINE_VARIABLE_RE, &*IS_INVALID_VARIABLE_RE] {
        let _ = regex.is_match("");
    }
}

impl Base {
    /// Processes the RPG Maker other file content.
    ///
    /// # Parameters
    ///
    /// - `filename` - Filename of the file that's being processed.
    /// - `content` - Content of the file that's being processed.
    /// - `translation` - Translation file contents. Ignored with [`crate::Mode::Read`], required otherwise.
    ///
    /// # Returns
    ///
    /// - Nothing if `mode` is [`crate::Mode::Write`] and no translation exists.
    /// - [`ProcessedData`], which contains RPG Maker data if `mode` is [`crate::Mode::Write`] and translation data otherwise.
    /// - [`Error`], if unable to parse the content.
    ///
    /// # Errors
    ///
    /// - [`Error::MarshalLoad`] - if unable to load the Marshal data.
    /// - [`Error::JsonParse`] - if unable to parse the JSON data.
    /// - [`Error::NoTranslation`] - if mode is not [`crate::Mode::Read`], and no translation was passed.
    ///
    /// # Panics
    ///
    /// May panic if passed content is not `Actors`, `Armors`, `Classes`, `Enemies`, `CommonEvents`, `Troops`, `Items`, `Skills`, `States`, `Weapons`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use rvpacker_txt_rs_lib::{core::Base, Mode, EngineType, Error};
    /// use std::fs::read;
    ///
    /// fn main() -> Result<(), Box<dyn std::error::Error>> {
    ///     let mut base = Base::new(Mode::read(), EngineType::VXAce);
    ///
    ///     let other_file_content = read("C:/Game/Data/Actors.rvdata2")?;
    ///     base.process_other("Actors.rvdata2", &other_file_content, None)?;
    ///     Ok(())
    /// }
    /// ```
    pub fn process_other(
        &mut self,
        filename: &str,
        content: &[u8],
        translation: Option<&str>,
    ) -> Result<Option<ProcessedData>, Error> {
        self.process_parsed_other(filename, content, None, translation)
    }

    /// [`Base::process_other`] for a file that may already be parsed: `parsed` is `content` parsed ahead of time,
    /// or [`None`] to parse it here.
    pub(crate) fn process_parsed_other(
        &mut self,
        filename: &str,
        content: &[u8],
        parsed: Option<RpgmData>,
        translation: Option<&str>,
    ) -> Result<Option<ProcessedData>, Error> {
        self.file_type = RPGMFileType::from_filename(filename);

        self.reset();
        self.initialize_translation(translation)?;

        if self.mode.is_purge() {
            return Ok(Some(self.finish_translation()));
        }

        let mut data = match parsed {
            Some(data) => data,
            None => parse_rpgm_file(content, self.engine_type)?,
        };
        let mut processed = false;

        {
            let mut root = data.root();

            // Skipping one, because the first entry is always null.
            root.for_each_element_mut(1, |object| {
                // Corrupt files may have objects without an ID; they carry nothing to translate.
                let Some(id) = object.member("id").and_then(|id| id.as_int()) else {
                    return;
                };
                let id = id as u32;

                // Only with duplicates removed does a missing section still have lines to translate, through another section.
                let missing_section = self.mode.is_write() && !self.translation.maps.contains_key(&id);

                if self.get_translation_map(id).is_break() {
                    return;
                }

                // Decoded like any other text, so a name in the read encoding counts. A missing one only loses the
                // header comment: the entry is still processed and flushed, or an append would drop its translations.
                if self.mode.is_read()
                    && let Some(entry_name) = object
                        .member(self.labels.name)
                        .and_then(|name| self.extract_string(&name, false).map(Cow::into_owned))
                {
                    self.update_metadata(id, &[(CommentPos::Name, &entry_name)]);
                }

                let translated = if self.file_type.is_events() || self.file_type.is_troops() {
                    self.process_object(object)
                } else {
                    self.process_array(object)
                };

                if !self.mode.is_write() {
                    self.flush_translation(id);
                }

                // A missing section is written only if one of its lines was translated, as with maps.
                if !missing_section || translated {
                    processed = true;
                }
            });
        }

        // Text that failed to decode fails this file, before anything of it is written.

        Self::take_decode_error()?;

        if !processed && (self.mode.is_write() || self.mode.is_default()) {
            return Ok(None);
        }

        Ok(Some(self.finish(data)))
    }

    fn process_variable(&self, variable_text: &str) -> Option<String> {
        if string_is_only_symbols(variable_text) {
            return None;
        }

        if !self.engine_type.is_mvmz()
            && (variable_text
                .lines()
                .all(|line| line.is_empty() || IS_INVALID_MULTILINE_VARIABLE_RE.is_match(line))
                || IS_INVALID_VARIABLE_RE.is_match(variable_text))
        {
            return None;
        }

        if self.mode.is_read() {
            return Some(variable_text.to_owned());
        }

        self.get_key(variable_text).map(|translated| translated.to_string())
    }

    /// Processes an object from `CommonEvents` or `Troops` file.
    /// Returns whether any line of `object` was translated.
    fn process_object(&mut self, object: &mut Value<'_>) -> bool {
        let mut walker = self.walker(self.selected_translation_map());

        if self.file_type.is_troops() {
            if let Some(mut pages) = object.member(self.labels.pages) {
                pages.for_each_element_mut(0, |page| {
                    if let Some(mut list_array) = page.member(walker.labels.list) {
                        walker.process_list(&mut list_array);
                    }
                });
            }
        } else if let Some(mut list) = object.member(self.labels.list) {
            walker.process_list(&mut list);
        }

        let translated = walker.hits.get() > 0;
        let found = walker.found;
        self.replay(found);

        translated
    }

    /// Processes an object array from `Actors`, `Armors`, `Classes`, `Enemies`, `Items`, `States`, `Weapons` files.
    ///
    /// Returns whether any of its fields was translated.
    fn process_array(&mut self, array: &mut Value<'_>) -> bool {
        let variable_pairs = [
            (self.labels.name, false),
            (self.labels.nickname, false),
            (self.labels.description, false),
            (self.labels.message1, true),
            (self.labels.message2, true),
            (self.labels.message3, true),
            (self.labels.message4, true),
            (self.labels.note, false),
        ];

        let mut translated = false;

        for (variable_label, is_message) in variable_pairs {
            let Some(mut object) = array.member(variable_label) else {
                continue;
            };

            let parsed = {
                let Some(string) = self.extract_string(&object, true) else {
                    continue;
                };

                if is_message {
                    let canonical = super::text::canonical_newlines(&string);
                    let source = if canonical.contains('\n') {
                        Cow::Owned(canonical.split('\n').map(str::trim).collect::<Vec<_>>().join("\n"))
                    } else {
                        Cow::Borrowed(canonical.trim())
                    };
                    self.process_variable(&source).map(|translated| {
                        if !self.mode.is_write() {
                            return translated;
                        }
                        let translated = super::text::canonical_newlines(&translated);
                        let mut out = String::with_capacity(translated.len() + 8);
                        let mut src_iter = canonical.split('\n');
                        for (index, tr_line) in translated.split('\n').enumerate() {
                            if index > 0 {
                                out.push('\n');
                            }
                            if let Some(src_line) = src_iter.next()
                                && !tr_line.is_empty()
                                && !tr_line.starts_with([' ', '\t'])
                            {
                                let leading =
                                    &src_line[..src_line.len() - src_line.trim_start_matches([' ', '\t']).len()];
                                out.push_str(leading);
                            }
                            out.push_str(tr_line);
                        }
                        out
                    })
                } else {
                    self.process_variable(&string)
                }
            };

            let Some(parsed) = parsed else {
                continue;
            };

            if self.mode.is_write() {
                self.write_translated(&mut object, parsed);
                translated = true;
            } else {
                self.insert_string(Cow::Owned(parsed));
            }
        }

        translated
    }
}
