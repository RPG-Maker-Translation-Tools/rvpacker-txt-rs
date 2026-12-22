//! Exchange translation files with editors and spreadsheets.
//!
//! [`export_json`] and [`import_json`] are always available. For binary game data, see [`crate::json`].
//!
//! ```
//! use rvpacker_txt_rs_lib::serde::{export_json, import_json};
//!
//! let rows = "<!>ID<#>1\nExit<#>Salida<#>Salir";
//! let json = export_json(rows)?;
//! assert_eq!(import_json(&json)?, rows);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Each other format has a Cargo feature with its own pair of functions:
//!
//! - `serde-csv`: `export_csv` and `import_csv`, one row per entry with a translation count and one column per variant.
//! - `serde-xlsx`: `export_xlsx` and `import_xlsx`, the same columns on the first sheet, passed as workbook bytes.
//! - `serde-xml`: `export_xml` and `import_xml`, an `<entries>` document.
//! - `serde-yaml`: `export_yaml` and `import_yaml`, the same tagged comments and translations as JSON.
//!
//! Blank lines are lost on export. CSV export prefixes formula-like text with
//! an apostrophe that import removes. XLSX stores cells as text.

#[cfg(feature = "serde-xlsx")]
use calamine::{Data, Reader as CalamineReader, Xlsx, open_workbook_from_rs};
#[cfg(feature = "serde-xml")]
use quick_xml::{
    escape::unescape,
    events::{BytesCData, BytesEnd, BytesStart, BytesText, Event},
    reader::Reader as XmlReader,
    writer::Writer as XmlWriter,
};
#[cfg(feature = "serde-xlsx")]
use rust_xlsxwriter::{Format, Workbook};

use crate::{get_comment_prefix, get_line_break, get_line_separator};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, error::Error};

#[cfg(any(feature = "serde-xlsx", feature = "serde-xml"))]
use std::io::Cursor;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Entry {
    Comment { text: String },
    Translation { source: String, translations: Vec<String> },
}

/// Splits a translation file into entries.
///
/// A line carrying the comment marker is metadata - an id, a name, a map's
/// displayed name - and is kept whole; every other line is a
/// `source{SEP}translation` row.
fn parse_entries(content: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    let content = crate::strip_bom(content);

    let mut lines = content.split('\n').peekable();
    while let Some(raw_line) = lines.next() {
        // Every `\r` before a `\n` is a line ending, so the text can't end in one: `entries_to_content` joins with `\n`,
        // and a kept `\r` would read back as a line ending. The last line has no `\n`, so its `\r` is text.
        let line = if lines.peek().is_some() {
            raw_line.trim_end_matches('\r')
        } else {
            raw_line
        };

        if line.trim().is_empty() {
            continue;
        }

        if line.starts_with(get_comment_prefix()) {
            entries.push(Entry::Comment { text: line.to_string() });
            continue;
        }

        let mut parts = line.split(get_line_separator());
        let source = parts.next().unwrap_or("").to_string();
        let translations: Vec<String> = parts.map(std::string::ToString::to_string).collect();

        entries.push(Entry::Translation { source, translations });
    }

    entries
}

/// `text` with each line break replaced by the break marker. A line break typed into a cell would otherwise split the
/// row in the `.txt`. A lone `\r` inside a line is preserved; a trailing `\r` on a non-last entry becomes `\r\n` when
/// joined with `\n` and is stripped by `parse_entries` on re-export.
fn one_line(text: &str) -> Cow<'_, str> {
    if text.contains('\n') {
        Cow::Owned(text.replace("\r\n", get_line_break()).replace('\n', get_line_break()))
    } else {
        Cow::Borrowed(text)
    }
}

fn entries_to_content(entries: &[Entry]) -> String {
    let sep = get_line_separator();
    let capacity = entries.iter().fold(entries.len(), |acc, e| match e {
        Entry::Comment { text } => acc + text.len(),
        Entry::Translation { source, translations } => {
            acc + source.len() + translations.iter().map(|t| sep.len() + t.len()).sum::<usize>()
        }
    });
    let mut content = String::with_capacity(capacity);

    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            content.push('\n');
        }
        match entry {
            Entry::Comment { text } => content.push_str(&one_line(text)),
            Entry::Translation { source, translations } => {
                content.push_str(&one_line(source));
                for translation in translations {
                    content.push_str(sep);
                    content.push_str(&one_line(translation));
                }
            }
        }
    }

    // `parse_entries` takes a leading BOM for the file's own, so text that starts with one needs another before it.
    if content.starts_with('\u{feff}') {
        content.insert(0, '\u{feff}');
    }

    content
}

#[cfg(any(feature = "serde-xlsx", feature = "serde-csv"))]
fn max_translations(entries: &[Entry]) -> usize {
    entries
        .iter()
        .filter_map(|e| match e {
            Entry::Translation { translations, .. } => Some(translations.len()),
            Entry::Comment { .. } => None,
        })
        .max()
        .unwrap_or(0)
}

#[cfg(any(feature = "serde-csv", feature = "serde-xlsx"))]
fn validate_tabular_header(
    first: Option<&str>,
    second: Option<&str>,
    third: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    if first == Some("type") && second == Some("source") && third == Some("translation_count") {
        Ok(())
    } else {
        Err("missing or invalid header row; expected `type, source, translation_count`".into())
    }
}

/// The header row shared by CSV and XLSX: the three fixed columns, then one `translation_N` per translation.
#[cfg(any(feature = "serde-csv", feature = "serde-xlsx"))]
fn header_names(max_t: usize) -> Vec<String> {
    let mut header = vec![
        "type".to_string(),
        "source".to_string(),
        "translation_count".to_string(),
    ];
    header.extend((1..=max_t).map(|i| format!("translation_{i}")));
    header
}

/// Builds one entry from a spreadsheet row, or none from an empty one. `available` is how many translation cells the
/// row has, and `translation(i)` reads the `i`-th of them. A count that isn't a number, one that leaves a filled
/// cell out, or a comment row with a filled translation cell is an error, since each would drop translations.
#[cfg(any(feature = "serde-csv", feature = "serde-xlsx"))]
fn row_entry(
    kind: &str,
    source: String,
    count: &str,
    available: usize,
    translation: impl Fn(usize) -> String,
) -> Result<Option<Entry>, Box<dyn Error>> {
    if kind.is_empty() && source.is_empty() && count.is_empty() && (0..available).all(|i| translation(i).is_empty()) {
        return Ok(None);
    }

    if kind == "comment" {
        if (0..available).any(|i| !translation(i).is_empty()) {
            return Err(format!(
                "`{source}` is a comment row, which holds all of its text, translation included, in the source cell"
            )
            .into());
        }

        return Ok(Some(Entry::Comment { text: source }));
    }

    if kind != "translation" {
        return Err(format!("unknown row type `{kind}` for `{source}`").into());
    }

    let count: usize = count
        .parse()
        .map_err(|_| format!("the translation_count of `{source}` is not a number: `{count}`"))?;

    if (count..available).any(|i| !translation(i).is_empty()) {
        return Err(format!("`{source}` has more translations than its translation_count, {count}").into());
    }

    if count > available {
        return Err(format!(
            "`{source}` has translation_count {count}, but the row only has {available} translation column(s)"
        )
        .into());
    }

    let translations = (0..count).map(translation).collect();
    Ok(Some(Entry::Translation { source, translations }))
}

/// Whether a spreadsheet would read a cell holding `text` as a formula: it starts with `=`, `+`, `-`, `@`, a tab or a
/// carriage return, after any number of `'`.
#[cfg(feature = "serde-csv")]
fn is_formula_like(text: &str) -> bool {
    text.trim_start_matches('\'')
        .starts_with(['=', '+', '-', '@', '\t', '\r'])
}

/// `text` as a CSV cell: a formula-like one gets a `'` in front, which spreadsheets show as text instead of running.
#[cfg(feature = "serde-csv")]
fn guard_cell(text: &str) -> String {
    if is_formula_like(text) {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

/// [`guard_cell`] undone. Only a `'` that [`guard_cell`] would have added is removed.
#[cfg(feature = "serde-csv")]
fn unguard_cell(cell: &str) -> String {
    match cell.strip_prefix('\'') {
        Some(rest) if is_formula_like(rest) => rest.to_owned(),
        _ => cell.to_owned(),
    }
}
/// CSV schema:
///
/// ```text
/// Header row: type,source,translation_count,translation_1..translation_N
/// - type: "comment" | "translation"
/// - For type="comment": source column holds the comment text; translation_count=0; translation_* empty
/// - For type="translation": source column holds the source string; translation_count=len(translations);
///   translation_1..translation_N hold each translation in order
/// - Text cells that a spreadsheet would read as a formula (starting with `=`, `+`, `-`, `@`, a tab or a carriage
///   return, after any number of `'`) get a `'` in front, which `import_csv` removes again.
/// ```
///
/// # Errors
///
/// Returns an error if the CSV writer fails.
#[cfg(feature = "serde-csv")]
pub fn export_csv(content: &str) -> Result<String, Box<dyn Error>> {
    let entries = parse_entries(content);
    let max_t = max_translations(&entries);

    let mut wtr = csv::WriterBuilder::new().from_writer(vec![]);

    let header = header_names(max_t);
    wtr.write_record(&header)?;

    let mut record = Vec::with_capacity(header.len());
    for entry in &entries {
        record.clear();
        match entry {
            Entry::Comment { text } => {
                record.push("comment".to_string());
                record.push(guard_cell(text));
                record.push("0".to_string());
            }
            Entry::Translation { source, translations } => {
                record.push("translation".to_string());
                record.push(guard_cell(source));
                record.push(translations.len().to_string());
                record.extend(translations.iter().map(|translation| guard_cell(translation)));
            }
        }
        record.resize(header.len(), String::new());
        wtr.write_record(&record)?;
    }

    Ok(String::from_utf8(wtr.into_inner()?)?)
}

/// Converts CSV in the [`export_csv`] layout back into translation text.
///
/// # Errors
///
/// Returns an error if the header row is missing or invalid, a row can't be read as CSV, its `translation_count` isn't
/// a number, it has a filled cell past that count, or it is a comment row with a filled translation cell.
#[cfg(feature = "serde-csv")]
pub fn import_csv(csv_content: &str) -> Result<String, Box<dyn Error>> {
    // Strip a leading UTF-8 BOM (e.g., from Excel's "CSV UTF-8" export) before validating the header.
    let csv_content = crate::strip_bom(csv_content);
    let mut rdr = csv::ReaderBuilder::new().from_reader(csv_content.as_bytes());
    let headers = rdr.headers()?;
    validate_tabular_header(headers.get(0), headers.get(1), headers.get(2))?;
    let mut entries = Vec::new();

    for result in rdr.records() {
        let record = result?;
        let kind = record.get(0).unwrap_or("");
        let source = unguard_cell(record.get(1).unwrap_or(""));
        let count = record.get(2).unwrap_or("");
        let available = record.len().saturating_sub(3);

        entries.extend(row_entry(kind, source, count, available, |i| {
            unguard_cell(record.get(3 + i).unwrap_or(""))
        })?);
    }

    Ok(entries_to_content(&entries))
}

/// XLSX escapes a control character as `_xHHHH_`. `rust_xlsxwriter` protects a literal `_xHHHH_` from being read as one,
/// but not a literal `_xHHHH` that the leading `_` of the next character's escape completes.
#[cfg(feature = "serde-xlsx")]
fn is_ambiguous_in_xlsx(text: &str) -> bool {
    text.match_indices("_x").any(|(at, _)| {
        text.as_bytes()
            .get(at + 2..at + 6)
            .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
            // The six bytes from `at` are ASCII, so `at + 6` is a character boundary.
            && matches!(
                text[at + 6..].chars().next(),
                Some('\0'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
            )
    })
}

/// XLSX schema: identical layout to CSV (see `export_csv`), written to sheet 1,
/// row 0 = header, bold. Row order corresponds to entry order.
///
/// # Errors
///
/// Returns an error if a text holds `_x` and four hex digits followed by a carriage return or another control
/// character, which XLSX can't store unchanged, or if the workbook can't be built or saved.
#[cfg(feature = "serde-xlsx")]
pub fn export_xlsx(content: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let entries = parse_entries(content);
    let max_t = max_translations(&entries);

    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    let bold = Format::new().set_bold();
    // Formatted as text, so that what a translator types, `- Yes` say, is not read as a formula, number or date.
    let text_format = Format::new().set_num_format("@");

    for column in std::iter::once(1).chain(3..3 + max_t.max(1) as u16) {
        worksheet.set_column_format(column, &text_format)?;
    }

    for (column, name) in header_names(max_t).iter().enumerate() {
        worksheet.write_string_with_format(0, column as u16, name, &bold)?;
    }

    for (row_idx, entry) in entries.iter().enumerate() {
        let row = (row_idx + 1) as u32;
        let ambiguous = match entry {
            Entry::Comment { text } => is_ambiguous_in_xlsx(text),
            Entry::Translation { source, translations } => {
                is_ambiguous_in_xlsx(source) || translations.iter().any(|text| is_ambiguous_in_xlsx(text))
            }
        };
        if ambiguous {
            return Err(format!(
                "row {} holds `_xHHHH` followed by a control character, which XLSX can't store unchanged",
                row + 1
            )
            .into());
        }

        match entry {
            Entry::Comment { text } => {
                worksheet.write_string(row, 0, "comment")?;
                worksheet.write_string_with_format(row, 1, text, &text_format)?;
                worksheet.write_string(row, 2, "0")?;
            }
            Entry::Translation { source, translations } => {
                worksheet.write_string(row, 0, "translation")?;
                worksheet.write_string_with_format(row, 1, source, &text_format)?;
                worksheet.write_string(row, 2, translations.len().to_string())?;
                for (i, t) in translations.iter().enumerate() {
                    worksheet.write_string_with_format(row, (3 + i) as u16, t, &text_format)?;
                }
            }
        }
    }

    Ok(workbook.save_to_buffer()?)
}

/// Converts an XLSX workbook in the [`export_xlsx`] layout back into translation text.
///
/// # Errors
///
/// Returns an error if `xlsx_bytes` isn't a readable workbook, it has no sheets, its header row is missing or invalid,
/// or a row holds a number, date, time, boolean or error value, has a `translation_count` that isn't a number, has a
/// filled cell past that count, or is a comment row with a filled translation cell.
#[cfg(feature = "serde-xlsx")]
pub fn import_xlsx(xlsx_bytes: &[u8]) -> Result<String, Box<dyn Error>> {
    let cursor = Cursor::new(xlsx_bytes);
    let mut workbook: Xlsx<_> = open_workbook_from_rs(cursor)?;

    let sheet_name = workbook.sheet_names().first().cloned().ok_or("no worksheet found")?;
    let range = workbook.worksheet_range(&sheet_name)?;

    let mut entries = Vec::new();
    let first_row = range.start().map_or(0, |(row, _)| row);
    let mut rows = range.rows().enumerate();
    let Some((_, header)) = rows.next() else {
        return Err("missing header row".into());
    };
    let cell_str = |cell: Option<&Data>| cell.map(ToString::to_string);
    let (h0, h1, h2) = (
        cell_str(header.first()),
        cell_str(header.get(1)),
        cell_str(header.get(2)),
    );
    validate_tabular_header(h0.as_deref(), h1.as_deref(), h2.as_deref())?;

    for (index, row) in rows {
        if row.is_empty() {
            continue;
        }

        // A spreadsheet turns text such as `1/2` into a date, `007` into a number, `TRUE` into a boolean and `- Yes` into
        // a failed formula, none of which would import as typed.
        if row.iter().enumerate().any(|(column, cell)| {
            column != 2
                && matches!(
                    cell,
                    Data::Int(_)
                        | Data::Float(_)
                        | Data::DateTime(_)
                        | Data::DateTimeIso(_)
                        | Data::DurationIso(_)
                        | Data::Bool(_)
                        | Data::Error(_)
                )
        }) {
            return Err(format!(
                "row {} holds a number, date, time, boolean or error value where text is expected; format the cell as \
                 text and type it again",
                first_row as usize + index + 1
            )
            .into());
        }

        let kind = row[0].to_string();
        let source = row.get(1).map(ToString::to_string).unwrap_or_default();
        let count = row.get(2).map(ToString::to_string).unwrap_or_default();
        let available = row.len().saturating_sub(3);

        entries.extend(row_entry(&kind, source, &count, available, |i| {
            row.get(3 + i).map(ToString::to_string).unwrap_or_default()
        })?);
    }

    Ok(entries_to_content(&entries))
}

/// XML schema:
/// <entries>
///   <comment><![CDATA[ ... ]]></comment>
///   <entry>
///     <source>...</source>
///     <translations>
///       <translation>...</translation>*
///     </translations>
///   </entry>
///   ...
/// </entries>
/// Element order corresponds to entry order.
///
/// # Errors
///
/// Returns an error if the XML can't be written.
#[cfg(feature = "serde-xml")]
pub fn export_xml(content: &str) -> Result<String, Box<dyn Error>> {
    let entries = parse_entries(content);
    let mut writer = XmlWriter::new_with_indent(Cursor::new(Vec::new()), ' ', 2);

    writer.write_event(Event::Start(BytesStart::new("entries")))?;

    for entry in &entries {
        match entry {
            Entry::Comment { text } => {
                writer.write_event(Event::Start(BytesStart::new("comment")))?;
                if text.contains('\r') {
                    // XML 1.0 §2.11 normalizes literal `\r` in CDATA to `\n`, so emit escaped text instead.
                    writer.write_event(Event::Text(BytesText::new(text)))?;
                } else {
                    // A CDATA section ends at the first `]]>`, so one inside the text is split across two sections.
                    let mut rest = text.as_str();

                    while let Some(at) = rest.find("]]>") {
                        writer.write_event(Event::CData(BytesCData::new(&rest[..at + 2])))?;
                        rest = &rest[at + 2..];
                    }

                    writer.write_event(Event::CData(BytesCData::new(rest)))?;
                }
                writer.write_event(Event::End(BytesEnd::new("comment")))?;
            }
            Entry::Translation { source, translations } => {
                writer.write_event(Event::Start(BytesStart::new("entry")))?;

                writer.write_event(Event::Start(BytesStart::new("source")))?;
                writer.write_event(Event::Text(BytesText::new(source)))?;
                writer.write_event(Event::End(BytesEnd::new("source")))?;

                writer.write_event(Event::Start(BytesStart::new("translations")))?;
                for t in translations {
                    writer.write_event(Event::Start(BytesStart::new("translation")))?;
                    writer.write_event(Event::Text(BytesText::new(t)))?;
                    writer.write_event(Event::End(BytesEnd::new("translation")))?;
                }
                writer.write_event(Event::End(BytesEnd::new("translations")))?;

                writer.write_event(Event::End(BytesEnd::new("entry")))?;
            }
        }
    }

    writer.write_event(Event::End(BytesEnd::new("entries")))?;

    let bytes = writer.into_inner().into_inner();
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{}",
        String::from_utf8(bytes)?
    ))
}

#[cfg(feature = "serde-xml")]
#[derive(Clone, Copy, Eq, PartialEq)]
enum XmlState {
    Root,
    Entries,
    Comment,
    Entry,
    Source,
    Translations,
    Translation { in_translations: bool },
    Closed,
}

/// Appends a piece of text to whichever element is open, or to the comment. Text other than indentation that belongs
/// to neither is an error, as it would be dropped.
#[cfg(feature = "serde-xml")]
fn push_text(
    text: &str,
    state: XmlState,
    comment_text: &mut String,
    source: &mut Option<String>,
    translations: &mut [String],
) -> Result<(), Box<dyn Error>> {
    match state {
        XmlState::Comment => comment_text.push_str(text),
        XmlState::Source => source.get_or_insert_default().push_str(text),
        XmlState::Translation { .. } => {
            if let Some(last) = translations.last_mut() {
                last.push_str(text);
            }
        }
        _ if !text.trim().is_empty() => {
            return Err(format!("`{}` is outside of any element that holds text", text.trim()).into());
        }
        _ => {}
    }

    Ok(())
}

/// Converts XML in the [`export_xml`] layout back into translation text.
///
/// # Errors
///
/// Returns an error if `xml_content` is malformed, isn't a whole `<entries>` document, or has an unknown element or
/// text outside the elements that hold it.
#[cfg(feature = "serde-xml")]
// Splitting this would only spread the parser's state over several functions.
#[allow(clippy::too_many_lines)]
pub fn import_xml(xml_content: &str) -> Result<String, Box<dyn Error>> {
    let mut reader = XmlReader::from_str(crate::strip_bom(xml_content));

    let mut entries: Vec<Entry> = Vec::new();
    let mut buf = Vec::new();

    let mut state = XmlState::Root;
    let mut comment_text = String::new();
    let mut current_source: Option<String> = None;
    let mut current_translations: Vec<String> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Start(e) => {
                let name = e.name();
                match (state, name.as_ref()) {
                    (XmlState::Root, "entries") => state = XmlState::Entries,
                    (XmlState::Entries, "comment") => {
                        comment_text.clear();
                        state = XmlState::Comment;
                    }
                    (XmlState::Entries, "entry") => {
                        current_source = None;
                        current_translations.clear();
                        state = XmlState::Entry;
                    }
                    (XmlState::Entry, "source") => {
                        if current_source.is_some() {
                            return Err("an <entry> has more than one <source>".into());
                        }
                        current_source = Some(String::new());
                        state = XmlState::Source;
                    }
                    (XmlState::Entry, "translations") => state = XmlState::Translations,
                    (XmlState::Entry | XmlState::Translations, "translation") => {
                        current_translations.push(String::new());
                        state = XmlState::Translation {
                            in_translations: state == XmlState::Translations,
                        };
                    }
                    (_, other) => return Err(format!("unexpected element <{other}>").into()),
                }
            }
            Event::Empty(e) => {
                let name = e.name();
                match (state, name.as_ref()) {
                    (XmlState::Root, "entries") => state = XmlState::Closed,
                    (XmlState::Entries, "comment") => entries.push(Entry::Comment { text: String::new() }),
                    (XmlState::Entry, "source") => {
                        if current_source.is_some() {
                            return Err("an <entry> has more than one <source>".into());
                        }
                        current_source = Some(String::new());
                    }
                    (XmlState::Entry | XmlState::Translations, "translation") => {
                        current_translations.push(String::new());
                    }
                    (XmlState::Entry, "translations") => {}
                    (_, other) => return Err(format!("unexpected element <{other}/>").into()),
                }
            }
            // The reader splits a run of text at every entity reference, so
            // the pieces are appended rather than assigned - assigning kept
            // only the piece after the last `&lt;`, which quietly ate the
            // comment marker and any game text holding a `<`.
            Event::Text(t) => {
                push_text(
                    &unescape(&t)?,
                    state,
                    &mut comment_text,
                    &mut current_source,
                    &mut current_translations,
                )?;
            }
            Event::GeneralRef(reference) => {
                let resolved = match reference.resolve_char_ref()? {
                    Some(char) => char.to_string(),
                    None => unescape(&format!("&{name};", name = &*reference))?.into_owned(),
                };

                push_text(
                    &resolved,
                    state,
                    &mut comment_text,
                    &mut current_source,
                    &mut current_translations,
                )?;
            }
            Event::CData(t) => {
                push_text(
                    &t.into_inner(),
                    state,
                    &mut comment_text,
                    &mut current_source,
                    &mut current_translations,
                )?;
            }
            Event::End(e) => match e.name().as_ref() {
                "entries" => state = XmlState::Closed,
                "comment" => {
                    entries.push(Entry::Comment {
                        text: std::mem::take(&mut comment_text),
                    });
                    state = XmlState::Entries;
                }
                "source" | "translations" => state = XmlState::Entry,
                "translation" => {
                    state = if matches!(state, XmlState::Translation { in_translations: true }) {
                        XmlState::Translations
                    } else {
                        XmlState::Entry
                    };
                }
                "entry" => {
                    let source = current_source.take().ok_or("an <entry> has no <source>")?;
                    entries.push(Entry::Translation {
                        source,
                        translations: std::mem::take(&mut current_translations),
                    });
                    state = XmlState::Entries;
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if state != XmlState::Closed {
        return Err("not a whole <entries> document".into());
    }

    Ok(entries_to_content(&entries))
}

/// JSON schema: array of entries, tagged by "type":
///
/// ```text
/// [
///   {"type":"comment","text":"..."},
///   {"type":"translation","source":"...","translations":["...","..."]}
/// ]
/// ```
///
/// Array order corresponds to entry order. Matches `Entry` serde representation.
///
/// # Errors
///
/// Returns an error if the entries can't be serialized.
pub fn export_json(content: &str) -> Result<String, Box<dyn Error>> {
    let entries = parse_entries(content);
    Ok(serde_json::to_string_pretty(&entries)?)
}

/// Parses the JSON that [`export_json`] writes back into translation text.
///
/// # Errors
///
/// Returns an error if `json_content` doesn't match the entry schema.
pub fn import_json(json_content: &str) -> Result<String, Box<dyn Error>> {
    let entries: Vec<Entry> = serde_json::from_str(crate::strip_bom(json_content))?;
    Ok(entries_to_content(&entries))
}

/// YAML schema: same structure as JSON (see `export_json`), serialized as YAML:
/// - type: comment
///   text: "..."
/// - type: translation
///   source: "..."
///   translations:
///     - "..."
///
/// # Errors
///
/// Returns an error if the entries can't be serialized.
#[cfg(feature = "serde-yaml")]
pub fn export_yaml(content: &str) -> Result<String, Box<dyn Error>> {
    let entries = parse_entries(content);
    Ok(yaml_serde::to_string(&entries)?)
}

/// Converts YAML in the [`export_yaml`] layout back into translation text.
///
/// # Errors
///
/// Returns an error if `yaml_content` doesn't match the entry schema.
#[cfg(feature = "serde-yaml")]
pub fn import_yaml(yaml_content: &str) -> Result<String, Box<dyn Error>> {
    let content = crate::strip_bom(yaml_content);
    let entries: Vec<Entry> = yaml_serde::from_str(content)?;
    Ok(entries_to_content(&entries))
}
