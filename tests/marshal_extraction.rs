mod event_scopes {
    use rvpacker_txt_rs_lib::{BaseFlags, EngineType, Mode, core::Base};
    use serde_json::{Value, json};

    const APPEND: Mode = Mode::Read {
        append: true,
        force: false,
    };
    const INFOS: &[u8] = br#"[null,{"id":1,"name":"Town","order":1}]"#;

    const FIRST: &str = "<!>EVENT ID<#>1\n<!>EVENT NAME<#>E1\n<!>EVENT POS<#>1,0";
    const SECOND: &str = "<!>EVENT ID<#>2\n<!>EVENT NAME<#>E2\n<!>EVENT POS<#>2,0";
    /// The header that ends the event scope, so the rows after it are map-wide again.
    const RESET: &str = "<!>EVENT ID<#>";

    /// A map whose events each hold one message box per line.
    fn map(events: &[(u32, &[&str])]) -> Vec<u8> {
        let events: Vec<Value> = std::iter::once(Value::Null)
            .chain(events.iter().map(|&(id, lines)| {
                let pages: Vec<Value> = lines
                    .iter()
                    .map(|line| json!({"list": [{"code": 401, "parameters": [line]}]}))
                    .collect();
                json!({"id": id, "name": format!("E{id}"), "x": id, "y": 0, "pages": pages})
            }))
            .collect();

        serde_json::to_vec(&json!({ "events": events })).unwrap()
    }

    fn game() -> Vec<u8> {
        map(&[(1, &["Hello", "Only one"]), (2, &["Hello", "Only two"])])
    }

    fn section(body: &[&str]) -> String {
        format!("<!>ID<#>1\n<!>NAME<#>Town\n<!>ORDER<#>1\n{}", body.join("\n"))
    }

    /// A translated file of [`game`], with a map-wide row of the user's own above the first event.
    fn translated() -> String {
        section(&[
            "Legacy<#>Old",
            FIRST,
            "Hello<#>First",
            "Only one<#>Uno",
            SECOND,
            "Hello<#>Second",
            "Only two<#>Dos",
        ])
    }

    /// Runs one non-write pass over the map, or over no map at all, and returns the rebuilt translation file.
    fn run(base: &mut Base, translation: Option<&str>, game: Option<&[u8]>) -> String {
        base.map_events = true;
        base.begin_maps(INFOS, translation).unwrap();

        if let Some(game) = game {
            base.process_map("Map001.json", game).unwrap();
        }

        let output = String::from_utf8(base.finish_maps().as_ref().to_vec()).unwrap();
        assert!(!output.contains('\0'), "an internal key reached the file:\n{output:?}");
        output
    }

    fn append(translation: &str, game: Option<&[u8]>) -> String {
        run(&mut Base::new(APPEND, EngineType::MVMZ), Some(translation), game)
    }

    #[test]
    fn a_first_read_scopes_each_row_to_its_event() {
        let output = run(&mut Base::new(Mode::read(), EngineType::MVMZ), None, Some(&game()));

        assert_eq!(
            output,
            section(&[FIRST, "Hello<#>", "Only one<#>", SECOND, "Hello<#>", "Only two<#>"])
        );
    }

    #[test]
    fn rows_the_game_dropped_stay_under_their_own_event() {
        let smaller = map(&[(1, &["Hello"])]);
        let output = append(&translated(), Some(&smaller));

        assert_eq!(
            output,
            section(&[
                FIRST,
                "Hello<#>First",
                RESET,
                "Legacy<#>Old",
                FIRST,
                "Only one<#>Uno",
                SECOND,
                "Hello<#>Second",
                "Only two<#>Dos",
            ])
        );
        assert_eq!(
            append(&output, Some(&smaller)),
            output,
            "a second append changed the file"
        );

        // The rewritten file still writes each event's own text.
        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(INFOS, Some(&output)).unwrap();
        let written = writer.process_map("Map001.json", &game()).unwrap().unwrap();
        let written: Value = serde_json::from_slice(written.as_ref()).unwrap();
        let line =
            |event: usize, page: usize| written["events"][event]["pages"][page]["list"][0]["parameters"][0].clone();

        assert_eq!(
            [line(1, 0), line(1, 1), line(2, 0), line(2, 1)],
            ["First", "Uno", "Second", "Dos"]
        );
    }

    #[test]
    fn leftovers_of_several_events_keep_their_order_over_repeated_appends() {
        let smaller = map(&[(1, &["Hello"])]);
        let translation = translated().replace("Only two<#>Dos", "Only two<#>Dos\nThird<#>Tres\nFourth<#>Cuatro");
        let first = append(&translation, Some(&smaller));

        assert!(
            first.ends_with(&format!(
                "{SECOND}\nHello<#>Second\nOnly two<#>Dos\nThird<#>Tres\nFourth<#>Cuatro"
            )),
            "{first}"
        );
        assert_eq!(append(&first, Some(&smaller)), first);
    }

    #[test]
    fn a_purge_keeps_event_scopes_and_ignores_the_plain_source() {
        let translation = translated()
            .replace("Only one<#>Uno", "Only one<#>")
            .replace("Only two<#>Dos", "Only two<#>\nLast<#>Fin");
        let mut base = Base::new(Mode::Purge, EngineType::MVMZ);
        base.flags = BaseFlags::CreateIgnore;

        let output = run(&mut base, Some(&translation), Some(&game()));

        assert_eq!(
            output,
            section(&[
                "Legacy<#>Old",
                FIRST,
                "Hello<#>First",
                SECOND,
                "Hello<#>Second",
                "Last<#>Fin"
            ])
        );

        let ignored: Vec<String> = base
            .ignore
            .map
            .values()
            .flat_map(|entry| entry.lines().map(std::borrow::Cow::into_owned))
            .collect();
        assert_eq!(ignored, ["Only one", "Only two"]);
    }

    /// Parsing reads a comment as part of the row after it, whatever header sits between them, so that is where a purge has
    /// to put the comments of a row it removes: otherwise the next rewrite moves them.
    #[test]
    fn a_purge_moves_a_removed_rows_comments_to_the_next_kept_row() {
        let purge = |translation: &str| {
            let mut base = Base::new(Mode::Purge, EngineType::MVMZ);
            run(&mut base, Some(translation), Some(&game()))
        };

        for (input, expected) in [
            // The next kept row belongs to another event.
            (
                &[
                    FIRST,
                    "Hello<#>First",
                    "<!> removed",
                    "Only one<#>",
                    SECOND,
                    "<!> kept",
                    "Hello<#>Second",
                ][..],
                &[
                    FIRST,
                    "Hello<#>First",
                    SECOND,
                    "<!> removed",
                    "<!> kept",
                    "Hello<#>Second",
                ][..],
            ),
            // It belongs to the removed row's own event, and an earlier event's row precedes both.
            (
                &[
                    FIRST,
                    "Hello<#>First",
                    SECOND,
                    "<!> removed",
                    "Hello<#>",
                    "Only two<#>Dos",
                ],
                &[FIRST, "Hello<#>First", SECOND, "<!> removed", "Only two<#>Dos"],
            ),
            // No row follows: the comment stays at the end of the section.
            (
                &[FIRST, "Hello<#>First", SECOND, "<!> removed", "Hello<#>"],
                &[FIRST, "Hello<#>First", "<!> removed"],
            ),
            // No row precedes: above the first row a comment is the section's own.
            (
                &[
                    FIRST,
                    "Hello<#>",
                    "<!> removed",
                    "Only one<#>",
                    SECOND,
                    "Hello<#>Second",
                ],
                &["<!> removed", SECOND, "Hello<#>Second"],
            ),
        ] {
            let purged = purge(&section(input));

            assert_eq!(purged, section(expected));
            assert_eq!(purge(&purged), purged, "a second purge changed the file");
        }
    }

    #[test]
    fn a_skipped_map_is_carried_over_as_it_was() {
        // Rows map-wide again after the events need the header that ends the scope.
        let translation = format!("{}\n{RESET}\nAfter<#>Apres", translated());
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.skip_maps.insert(1);

        assert_eq!(run(&mut base, Some(&translation), Some(&game())), translation);
    }

    #[test]
    fn a_map_the_game_dropped_keeps_its_scoped_rows() {
        let translation = format!("{}\n{RESET}\nAfter<#>Apres", translated());

        assert_eq!(append(&translation, None), translation);
    }
}

mod vxace_choices {
    // Choice lists go through the same command walker as dialogue. A choice's `if(...)` condition is part of its text, as
    // a dialogue line's is, and the choice text itself must still be read.

    use marshal_rs::Arena;
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    /// `CommonEvents.rvdata2` with one event: a choice list whose first choice ends in an `if(...)` condition, then the end.
    fn common_events() -> Vec<u8> {
        let mut arena = Arena::builder();

        let yes = arena.push_string("Yes if(s[1])".to_owned());
        let no = arena.push_string("No".to_owned());
        let choices = arena.push_array(&[yes, no]).expect("choices");
        let cancel = arena.push_fixnum(0);
        let choice_params = arena.push_array(&[choices, cancel]).expect("choice parameters");
        let choice_code = arena.push_fixnum(102);
        let choice_command = arena
            .push_object(
                b"RPG::EventCommand".to_vec(),
                &[
                    (b"@code".to_vec(), choice_code),
                    (b"@parameters".to_vec(), choice_params),
                ],
            )
            .expect("choice command");

        let end_code = arena.push_fixnum(0);
        let end_params = arena.push_array(&[]).expect("end parameters");
        let end_command = arena
            .push_object(
                b"RPG::EventCommand".to_vec(),
                &[(b"@code".to_vec(), end_code), (b"@parameters".to_vec(), end_params)],
            )
            .expect("end command");

        let list = arena.push_array(&[choice_command, end_command]).expect("command list");
        let id = arena.push_fixnum(1);
        let name = arena.push_string("EV".to_owned());
        let event = arena
            .push_object(
                b"RPG::CommonEvent".to_vec(),
                &[
                    (b"@id".to_vec(), id),
                    (b"@name".to_vec(), name),
                    (b"@list".to_vec(), list),
                ],
            )
            .expect("event");

        let nil = arena.push_nil();
        let root = arena.push_array(&[nil, event]).expect("root");
        arena.set_root(root);

        marshal_rs::dump(&arena)
    }

    #[test]
    fn a_choice_condition_stays_in_the_translation() {
        let data = Base::new(Mode::read(), EngineType::VXAce)
            .process_other("CommonEvents.rvdata2", &common_events(), None)
            .expect("read failed")
            .expect("nothing was processed");
        let text = String::from_utf8(data.as_ref().to_vec()).expect("translation is not UTF-8");

        assert!(text.contains("Yes if(s[1])<#>"), "{text}");
        assert!(text.contains("No<#>"), "{text}");
    }
}

mod vxace_notes {
    // XP, VX and VX Ace database fields that hold script markup rather than text are left alone, and battle messages are
    // trimmed line by line.

    use marshal_rs::{Arena, ValueRef};
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    /// A `States.rvdata2` with one state holding the given string fields.
    fn states(fields: &[(&str, &str)]) -> Vec<u8> {
        let mut arena = Arena::builder();
        let id = arena.push_fixnum(1);
        let mut members = vec![(b"@id".to_vec(), id)];

        for &(name, value) in fields {
            let value = arena.push_string(value.to_owned());
            members.push((name.as_bytes().to_vec(), value));
        }

        let state = arena.push_object(b"RPG::State".to_vec(), &members).unwrap();
        let nil = arena.push_nil();
        let root = arena.push_array(&[nil, state]).unwrap();
        arena.set_root(root);

        marshal_rs::dump(&arena)
    }

    fn field(data: &[u8], name: &str) -> String {
        let arena = marshal_rs::load(data).unwrap();
        let value = ValueRef::new(&arena, arena.root())
            .at(1)
            .and_then(|state| state.get(name))
            .and_then(|value| value.as_bytes().map(<[u8]>::to_vec))
            .unwrap();

        String::from_utf8(value).unwrap()
    }

    #[test]
    fn note_tags_and_separators_are_not_text_and_messages_are_trimmed_per_line() {
        let note = "<tag>\r\n\r\n# <other: 1>.\r\na1";
        let game = states(&[
            ("@name", "--- states ---"),
            ("@nickname", "///unused"),
            ("@description", "Poisoned"),
            ("@message1", "  %1 falls \r\n  and sleeps "),
            ("@note", note),
        ]);

        let extracted = Base::new(Mode::read(), EngineType::VXAce)
            .process_other("States.rvdata2", &game, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(extracted.as_ref()),
            "<!>ID<#>1\n<!>NAME<#>--- states ---\nPoisoned<#>\n%1 falls\\#and sleeps<#>"
        );

        // Rows naming the markup fields must not rewrite them.
        let translation = "<!>ID<#>1\n--- states ---<#>X\n///unused<#>X\n<tag>\\#\\## <other: \
                           1>.\\#a1<#>X\nPoisoned<#>Empoisonne\n%1 falls\\#and sleeps<#>%1 tombe\\#et dort";
        let written = Base::new(Mode::Write, EngineType::VXAce)
            .process_other("States.rvdata2", &game, Some(translation))
            .unwrap()
            .unwrap();
        let written = written.as_ref();

        assert_eq!(field(written, "@name"), "--- states ---");
        assert_eq!(field(written, "@nickname"), "///unused");
        assert_eq!(field(written, "@note"), note);
        assert_eq!(field(written, "@description"), "Empoisonne");
        // The message keeps each line's leading spaces, which the game puts after the actor's name.
        assert_eq!(field(written, "@message1"), "  %1 tombe\n  et dort");
    }
}

mod vxace_text {
    // Text in VX Ace maps that carries markup outside the translatable words: the Advanced Text System's tile and actor
    // prefixes and shop talk. The markup stays out of the translation file and is put back around the translation on
    // write. A trailing `if(...)` condition is part of the text. The fixture is written by `tests/fixtures/vxace-text/generate.rb`.

    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    const MAPINFOS: &[u8] = include_bytes!("fixtures/vxace-text/MapInfos.rvdata2");
    const MAP: &[u8] = include_bytes!("fixtures/vxace-text/Map001.rvdata2");

    fn read() -> String {
        let mut base = Base::new(Mode::read(), EngineType::VXAce);
        base.begin_maps(MAPINFOS, None).expect("begin_maps failed");
        base.process_map("Map001.rvdata2", MAP).expect("read failed");

        String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8")
    }

    /// Writes the map with each `(source, translation)` filled in, returning the Marshal bytes of the new map.
    fn write(translations: &[(&str, &str)]) -> Vec<u8> {
        let mut text = read();

        for (source, translation) in translations {
            let line = format!("{source}<#>");
            assert!(
                text.contains(&line),
                "{source:?} is not in the translation file:\n{text}"
            );
            text = text.replace(&line, &format!("{source}<#>{translation}"));
        }

        let mut base = Base::new(Mode::Write, EngineType::VXAce);
        base.begin_maps(MAPINFOS, Some(&text)).expect("begin_maps failed");

        base.process_map("Map001.rvdata2", MAP)
            .expect("write failed")
            .expect("the map was not written")
            .as_ref()
            .to_vec()
    }

    /// Marshal stores strings as their raw bytes, so the text is findable in the output as it is.
    fn contains(bytes: &[u8], needle: &str) -> bool {
        bytes.windows(needle.len()).any(|window| window == needle.as_bytes())
    }

    #[test]
    fn the_markup_is_kept_out_of_the_translation_file() {
        let text = read();

        assert!(text.contains("Hello there.<#>"), "{text}");
        assert!(text.contains("Second line.<#>"), "{text}");
        assert!(text.contains("Take it.if(s[1])<#>"), "{text}");
        assert!(text.contains("Welcome.<#>"), "{text}");

        // The actor prefix stays in the source line, so it can be restored if a translation drops it.
        assert!(text.contains(r"\et[1]Hi there.<#>"), "{text}");

        assert!(!text.contains(r"\nbt"), "{text}");
        assert!(!text.contains(r"\nblt"), "{text}");
        assert!(!text.contains("shop_talk"), "{text}");
    }

    #[test]
    fn a_tile_prefix_is_put_back_before_the_translation() {
        let bytes = write(&[("Hello there.", "[Hello there.]"), ("Second line.", "[Second line.]")]);

        assert!(contains(&bytes, r"\nbt[Hello there.]"));
        assert!(contains(&bytes, r"\nblt[Second line.]"));
    }

    #[test]
    fn an_actor_prefix_is_put_back_before_the_translation() {
        let bytes = write(&[(r"\et[1]Hi there.", "[Hi there.]")]);

        assert!(contains(&bytes, r"\et[1][Hi there.]"), "the actor prefix was lost");
    }

    #[test]
    fn an_actor_prefix_the_translation_already_has_is_not_doubled() {
        let bytes = write(&[(r"\et[1]Hi there.", r"\et[1][Hi there.]")]);

        assert!(contains(&bytes, r"\et[1][Hi there.]"));
        assert!(!contains(&bytes, r"\et[1]\et[1]"), "the actor prefix was doubled");
    }

    #[test]
    fn an_if_condition_is_translated_with_the_text() {
        let bytes = write(&[("Take it.if(s[1])", "[Take it.if(s[1])]")]);

        assert!(contains(&bytes, "[Take it.if(s[1])]"));
        // The condition is part of the translation, so the writer must not put it back a second time.
        assert_eq!(
            bytes.windows(8).filter(|window| *window == b"if(s[1])").count(),
            1,
            "the condition was duplicated"
        );
    }

    #[test]
    fn choices_misc_system_and_credit_text_is_read_and_written_back() {
        // Each kind of line has its own write rule: choices are read from an array, misc and shop lines carry text in their
        // second parameter, and a code 101 is not a message box on VX Ace, so the line after it is read as a plain message.
        let sources = [
            "Yes.",
            "No.",
            "Old name.",
            "Other misc.",
            "System message.",
            "Credit line.",
            "After start.",
        ];

        let text = read();
        for source in sources {
            assert!(
                text.contains(&format!("{source}<#>")),
                "{source:?} is not in the translation file:\n{text}"
            );
        }

        let translations: Vec<(&str, String)> = sources.iter().map(|source| (*source, format!("[{source}]"))).collect();
        let translations: Vec<(&str, &str)> = translations
            .iter()
            .map(|(source, translation)| (*source, translation.as_str()))
            .collect();
        let bytes = write(&translations);

        for (_, translation) in &translations {
            assert!(contains(&bytes, translation), "{translation} was not written");
        }
    }

    #[test]
    fn shop_talk_is_put_back_around_the_translation() {
        let bytes = write(&[("Welcome.", r#"Say "hello"."#)]);

        assert!(
            contains(&bytes, r#"shop_talk_1 = "Say \"hello\".""#),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
    }

    /// Lines that only look like the markup above: shop script lines without a quoted translatable literal, and a tile
    /// prefix with nothing but symbols after it. Their code, then their text.
    const LOOK_ALIKES: [(i32, &str); 8] = [
        (655, r#"shop_item_1 = "Sword""#),
        (655, "shop_talk_1 = hello"),
        (655, r#"shop_talk_2 = "!!!""#),
        (655, r#"shop_talk_3 = "open\""#),
        (655, r#"shop_talk_4 = "a" + "b""#),
        (655, r#"shop_talk_5 = "unclosed"#),
        (655, "shop_talk_6"),
        (401, r"\nbt!!!"),
    ];

    /// A `CommonEvents.rvdata2` whose one event runs [`LOOK_ALIKES`].
    fn look_alikes() -> Vec<u8> {
        let mut arena = marshal_rs::Arena::builder();
        let commands: Vec<_> = LOOK_ALIKES
            .iter()
            .map(|&(code, text)| {
                let code = arena.push_fixnum(code);
                let text = arena.push_string(text.to_owned());
                let parameters = arena.push_array(&[text]).unwrap();
                let fields = [(b"@code".to_vec(), code), (b"@parameters".to_vec(), parameters)];
                arena.push_object(b"RPG::EventCommand".to_vec(), &fields).unwrap()
            })
            .collect();
        let list = arena.push_array(&commands).unwrap();
        let id = arena.push_fixnum(1);
        let fields = [(b"@id".to_vec(), id), (b"@list".to_vec(), list)];
        let event = arena.push_object(b"RPG::CommonEvent".to_vec(), &fields).unwrap();
        let nil = arena.push_nil();
        let root = arena.push_array(&[nil, event]).unwrap();
        arena.set_root(root);

        marshal_rs::dump(&arena)
    }

    #[test]
    fn lines_that_only_look_like_markup_are_neither_read_nor_rewritten() {
        let game = look_alikes();
        let extracted = Base::new(Mode::read(), EngineType::VXAce)
            .process_other("CommonEvents.rvdata2", &game, None)
            .unwrap()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(extracted.as_ref()), "");

        // Even a row naming the whole line, or the words inside it, must not rewrite script code.
        let translation: String = ["!!!", r"open\", r#"a" + "b"#, "Sword", "hello"]
            .into_iter()
            .chain(LOOK_ALIKES.iter().map(|&(_, text)| text))
            .fold(String::new(), |mut out, source| {
                use std::fmt::Write as _;
                write!(out, "\n{source}<#>BROKEN").unwrap();
                out
            });
        let written = Base::new(Mode::Write, EngineType::VXAce)
            .process_other("CommonEvents.rvdata2", &game, Some(&format!("<!>ID<#>1{translation}")))
            .unwrap()
            .unwrap();

        assert_eq!(written.as_ref(), game);
    }
}

mod xp_dialogue {
    // XP combines a Show Text command with its following text lines. The final box must also flush at the end of a list.
    // The default XP project's event lists each end in a box of two lines, `Multiline` and `Text`.

    use rvpacker_txt_rs_lib::{EngineType, FileFlags, Mode, Processor};
    use std::{fs, path::Path};

    fn processor(mode: Mode) -> Processor {
        Processor {
            mode,
            file_flags: FileFlags::Map,
            ..Default::default()
        }
    }

    #[test]
    fn the_last_message_box_of_an_event_list_is_read_and_written() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("tests/RMXP/Data");
        let workspace = manifest.join("target/xp-dialogue");
        let translation = workspace.join("translation");
        let output = workspace.join("output");
        let _ = fs::remove_dir_all(&workspace);

        processor(Mode::read())
            .process(EngineType::XP, &source, &translation, None)
            .expect("read failed");

        let maps = fs::read_to_string(translation.join("maps.txt")).unwrap();
        assert!(
            maps.contains(r"Multiline\#Text<#>"),
            "the last box was not read:\n{maps}"
        );

        fs::write(
            translation.join("maps.txt"),
            maps.replace(r"Multiline\#Text<#>", r"Multiline\#Text<#>Первая\#Вторая"),
        )
        .unwrap();

        processor(Mode::Write)
            .process(EngineType::XP, &source, &translation, Some(&output))
            .expect("write failed");

        let written = fs::read(output.join("Data/Map001.rxdata")).unwrap();
        let contains = |needle: &str| written.windows(needle.len()).any(|window| window == needle.as_bytes());

        assert!(contains("Первая") && contains("Вторая"), "the last box was not written");

        // XP keeps its strings as raw bytes, as the editor writes them: no string of the file is tagged with an encoding.
        let json = rvpacker_txt_rs_lib::json::generate_file(&written, "Map001.rxdata", None).unwrap();
        assert!(
            !json.contains(r#""__type": "str""#),
            "a string was written with an encoding tag"
        );
    }

    #[test]
    fn a_choice_stays_after_the_xp_message_it_follows() {
        use marshal_rs::{Arena, ValueId};
        use rvpacker_txt_rs_lib::core::Base;

        let mut arena = Arena::builder();
        let command = |arena: &mut Arena<'static>, code, params: &[ValueId]| {
            let code = arena.push_fixnum(code);
            let params = arena.push_array(params).unwrap();
            arena
                .push_object(
                    b"RPG::EventCommand".to_vec(),
                    &[(b"@code".to_vec(), code), (b"@parameters".to_vec(), params)],
                )
                .unwrap()
        };
        let message = arena.push_bytes(b"Pick an answer.".to_vec());
        let start = command(&mut arena, 101, &[message]);
        let option = arena.push_bytes(b"Yes.".to_vec());
        let options = arena.push_array(&[option]).unwrap();
        let choice = command(&mut arena, 102, &[options]);
        let list = arena.push_array(&[start, choice]).unwrap();
        let event_id = arena.push_fixnum(1);
        let event = arena
            .push_object(
                b"RPG::CommonEvent".to_vec(),
                &[(b"@id".to_vec(), event_id), (b"@list".to_vec(), list)],
            )
            .unwrap();
        let nil = arena.push_nil();
        let root = arena.push_array(&[nil, event]).unwrap();
        arena.set_root(root);

        let text = Base::new(Mode::read(), EngineType::XP)
            .process_other("CommonEvents.rxdata", &marshal_rs::dump(&arena), None)
            .unwrap()
            .unwrap();
        let text = std::str::from_utf8(text.as_ref()).unwrap();
        assert!(text.contains("Pick an answer.<#>\nYes.<#>"), "{text}");
    }
}

mod untranslated_marshal {
    // Writing a partial translation into a Marshal engine's file must leave every untranslated string as it was.

    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base, get_line_separator, json::generate_file};
    use std::{fs::read, path::Path};

    #[test]
    fn untranslated_event_text_survives_a_write() {
        for name in ["CommonEvents.rvdata2", "Troops.rvdata2"] {
            let content = read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/RMVXACE/Data")
                    .join(name),
            )
            .unwrap();

            let mut read_base = Base::new(Mode::read(), EngineType::VXAce);
            let text = read_base.process_other(name, &content, None).unwrap().unwrap();
            let text = String::from_utf8(text.as_ref().to_vec()).unwrap();

            // Only the first entry gets a translation.
            let separator = get_line_separator();
            let mut translated = false;
            let filled: Vec<String> = text
                .lines()
                .map(|line| {
                    if !translated
                        && line.ends_with(separator)
                        && !line.starts_with(rvpacker_txt_rs_lib::DEFAULT_COMMENT_PREFIX)
                    {
                        translated = true;
                        format!("{line}ZZZ")
                    } else {
                        line.to_owned()
                    }
                })
                .collect();
            assert!(translated);

            let mut write_base = Base::new(Mode::Write, EngineType::VXAce);
            let written = write_base
                .process_other(name, &content, Some(&filled.join("\n")))
                .unwrap()
                .unwrap();

            let before = generate_file(&content, name, None).unwrap();
            let after = generate_file(written.as_ref(), name, None).unwrap();

            let changed: Vec<_> = before.lines().zip(after.lines()).filter(|(a, b)| a != b).collect();
            assert!(!changed.is_empty());
            assert!(
                changed.iter().all(|(_, after)| after.contains("ZZZ")),
                "{name}: {changed:?}"
            );
        }
    }
}

mod malformed_commands {
    // Each malformed command is put between two valid dialogue lines on its own. The command must be skipped, and the two
    // lines around it must still be read and written, so one bad command can't cost its neighbours.

    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
    use serde_json::{Value as Json, from_slice};

    /// Commands with a wrong shape: missing or mistyped parameters, symbols only, or a choice list that isn't one.
    const MALFORMED: &[&str] = &[
        r#"{"code":401}"#,
        r#"{"code":401,"parameters":[1]}"#,
        r#"{"code":102,"parameters":"Yes"}"#,
        r#"{"code":102,"parameters":[[1,2],0]}"#,
        r#"{"code":102,"parameters":[["Yes."],"x"]}"#,
        r#"{"code":102,"parameters":[["---"],0]}"#,
        r#"{"code":102,"parameters":[[],0]}"#,
        r#"{"code":402,"parameters":"0"}"#,
        r#"{"code":101,"parameters":null}"#,
        r#"{"code":357,"parameters":["Plugin","Command"]}"#,
    ];

    /// A map with `command` after `First.` in event 1, and `Second.` in event 2. The two lines are in different events, so
    /// they can't merge into one message with each other.
    fn map_with(command: &str) -> String {
        format!(
            r#"{{"displayName":"Town","events":[null,
    {{"id":1,"name":"EV001","x":1,"y":1,"pages":[
    {{"list":[{{"code":401,"parameters":["First."]}},
    {command},
    {{"code":0,"parameters":[]}}]}}]}},
    {{"id":2,"name":"EV002","x":2,"y":2,"pages":[
    {{"list":[{{"code":401,"parameters":["Second."]}},
    {{"code":0,"parameters":[]}}]}}]}}]}}"#
        )
    }

    const MAPINFOS: &[u8] = br#"[null,{"id":1,"name":"Town","order":1,"parentId":0}]"#;

    fn read(map: &str) -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.begin_maps(MAPINFOS, None).expect("begin_maps failed");
        base.process_map("Map001.json", map.as_bytes()).expect("read failed");

        String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8")
    }

    fn write(map: &str, translation: &str) -> Json {
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.begin_maps(MAPINFOS, Some(translation)).expect("begin_maps failed");

        let data = base
            .process_map("Map001.json", map.as_bytes())
            .expect("write failed")
            .expect("the map was not written");

        from_slice(data.as_ref()).expect("not valid JSON")
    }

    #[test]
    fn a_malformed_command_does_not_cost_its_neighbours() {
        for command in MALFORMED {
            let map = map_with(command);
            let text = read(&map);

            assert!(text.contains("First.<#>"), "{command}: First. was not read:\n{text}");
            assert!(text.contains("Second.<#>"), "{command}: Second. was not read:\n{text}");

            let translated = text
                .replace("First.<#>", "First.<#>[First.]")
                .replace("Second.<#>", "Second.<#>[Second.]");
            let json = write(&map, &translated);
            let first = json["events"][1]["pages"][0]["list"].to_string();
            let second = json["events"][2]["pages"][0]["list"].to_string();

            assert!(
                first.contains(r#""[First.]""#),
                "{command}: First. was not written:\n{first}"
            );
            assert!(
                second.contains(r#""[Second.]""#),
                "{command}: Second. was not written:\n{second}"
            );
        }
    }
}

mod malformed_lists {
    // Event command lists with commands that are missing their parameters, have no code, or carry the wrong type. Each of
    // those must be skipped, and the rest of the list must still read and write.

    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
    use serde_json::{Value as Json, from_slice};

    const MAPINFOS: &str = r#"[null,{"id":1,"name":"Town","order":1,"parentId":0}]"#;

    /// Valid text around a run of commands that are malformed in one way or another.
    const MAP: &str = r#"{"displayName":"Town","events":[null,
    {"id":1,"name":"EV001","x":1,"y":1,"pages":[
    {"list":[{"code":401,"parameters":["First."]},
    {"code":401,"parameters":[""]},
    {"code":401,"parameters":["Second."]},
    {"code":102,"parameters":[]},
    {"code":102,"parameters":[["Yes.",5,"No."],0]},
    {"code":402,"parameters":[]},
    {"parameters":["No code here."]},
    {"code":320,"parameters":[]},
    {"code":0,"parameters":[]}]}]}]}"#;

    fn read() -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), None).expect("begin_maps failed");
        base.process_map("Map001.json", MAP.as_bytes()).expect("read failed");

        String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8")
    }

    fn write(translation: &str) -> Json {
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), Some(translation))
            .expect("begin_maps failed");

        let data = base
            .process_map("Map001.json", MAP.as_bytes())
            .expect("write failed")
            .expect("the map was not written");

        from_slice(data.as_ref()).expect("not valid JSON")
    }

    #[test]
    fn valid_text_around_malformed_commands_is_read() {
        let text = read();

        assert!(text.contains("First."), "{text}");
        assert!(text.contains("Second."), "{text}");
        assert!(text.contains("Yes.<#>"), "{text}");
        assert!(text.contains("No.<#>"), "{text}");
        assert!(
            !text.contains("No code here."),
            "a command without a code was read as text:\n{text}"
        );
    }

    #[test]
    fn valid_text_around_malformed_commands_is_written() {
        let text = read()
            .replace(r"First.\#\#Second.<#>", r"First.\#\#Second.<#>[First.][Second.]")
            .replace("Yes.<#>", "Yes.<#>[Yes.]")
            .replace("No.<#>", "No.<#>[No.]");

        let json = write(&text);
        let list = json["events"][1]["pages"][0]["list"].to_string();

        assert!(list.contains(r#""[First.][Second.]""#), "{list}");
        assert!(list.contains(r#""[Yes.]""#), "{list}");
        assert!(list.contains(r#""[No.]""#), "{list}");
        // The command without a code is written back as it was.
        assert!(list.contains("No code here."), "{list}");
    }

    #[test]
    fn marshal_map_handles_array_events_and_non_container_events() {
        let mut infos_arena = marshal_rs::arena::Arena::builder();
        let name = infos_arena.push_string("Town".to_owned());
        let order = infos_arena.push_fixnum(1);
        let info = infos_arena
            .push_object(
                b"RPG::MapInfo".to_vec(),
                &[(b"@name".to_vec(), name), (b"@order".to_vec(), order)],
            )
            .unwrap();
        let key = infos_arena.push_fixnum(1);
        let hash = infos_arena.push_hash(&[(key, info)], None).unwrap();
        infos_arena.set_root(hash);
        let mapinfos = marshal_rs::dump(&infos_arena);

        for make_events in [
            |arena: &mut marshal_rs::arena::Arena<'static>| arena.push_bool(false),
            |arena: &mut marshal_rs::arena::Arena<'static>| arena.push_nil(),
        ] {
            let mut map_arena = marshal_rs::arena::Arena::builder();
            let events = make_events(&mut map_arena);
            let root = map_arena
                .push_object(b"RPG::Map".to_vec(), &[(b"@events".to_vec(), events)])
                .unwrap();
            map_arena.set_root(root);
            let map_bytes = marshal_rs::dump(&map_arena);

            let mut reader = Base::new(Mode::read(), EngineType::VXAce);
            reader.begin_maps(&mapinfos, None).unwrap();
            assert!(reader.process_map("Map001.rvdata2", &map_bytes).unwrap().is_none());
            assert!(reader.finish_maps().as_ref().is_empty());
        }

        let mut map_arena = marshal_rs::arena::Arena::builder();
        let code = map_arena.push_fixnum(401);
        let line = map_arena.push_string("Array event.".to_owned());
        let params = map_arena.push_array(&[line]).unwrap();
        let cmd = map_arena
            .push_object(
                b"RPG::EventCommand".to_vec(),
                &[(b"@code".to_vec(), code), (b"@parameters".to_vec(), params)],
            )
            .unwrap();
        let list = map_arena.push_array(&[cmd]).unwrap();
        let page = map_arena
            .push_object(b"RPG::Event::Page".to_vec(), &[(b"@list".to_vec(), list)])
            .unwrap();
        let pages = map_arena.push_array(&[page]).unwrap();
        let ev_id = map_arena.push_fixnum(1);
        let event = map_arena
            .push_object(
                b"RPG::Event".to_vec(),
                &[(b"@id".to_vec(), ev_id), (b"@pages".to_vec(), pages)],
            )
            .unwrap();
        let nil = map_arena.push_nil();
        let events = map_arena.push_array(&[nil, event]).unwrap();
        let root = map_arena
            .push_object(b"RPG::Map".to_vec(), &[(b"@events".to_vec(), events)])
            .unwrap();
        map_arena.set_root(root);
        let array_map = marshal_rs::dump(&map_arena);

        let mut reader = Base::new(Mode::read(), EngineType::VXAce);
        reader.begin_maps(&mapinfos, None).unwrap();
        reader.process_map("Map001.rvdata2", &array_map).unwrap();
        let extracted = String::from_utf8(reader.finish_maps().as_ref().to_vec()).unwrap();
        assert!(extracted.contains("Array event.<#>"), "{extracted}");

        let translation = extracted.replace("Array event.<#>", "Array event.<#>Translated.");
        let mut writer = Base::new(Mode::Write, EngineType::VXAce);
        writer.begin_maps(&mapinfos, Some(&translation)).unwrap();
        let written = writer.process_map("Map001.rvdata2", &array_map).unwrap().unwrap();
        assert!(
            written
                .as_ref()
                .windows(b"Translated.".len())
                .any(|w| w == b"Translated."),
            "translated text was not written back to array-backed events"
        );
    }
}

#[test]
fn iso_2022_jp_declared_encoding_is_decoded_even_though_ascii() {
    use marshal_rs::Arena;
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    let mut arena = Arena::builder();
    let nil = arena.push_nil();
    let id1 = arena.push_fixnum(1);
    let name = arena.push_str_with_encoding_name(b"\x1b$B$\"\x1b(B".to_vec(), b"ISO-2022-JP");
    let actor = arena
        .push_object(
            b"RPG::Actor".to_vec(),
            &[(b"@id".to_vec(), id1), (b"@name".to_vec(), name)],
        )
        .unwrap();
    let arr = arena.push_array(&[nil, actor]).unwrap();
    arena.set_root(arr);
    let raw = marshal_rs::dump(&arena);

    let mut base = Base::new(Mode::read(), EngineType::VXAce);
    let out = String::from_utf8(
        base.process_other("Actors.rvdata2", &raw, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert!(out.contains("あ<#>"), "{out:?}");
}
