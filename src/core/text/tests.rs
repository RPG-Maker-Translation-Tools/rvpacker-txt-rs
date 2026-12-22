use super::*;

#[test]
fn translation_presence() {
    assert!(!has_translation(""));
    assert!(!has_translation("<#>"));
    assert!(has_translation("<#>x"));
}

#[test]
fn blank_lines_are_dropped_from_a_legacy_source() {
    assert_eq!(without_blank_lines("a"), None);
    assert_eq!(without_blank_lines("a\\#b"), None);
    assert_eq!(without_blank_lines("a\\#\\#b").as_deref(), Some("a\\#b"));
    assert_eq!(without_blank_lines("\\#a\\#").as_deref(), Some("a"));
    assert_eq!(without_blank_lines("\\#\\#"), None);
}

#[test]
fn push_entries_writes_nonempty_and_skips_empty_entries() {
    let mut out = Vec::new();
    let entry = TranslationEntry {
        comments: Vec::new(),
        translation: Cow::Borrowed("translated"),
    };
    push_entries(&mut out, "", &entry);
    assert_eq!(out, b"<#>translated\n");

    let mut nonempty_out = Vec::new();
    push_entries(&mut nonempty_out, "source", &entry);
    assert_eq!(nonempty_out, b"source<#>translated\n");

    let mut empty_out = Vec::new();
    push_entries(&mut empty_out, "", &TranslationEntry::default());
    assert_eq!(empty_out, b"");
}

#[test]
fn string_is_only_symbols_treats_non_ascii_whitespace_as_whitespace() {
    assert!(string_is_only_symbols("\u{3000}\u{3000}"));
    assert!(string_is_only_symbols("\u{3000}...\u{3000}"));
    assert!(!string_is_only_symbols("\u{3000}あ\u{3000}"));
}
