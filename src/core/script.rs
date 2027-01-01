//! XP, VX and VX Ace Ruby scripts.
//!
//! [`Base::process_scripts`] takes the content of a `Scripts` data file and translates its string literals.
//!
//! ```no_run
//! use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
//!
//! let scripts = std::fs::read("Data/Scripts.rvdata2").unwrap();
//! let mut base = Base::new(Mode::read(), EngineType::VXAce);
//! let rows = base.process_scripts(&scripts, None)?;
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

use super::{Base, string_is_only_symbols};
use crate::{
    CommentPos, ProcessedData,
    marshal_compat::{RpgmData, load_marshal, marshal_declared_encoding},
    types::{EngineType, Error, Lines, RPGMFileType, Scripts},
};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use marshal_rs::{
    Kind,
    arena::{Arena, ValueId},
    value::ValueRef,
};
use regex::Regex;
use std::{
    borrow::Cow,
    io::{Read, Write},
    mem::take,
    ops::Range,
    sync::LazyLock,
};

// Compiled once, on first use, and never on write, which doesn't filter.
static SCRIPT_REGEXPS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
    [
        Regex::new(r"(Graphics|Data|Audio|Movies|System)\/.*\/?").expect("valid regex"),
        Regex::new(r"r[xv]data2?$").expect("valid regex"),
        Regex::new(r"^[\d\p{P}+-]*$").expect("valid regex"),
        Regex::new(r"^(Actor<id>|ExtraDropItem|EquipLearnSkill|GameOver|Iconset|Window|true|false|MActor%d|[wr]b|\\f|\\n|\[[A-Z]*\])$")
            .expect("valid regex"),
    ]
});

/// See [`super::fuzz_warm_up`].
#[cfg(any(fuzzing, feature = "fuzzing"))]
pub(super) fn warm_up() {
    for regex in &*SCRIPT_REGEXPS {
        let _ = regex.is_match("");
    }
}

/// `text` fit for a string literal quoted with `quote`: every `quote` in it that is not escaped already gets a
/// backslash, or it would end the literal early. Escape Ruby interpolation in double quotes too.
pub(super) fn escape_quote(text: &str, quote: char) -> Cow<'_, str> {
    let trailing = text.as_bytes().iter().rev().take_while(|&&byte| byte == b'\\').count();
    if trailing.is_multiple_of(2) && !text.contains(quote) && (quote != '"' || !text.contains('#')) {
        return Cow::Borrowed(text);
    }

    let mut escaped = String::with_capacity(text.len() + 1);
    let mut backslashes = 0_usize;

    let mut chars = text.chars();
    while let Some(char) = chars.next() {
        let interpolation = char == '#' && quote == '"' && chars.as_str().starts_with(['{', '@', '$']);
        if (char == quote || interpolation) && backslashes.is_multiple_of(2) {
            escaped.push('\\');
        }

        backslashes = if char == '\\' { backslashes + 1 } else { 0 };
        escaped.push(char);
    }

    if !backslashes.is_multiple_of(2) {
        escaped.push('\\');
    }

    Cow::Owned(escaped)
}

#[test]
fn escapes_ruby_interpolation_only_in_double_quotes() {
    assert_eq!(escape_quote("a #{b}", '"'), r"a \#{b}");
    assert_eq!(
        escape_quote(r"#@x #$x \#{x} \\#{x} #1", '"'),
        r"\#@x \#$x \#{x} \\\#{x} #1"
    );
    assert_eq!(escape_quote("a #{b}", '\''), "a #{b}");
}

/// The most bytes all scripts together may inflate to.
const MAX_SCRIPTS_BYTES: u64 = 256 << 20;

impl Base {
    /// Processes the RPG Maker scripts file content.
    ///
    /// # Parameters
    ///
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
    /// May panic if passed content is not `Scripts`.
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
    ///     let script_file_content = read("C:/Game/Data/Scripts.rvdata2")?;
    ///     base.process_scripts(&script_file_content, None)?;
    ///     Ok(())
    /// }
    /// ```
    #[allow(clippy::too_many_lines)]
    pub fn process_scripts(
        &mut self,
        content: &[u8],
        translation: Option<&str>,
    ) -> Result<Option<ProcessedData>, Error> {
        self.reset();
        self.file_type = RPGMFileType::Scripts;
        self.initialize_translation(translation)?;

        if self.mode.is_purge() {
            return Ok(Some(self.finish_translation()));
        }

        // Scripts.* never carries an encoding ivar's UTF-8 validity check
        // meaningfully - its zlib-compressed bodies are tagged UTF-8 by Ruby
        // regardless, so it's loaded via raw `Arena`/`ValueRef` here rather
        // than through the shared `Value` cursor, which would otherwise try
        // (and fail) to classify that binary content as text.
        let mut arena = load_marshal(content, self.engine_type.ruby_version())?.into_owned();
        let root = arena.root();

        let mut scripts = Self::decode_scripts(&arena, root, self.read_encoding)?;

        let mut processed = false;

        let script_ids: Vec<ValueId> = ValueRef::new(&arena, root).array().map(|v| v.id()).collect();
        let contents = take(&mut scripts.contents);
        let names = take(&mut scripts.names);

        // Extract once so empty scripts don't claim a same-named section's id in `ids_by_name`.
        let extracted_per_script: Vec<(Vec<String>, Vec<Range<usize>>)> = contents
            .iter()
            .map(|code| {
                let (extracted_strings, ranges) = self.extract_strings(code);
                if self.mode.is_write() {
                    let kept_ranges = ranges
                        .into_iter()
                        .filter(|(s, _)| !s.trim().is_empty())
                        .map(|(_, range)| range)
                        .collect();
                    (Vec::new(), kept_ranges)
                } else {
                    let kept_strings = extracted_strings
                        .into_iter()
                        .filter(|extracted| {
                            !extracted.trim().is_empty()
                                && !string_is_only_symbols(extracted)
                                && !extracted.contains("@window")
                                && !extracted.contains(r"\$game")
                                && !extracted.starts_with(r"\\e")
                                && !extracted.contains("ALPHAC")
                                && !extracted.contains('_')
                                && !extracted.contains('(')
                                && !SCRIPT_REGEXPS.iter().any(|re| re.is_match(extracted))
                        })
                        .collect();
                    (kept_strings, Vec::new())
                }
            })
            .collect();

        // A script has no id of its own, so it takes the id of the section with its name: a script inserted into the
        // game must not shift every translation after it.
        let ids = self.ids_by_name(
            names
                .iter()
                .zip(&extracted_per_script)
                .map(|(name, (strings, ranges))| (name.as_str(), !strings.is_empty() || !ranges.is_empty())),
        );

        for ((((script_element_id, script_name), code), (extracted_strings, ranges)), id) in script_ids
            .into_iter()
            .zip(names)
            .zip(contents)
            .zip(extracted_per_script)
            .zip(ids)
        {
            if extracted_strings.is_empty() && ranges.is_empty() {
                if !self.mode.is_write() && !self.is_skipped_section(id) {
                    processed = true;
                }
                continue;
            }

            if self.get_translation_map(id).is_break() {
                continue;
            }

            processed = true;

            if self.mode.is_read() {
                self.update_metadata(id, &[(CommentPos::Name, script_name.as_str())]);
            }

            if self.mode.is_write() {
                let mut rewritten = String::new();
                let mut copied = 0;

                for range in ranges {
                    let extracted = &code[range.clone()];
                    if let Some(translated) = self.get_key(extracted) {
                        if copied == 0 {
                            rewritten.reserve(code.len());
                        }
                        // `range` sits between the quotes, so the one before it is the literal's own.
                        let quote = char::from(code.as_bytes()[range.start - 1]);
                        rewritten.push_str(&code[copied..range.start]);
                        rewritten.push_str(&escape_quote(translated, quote));
                        copied = range.end;
                    }
                }

                if copied != 0 {
                    rewritten.push_str(&code[copied..]);
                    let encoded_code = self.encode_text(&rewritten);
                    let mut buf = Vec::with_capacity(encoded_code.len());

                    let mut encoder = ZlibEncoder::new(&mut buf, Compression::default());
                    encoder.write_all(&encoded_code).unwrap();
                    encoder.finish().unwrap();

                    if self.engine_type.is_vx_ace()
                        && let Some(enc) = self.write_encoding.filter(|&e| e != encoding_rs::UTF_8)
                    {
                        let body_id = arena.push_str_with_encoding_name(buf, enc.name().as_bytes());
                        arena.set_array_value(script_element_id, 2, body_id);

                        // Keep script names that cannot be represented in the legacy codepage in UTF-8.
                        let (name_bytes, _, unmappable) = enc.encode(&script_name);
                        if !unmappable {
                            let name_id =
                                arena.push_str_with_encoding_name(name_bytes.into_owned(), enc.name().as_bytes());
                            arena.set_array_value(script_element_id, 1, name_id);
                        }
                    } else {
                        arena.set_array_bytes(script_element_id, 2, buf);
                    }
                }
            } else {
                for extracted in extracted_strings {
                    self.insert_string(Cow::Owned(extracted));
                }

                self.flush_translation(id);
            }
        }

        // Code that cannot be written in the write encoding fails the file before anything of it is written.
        Self::take_decode_error()?;

        if !processed && (self.mode.is_write() || self.mode.is_default()) {
            return Ok(None);
        }

        Ok(Some(self.finish(RpgmData::Marshal(arena))))
    }

    pub(super) fn is_escaped(index: usize, string: &str) -> bool {
        string.as_bytes()[..index]
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'\\')
            .count()
            % 2
            == 1
    }

    /// Read: the distinct strings. Write: every occurrence with its range, so repeats get translated too.
    // shortcut: a line scanner that knows only `'`/`"` strings and `#` comments - heredocs, `%q` and regex literals
    // holding a quote can misalign it. Write only replaces spans that equal a translated line, so the damage is noise
    // lines on read; upgrade if real scripts show it.
    fn extract_strings<'a>(&self, ruby_code: &'a str) -> (Lines, Vec<(&'a str, Range<usize>)>) {
        let mut strings = Lines::default();
        let mut ranges = Vec::new();
        let mut inside_string = false;
        let mut inside_multiline_comment = false;
        let mut string_start_index = 0;
        let mut current_quote_type = '\0';
        let mut global_index = 0;

        for line in ruby_code.split_inclusive('\n') {
            let trimmed = line.trim();

            let is_doc_marker = |marker: &str| {
                line.strip_prefix(marker)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
            };

            if !inside_string {
                if trimmed.starts_with('#') {
                    global_index += line.len();
                    continue;
                }

                if is_doc_marker("=begin") {
                    inside_multiline_comment = true;
                } else if inside_multiline_comment && is_doc_marker("=end") {
                    inside_multiline_comment = false;
                    global_index += line.len();
                    continue;
                }
            }

            if inside_multiline_comment {
                global_index += line.len();
                continue;
            }

            let char_indices = line.char_indices();

            for (i, char) in char_indices {
                if !inside_string && char == '#' {
                    break;
                }

                if !inside_string && (char == '"' || char == '\'') {
                    inside_string = true;
                    string_start_index = global_index + i;
                    current_quote_type = char;
                } else if inside_string && char == current_quote_type && !Self::is_escaped(i, line) {
                    let range = string_start_index + 1..global_index + i;

                    let extracted_string = &ruby_code[range.clone()];

                    if !extracted_string.is_empty() {
                        if self.mode.is_write() {
                            ranges.push((extracted_string, range));
                        } else if !strings.contains(extracted_string) {
                            strings.insert(extracted_string.to_owned());
                        }
                    }

                    inside_string = false;
                    current_quote_type = '\0';
                }
            }

            global_index += line.len();
        }

        (strings, ranges)
    }

    /// Decodes an array of script entries into [`Scripts`] struct that holds `numbers`, `scripts` and `names` fields.
    ///
    /// # Parameters
    ///
    /// - `arena` - The loaded `Scripts.*` arena.
    /// - `root` - The scripts array's id within `arena`.
    /// - `encoding` - Codepage to decode each script's name and source with,
    ///   or [`None`] for UTF-8. [`Base::process_scripts`] passes
    ///   [`Base::set_read_encoding`]'s codepage through here.
    ///
    /// # Returns
    ///
    /// A [`Scripts`] struct that holds `numbers`, `scripts` and `names` fields.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidScripts`] - if `root` is not an array, an entry is missing a part or its source is not valid
    ///   zlib data, or the sources are larger than 256 MiB together.
    /// - [`Error::InvalidText`] - if a name or source is not valid in `encoding`.
    ///
    pub fn decode_scripts(
        arena: &Arena<'static>,
        root: ValueId,
        encoding: Option<&'static encoding_rs::Encoding>,
    ) -> Result<Scripts, Error> {
        if ValueRef::new(arena, root).kind() != Kind::Array {
            return Err(Error::InvalidScripts("the file does not hold an array"));
        }

        let scripts_len = ValueRef::new(arena, root).len();
        let mut numbers = Vec::with_capacity(scripts_len);
        let mut contents = Vec::with_capacity(scripts_len);
        let mut names = Vec::with_capacity(scripts_len);

        let mut remaining = MAX_SCRIPTS_BYTES;

        for script in ValueRef::new(arena, root).array() {
            // A script is `[magic number, name, zlib-compressed source]`.
            let entry0 = script
                .at(0)
                .ok_or(Error::InvalidScripts("an entry has no magic number"))?;

            // The magic number is a plain integer in modern data, but can be
            // stored as a numeric string in older/hand-edited files.
            let script_number = if let Some(n) = entry0.as_i64() {
                n as i32
            } else {
                entry0
                    .as_bytes()
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .and_then(|text| text.parse::<i32>().ok())
                    .ok_or(Error::InvalidScripts("a magic number is not an integer"))?
            };

            let script_name = script.at(1).ok_or(Error::InvalidScripts("an entry has no name"))?;
            let script_name_data = script_name
                .as_bytes()
                .ok_or(Error::InvalidScripts("an entry has no name"))?;
            let name_declared = marshal_declared_encoding(&script_name);
            let script_body = script.at(2).ok_or(Error::InvalidScripts("an entry has no source"))?;
            let body_declared = marshal_declared_encoding(&script_body);
            let script_data = script_body
                .as_bytes()
                .ok_or(Error::InvalidScripts("an entry has no source"))?;

            // Capped: a few KiB of zlib can inflate to gigabytes. Real scripts stay far below this.
            let mut decoded_script = Vec::with_capacity(script_data.len());
            ZlibDecoder::new(script_data)
                .take(remaining + 1)
                .read_to_end(&mut decoded_script)
                .map_err(|_| Error::InvalidScripts("a source is not valid zlib data"))?;

            remaining = remaining
                .checked_sub(decoded_script.len() as u64)
                .ok_or(Error::InvalidScripts("the sources are larger than 256 MiB"))?;

            numbers.push(script_number);
            let body_is_legacy = body_declared.is_some_and(|enc| enc != encoding_rs::UTF_8);
            contents.push(
                // Taking a UTF-8 buffer as is skips copying the whole script; anything else fails the same way the
                // decoder reports it. VX Ace zlib bodies are untagged ASCII-8BIT, so a UTF-8 name also marks Ruby 1.9.
                if !body_is_legacy
                    && (encoding.is_none_or(|enc| enc == encoding_rs::UTF_8)
                        || body_declared == Some(encoding_rs::UTF_8)
                        || name_declared == Some(encoding_rs::UTF_8))
                {
                    match String::from_utf8(decoded_script) {
                        Ok(text) => text,
                        Err(error) => Self::decode_bytes_with(error.as_bytes(), body_declared.or(encoding))?,
                    }
                } else {
                    Self::decode_bytes_with(&decoded_script, body_declared.or(encoding))?
                },
            );
            names.push(Self::decode_bytes_with(script_name_data, name_declared.or(encoding))?);
        }

        Ok(Scripts::new(numbers, contents, names))
    }

    /// Encodes decoded [`Scripts`] struct back to a fresh `Arena`, rooted at
    /// the scripts array.
    ///
    /// # Parameters
    ///
    /// - [`Scripts`] struct to encode.
    ///
    /// # Returns
    ///
    /// - [`Arena`] holding the encoded scripts array, ready for [`marshal_rs::dump()`].
    ///
    /// # Panics
    ///
    /// May panic if encoder gets interrupted.
    ///
    #[must_use]
    pub fn encode_scripts(scripts: &Scripts) -> Arena<'static> {
        // UTF-8 encodes any text, so this cannot fail.
        Self::encode_scripts_for(scripts, EngineType::VXAce, None).expect("UTF-8 can encode anything")
    }

    /// [`Base::encode_scripts`] for `engine_type`: XP and VX (Ruby 1.8) keep script names as raw bytes, the others
    /// as strings tagged with their encoding. Sources, and the names of XP and VX, are encoded in `write_encoding`,
    /// UTF-8 if [`None`].
    ///
    /// # Errors
    ///
    /// - [`Error::UnsupportedWriteEncoding`]/[`Error::UnmappableText`] - if a source or name can't be encoded.
    pub(crate) fn encode_scripts_for(
        scripts: &Scripts,
        engine_type: EngineType,
        write_encoding: Option<&'static encoding_rs::Encoding>,
    ) -> Result<Arena<'static>, Error> {
        let mut arena = engine_type
            .ruby_version()
            .map_or_else(Arena::builder, Arena::builder_for);
        let mut entries = Vec::with_capacity(scripts.contents.len());

        for ((content, name), number) in scripts
            .contents
            .iter()
            .zip(scripts.names.iter())
            .zip(scripts.numbers.iter())
        {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder
                .write_all(&Self::encode_bytes_with(content, write_encoding)?)
                .unwrap();
            let compressed_content = encoder.finish().unwrap();

            let number_id = arena.push_fixnum(*number);
            let name_id = if engine_type.is_vx_ace() {
                match write_encoding.filter(|&enc| enc != encoding_rs::UTF_8) {
                    Some(enc) => arena
                        .push_str_with_encoding_name(Self::encode_bytes_with(name, Some(enc))?, enc.name().as_bytes()),
                    None => arena.push_string(name.clone()),
                }
            } else {
                arena.push_bytes(Self::encode_bytes_with(name, write_encoding)?)
            };
            let content_id = arena.push_bytes(compressed_content);

            entries.push(arena.push_array(&[number_id, name_id, content_id]).unwrap());
        }

        let root = arena.push_array(&entries).unwrap();
        arena.set_root(root);
        Ok(arena)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_scripts_rejects_missing_name_or_source() {
        let make_entry = |build: &dyn Fn(&mut Arena<'static>) -> Vec<marshal_rs::ValueId>| {
            let mut arena = Arena::builder();
            let elems = build(&mut arena);
            let entry = arena.push_array(&elems).unwrap();
            let root = arena.push_array(&[entry]).unwrap();
            arena.set_root(root);
            arena
        };

        let missing_name_elem = make_entry(&|a| vec![a.push_fixnum(1)]);
        assert!(matches!(
            Base::decode_scripts(&missing_name_elem, missing_name_elem.root(), None),
            Err(Error::InvalidScripts("an entry has no name"))
        ));

        let non_bytes_name = make_entry(&|a| vec![a.push_fixnum(1), a.push_fixnum(2)]);
        assert!(matches!(
            Base::decode_scripts(&non_bytes_name, non_bytes_name.root(), None),
            Err(Error::InvalidScripts("an entry has no name"))
        ));

        let missing_source_elem = make_entry(&|a| vec![a.push_fixnum(1), a.push_string("Main".to_owned())]);
        assert!(matches!(
            Base::decode_scripts(&missing_source_elem, missing_source_elem.root(), None),
            Err(Error::InvalidScripts("an entry has no source"))
        ));

        let non_bytes_source =
            make_entry(&|a| vec![a.push_fixnum(1), a.push_string("Main".to_owned()), a.push_fixnum(9)]);
        assert!(matches!(
            Base::decode_scripts(&non_bytes_source, non_bytes_source.root(), None),
            Err(Error::InvalidScripts("an entry has no source"))
        ));
    }

    #[test]
    fn encode_scripts_tags_legacy_vxace_name_with_shift_jis() {
        // VXAce with non-UTF-8 Shift_JIS write encoding tags the script name with Shift_JIS and round-trips.
        let scripts = Scripts::new(vec![1], vec!["# 日本語\n".to_owned()], vec!["メイン".to_owned()]);
        let arena = Base::encode_scripts_for(&scripts, EngineType::VXAce, Some(encoding_rs::SHIFT_JIS)).unwrap();
        let bytes = marshal_rs::dump(&arena);
        let reloaded = marshal_rs::load(&bytes).unwrap().into_owned();
        let name_node = ValueRef::new(&reloaded, reloaded.root())
            .at(0)
            .and_then(|entry| entry.at(1))
            .expect("script name node");
        assert_eq!(name_node.encoding_name(), Some(b"Shift_JIS".as_slice()));
        let decoded = Base::decode_scripts(&reloaded, reloaded.root(), Some(encoding_rs::SHIFT_JIS)).unwrap();
        assert_eq!(decoded.names, vec!["メイン"]);
        assert_eq!(decoded.contents, vec!["# 日本語\n"]);
    }
}
