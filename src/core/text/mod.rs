//! Preview the last filled translation in a row, including its line breaks.
//!
//! ```
//! use rvpacker_txt_rs_lib::core::text::{CustomReplace, TranslationLine, split_translation_line};
//!
//! let row = r"Welcome\#back!<#>Hola<#>¡Bienvenido\#de nuevo!<#>";
//! let TranslationLine::Split { translation, .. } = split_translation_line(row, true) else {
//!     panic!("Expected a translated row");
//! };
//! assert_eq!(translation, "¡Bienvenido\nde nuevo!");
//! assert_eq!(translation.normalize(), r"¡Bienvenido\#de nuevo!");
//! ```
//!
//! [`split_translation_line`] with `false` keeps line-break markers for editing.
//! With `true`, an empty translation yields [`TranslationLine::Untranslated`].
//! A missing separator yields [`TranslationLine::Malformed`].
//!
//! See [`crate::serde`] to preserve every translation column, [`string_is_only_symbols`]
//! to filter punctuation-only rows and [`latinize_string`] to convert common CJK punctuation.

use crate::{constants::is_symbol, get_id_comment, get_line_break, get_line_separator, types::TranslationEntry};
use memchr::{memchr2, memmem};
use std::{borrow::Cow, io::Write as _};

/// Converts between RPG Maker's line breaks and the library's.
///
/// Implemented for [`str`], so a consumer parsing the generated `.txt` files can
/// round-trip a line the same way this crate does.
pub trait CustomReplace {
    /// Normalizes RPG Maker line break symbols (`\n`, `\r`, `\r\n`) to the custom internal format that the library uses.
    fn normalize(&self) -> Cow<'_, str>;

    /// Denormalizes library line break symbols to the format that RPG Maker uses (`\n`).
    fn denormalize(&self) -> Cow<'_, str>;
}

impl CustomReplace for str {
    fn normalize(&self) -> Cow<'_, str> {
        normalize_breaks(self, get_line_break())
    }

    fn denormalize(&self) -> Cow<'_, str> {
        replace_all(self, &memmem::Finder::new(get_line_break()), "\n")
    }
}

pub(crate) fn canonical_newlines(text: &str) -> Cow<'_, str> {
    if text.as_bytes().contains(&b'\r') {
        normalize_breaks(text, "\n")
    } else {
        Cow::Borrowed(text)
    }
}

/// `source` as earlier versions extracted a dialogue, without its blank lines. [`None`] if it has none, or nothing else.
pub(crate) fn without_blank_lines(source: &str) -> Option<String> {
    let line_break = get_line_break();

    if !source.split(line_break).any(str::is_empty) {
        return None;
    }

    let mut lines = source.split(line_break).filter(|line| !line.is_empty());
    let mut joined = String::from(lines.next()?);

    for line in lines {
        joined.push_str(line_break);
        joined.push_str(line);
    }

    Some(joined)
}

pub(crate) fn has_translation(fields: &str) -> bool {
    fields.split(get_line_separator()).any(|field| !field.is_empty())
}

fn normalize_breaks<'a>(text: &'a str, line_break: &str) -> Cow<'a, str> {
    let bytes = text.as_bytes();

    let Some(mut at) = memchr2(b'\r', b'\n', bytes) else {
        return Cow::Borrowed(text);
    };
    let mut output = String::with_capacity(text.len() + line_break.len());
    let mut copied = 0;

    // `\r` and `\n` are ASCII, so every index here is on a character boundary.
    loop {
        output.push_str(&text[copied..at]);
        output.push_str(line_break);

        // `\r\n` is one break.
        copied = if bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n') {
            at + 2
        } else {
            at + 1
        };

        match memchr2(b'\r', b'\n', &bytes[copied..]) {
            Some(next) => at = copied + next,
            None => break,
        }
    }

    output.push_str(&text[copied..]);
    Cow::Owned(output)
}

/// One SIMD search pass
fn replace_all<'a>(text: &'a str, from: &memmem::Finder<'_>, to: &str) -> Cow<'a, str> {
    let mut matches = from.find_iter(text.as_bytes());

    let Some(first) = matches.next() else {
        return Cow::Borrowed(text);
    };

    let mut output = String::with_capacity(text.len());
    let mut copied = 0;

    // Matches of a `str` needle start and end on character boundaries.
    for start in std::iter::once(first).chain(matches) {
        output.push_str(&text[copied..start]);
        output.push_str(to);
        copied = start + from.needle().len();
    }

    output.push_str(&text[copied..]);
    Cow::Owned(output)
}

/// Latinize CJK/Unicode (mainly punctuation) characters to their Latin equivalents.
///
/// # Parameters
///
/// - `string` - String to latinize.
///
/// # Returns
///
/// - [`Cow<str>`] - as owned if replacements occurred, as borrowed otherwise.
///
#[must_use]
pub fn latinize_string(string: &str) -> Cow<'_, str> {
    let mut result: Option<String> = None;

    for (offset, char) in string.char_indices() {
        let replacement = match char {
            '。' => ".",
            '、' | '，' => ",",
            '・' | '※' => "·",
            '゠' => "–",
            '＝' | 'ー' => "—",
            '「' | '」' | '〈' | '〉' => "'",
            '『' | '』' | '《' | '》' => "\"",
            '（' | '〔' | '｟' | '〘' => "(",
            '）' | '〕' | '｠' | '〙' => ")",
            '｛' => "{",
            '｝' => "}",
            '［' | '【' | '〖' | '〚' => "[",
            '］' | '】' | '〗' | '〛' => "]",
            '〜' => "~",
            '？' => "?",
            '！' => "!",
            '：' => ":",
            '…' | '‥' => "...",
            '　' => " ",
            'Ⅰ' => "I",
            'ⅰ' => "i",
            'Ⅱ' => "II",
            'ⅱ' => "ii",
            'Ⅲ' => "III",
            'ⅲ' => "iii",
            'Ⅳ' => "IV",
            'ⅳ' => "iv",
            'Ⅴ' => "V",
            'ⅴ' => "v",
            'Ⅵ' => "VI",
            'ⅵ' => "vi",
            'Ⅶ' => "VII",
            'ⅶ' => "vii",
            'Ⅷ' => "VIII",
            'ⅷ' => "viii",
            'Ⅸ' => "IX",
            'ⅸ' => "ix",
            'Ⅹ' => "X",
            'ⅹ' => "x",
            'Ⅺ' => "XI",
            'ⅺ' => "xi",
            'Ⅻ' => "XII",
            'ⅻ' => "xii",
            'Ⅼ' => "L",
            'ⅼ' => "l",
            'Ⅽ' => "C",
            'ⅽ' => "c",
            'Ⅾ' => "D",
            'ⅾ' => "d",
            'Ⅿ' => "M",
            'ⅿ' => "m",
            _ => {
                if let Some(s) = &mut result {
                    s.push(char);
                }
                continue;
            }
        };

        let s = result.get_or_insert_with(|| {
            let mut s = String::with_capacity(string.len());
            s.push_str(&string[..offset]);
            s
        });
        s.push_str(replacement);
    }

    match result {
        Some(s) => Cow::Owned(s),
        None => Cow::Borrowed(string),
    }
}

/// Outcome of splitting one `source{SEP}translation` line from a translation file.
pub enum TranslationLine<'a> {
    /// No separator present; the caller should warn and skip the line.
    Malformed,
    /// Empty translation on a write pass - the entry is unused, so skip it.
    Untranslated,
    /// A source and a non-empty translation.
    Split {
        /// The source text. Line-break markers become real line breaks when the split is for writing.
        source: Cow<'a, str>,
        /// The translation text. Line-break markers become real line breaks when the split is for writing.
        translation: Cow<'a, str>,
    },
}

/// Splits one translation-file line into its source and translation halves.
///
/// The translation is the last non-empty field after the first separator, so files
/// carrying several translation columns still resolve to the rightmost filled one.
///
/// Borrows throughout; allocates only where `write` forces denormalization.
#[must_use]
pub fn split_translation_line(line: &str, write: bool) -> TranslationLine<'_> {
    LineSplitter::new().split(line, write)
}

/// [`split_translation_line`] with its searches set up once, for a whole file of lines.
pub(crate) struct LineSplitter {
    separator: memmem::Finder<'static>,
    separator_rev: memmem::FinderRev<'static>,
    line_break: memmem::Finder<'static>,
}

impl LineSplitter {
    pub(crate) fn new() -> Self {
        Self {
            separator: memmem::Finder::new(get_line_separator()),
            separator_rev: memmem::FinderRev::new(get_line_separator()),
            line_break: memmem::Finder::new(get_line_break()),
        }
    }

    pub(crate) fn split_fields<'a>(&self, line: &'a str) -> Option<(&'a str, &'a str)> {
        let at = self.separator.find(line.as_bytes())?;
        Some((&line[..at], &line[at + self.separator.needle().len()..]))
    }

    pub(crate) fn split_for_rewrite<'a>(&self, line: &'a str) -> TranslationLine<'a> {
        self.split_fields(line)
            .map_or(TranslationLine::Malformed, |(source, fields)| TranslationLine::Split {
                source: Cow::Borrowed(source),
                translation: Cow::Borrowed(fields),
            })
    }

    pub(crate) fn split<'a>(&self, line: &'a str, write: bool) -> TranslationLine<'a> {
        let Some((source, rest)) = self.split_fields(line) else {
            return TranslationLine::Malformed;
        };
        let separator_len = self.separator.needle().len();

        // The last non-empty field. Usually there is just one, so there is nothing to search past.
        let mut end = rest.len();
        let mut translation = "";
        for start in self.separator_rev.rfind_iter(rest.as_bytes()) {
            translation = &rest[start + separator_len..end];
            if !translation.is_empty() {
                break;
            }
            end = start;
        }
        if translation.is_empty() {
            translation = &rest[..end];
        }

        if write {
            // Lines with no translation are unused on write.
            if translation.is_empty() {
                return TranslationLine::Untranslated;
            }

            TranslationLine::Split {
                source: replace_all(source, &self.line_break, "\n"),
                translation: replace_all(translation, &self.line_break, "\n"),
            }
        } else {
            TranslationLine::Split {
                source: Cow::Borrowed(source),
                translation: Cow::Borrowed(translation),
            }
        }
    }
}

/// `comments` are the section's own comment lines, which must follow its id line to be parsed back under it.
pub(crate) fn push_metadata(output: &mut Vec<u8>, id: u32, metadata: &[String], comments: &[String]) {
    output.extend_from_slice(get_id_comment().as_bytes());
    output.extend_from_slice(get_line_separator().as_bytes());
    let _ = write!(output, "{id}");
    output.push(b'\n');

    for comment in metadata.iter().chain(comments).filter(|c| !c.is_empty()) {
        output.extend_from_slice(comment.as_bytes());
        output.push(b'\n');
    }
}

pub(crate) fn push_entries(output: &mut Vec<u8>, source: &str, translation: &TranslationEntry) {
    for comment in translation.comments.iter().filter(|c| !c.is_empty()) {
        output.extend_from_slice(comment.as_bytes());
        output.push(b'\n');
    }

    if !source.is_empty() || !translation.is_empty() {
        output.extend_from_slice(source.as_bytes());
        output.extend_from_slice(get_line_separator().as_bytes());
        if !translation.is_empty() {
            output.extend_from_slice(translation.as_bytes());
        }
        output.push(b'\n');
    }
}

/// Whether every character is punctuation, whitespace or a numeral form, which
/// makes the string untranslatable.
///
/// Quotes and digits are *not* counted as symbols: a translator may want to swap
/// quotes for the target locale's, and a bare number can still be meaningful.
#[must_use]
pub fn string_is_only_symbols(string: &str) -> bool {
    string.chars().all(is_symbol)
}

#[cfg(test)]
mod tests;
