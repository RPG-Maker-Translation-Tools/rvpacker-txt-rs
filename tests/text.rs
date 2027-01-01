use rvpacker_txt_rs_lib::core::{
    Glob, IgnoreEntry,
    text::{CustomReplace, TranslationLine, latinize_string, split_translation_line, string_is_only_symbols},
};
use std::borrow::Cow;

fn split(line: &str, write: bool) -> (String, String) {
    match split_translation_line(line, write) {
        TranslationLine::Split { source, translation } => (source.into_owned(), translation.into_owned()),
        TranslationLine::Malformed => panic!("malformed: {line}"),
        TranslationLine::Untranslated => panic!("untranslated: {line}"),
    }
}

mod line_breaks {
    use super::*;

    #[test]
    fn every_break_becomes_one_marker() {
        assert_eq!("a\nb".normalize(), r"a\#b");
        assert_eq!("a\rb".normalize(), r"a\#b");
        // The alternation puts `\r\n` first, so a CRLF pair collapses into a
        // single marker instead of two.
        assert_eq!("a\r\nb".normalize(), r"a\#b");
        // Several breaks in one string, as a multi-line message has.
        assert_eq!("a\nb\rc\r\nd".normalize(), r"a\#b\#c\#d");
    }

    #[test]
    fn text_without_breaks_is_borrowed() {
        assert!(matches!("plain text".normalize(), Cow::Borrowed(_)));
        assert!(matches!("plain text".denormalize(), Cow::Borrowed(_)));
    }

    #[test]
    fn denormalize_restores_line_feeds() {
        assert_eq!(r"a\#b\#c".denormalize(), "a\nb\nc");
    }

    #[test]
    fn a_lone_backslash_is_left_alone() {
        // Escapes RPG Maker itself interprets must survive; only the library's
        // own `\#` marker is a break.
        assert_eq!(r"damage \c[2]x2".denormalize(), r"damage \c[2]x2");
    }
}

mod splitting {
    use super::*;

    #[test]
    fn takes_the_rightmost_filled_column() {
        assert_eq!(
            split("source<#>first<#>second", false),
            ("source".to_owned(), "second".to_owned())
        );
        assert_eq!(
            split("source<#>filled<#>", false),
            ("source".to_owned(), "filled".to_owned())
        );
    }

    #[test]
    fn a_line_without_a_separator_is_malformed() {
        assert!(matches!(
            split_translation_line("no separator here", false),
            TranslationLine::Malformed
        ));
    }

    #[test]
    fn an_empty_translation_reads_but_does_not_write() {
        assert_eq!(split("source<#>", false), ("source".to_owned(), String::new()));
        assert!(matches!(
            split_translation_line("source<#>", true),
            TranslationLine::Untranslated
        ));
    }

    #[test]
    fn writing_denormalizes_both_halves() {
        assert_eq!(split(r"a\#b<#>c\#d", true), ("a\nb".to_owned(), "c\nd".to_owned()));
    }
}

mod symbols {
    use super::*;

    #[test]
    fn punctuation_only_text_is_symbols() {
        assert!(string_is_only_symbols("..."));
        assert!(string_is_only_symbols("---"));
        assert!(string_is_only_symbols("  \t\n"));
        // Vacuously true: there is no character that is not a symbol.
        assert!(string_is_only_symbols(""));
    }

    #[test]
    fn letters_digits_and_quotes_are_not_symbols() {
        assert!(!string_is_only_symbols("a"));
        assert!(!string_is_only_symbols("...text..."));
        // Digits are meaningful on their own, and quotes may need swapping for
        // the target locale's, so neither counts as a symbol.
        assert!(!string_is_only_symbols("123"));
        assert!(!string_is_only_symbols("\"\""));
    }
}

mod latinize {
    use super::*;

    #[test]
    fn every_mapped_character_is_latinized() {
        for (from, to) in [
            ("。", "."),
            ("、", ","),
            ("，", ","),
            ("・", "·"),
            ("※", "·"),
            ("゠", "–"),
            ("＝", "—"),
            ("ー", "—"),
            ("「", "'"),
            ("」", "'"),
            ("〈", "'"),
            ("〉", "'"),
            ("『", "\""),
            ("』", "\""),
            ("《", "\""),
            ("》", "\""),
            ("（", "("),
            ("〔", "("),
            ("｟", "("),
            ("〘", "("),
            ("）", ")"),
            ("〕", ")"),
            ("｠", ")"),
            ("〙", ")"),
            ("｛", "{"),
            ("｝", "}"),
            ("［", "["),
            ("【", "["),
            ("〖", "["),
            ("〚", "["),
            ("］", "]"),
            ("】", "]"),
            ("〗", "]"),
            ("〛", "]"),
            ("〜", "~"),
            ("？", "?"),
            ("！", "!"),
            ("：", ":"),
            ("…", "..."),
            ("‥", "..."),
            ("　", " "),
            ("Ⅰ", "I"),
            ("ⅰ", "i"),
            ("Ⅱ", "II"),
            ("ⅱ", "ii"),
            ("Ⅲ", "III"),
            ("ⅲ", "iii"),
            ("Ⅳ", "IV"),
            ("ⅳ", "iv"),
            ("Ⅴ", "V"),
            ("ⅴ", "v"),
            ("Ⅵ", "VI"),
            ("ⅵ", "vi"),
            ("Ⅶ", "VII"),
            ("ⅶ", "vii"),
            ("Ⅷ", "VIII"),
            ("ⅷ", "viii"),
            ("Ⅸ", "IX"),
            ("ⅸ", "ix"),
            ("Ⅹ", "X"),
            ("ⅹ", "x"),
            ("Ⅺ", "XI"),
            ("ⅺ", "xi"),
            ("Ⅻ", "XII"),
            ("ⅻ", "xii"),
            ("Ⅼ", "L"),
            ("ⅼ", "l"),
            ("Ⅽ", "C"),
            ("ⅽ", "c"),
            ("Ⅾ", "D"),
            ("ⅾ", "d"),
            ("Ⅿ", "M"),
            ("ⅿ", "m"),
        ] {
            assert_eq!(latinize_string(from), to, "{from:?}");
        }
    }

    #[test]
    fn borrows_when_nothing_changes() {
        assert!(matches!(latinize_string("plain"), Cow::Borrowed(_)));
    }

    #[test]
    fn keeps_the_prefix_before_the_first_replacement() {
        assert_eq!(latinize_string("Hello、world"), "Hello,world");
    }
}

mod globs {
    use super::*;

    fn matches(pattern: &str, text: &str) -> bool {
        Glob::new(pattern.to_owned()).matches(text)
    }

    #[test]
    fn a_star_in_the_text_does_not_eat_the_wildcard() {
        assert!(matches("*", "*abc"));
        assert!(matches("*x", "*abx"));
        assert!(matches("a*b", "a*b"));
    }

    #[test]
    fn star_spans_any_run_including_none() {
        assert!(matches("The Fellowship*", "The Fellowship"));
        assert!(matches("The Fellowship*", "The Fellowship of the Ring"));
        assert!(!matches("The Fellowship*", "the fellowship"));

        assert!(matches("*soul", "black soul"));
        assert!(!matches("*soul", "soulless"));

        assert!(matches("*", ""));
        assert!(matches("*", "anything"));
        assert!(matches("**", "anything"));
    }

    #[test]
    fn question_mark_spans_exactly_one() {
        assert!(matches("test_armor?", "test_armor1"));
        assert!(!matches("test_armor?", "test_armor"));
        assert!(!matches("test_armor?", "test_armor12"));
    }

    #[test]
    fn wildcards_step_over_whole_characters() {
        assert!(matches("こんにちは?", "こんにちは？"));
        assert!(!matches("こんにちは?", "こんにちは？？"));
        assert!(matches("*？", "こんにちは？"));
        assert!(matches("a*é", "aèé"));
    }

    #[test]
    fn backtracks_past_a_false_start() {
        // The first place the star could stop is not the matching one.
        assert!(matches("*abc", "abxabc"));
        assert!(matches("a*b*c", "axxbxxc"));
        assert!(!matches("a*b*c", "axxbxx"));
    }

    #[test]
    fn a_pattern_without_wildcards_matches_exactly() {
        assert!(matches("Torch", "Torch"));
        assert!(!matches("Torch", "Torches"));
        assert!(!matches("Torch", "Torc"));
        assert!(matches("", ""));
        assert!(!matches("", "x"));
    }
}

mod ignore_entries {
    use super::*;

    #[test]
    fn plain_lines_match_exactly() {
        let mut entry = IgnoreEntry::default();
        assert!(entry.is_empty());

        entry.insert_line("Torch");
        assert!(entry.contains("Torch"));
        assert!(!entry.contains("Torches"));
        assert!(!entry.is_empty());
    }

    #[test]
    fn a_marked_line_becomes_a_glob() {
        let mut entry = IgnoreEntry::default();
        entry.insert_line("<!>Glob<#>test_*");

        assert!(entry.contains("test_armor"));
        // The marked line is stored as a pattern, not as a literal.
        assert!(!entry.contains("<!>Glob<#>test_*"));
    }

    #[test]
    fn lines_round_trip_with_their_markers() {
        let mut entry = IgnoreEntry::default();
        entry.insert_line("Torch");
        entry.insert_line("<!>Glob<#>*soul");

        let mut lines: Vec<String> = entry.lines().map(Cow::into_owned).collect();
        lines.sort_unstable();

        assert_eq!(lines, ["<!>Glob<#>*soul", "Torch"]);
    }
}

mod dialogue_lines {
    // A message box with several lines is one translation entry, joined by the `\#` marker. A translation can have more or
    // fewer lines than its source, and each case has its own rule for where the lines go on write.

    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
    use serde_json::{Value as Json, from_slice};

    /// One event whose message box has two lines: `Hello there.` and `Second page.`.
    const MAP: &str = r#"{"displayName":"Town","events":[null,
    {"id":1,"name":"EV001","x":5,"y":7,"pages":[
    {"list":[{"code":101,"parameters":["",0,0,2]},
    {"code":401,"parameters":["Hello there."]},
    {"code":401,"parameters":["Second page."]},
    {"code":0,"parameters":[]}]}]}]}"#;

    const SOURCE: &str = r"Hello there.\#Second page.<#>";

    const MAPINFOS: &str = r#"[null,{"id":1,"name":"Town","order":1,"parentId":0}]"#;

    fn read() -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), None).expect("begin_maps failed");
        base.process_map("Map001.json", MAP.as_bytes()).expect("read failed");

        String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8")
    }

    /// Writes the map with `translation` as the translation of the message box, returning the new JSON.
    fn write(translation: &str) -> Json {
        let text = read();
        assert!(
            text.contains(SOURCE),
            "the message box is not in the translation file:\n{text}"
        );
        let text = text.replace(SOURCE, &format!("{SOURCE}{translation}"));

        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), Some(&text))
            .expect("begin_maps failed");

        let data = base
            .process_map("Map001.json", MAP.as_bytes())
            .expect("write failed")
            .expect("the map was not written");

        from_slice(data.as_ref()).expect("not valid JSON")
    }

    fn lines(json: &Json) -> (&Json, &Json) {
        let list = &json["events"][1]["pages"][0]["list"];

        (&list[1]["parameters"][0], &list[2]["parameters"][0])
    }

    #[test]
    fn a_translation_with_the_same_line_count_maps_line_by_line() {
        let json = write(r"[One]\#[Two]");

        assert_eq!(lines(&json), (&Json::from("[One]"), &Json::from("[Two]")));
    }

    #[test]
    fn a_translation_with_fewer_lines_blanks_the_leftover_source_lines() {
        let json = write("[Only]");

        assert_eq!(lines(&json), (&Json::from("[Only]"), &Json::from(" ")));
    }

    #[test]
    fn a_translation_with_more_lines_keeps_the_extra_lines_in_the_last_one() {
        let json = write(r"[One]\#[Two]\#[Three]");

        // Each line is written once: the last source line takes the rest of the translation, not a copy of its own line.
        assert_eq!(lines(&json), (&Json::from("[One]"), &Json::from("[Two]\n[Three]")));
    }

    #[test]
    fn blank_dialogue_slots_can_be_translated_and_old_files_still_write() {
        let map = MAP.replace(
            r#"{"code":401,"parameters":["Second page."]}"#,
            r#"{"code":401,"parameters":[""]},{"code":401,"parameters":["Second page."]}"#,
        );

        let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
        reader.begin_maps(MAPINFOS.as_bytes(), None).unwrap();
        reader.process_map("Map001.json", map.as_bytes()).unwrap();
        let extracted = std::str::from_utf8(reader.finish_maps().as_ref()).unwrap().to_owned();
        assert!(extracted.contains(r"Hello there.\#\#Second page.<#>"));

        for (source, translation, middle) in [
            (r"Hello there.\#\#Second page.", r"First\#Middle\#Last", "Middle"),
            (r"Hello there.\#Second page.", r"First\#Last", ""),
        ] {
            let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
            let text = format!("<!>ID<#>1\n{source}<#>{translation}");
            writer.begin_maps(MAPINFOS.as_bytes(), Some(&text)).unwrap();
            let output = writer.process_map("Map001.json", map.as_bytes()).unwrap().unwrap();
            let data: Json = from_slice(output.as_ref()).unwrap();
            let commands = &data["events"][1]["pages"][0]["list"];
            assert_eq!(commands[1]["parameters"][0], "First");
            assert_eq!(commands[2]["parameters"][0], middle);
            assert_eq!(commands[3]["parameters"][0], "Last");
        }
    }
}

mod translation_sections {
    // How an append treats the sections of a translation file: ids the game no longer has text for, user comments, and
    // repeated or stray sections.

    use rvpacker_txt_rs_lib::{
        BaseFlags, DuplicateMode, EngineType, Error, Mode, ProcessedData, RPGMFileType, core::Base, types::Scripts,
    };

    const APPEND: Mode = Mode::Read {
        append: true,
        force: false,
    };

    /// An `Items.json` whose one item has the given description.
    fn items(description: &str) -> String {
        format!(r#"[null,{{"id":1,"name":"","description":"{description}"}}]"#)
    }

    fn append(game: &str, translation: &str) -> Result<String, Error> {
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        let data = base
            .process_other("Items.json", game.as_bytes(), Some(translation))?
            .expect("an append always yields a translation file");

        Ok(text(&data))
    }

    fn text(data: &ProcessedData) -> String {
        let bytes: &[u8] = data.as_ref();

        String::from_utf8(bytes.to_vec()).expect("translation output is UTF-8")
    }

    #[test]
    fn a_translation_the_game_no_longer_has_keeps_its_section_header() {
        let output = append(&items(""), "<!>ID<#>1\nA rusty sword<#>Ржавый меч\n").unwrap();

        assert!(output.starts_with("<!>ID<#>1\n"), "the header is missing:\n{output}");
        assert!(output.contains("A rusty sword<#>Ржавый меч"));
    }

    #[test]
    fn comments_after_the_last_entry_survive_an_append() {
        let output = append(
            &items("A rusty sword"),
            "<!>ID<#>1\nA rusty sword<#>Ржавый меч\n<!> keep me\n",
        )
        .unwrap();

        assert!(output.ends_with("<!> keep me"), "the comment is gone:\n{output}");
    }

    #[test]
    fn a_repeated_section_id_is_rejected() {
        let result = append(
            &items("A rusty sword"),
            "<!>ID<#>1\nA rusty sword<#>One\n<!>ID<#>1\nA rusty sword<#>Two\n",
        );

        assert!(matches!(result, Err(Error::DuplicateSection { id: 1, line: 3 })));
    }

    #[test]
    fn a_section_the_game_no_longer_has_is_kept() {
        let output = append(
            &items("A rusty sword"),
            "<!>ID<#>1\nA rusty sword<#>Меч\n<!>ID<#>2\nGone item<#>Пропавший\n",
        )
        .unwrap();

        assert!(output.contains("<!>ID<#>2\nGone item<#>Пропавший"), "{output}");
        assert!(output.find("<!>ID<#>1").unwrap() < output.find("<!>ID<#>2").unwrap());
    }

    #[test]
    fn skip_obsolete_drops_a_section_the_game_no_longer_has() {
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.flags = BaseFlags::SkipObsolete;

        let data = base
            .process_other(
                "Items.json",
                items("A rusty sword").as_bytes(),
                Some("<!>ID<#>1\nA rusty sword<#>Меч\n<!>ID<#>2\nGone item<#>Пропавший\n"),
            )
            .unwrap()
            .unwrap();
        let output = text(&data);

        assert!(output.contains("A rusty sword<#>Меч"), "{output}");
        assert!(!output.contains("Gone item"), "{output}");
    }

    const THREE_ITEMS: &str = r#"[null,{"id":1,"name":"","description":"A"},{"id":2,"name":"","description":"B"},{"id":3,"name":"","description":"A"}]"#;

    /// Like [`append`], but with one entry per line shared between sections and the given flags.
    fn append_deduplicated(game: &str, translation: &str, flags: BaseFlags) -> String {
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Remove;
        base.flags = flags;

        text(
            &base
                .process_other("Items.json", game.as_bytes(), Some(translation))
                .unwrap()
                .unwrap(),
        )
    }

    #[test]
    fn deduplicated_append_keeps_what_the_game_no_longer_has_under_its_section() {
        let translation = "<!>ID<#>1\nA<#>TA\nGone1<#>O1\n<!>ID<#>2\nB<#>TB\nGone2<#>O2\n<!>ID<#>3\nGone3<#>O3\n<!\
                           >ID<#>9\nGone9<#>O9\n";

        // `A` repeats under id 3 and is shared, so id 3 is left holding only what is gone; ids 3 and 9 are kept either way.
        assert_eq!(
            append_deduplicated(THREE_ITEMS, translation, BaseFlags::empty()),
            "<!>ID<#>1\nA<#>TA\nGone1<#>O1\n<!>ID<#>2\nB<#>TB\nGone2<#>O2\n<!>ID<#>3\nGone3<#>O3\n<!>ID<#>9\nGone9<#\
             >O9"
        );
    }

    #[test]
    fn deduplicated_append_drops_obsolete_entries_on_request() {
        let translation = "<!>ID<#>1\nA<#>TA\nGone1<#>O1\n<!>ID<#>2\nB<#>TB\nGone2<#>O2\n<!>ID<#>9\nGone9<#>O9\n";
        let output = append_deduplicated(THREE_ITEMS, translation, BaseFlags::SkipObsolete);

        assert!(output.contains("A<#>TA") && output.contains("B<#>TB"), "{output}");
        assert!(!output.contains("Gone"), "{output}");
    }

    #[test]
    fn a_line_without_a_separator_is_kept_and_its_neighbours_are_applied() {
        let game = r#"[null,{"id":1,"name":"N","description":"D"}]"#;
        let existing = "<!>ID<#>1\nN<#>TN\nnot a line\nD<#>TD\n";

        assert_eq!(
            append(game, existing).unwrap(),
            "<!>ID<#>1\n<!>NAME<#>N\nN<#>TN\nnot a line\nD<#>TD"
        );

        let mut base = Base::new(Mode::Purge, EngineType::MVMZ);
        let purged = base
            .process_other("Items.json", game.as_bytes(), Some(existing))
            .unwrap()
            .unwrap();
        assert_eq!(text(&purged), "<!>ID<#>1\nN<#>TN\nnot a line\nD<#>TD");

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        let written = writer
            .process_other("Items.json", game.as_bytes(), Some(existing))
            .unwrap()
            .unwrap();
        assert!(
            text(&written).contains("TN") && text(&written).contains("TD"),
            "{}",
            text(&written)
        );
    }

    #[test]
    fn deduplicated_append_preserves_and_claims_legacy_blank_line_key() {
        let mapinfos = r#"[null,{"id":1,"name":"Town","order":1,"parentId":0}]"#;
        let map = r#"{"displayName":"","events":[null,{"id":1,"name":"EV001","x":0,"y":0,"pages":[{"list":[{"code":101,"parameters":["",0,0,2]},{"code":401,"parameters":["Line 1"]},{"code":401,"parameters":[""]},{"code":401,"parameters":["Line 2"]},{"code":0,"parameters":[]}]}]}]}"#;
        let existing = "<!>ID<#>1\n<!>NAME<#>Town\n<!>ORDER<#>1\nLine 1\\#Line 2<#>T1\\#T2\n";

        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Remove;
        base.begin_maps(mapinfos.as_bytes(), Some(existing)).unwrap();
        base.process_map("Map001.json", map.as_bytes()).unwrap();
        let output = text(&base.finish_maps());
        assert_eq!(
            output,
            "<!>ID<#>1\n<!>NAME<#>Town\n<!>ORDER<#>1\nLine 1\\#Line 2<#>T1\\#T2"
        );

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.duplicate_mode = DuplicateMode::Remove;
        writer.begin_maps(mapinfos.as_bytes(), Some(&output)).unwrap();
        let written = text(
            &writer
                .process_map("Map001.json", map.as_bytes())
                .unwrap()
                .expect("map should be written"),
        );
        assert!(written.contains(r#""parameters":["T1"]"#), "{written}");
        assert!(written.contains(r#""parameters":[""]"#), "{written}");
        assert!(written.contains(r#""parameters":["T2"]"#), "{written}");
    }

    #[test]
    fn append_does_not_steal_active_no_blank_line_translation() {
        let existing = "<!>ID<#>1\n<!>NAME<#>M1\n<!>ORDER<#>1\nHello\\#World<#>T\n";

        // DuplicateMode::Remove across two maps
        let mapinfos = r#"[null,{"id":1,"name":"M1","order":1},{"id":2,"name":"M2","order":2}]"#;
        let map1 = r#"{"displayName":"","events":[null,{"id":1,"name":"E1","x":0,"y":0,"pages":[{"list":[{"code":401,"indent":0,"parameters":["Hello"]},{"code":401,"indent":0,"parameters":[""]},{"code":401,"indent":0,"parameters":["World"]}]}]}]}"#;
        let map2 = r#"{"displayName":"","events":[null,{"id":1,"name":"E1","x":0,"y":0,"pages":[{"list":[{"code":401,"indent":0,"parameters":["Hello"]},{"code":401,"indent":0,"parameters":["World"]}]}]}]}"#;
        let mut dedup = Base::new(APPEND, EngineType::MVMZ);
        dedup.duplicate_mode = DuplicateMode::Remove;
        dedup.begin_maps(mapinfos.as_bytes(), Some(existing)).unwrap();
        dedup.process_map("Map001.json", map1.as_bytes()).unwrap();
        dedup.process_map("Map002.json", map2.as_bytes()).unwrap();
        let dedup_out = text(&dedup.finish_maps());
        assert_eq!(
            dedup_out,
            "<!>ID<#>1\n<!>NAME<#>M1\n<!>ORDER<#>1\nHello\\#\\#World<#>\n<!>ID<#>2\n<!>NAME<#>M2\n<!>ORDER<#>2\nHello\\#World<#>T"
        );

        // DuplicateMode::Allow within one map
        let mapinfos1 = r#"[null,{"id":1,"name":"M1","order":1}]"#;
        let map_both = r#"{"displayName":"","events":[null,{"id":1,"name":"E1","x":0,"y":0,"pages":[{"list":[{"code":401,"indent":0,"parameters":["Hello"]},{"code":401,"indent":0,"parameters":[""]},{"code":401,"indent":0,"parameters":["World"]},{"code":101,"indent":0,"parameters":[]},{"code":401,"indent":0,"parameters":["Hello"]},{"code":401,"indent":0,"parameters":["World"]}]}]}]}"#;
        let mut allow = Base::new(APPEND, EngineType::MVMZ);
        allow.duplicate_mode = DuplicateMode::Allow;
        allow.begin_maps(mapinfos1.as_bytes(), Some(existing)).unwrap();
        allow.process_map("Map001.json", map_both.as_bytes()).unwrap();
        let allow_out = text(&allow.finish_maps());
        assert_eq!(
            allow_out,
            "<!>ID<#>1\n<!>NAME<#>M1\n<!>ORDER<#>1\nHello\\#\\#World<#>\nHello\\#World<#>T"
        );
    }

    #[test]
    fn allow_append_with_map_events_does_not_steal_another_events_legacy_row() {
        let mapinfos = br#"[null,{"id":1,"name":"M1","order":1,"parentId":0}]"#;
        let map = br#"{
            "displayName": "",
            "events": [
                null,
                {"id":1,"name":"Ev1","pages":[{"list":[
                    {"code":101,"indent":0,"parameters":["",0,0,2]},
                    {"code":401,"indent":0,"parameters":["Hello"]},
                    {"code":401,"indent":0,"parameters":[""]},
                    {"code":401,"indent":0,"parameters":["World"]},
                    {"code":0,"indent":0,"parameters":[]}
                ]}]},
                {"id":2,"name":"Ev2","pages":[{"list":[
                    {"code":101,"indent":0,"parameters":["",0,0,2]},
                    {"code":401,"indent":0,"parameters":["Hello"]},
                    {"code":401,"indent":0,"parameters":["World"]},
                    {"code":0,"indent":0,"parameters":[]}
                ]}]}
            ]
        }"#;
        let existing = "<!>ID<#>1\nHello\\#World<#>T";

        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Allow;
        base.map_events = true;
        base.begin_maps(mapinfos, Some(existing)).unwrap();
        base.process_map("Map001.json", map).unwrap();
        let out = text(&base.finish_maps());

        assert_eq!(
            out,
            "<!>ID<#>1\n<!>NAME<#>M1\n<!>ORDER<#>1\n\
             <!>EVENT ID<#>1\n<!>EVENT NAME<#>Ev1\n<!>EVENT POS<#>0,0\nHello\\#\\#World<#>\n\
             <!>EVENT ID<#>2\n<!>EVENT NAME<#>Ev2\n<!>EVENT POS<#>0,0\nHello\\#World<#>T"
        );
    }

    #[test]
    fn append_and_purge_preserve_skipped_section_with_metadata_and_comments() {
        let game = r#"[null,{"id":1,"name":"","description":"A"},{"id":2,"name":"","description":"B"}]"#;
        let existing = "<!>ID<#>1\n<!>NAME<#>Herb\n<!> keep me\n<!>ID<#>2\nB<#>TB\n";

        for mode in [APPEND, Mode::Purge] {
            let mut base = Base::new(mode, EngineType::MVMZ);
            base.skip_events
                .insert(RPGMFileType::Items, std::iter::once(1).collect());

            let output = text(
                &base
                    .process_other("Items.json", game.as_bytes(), Some(existing))
                    .unwrap()
                    .unwrap(),
            );

            assert_eq!(
                output, "<!>ID<#>1\n<!>NAME<#>Herb\n<!> keep me\n<!>ID<#>2\nB<#>TB",
                "{mode:?}"
            );
        }
    }

    #[test]
    fn lines_before_the_first_section_are_ignored() {
        let output = append(&items("A rusty sword"), "stray line\n<!>ID<#>1\nA rusty sword<#>Меч\n").unwrap();

        assert_eq!(output, "<!>ID<#>1\nA rusty sword<#>Меч");
    }

    #[test]
    fn skipped_ids_are_left_out_of_a_first_read() {
        let game = r#"[null,{"id":1,"name":"","description":"A"},{"id":2,"name":"","description":"B"}]"#;

        for duplicates in [DuplicateMode::Allow, DuplicateMode::Remove] {
            let mut base = Base::new(Mode::read(), EngineType::MVMZ);
            base.duplicate_mode = duplicates;
            base.skip_events
                .insert(RPGMFileType::Items, std::iter::once(1).collect());

            let output = text(
                &base
                    .process_other("Items.json", game.as_bytes(), None)
                    .unwrap()
                    .unwrap(),
            );

            assert!(!output.contains("A<#>") && output.contains("B<#>"), "{output}");
        }
    }

    /// A translated map display name survives an append only while the game's name is unchanged.
    #[test]
    fn a_changed_map_display_name_loses_its_translation() {
        let mapinfos = r#"[null,{"id":1,"name":"Town","order":1,"parentId":0}]"#;
        let map = |name: &str| format!(r#"{{"displayName":"{name}","events":[null]}}"#);

        let run = |mode: Mode, name: &str, translation: Option<&str>| {
            let mut base = Base::new(mode, EngineType::MVMZ);
            base.begin_maps(mapinfos.as_bytes(), translation).unwrap();
            base.process_map("Map001.json", map(name).as_bytes()).unwrap();
            text(&base.finish_maps())
        };

        let first = run(Mode::read(), "Town", None);
        assert!(first.contains("Town<#>"), "{first}");
        let translated = first.replace("Town<#>", "Town<#>Город");

        assert!(run(APPEND, "Town", Some(&translated)).contains("Town<#>Город"));

        let changed = run(APPEND, "Village", Some(&translated));
        assert!(
            changed.contains("Village<#>") && !changed.contains("Город"),
            "{changed}"
        );

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(mapinfos.as_bytes(), Some(&translated)).unwrap();
        let current = map("Village");
        let output = writer.process_map("Map001.json", current.as_bytes()).unwrap();
        assert!(output.is_none_or(|data| data.as_ref() == current.as_bytes()));
    }

    #[test]
    fn skipped_ids_are_not_translated_on_write() {
        let game = r#"[null,{"id":1,"name":"","description":"A"},{"id":2,"name":"","description":"B"}]"#;

        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.skip_events
            .insert(RPGMFileType::Items, std::iter::once(1).collect());

        let written = text(
            &base
                .process_other(
                    "Items.json",
                    game.as_bytes(),
                    Some("<!>ID<#>1\nA<#>TA\n<!>ID<#>2\nB<#>TB\n"),
                )
                .unwrap()
                .unwrap(),
        );

        assert_eq!(written, game.replace("\"B\"", "\"TB\""));
    }

    const FOUR_MAPS: &[u8] = br#"[null,{"id":1,"name":"Town","order":1},{"id":2,"name":"b","order":2},{"id":3,"name":"Cave","order":3},{"id":4,"name":"Nothing","order":4}]"#;

    /// Sections holding nothing but what the user wrote or translated: a stray line above the first entry and a comment
    /// after the last one, only a comment, and only a translated display name.
    const USER_SECTIONS: &str = "<!>ID<#>1\n<!>NAME<#>Town\n<!>ORDER<#>1\nstray without separator\nA<#>TA\n<!> after \
                                 the last row\n<!>ID<#>2\n<!> only a comment\n<!>ID<#>3\n<!>NAME<#>Cave\n<!>IN-GAME \
                                 DISPLAYED NAME: Town<#>Ville";
    /// A section with nothing but its generated name, which no one is going to miss.
    const NAME_ONLY_SECTION: &str = "\n<!>ID<#>4\n<!>NAME<#>Nothing";

    /// Runs `mode` over [`USER_SECTIONS`], with the maps in `skipped` present in the game but left untouched, and no other
    /// map files.
    fn rewrite_maps(mode: Mode, duplicates: DuplicateMode, flags: BaseFlags, skipped: &[u32]) -> String {
        let translation = format!("{USER_SECTIONS}{NAME_ONLY_SECTION}");
        let mut base = Base::new(mode, EngineType::MVMZ);
        base.duplicate_mode = duplicates;
        base.flags = flags;
        base.skip_maps.extend(skipped);
        base.begin_maps(FOUR_MAPS, Some(&translation)).unwrap();

        for id in skipped {
            base.process_map(&format!("Map{id:03}.json"), br#"{"events":[]}"#)
                .unwrap();
        }

        text(&base.finish_maps())
    }

    #[test]
    fn append_and_purge_keep_sections_that_hold_only_user_text() {
        for duplicates in [DuplicateMode::Allow, DuplicateMode::Remove] {
            for mode in [APPEND, Mode::Purge] {
                assert_eq!(
                    rewrite_maps(mode, duplicates, BaseFlags::empty(), &[]),
                    USER_SECTIONS,
                    "{mode:?} {duplicates:?}"
                );
            }
        }
    }

    #[test]
    fn a_purge_keeps_skipped_sections_whole() {
        for duplicates in [DuplicateMode::Allow, DuplicateMode::Remove] {
            assert_eq!(
                rewrite_maps(Mode::Purge, duplicates, BaseFlags::empty(), &[1, 2, 3, 4]),
                format!("{USER_SECTIONS}{NAME_ONLY_SECTION}"),
                "{duplicates:?}"
            );
        }
    }

    #[test]
    fn skip_obsolete_drops_unvisited_user_sections_too() {
        for duplicates in [DuplicateMode::Allow, DuplicateMode::Remove] {
            assert_eq!(
                rewrite_maps(APPEND, duplicates, BaseFlags::SkipObsolete, &[]),
                "",
                "{duplicates:?}"
            );
        }
    }

    #[test]
    fn skip_obsolete_keeps_user_comments_of_an_id_the_game_still_has() {
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.flags = BaseFlags::SkipObsolete;
        let translation = "<!>ID<#>1\n<!> only a comment";

        let output = base
            .process_other("Items.json", items("").as_bytes(), Some(translation))
            .unwrap()
            .unwrap();

        assert_eq!(text(&output), translation);
    }

    #[test]
    fn the_later_copy_of_a_repeated_line_wins_unless_it_is_empty() {
        let game = r#"[null,{"id":1,"name":"A","description":"B"}]"#;
        let output = append(game, "<!>ID<#>1\nA<#>One\nA<#>Two\nB<#>\nB<#>TB\n").unwrap();

        assert_eq!(output, "<!>ID<#>1\n<!>NAME<#>A\nA<#>Two\nB<#>TB");
    }

    #[test]
    fn a_translation_in_a_later_section_fills_the_shared_line() {
        // The line is first listed untranslated under id 1; id 3 has the translation.
        let translation = "<!>ID<#>1\nZ<#>TZ\n<!> first\nA<#>\n<!>ID<#>3\nY<#>TY\n<!> third\nA<#>TA\n";

        assert_eq!(
            append_deduplicated(THREE_ITEMS, translation, BaseFlags::empty()),
            "<!>ID<#>1\n<!> first\n<!> third\nA<#>TA\nZ<#>TZ\n<!>ID<#>2\nB<#>\n<!>ID<#>3\nY<#>TY"
        );
    }

    #[test]
    fn a_moved_line_keeps_its_translation_under_deduplicated_append() {
        // Section 1 dropped `Moved` and section 2 added it: section 1 must not emit `Moved` as a leftover
        // and leave section 2 untranslated.
        let game = r#"[null,{"id":1,"name":"","description":"Keep1"},{"id":2,"name":"","description":"Moved"}]"#;
        let translation = "<!>ID<#>1\nKeep1<#>TK1\nMoved<#>TM\n<!>ID<#>2\n";

        assert_eq!(
            append_deduplicated(game, translation, BaseFlags::empty()),
            "<!>ID<#>1\nKeep1<#>TK1\n<!>ID<#>2\nMoved<#>TM"
        );
    }

    #[test]
    fn the_first_translation_of_a_shared_line_wins_and_keeps_every_comment() {
        let translation = "<!>ID<#>1\nZ<#>TZ\n<!> first\nA<#>One\n<!>ID<#>3\nY<#>TY\n<!> third\nA<#>Three\n";

        assert_eq!(
            append_deduplicated(THREE_ITEMS, translation, BaseFlags::empty()),
            "<!>ID<#>1\n<!> first\n<!> third\nA<#>One\nZ<#>TZ\n<!>ID<#>2\nB<#>\n<!>ID<#>3\nY<#>TY"
        );
    }

    #[test]
    fn a_line_repeated_under_removed_ids_stays_with_the_id_that_translated_it() {
        let game = items("A");

        for (translation, kept) in [
            ("<!>ID<#>4\nGone<#>\n<!>ID<#>5\nGone<#>TG\n", "<!>ID<#>5\nGone<#>TG"),
            (
                "<!>ID<#>4\nGone<#>First\n<!>ID<#>5\nGone<#>Second\n",
                "<!>ID<#>4\nGone<#>First",
            ),
        ] {
            assert_eq!(
                append_deduplicated(&game, translation, BaseFlags::empty()),
                format!("<!>ID<#>1\nA<#>\n{kept}")
            );
        }
    }

    #[test]
    fn a_positional_comment_without_a_separator_is_rejected_with_its_line() {
        for comment in ["<!>NAME", "<!>ORDER"] {
            let result = append(&items("A"), &format!("<!>ID<#>1\n{comment}\nA<#>TA\n"));

            assert!(
                matches!(result, Err(Error::InvalidTranslation(2))),
                "{comment}: {result:?}"
            );
        }
    }

    #[test]
    fn an_unnamed_script_does_not_take_a_section_that_belongs_to_another() {
        let scripts = marshal_rs::dump(&Base::encode_scripts(&Scripts::new(
            vec![7],
            vec!["x = 'Hello'".to_owned()],
            vec![String::new()],
        )));
        let run = |mode: Mode, translation: &str| {
            Base::new(mode, EngineType::VXAce)
                .process_scripts(&scripts, Some(translation))
                .unwrap()
        };

        // A section with a name is not this script's, even in its position.
        let translation = "<!>ID<#>1
<!>NAME<#>Main
Hello<#>Salut";

        assert_eq!(
            text(&run(APPEND, translation).unwrap()),
            format!(
                "<!>ID<#>2
Hello<#>
{translation}"
            )
        );
        assert!(run(Mode::Write, translation).is_none());

        // A nameless section is matched by position.
        assert_eq!(
            text(
                &run(
                    APPEND,
                    "<!>ID<#>1
Hello<#>Salut"
                )
                .unwrap()
            ),
            "<!>ID<#>1
Hello<#>Salut"
        );
    }

    #[test]
    fn rows_the_game_dropped_keep_their_order() {
        let translation = "<!>ID<#>1\nA<#>TA\nFirst<#>1\nSecond<#>2\nThird<#>3";

        assert_eq!(
            append(&items("A"), translation).unwrap(),
            "<!>ID<#>1\nA<#>TA\nFirst<#>1\nSecond<#>2\nThird<#>3"
        );
    }

    #[test]
    fn purge_preserves_section_with_only_untranslated_entries_and_trailing_comment() {
        let mut base = Base::new(Mode::Purge, EngineType::MVMZ);
        let data = base
            .process_other(
                "Items.json",
                items("A").as_bytes(),
                Some("<!>ID<#>1\nA<#>\n<!> trailing"),
            )
            .unwrap()
            .expect("purge yields translation output");

        assert_eq!(text(&data), "<!>ID<#>1\n<!> trailing");
    }

    #[test]
    fn purge_drops_sections_whose_rows_and_display_name_are_untranslated() {
        let mut items_base = Base::new(Mode::Purge, EngineType::MVMZ);
        items_base.flags = BaseFlags::CreateIgnore;
        let items_out = items_base
            .process_other(
                "Items.json",
                items("A").as_bytes(),
                Some("<!>ID<#>1\n<!>NAME<#>Potion\nA<#>\n<!>ID<#>2\n<!>NAME<#>Elixir\nB<#>TB"),
            )
            .unwrap()
            .unwrap();
        assert_eq!(text(&items_out), "<!>ID<#>2\n<!>NAME<#>Elixir\nB<#>TB");
        assert!(items_base.ignore.map.values().any(|entry| entry.contains("A")));

        let mut maps_base = Base::new(Mode::Purge, EngineType::MVMZ);
        maps_base
            .begin_maps(
                FOUR_MAPS,
                Some(
                    "<!>ID<#>1\n<!>NAME<#>Town\n<!>ORDER<#>1\n<!>IN-GAME DISPLAYED NAME: \
                     Town<#>\nLine<#>\n<!>ID<#>3\n<!>NAME<#>Cave\n<!>IN-GAME DISPLAYED NAME: Town<#>Ville",
                ),
            )
            .unwrap();
        maps_base
            .process_map(
                "Map001.json",
                br#"{"displayName":"Town","events":[null,{"id":1,"name":"EV","pages":[{"list":[{"code":401,"parameters":["Line"]}]}]}]}"#,
            )
            .unwrap();
        assert_eq!(
            text(&maps_base.finish_maps()),
            "<!>ID<#>3\n<!>NAME<#>Cave\n<!>IN-GAME DISPLAYED NAME: Town<#>Ville"
        );
    }
}

mod append_stable {
    // Appending to a translation file the same game produced changes nothing: no section appears for an id the game has
    // no text for, such as the System sections an engine does not have.

    use rvpacker_txt_rs_lib::{EngineType, FileFlags, Mode, Processor};
    use std::{fs, path::Path};

    fn append_changes_nothing(dir: &str, data: &str, engine: EngineType, file_flags: FileFlags) {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("tests").join(dir).join(data);
        let translation = manifest.join("target/append-stable").join(dir);
        let _ = fs::remove_dir_all(&translation);

        let run = |mode| {
            Processor {
                file_flags,
                ..Processor::new(mode)
            }
            .process(engine, &source, &translation, None)
            .expect("run failed");
        };

        run(Mode::Read {
            append: false,
            force: true,
        });
        let read: Vec<_> = fs::read_dir(&translation)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let text = fs::read_to_string(&path).unwrap();
                (path, text)
            })
            .collect();

        assert!(!read.is_empty(), "the first read wrote no translation files");

        run(Mode::Read {
            append: true,
            force: true,
        });

        for (path, before) in read {
            let after = fs::read_to_string(&path).unwrap();
            assert_eq!(before, after, "{} changed on append", path.display());
        }
    }

    #[test]
    fn all_engines() {
        for (dir, data, engine, file_flags) in [
            ("RMXP", "Data", EngineType::XP, FileFlags::all()),
            ("RMVX", "Data", EngineType::VX, FileFlags::all()),
            ("RMVXACE", "Data", EngineType::VXAce, FileFlags::all()),
            ("RMMV", "data", EngineType::MVMZ, FileFlags::all()),
            ("RMMZ", "data", EngineType::MVMZ, FileFlags::all() & !FileFlags::Scripts),
        ] {
            append_changes_nothing(dir, data, engine, file_flags);
        }
    }
}

mod translation_edge_cases {
    use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, Mode, core::Base, types::Scripts};

    fn text(data: &rvpacker_txt_rs_lib::ProcessedData) -> String {
        String::from_utf8(data.as_ref().to_vec()).unwrap()
    }

    #[test]
    fn skipped_section_with_metadata_or_comments_only_survives_append_and_purge() {
        let mapinfos = br#"[null,{"id":1,"name":"Town","order":1},{"id":2,"name":"Skip","order":2}]"#;
        let translation = "<!>ID<#>1\n<!>NAME<#>Town\nHello<#>Bonjour\n<!>ID<#>2\n<!>NAME<#>Skip\n<!> user comment\n";

        for mode in [
            Mode::Read {
                append: true,
                force: true,
            },
            Mode::Purge,
        ] {
            let mut base = Base::new(mode, EngineType::MVMZ);
            base.skip_maps.insert(2);
            base.begin_maps(mapinfos, Some(translation)).unwrap();
            base.process_map("Map002.json", br#"{"events":[]}"#).unwrap();
            let out = text(&base.finish_maps());
            assert!(
                out.contains("<!>ID<#>2\n<!>NAME<#>Skip\n<!> user comment"),
                "{mode:?}: {out}"
            );
        }
    }

    #[test]
    fn repeated_source_empty_later_copy_keeps_existing_translation() {
        let items = br#"[null,{"id":1,"name":"Potion","description":"Desc"}]"#;
        let translation = "<!>ID<#>1\n<!>NAME<#>Potion\nPotion<#>Keep\nPotion<#>\n";

        let mut appender = Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::MVMZ,
        );
        let output = text(
            &appender
                .process_other("Items.json", items, Some(translation))
                .unwrap()
                .unwrap(),
        );
        assert!(output.contains("Potion<#>Keep"), "{output}");
    }

    #[test]
    fn purge_preserves_top_level_comment_when_section_has_no_entries() {
        let items = br#"[null,{"id":1,"name":"Potion","description":"Desc"}]"#;
        let mut purger = Base::new(Mode::Purge, EngineType::MVMZ);
        let output = text(
            &purger
                .process_other(
                    "Items.json",
                    items,
                    Some("<!>ID<#>1\n<!>NAME<#>Potion\n<!> top comment\n"),
                )
                .unwrap()
                .unwrap(),
        );
        assert!(output.contains("<!> top comment"), "{output}");
    }

    #[test]
    fn ids_by_name_handles_fallback_pop_and_unnamed_section() {
        let scripts = Scripts::new(
            vec![1, 2],
            vec!["a = \"One\"\n".to_owned(), "b = \"Two\"\n".to_owned()],
            vec!["Custom".to_owned(), String::new()],
        );
        let raw = marshal_rs::dump(&Base::encode_scripts(&scripts));
        // Section 5 holds the name "Custom" (position != id -> fallback pop),
        // section 2 is unnamed (matches the second unnamed script at position 2).
        let translation = "<!>ID<#>2\nTwo<#>Deux\n<!>ID<#>5\n<!>NAME<#>Custom\nOne<#>Un\n";

        let mut base = Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::VXAce,
        );
        let out = text(&base.process_scripts(&raw, Some(translation)).unwrap().unwrap());
        assert!(out.contains("<!>ID<#>5\n<!>NAME<#>Custom\nOne<#>Un"), "{out}");
        assert!(out.contains("<!>ID<#>2\nTwo<#>Deux"), "{out}");
    }

    #[test]
    fn allow_dup_append_with_multi_block_map_events_keeps_lines() {
        let mapinfos = br#"[null,{"id":1,"name":"Town","order":1}]"#;
        let map = br#"{"events":[null,{"id":1,"name":"EV1","pages":[{"list":[{"code":401,"parameters":["A"]},{"code":0,"parameters":[]}]}]},{"id":2,"name":"EV2","pages":[{"list":[{"code":401,"parameters":["A"]},{"code":0,"parameters":[]}]}]}]}"#;
        let translation = "<!>ID<#>1\n<!>NAME<#>Town\n<!>ORDER<#>1\n<!>EVENT ID<#>1\nA<#>TA\n<!>EVENT ID<#>2\nA<#>TB\n";

        let mut base = Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::MVMZ,
        );
        base.duplicate_mode = DuplicateMode::Allow;
        base.map_events = true;
        base.begin_maps(mapinfos, Some(translation)).unwrap();
        base.process_map("Map001.json", map).unwrap();
        let out = text(&base.finish_maps());
        assert_eq!(
            out,
            "<!>ID<#>1\n<!>NAME<#>Town\n<!>ORDER<#>1\n\
             <!>EVENT ID<#>1\n<!>EVENT NAME<#>EV1\n<!>EVENT POS<#>0,0\nA<#>TA\n\
             <!>EVENT ID<#>2\n<!>EVENT NAME<#>EV2\n<!>EVENT POS<#>0,0\nA<#>TB"
        );
    }
}
