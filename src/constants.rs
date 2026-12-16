//! Default translation markers and filenames for project settings.
//!
//! ```
//! use rvpacker_txt_rs_lib::constants::{DEFAULT_COMMENT_PREFIX, DEFAULT_LINE_SEPARATOR};
//!
//! let header = format!("{DEFAULT_COMMENT_PREFIX}ID{DEFAULT_LINE_SEPARATOR}1");
//! assert_eq!(header, "<!>ID<#>1");
//! ```
//!
//! For custom project markers, read the active values with [`crate::get_line_separator`],
//! [`crate::get_line_break`] and [`crate::get_comment_prefix`].
//!
//! [`RVPACKER_IGNORE_FILE`] names the exclusion list. The CLI stores settings and
//! extraction hashes in [`RVPACKER_METADATA_FILE`].

pub(crate) const COULD_NOT_SPLIT_LINE_MSG: &str = "Couldn't split line to source and translation parts.";
pub(crate) const AT_POSITION_MSG: &str = "At position";
pub(crate) const IN_FILE_MSG: &str = "In file";

/// Quotes aren't included in this set because user might want to change them.
/// For example, in Europe, guillemets are used instead of default quotes.
// One pattern, which rustfmt puts a character per line.
#[allow(clippy::too_many_lines)]
pub(crate) const fn is_symbol(char: char) -> bool {
    matches!(
        char,
        ',' | '.'
            | '('
            | ')'
            | '+'
            | '-'
            | ':'
            | ';'
            | '['
            | ']'
            | '^'
            | '~'
            | '%'
            | '&'
            | '!'
            | '№'
            | '$'
            | '@'
            | '`'
            | '*'
            | '/'
            | '→'
            | '×'
            | '？'
            | '?'
            | 'ｘ'
            | '％'
            | '▼'
            | '|'
            | '♥'
            | '♪'
            | '！'
            | '：'
            | '〜'
            | '『'
            | '』'
            | '「'
            | '」'
            | '〽'
            | '。'
            | '…'
            | '‥'
            | '＝'
            | '゠'
            | '、'
            | '，'
            | '【'
            | '】'
            | '［'
            | '］'
            | '｛'
            | '｝'
            | '（'
            | '）'
            | '〔'
            | '〕'
            | '｟'
            | '｠'
            | '〘'
            | '〙'
            | '〈'
            | '〉'
            | '《'
            | '》'
            | '・'
            | '\\'
            | '#'
            | '<'
            | '>'
            | '='
            | '_'
            | 'ー'
            | '※'
            | '▶'
            | 'Ⅰ'
            | 'ⅰ'
            | 'Ⅱ'
            | 'ⅱ'
            | 'Ⅲ'
            | 'ⅲ'
            | 'Ⅳ'
            | 'ⅳ'
            | 'Ⅴ'
            | 'ⅴ'
            | 'Ⅵ'
            | 'ⅵ'
            | 'Ⅶ'
            | 'ⅶ'
            | 'Ⅷ'
            | 'ⅷ'
            | 'Ⅸ'
            | 'ⅸ'
            | 'Ⅹ'
            | 'ⅹ'
            | 'Ⅺ'
            | 'ⅺ'
            | 'Ⅻ'
            | 'ⅻ'
            | 'Ⅼ'
            | 'ⅼ'
            | 'Ⅽ'
            | 'ⅽ'
            | 'Ⅾ'
            | 'ⅾ'
            | 'Ⅿ'
            | 'ⅿ'
            | ' '
            | '\t'
            | '\r'
            | '\n'
    )
}

/// The comment prefix a `.txt` file starts its comment lines with, unless [`set_comment_prefix`](crate::set_comment_prefix) was called.
pub const DEFAULT_COMMENT_PREFIX: &str = "<!>";
/// The marker that stands in for a line break in `.txt` files, unless [`set_line_break`](crate::set_line_break) was called.
pub const DEFAULT_LINE_BREAK: &str = r"\#";
/// The separator between a source and its translation, unless [`set_line_separator`](crate::set_line_separator) was called.
pub const DEFAULT_LINE_SEPARATOR: &str = "<#>";

/// The name of the ignore file that [`BaseFlags::Ignore`](crate::BaseFlags::Ignore) reads and [`BaseFlags::CreateIgnore`](crate::BaseFlags::CreateIgnore) writes.
pub const RVPACKER_IGNORE_FILE: &str = ".rvpacker-ignore";
/// Name of a settings file that stores the separators, prefixes and break marker beside a project.
/// The library never reads or writes it.
pub const RVPACKER_METADATA_FILE: &str = ".rvpacker-metadata";
