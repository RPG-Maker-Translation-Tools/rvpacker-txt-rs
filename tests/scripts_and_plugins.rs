mod plugins {
    // `js/plugins.js` processing: which strings are extracted, which are skipped,
    // what a malformed file is rejected for, and that a translation is written back.

    use rvpacker_txt_rs_lib::{EngineType, Error, Mode, ProcessedData, core::Base};
    use serde_json::{Value, json};

    /// A `plugins.js` whose one plugin has the given parameters.
    #[allow(clippy::needless_pass_by_value)]
    fn plugin(parameters: Value) -> String {
        format!("plugins = [{}]", json!({"name": "Demo", "parameters": parameters}))
    }

    /// The translation file a read of `content` produces.
    fn extract(content: &str) -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        let data = base
            .process_plugins(content.as_bytes(), None)
            .expect("plugins should parse")
            .expect("a read always yields a translation file");
        let bytes: &[u8] = data.as_ref();

        String::from_utf8(bytes.to_vec()).expect("translation output is UTF-8")
    }

    mod extraction {
        use super::*;

        #[test]
        fn strings_nested_in_objects_and_arrays_are_extracted() {
            for (case, input, expected) in [
                (
                    "nested",
                    json!({"list": [{"inner": "Nested line."}]}),
                    &["Nested line.<#>"][..],
                ),
                (
                    "array",
                    json!({"lines": ["First line.", "Second line."]}),
                    &["First line.<#>", "Second line.<#>"],
                ),
            ] {
                let extracted = extract(&plugin(input));
                for line in expected {
                    assert!(extracted.contains(line), "{case}: {extracted}");
                }
            }
        }

        #[test]
        fn engine_keys_are_never_extracted() {
            // `description` and `Menu Text` match the key filter, so their values are format, not text.
            let baseline = extract(&plugin(json!({})));
            let text = extract(&plugin(
                json!({"description": "Adds a menu.", "Menu Text": "Fancy Menu Entry"}),
            ));

            assert_eq!(text, baseline);
        }
    }

    mod skipped_values {
        use super::*;

        #[test]
        fn values_that_are_not_text_are_skipped() {
            let baseline = extract(&plugin(json!({})));

            for value in [
                "",
                "   ",
                "true",
                "false",
                "none",
                "time",
                "off",
                "...",
                "!!!",
                "→",
                "rgba(0, 0, 0, 0.5)",
                "this.isOpen()",
            ] {
                assert_eq!(
                    extract(&plugin(json!({"text": value}))),
                    baseline,
                    "{value:?} should not be extracted"
                );
            }
        }

        #[test]
        fn a_this_expression_without_a_call_is_text() {
            // Only `this.name()` is code; `this.label` is a word.
            let baseline = extract(&plugin(json!({})));

            let extracted = extract(&plugin(json!({"text": "this.label"})));

            assert_ne!(extracted, baseline);
            assert!(extracted.contains("this.label<#>"));
        }

        #[test]
        fn a_latin_key_keeps_a_value_the_filters_would_drop() {
            let baseline = extract(&plugin(json!({})));

            let extracted = extract(&plugin(json!({"LATIN1": "true", "LATIN2": "", "LATIN3": "   "})));

            assert_ne!(extracted, baseline);
            assert_eq!(extracted, "<!>ID<#>1\n<!>NAME<#>Demo\ntrue<#>");
        }
    }

    mod rejection {
        use super::*;

        #[test]
        fn malformed_content_is_rejected() {
            for (label, content) in [
                ("no assignment", &b"[]"[..]),
                ("not an array", b"plugins = {}"),
                ("no plugin name", b"plugins = [{\"status\":true}]"),
                ("not utf-8", b"plugins = [\xff]"),
            ] {
                let mut base = Base::new(Mode::read(), EngineType::MVMZ);

                assert!(
                    matches!(base.process_plugins(content, None), Err(Error::InvalidPlugins(_))),
                    "{label}"
                );
            }
        }

        #[test]
        fn invalid_json_is_a_parse_error() {
            let mut base = Base::new(Mode::read(), EngineType::MVMZ);

            assert!(matches!(
                base.process_plugins(b"plugins = [}", None),
                Err(Error::JsonParse(_))
            ));
        }

        #[test]
        fn writing_without_a_translation_is_rejected() {
            let mut base = Base::new(Mode::Write, EngineType::MVMZ);

            assert!(matches!(
                base.process_plugins(plugin(json!({"text": "Hello world."})).as_bytes(), None),
                Err(Error::NoTranslation)
            ));
        }

        #[test]
        fn writing_an_empty_translation_yields_nothing() {
            // No plugin has a section in an empty translation, so there is nothing to write.
            let mut base = Base::new(Mode::Write, EngineType::MVMZ);
            let result = base.process_plugins(plugin(json!({"text": "Hello world."})).as_bytes(), Some(""));

            assert!(matches!(result, Ok(None)));
        }
    }

    mod round_trip {
        use super::*;

        #[test]
        fn a_translated_plugin_string_is_written_back() {
            let source = plugin(json!({"text": "Hello world."}));
            let extracted = extract(&source);

            assert!(
                extracted.contains("Hello world.<#>"),
                "the read did not extract the plugin text in the expected form"
            );

            let translated = extracted.replace("Hello world.<#>", "Hello world.<#>Hola mundo.");
            let mut base = Base::new(Mode::Write, EngineType::MVMZ);
            let data = base
                .process_plugins(source.as_bytes(), Some(translated.as_str()))
                .expect("writing should succeed")
                .expect("a translated plugin should produce output");
            let ProcessedData::RPGMData(bytes) = data else {
                panic!("writing should produce game data");
            };
            let output = String::from_utf8(bytes).expect("plugins output is UTF-8");

            assert!(output.starts_with("plugins = "), "the original assignment is kept");
            assert!(output.contains("Hola mundo."));
            assert!(!output.contains("Hello world."));
        }
    }

    #[test]
    fn plugins_nested_too_deeply_are_rejected() {
        // Well past `MAX_NESTING` (256); raise it if that limit ever goes up.
        let depth = 1000;
        let text = format!(
            "plugins = [{{\"name\":\"Demo\",\"parameters\":{}{}}}]",
            "[".repeat(depth),
            "]".repeat(depth)
        );
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);

        assert!(matches!(
            base.process_plugins(text.as_bytes(), None),
            Err(Error::InvalidPlugins(_))
        ));
    }

    #[test]
    fn an_equals_sign_in_a_comment_above_an_unnamed_plugins_list_is_skipped() {
        let text = extract(&format!(
            "/* Version = 1 */\n{}",
            plugin(json!({"text": "Hello world."}))
        ));

        assert!(text.contains("Hello world."));
    }

    #[test]
    fn a_comment_mentioning_plugins_and_equals_before_var_plugins_is_skipped() {
        let body = format!(
            "// Generated plugins = UTF-8\n/* plugins = legacy */\nvar $plugins = [{}];",
            json!({"name": "Demo", "parameters": {"text": "Hello world."}})
        );
        assert!(extract(&body).contains("Hello world."));
    }
}

mod scripts_decode {
    // Malformed `Scripts` files are reported, not unwrapped, and text a write codepage cannot hold fails the file.

    use rvpacker_txt_rs_lib::{EngineType, Error, FileFlags, Mode, Processor, core::Base};
    use std::{
        fs::{create_dir_all, read_to_string, remove_dir_all, write},
        path::Path,
    };

    fn decode(marshal: &[u8]) -> Result<Vec<String>, Error> {
        let arena = marshal_rs::load(marshal).unwrap().into_owned();

        Base::decode_scripts(&arena, arena.root(), None).map(|scripts| scripts.contents)
    }

    #[test]
    fn a_script_entry_missing_a_part_is_invalid() {
        for (what, marshal) in [
            ("no magic number", &b"\x04\x08[\x06[\x00"[..]),
            ("no name", b"\x04\x08[\x06[\x06i\x06"),
            ("no source", b"\x04\x08[\x06[\x07i\x06\"\x06n"),
            // The magic number is a string that is not a number.
            ("a non-numeric magic number", b"\x04\x08[\x06[\x08\"\x06x\"\x06n\"\x06s"),
            // The source is 7 bytes of text, not zlib data.
            (
                "a source that is not zlib",
                b"\x04\x08[\x06[\x08i\x06\"\x06n\"\x0cgarbage",
            ),
        ] {
            assert!(matches!(decode(marshal), Err(Error::InvalidScripts(_))), "{what}");
        }
    }

    /// A translation a write codepage cannot represent names the file it was meant for.
    #[test]
    fn unmappable_text_names_its_file() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scripts_decode");
        let _ = remove_dir_all(&root);
        let translation = root.join("translation");
        create_dir_all(&translation).unwrap();

        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RMVXACE/Data");
        let mut reader = Processor {
            file_flags: FileFlags::Actors,
            ..Default::default()
        };
        reader.process(EngineType::VXAce, &source, &translation, None).unwrap();

        let actors = translation.join("actors.txt");
        write(
            &actors,
            read_to_string(&actors).unwrap().replace("\nEric<#>", "\nEric<#>😀"),
        )
        .unwrap();

        let mut writer = Processor {
            mode: Mode::Write,
            file_flags: FileFlags::Actors,
            write_encoding: Some(encoding_rs::SHIFT_JIS),
            ..Default::default()
        };
        let result = writer.process(EngineType::VXAce, &source, &translation, Some(&root.join("output")));

        assert!(
            matches!(&result, Err(Error::UnmappableText { file, .. }) if file == "Actors.rvdata2"),
            "{result:?}"
        );
    }

    #[test]
    fn vx_ace_utf8_scripts_honor_declared_encoding_over_read_encoding() {
        let scripts = rvpacker_txt_rs_lib::types::Scripts::new(
            vec![1],
            vec!["# ▼ メニュー\nputs 'こんにちは'".to_owned()],
            vec!["▼ Main".to_owned()],
        );
        let bytes = marshal_rs::dump(&Base::encode_scripts(&scripts));
        let arena = marshal_rs::load(&bytes).unwrap().into_owned();

        let decoded = Base::decode_scripts(&arena, arena.root(), Some(encoding_rs::SHIFT_JIS)).unwrap();
        assert_eq!(decoded.names, ["▼ Main"]);
        assert_eq!(decoded.contents, ["# ▼ メニュー\nputs 'こんにちは'"]);
    }

    #[test]
    fn vx_ace_legacy_tagged_script_body_honors_declared_encoding() {
        let scripts_bytes = std::fs::read("tests/RMVXACE/Data/Scripts.rvdata2").unwrap();
        let mut reader = Base::new(Mode::read(), EngineType::VXAce);
        let read_data = reader.process_scripts(&scripts_bytes, None).unwrap().unwrap();
        let read_text = std::str::from_utf8(read_data.as_ref()).unwrap();

        let mut modified = String::new();
        let mut replaced = false;
        for line in read_text.lines() {
            if !replaced && let Some(src) = line.strip_suffix("<#>") {
                modified.push_str(src);
                modified.push_str("<#>Привет\n");
                replaced = true;
            } else {
                modified.push_str(line);
                modified.push('\n');
            }
        }
        assert!(replaced);

        let mut writer = Base::new(Mode::Write, EngineType::VXAce);
        writer.set_write_encoding(Some(encoding_rs::WINDOWS_1251)).unwrap();
        let written = writer
            .process_scripts(&scripts_bytes, Some(&modified))
            .unwrap()
            .unwrap();

        let mut decoded_reader = Base::new(Mode::read(), EngineType::VXAce);
        let decoded = decoded_reader.process_scripts(written.as_ref(), None).unwrap().unwrap();
        let decoded_text = std::str::from_utf8(decoded.as_ref()).unwrap();
        assert!(decoded_text.contains("Привет"), "{decoded_text}");
    }
}

mod scripts_plugins_system {
    // Scripts and plugins have no ids of their own, so their translations follow their names. A translated string goes back
    // into Ruby code as a valid literal, and a plugin file keeps its layout. The game title is translated like any line.

    use marshal_rs::dump;
    use rvpacker_txt_rs_lib::{EngineType, Mode, ProcessedData, core::Base, types::Scripts};

    fn scripts_file(scripts: &[(&str, &str)]) -> Vec<u8> {
        let numbers = (0..scripts.len() as i32).collect();
        let contents = scripts.iter().map(|(_, code)| (*code).to_owned()).collect();
        let names = scripts.iter().map(|(name, _)| (*name).to_owned()).collect();

        dump(&Base::encode_scripts(&Scripts::new(numbers, contents, names)))
    }

    fn codes(data: &ProcessedData) -> Vec<String> {
        let bytes: &[u8] = data.as_ref();
        let arena = marshal_rs::load(bytes).unwrap().into_owned();

        Base::decode_scripts(&arena, arena.root(), None).unwrap().contents
    }

    fn text(data: &ProcessedData) -> String {
        let bytes: &[u8] = data.as_ref();

        String::from_utf8(bytes.to_vec()).unwrap()
    }

    fn read(engine: EngineType, content: &[u8], plugins: bool) -> String {
        let mut base = Base::new(Mode::read(), engine);
        let data = if plugins {
            base.process_plugins(content, None)
        } else {
            base.process_scripts(content, None)
        };

        text(&data.unwrap().unwrap())
    }

    mod scripts {
        use super::*;

        fn write(content: &[u8], translation: &str) -> Vec<String> {
            let data = Base::new(Mode::Write, EngineType::VXAce)
                .process_scripts(content, Some(translation))
                .unwrap()
                .unwrap();

            codes(&data)
        }

        #[test]
        fn a_quote_in_a_translation_is_escaped() {
            let content = scripts_file(&[("Main", "x = 'Gold'\ny = \"Gold\"\n")]);
            let translation = read(EngineType::VXAce, &content, false).replace("Gold<#>", "Gold<#>It's \"gold\"");

            assert_eq!(
                write(&content, &translation),
                [r#"x = 'It\'s "gold"'"#.to_owned() + "\n" + r#"y = "It's \"gold\"""# + "\n"]
            );
        }

        #[test]
        fn an_escaped_quote_in_a_translation_is_left_alone() {
            let content = scripts_file(&[("Main", "x = 'Gold'\n")]);
            let translation = read(EngineType::VXAce, &content, false).replace("Gold<#>", r"Gold<#>It\'s gold");

            assert_eq!(write(&content, &translation), [r"x = 'It\'s gold'".to_owned() + "\n"]);
        }

        /// Escaped quotes, a string running over lines that look like comments, and quoted text inside real comments.
        const AWKWARD: &str = r#"=begin
puts "in a block comment"
=end
# "in a line comment"
greeting = "say \"hi\""
notes = "first # no comment
=begin
last"
name = 'plain' # "after code"
"#;

        #[test]
        fn only_whole_string_literals_are_read_and_replaced() {
            let content = scripts_file(&[("Main", AWKWARD)]);

            assert_eq!(
                read(EngineType::VXAce, &content, false),
                "<!>ID<#>1\n<!>NAME<#>Main\nsay \\\"hi\\\"<#>\nfirst # no comment\\#=begin\\#last<#>\nplain<#>"
            );

            let translation = "<!>ID<#>1\n<!>NAME<#>Main\nsay \\\"hi\\\"<#>say \"bye\"\nfirst # no \
                               comment\\#=begin\\#last<#>one\\#two";

            assert_eq!(
                write(&content, translation),
                [AWKWARD
                    .replace(r#"say \"hi\""#, r#"say \"bye\""#)
                    .replace("first # no comment\n=begin\nlast", "one\ntwo")]
            );
        }

        #[test]
        fn a_script_with_nothing_translated_keeps_its_compressed_bytes() {
            // Stored, not deflated, so that recompressing it would change the bytes.
            let compressed = |code: &str| {
                let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::none());
                std::io::Write::write_all(&mut encoder, code.as_bytes()).unwrap();
                encoder.finish().unwrap()
            };
            let mut arena = marshal_rs::Arena::builder();
            let entries: Vec<_> = [("Main", "x = 'Gold'"), ("Other", "y = 'Silver'")]
                .into_iter()
                .map(|(name, code)| {
                    let number = arena.push_fixnum(1);
                    let name = arena.push_string(name.to_owned());
                    let code = arena.push_bytes(compressed(code));
                    arena.push_array(&[number, name, code]).unwrap()
                })
                .collect();
            let root = arena.push_array(&entries).unwrap();
            arena.set_root(root);
            let content = dump(&arena);

            let translation = read(EngineType::VXAce, &content, false)
                .replace("Gold<#>", "Gold<#>Or")
                // A section whose translated row matches nothing in its script.
                .replace("Silver<#>", "Gone<#>Parti");
            let written = Base::new(Mode::Write, EngineType::VXAce)
                .process_scripts(&content, Some(&translation))
                .unwrap()
                .unwrap();
            let written = marshal_rs::load(written.as_ref()).unwrap();
            let stored = marshal_rs::value::ValueRef::new(&written, written.root())
                .at(1)
                .and_then(|entry| entry.at(2))
                .and_then(|code| code.as_bytes().map(<[u8]>::to_vec))
                .unwrap();

            assert_eq!(stored, compressed("y = 'Silver'"));
        }

        #[test]
        fn nothing_to_process_yields_no_file() {
            let content = scripts_file(&[("Main", "x = 'Gold'\n")]);
            let untranslated = Base::new(Mode::Write, EngineType::VXAce)
                .process_scripts(&content, Some(""))
                .unwrap();
            assert!(untranslated.is_none());

            let empty = Base::new(Mode::read(), EngineType::VXAce)
                .process_scripts(&scripts_file(&[]), None)
                .unwrap();
            assert!(empty.is_none());
        }

        #[test]
        fn a_script_inserted_into_the_game_does_not_shift_the_translations() {
            let before = scripts_file(&[("Alpha", "a = 'First'\n"), ("Beta", "b = 'Second'\n")]);
            let translation = read(EngineType::VXAce, &before, false)
                .replace("First<#>", "First<#>Первый")
                .replace("Second<#>", "Second<#>Второй");

            let after = scripts_file(&[
                ("Alpha", "a = 'First'\n"),
                ("Inserted", "i = 'Fresh'\n"),
                ("Beta", "b = 'Second'\n"),
            ]);

            assert_eq!(
                write(&after, &translation),
                ["a = 'Первый'\n", "i = 'Fresh'\n", "b = 'Второй'\n"]
            );
        }
    }

    mod plugins {
        use super::*;

        const GAME: &str = r#"// Generated by RPG Maker.
    // Do not edit this file directly = please.
    var $plugins =
    [
    {"name":"Alpha","status":true,"description":"","parameters":{"text":"First"}},
    {"name":"Beta","status":true,"description":"","parameters":{"text":"Second"}}
    ];
    "#;

        const GAME_WITH_ONE_INSERTED: &str = r#"// Generated by RPG Maker.
    // Do not edit this file directly = please.
    var $plugins =
    [
    {"name":"Alpha","status":true,"description":"","parameters":{"text":"First"}},
    {"name":"Inserted","status":true,"description":"","parameters":{"text":"Fresh"}},
    {"name":"Beta","status":true,"description":"","parameters":{"text":"Second"}}
    ];
    "#;
        #[test]
        fn a_plugin_inserted_into_the_game_does_not_shift_the_translations() {
            let translation = read(EngineType::MVMZ, GAME.as_bytes(), true)
                .replace("First<#>", "First<#>Первый")
                .replace("Second<#>", "Second<#>Второй");

            let data = Base::new(Mode::Write, EngineType::MVMZ)
                .process_plugins(GAME_WITH_ONE_INSERTED.as_bytes(), Some(&translation))
                .unwrap()
                .unwrap();

            assert_eq!(
                text(&data),
                GAME_WITH_ONE_INSERTED
                    .replace("First", "Первый")
                    .replace("Second", "Второй")
            );
        }
    }

    mod system {
        use super::*;

        const SYSTEM: &str = r#"{"gameTitle":"Foo"}"#;

        #[test]
        fn an_empty_title_is_neither_read_nor_written() {
            let empty = r#"{"gameTitle":"","currencyUnit":"G"}"#;
            let extracted = Base::new(Mode::read(), EngineType::MVMZ)
                .process_system(empty.as_bytes(), None)
                .unwrap()
                .unwrap();
            assert_eq!(text(&extracted), "<!>ID<#>7\n<!>NAME<#>Currency Unit\nG<#>");

            // Neither an empty title nor one without a translated line changes on write.
            for (game, translation) in [(empty, "<!>ID<#>8\nx<#>y"), (SYSTEM, "<!>ID<#>8\nother<#>y")] {
                let written = Base::new(Mode::Write, EngineType::MVMZ)
                    .process_system(game.as_bytes(), Some(translation))
                    .unwrap()
                    .unwrap();

                assert_eq!(text(&written), game);
            }
        }
    }

    #[test]
    fn unnamed_scripts_write_literal_trailing_backslashes() {
        let scripts = scripts_file(&[("", "name = 'Gold'\n")]);
        let translation = "<!>ID<#>1\nGold<#>Folder\\";

        let output = Base::new(Mode::Write, EngineType::VXAce)
            .process_scripts(&scripts, Some(translation))
            .unwrap()
            .unwrap();
        assert_eq!(codes(&output), [r"name = 'Folder\\'".to_owned() + "\n"]);
    }

    #[test]
    fn plugin_write_keeps_each_section_and_uses_the_last_duplicate_key() {
        use rvpacker_txt_rs_lib::DuplicateMode;

        let game = br#"var $plugins = [
            {"name":"One","parameters":{"Message":"Ignored","Message":"Shared text"}},
            {"name":"Two","parameters":{"Message":"Shared text"}}
        ];"#;
        let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
        reader.duplicate_mode = DuplicateMode::Remove;
        let extracted = text(&reader.process_plugins(game, None).unwrap().unwrap());
        assert!(!extracted.contains("Ignored<#>"));
        assert_eq!(extracted.matches("Shared text<#>").count(), 2);
        let translation = "<!>ID<#>1\n<!>NAME<#>One\nShared text<#>First \
                           translation\n<!>ID<#>2\n<!>NAME<#>Two\nShared text<#>Second translation";
        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.duplicate_mode = DuplicateMode::Remove;
        let output = text(&writer.process_plugins(game, Some(translation)).unwrap().unwrap());
        let data: serde_json::Value =
            serde_json::from_str(output.split_once('=').unwrap().1.trim_end_matches(';')).unwrap();
        assert_eq!(data[0]["parameters"]["Message"], "First translation");
        assert_eq!(data[1]["parameters"]["Message"], "Second translation");
        assert!(output.contains(r#""Message":"Ignored""#));
    }

    #[test]
    fn purge_on_empty_plugins_and_scripts_still_returns_output() {
        let purged_plugins = Base::new(Mode::Purge, EngineType::MVMZ)
            .process_plugins(b"var $plugins = [];", Some("<!>ID<#>1\nOld<#>Keep"))
            .unwrap()
            .expect("purge on empty plugins must still return output");
        assert_eq!(text(&purged_plugins), "<!>ID<#>1\nOld<#>Keep");

        let purged_scripts = Base::new(Mode::Purge, EngineType::VXAce)
            .process_scripts(&scripts_file(&[]), Some("<!>ID<#>1\nOld<#>Keep"))
            .unwrap()
            .expect("purge on empty scripts must still return output");
        assert_eq!(text(&purged_scripts), "<!>ID<#>1\nOld<#>Keep");
    }

    #[test]
    fn append_with_skip_obsolete_on_empty_plugins_and_scripts_returns_output() {
        let mut plugins_base = Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::MVMZ,
        );
        plugins_base.flags = rvpacker_txt_rs_lib::BaseFlags::SkipObsolete;
        let plugins_out = plugins_base
            .process_plugins(b"var $plugins = [];", Some("<!>ID<#>1\nOld<#>Keep"))
            .unwrap()
            .expect("append+SkipObsolete on empty plugins must return output");
        assert_eq!(text(&plugins_out), "");

        let mut scripts_base = Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::VXAce,
        );
        scripts_base.flags = rvpacker_txt_rs_lib::BaseFlags::SkipObsolete;
        let scripts_out = scripts_base
            .process_scripts(&scripts_file(&[]), Some("<!>ID<#>1\nOld<#>Keep"))
            .unwrap()
            .expect("append+SkipObsolete on empty scripts must return output");
        assert_eq!(text(&scripts_out), "");
    }

    #[test]
    fn scripts_filter_drops_engine_patterns_and_keeps_plain_text() {
        let content = scripts_file(&[(
            "Main",
            concat!(
                "a = \"foo @window bar\"\n",
                "b = 'foo \\$game bar'\n",
                "c = '\\\\e foo'\n",
                "d = \"ALPHAC test\"\n",
                "e = \"Keep me\"\n",
            ),
        )]);

        let extracted = read(EngineType::VXAce, &content, false);
        assert_eq!(extracted, "<!>ID<#>1\n<!>NAME<#>Main\nKeep me<#>");
    }
}

#[test]
fn a_comment_after_the_plugins_array_is_left_alone() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    let js = "var $plugins =\n[{\"name\":\"A\",\"status\":true,\"parameters\":{\"Intro\":\"Hello world\"}}];\n// end \
              [of] file\n";

    let read = Base::new(Mode::read(), EngineType::MVMZ)
        .process_plugins(js.as_bytes(), None)
        .unwrap()
        .unwrap();
    let text = String::from_utf8(read.as_ref().to_vec()).unwrap();
    let translation = text.replace("Hello world<#>", "Hello world<#>Hi");

    let written = Base::new(Mode::Write, EngineType::MVMZ)
        .process_plugins(js.as_bytes(), Some(&translation))
        .unwrap()
        .unwrap();
    let written = String::from_utf8(written.as_ref().to_vec()).unwrap();
    assert!(written.contains("\"Intro\":\"Hi\""), "{written}");
    assert!(written.ends_with("];\n// end [of] file\n"), "{written}");
}

#[test]
fn bom_right_before_plugins_declaration_still_processes() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    let js = "\u{feff}plugins = \
              [{\"name\":\"A\",\"status\":true,\"description\":\"\",\"parameters\":{\"Intro\":\"Hello world\"}}];";
    let read = Base::new(Mode::read(), EngineType::MVMZ)
        .process_plugins(js.as_bytes(), None)
        .unwrap()
        .unwrap();
    let text = String::from_utf8(read.as_ref().to_vec()).unwrap();
    assert!(text.contains("Hello world<#>"), "{text}");

    let translation = text.replace("Hello world<#>", "Hello world<#>Salut");
    let written = Base::new(Mode::Write, EngineType::MVMZ)
        .process_plugins(js.as_bytes(), Some(&translation))
        .unwrap()
        .unwrap();
    let written = String::from_utf8(written.as_ref().to_vec()).unwrap();
    assert!(written.starts_with('\u{feff}'), "{written}");
    assert!(written.contains("\"Intro\":\"Salut\""), "{written}");
}

#[test]
fn plugins_declaration_after_string_containing_comment_tokens_parses() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    for js in [
        r#"var note="https://example.com";var $plugins=[{"name":"A","status":true,"description":"","parameters":{"Intro":"Hello"}}];"#,
        "var note=\"/*\";\nvar $plugins=[{\"name\":\"A\",\"status\":true,\"description\":\"\",\"parameters\":{\"Intro\":\"Hello\"}}];",
    ] {
        let read = Base::new(Mode::read(), EngineType::MVMZ)
            .process_plugins(js.as_bytes(), None)
            .unwrap()
            .unwrap();
        let text = String::from_utf8(read.as_ref().to_vec()).unwrap();
        assert!(text.contains("Hello<#>"), "{js} -> {text}");
    }
}

#[test]
fn ruby_doc_comments_require_column_zero_and_boundary() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base, types::Scripts};

    let code = "=begin\n  =end\n=endfoo\nputs \"still inside comment\"\n=end\n  =begin\nputs \"real code\"\n";
    let scripts = Scripts::new(vec![1], vec![code.to_owned()], vec!["Main".to_owned()]);
    let bytes = marshal_rs::dump(&Base::encode_scripts(&scripts));
    let out = Base::new(Mode::read(), EngineType::VXAce)
        .process_scripts(&bytes, None)
        .unwrap()
        .unwrap();
    let text = String::from_utf8(out.as_ref().to_vec()).unwrap();
    assert!(!text.contains("still inside comment"), "{text}");
    assert!(text.contains("real code<#>"), "{text}");
}

#[test]
fn decode_scripts_enforces_256_mib_decompression_cap() {
    use rvpacker_txt_rs_lib::{EngineType, Error, Mode, core::Base};
    use std::io::Write;

    // 8 entries * 32 MiB + 1 byte = 256 MiB + 1 byte.
    // All-zero chunks compress down to ~32 KiB each and run quickly even in debug.
    let mut enc32 = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let zeros = vec![0u8; 32 * 1024 * 1024];
    enc32.write_all(&zeros).unwrap();
    let chunk32 = enc32.finish().unwrap();

    let mut enc1 = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    enc1.write_all(b"x").unwrap();
    let chunk1 = enc1.finish().unwrap();

    let write_len = |out: &mut Vec<u8>, n: usize| {
        if n == 0 {
            out.push(0);
        } else if n < 123 {
            out.push((n + 5) as u8);
        } else if n < 256 {
            out.push(1);
            out.push(n as u8);
        } else if n < 65536 {
            out.push(2);
            out.extend_from_slice(&(n as u16).to_le_bytes());
        } else {
            out.push(3);
            let b = (n as u32).to_le_bytes();
            out.extend_from_slice(&b[..3]);
        }
    };

    let mut raw = vec![0x04, 0x08, b'['];
    write_len(&mut raw, 9);
    for idx in 0..9_u8 {
        raw.extend_from_slice(&[b'[', 8, b'i', idx + 5, b'"', 6, b'a', b'"']);
        let body = if idx < 8 { &chunk32 } else { &chunk1 };
        write_len(&mut raw, body.len());
        raw.extend_from_slice(body);
    }

    let Err(err) = Base::new(Mode::read(), EngineType::VXAce).process_scripts(&raw, None) else {
        panic!("expected zlib bomb cap to trigger");
    };
    assert!(
        matches!(err, Error::InvalidScripts("the sources are larger than 256 MiB")),
        "{err:?}"
    );
}

#[test]
fn vx_ace_scripts_keep_legacy_encoding_for_valid_utf8_bytes() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, Scripts, core::Base};

    let content = marshal_rs::dump(&Base::encode_scripts(&Scripts::new(
        vec![1],
        vec!["msg = \"Hello world\"\n".to_owned()],
        vec!["Main".to_owned()],
    )));
    let mut reader = Base::new(Mode::read(), EngineType::VXAce);
    let read = String::from_utf8(
        reader
            .process_scripts(&content, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    // "Рђ" in Windows-1251 is `0xD0 0x90`, which happens to be valid UTF-8 for "А".
    let translation = read.replace("Hello world<#>", "Hello world<#>Рђ");

    let mut writer = Base::new(Mode::Write, EngineType::VXAce);
    writer.set_write_encoding(Some(encoding_rs::WINDOWS_1251)).unwrap();
    let written = writer.process_scripts(&content, Some(&translation)).unwrap().unwrap();
    let arena = marshal_rs::load(written.as_ref()).unwrap().into_owned();
    let decoded = Base::decode_scripts(&arena, arena.root(), Some(encoding_rs::WINDOWS_1251)).unwrap();
    assert_eq!(decoded.contents[0], "msg = \"Рђ\"\n");
}

#[test]
fn plugins_skips_comments_containing_equals_and_closing_bracket() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    let with_eq = br#"var $plugins /* a = b */ = [{"name":"Demo","status":true,"parameters":{"Text":"Hi"}}];"#;
    let with_bracket = br#"var $plugins = /* ] */ [{"name":"Demo","status":true,"parameters":{"Text":"Hi"}}];"#;

    for source in [with_eq.as_slice(), with_bracket.as_slice()] {
        let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
        let read = String::from_utf8(reader.process_plugins(source, None).unwrap().unwrap().as_ref().to_vec()).unwrap();
        assert!(read.contains("Hi<#>"), "{read}");

        let tr = read.replace("Hi<#>", "Hi<#>Hola");
        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        let written = String::from_utf8(
            writer
                .process_plugins(source, Some(&tr))
                .unwrap()
                .unwrap()
                .as_ref()
                .to_vec(),
        )
        .unwrap();
        assert!(written.contains("Hola"), "{written}");
        assert!(
            written.contains("/* a = b */") || written.contains("/* ] */"),
            "comment was lost: {written}"
        );
    }
}

#[test]
fn vx_ace_unicode_script_name_round_trips_with_legacy_write_encoding() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, Scripts, core::Base};

    let content = marshal_rs::dump(&Base::encode_scripts(&Scripts::new(
        vec![1],
        vec!["msg = \"Hello world\"\n".to_owned()],
        vec!["▼ Main".to_owned()],
    )));
    let mut reader = Base::new(Mode::read(), EngineType::VXAce);
    let read = String::from_utf8(
        reader
            .process_scripts(&content, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    let translation = read.replace("Hello world<#>", "Hello world<#>Рђ");

    let mut writer = Base::new(Mode::Write, EngineType::VXAce);
    writer.set_write_encoding(Some(encoding_rs::WINDOWS_1251)).unwrap();
    let written = writer.process_scripts(&content, Some(&translation)).unwrap().unwrap();
    let arena = marshal_rs::load(written.as_ref()).unwrap().into_owned();
    let decoded = Base::decode_scripts(&arena, arena.root(), Some(encoding_rs::WINDOWS_1251)).unwrap();
    assert_eq!(decoded.names[0], "▼ Main");
    assert_eq!(decoded.contents[0], "msg = \"Рђ\"\n");
}

#[test]
fn plugins_invalid_utf8_reports_utf8_error() {
    use rvpacker_txt_rs_lib::{EngineType, Error, Mode, core::Base};

    let mut base = Base::new(Mode::read(), EngineType::MVMZ);
    let Err(err) = base.process_plugins(b"\xff\xfe", None) else {
        panic!("expected InvalidPlugins error");
    };
    assert!(
        matches!(err, Error::InvalidPlugins("file is not valid UTF-8")),
        "{err:?}"
    );
}

#[test]
fn plugins_handles_brackets_in_strings_and_trailing_comment() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    let source = br#"var $plugins = [{"name":"Demo","status":true,"parameters":{"Text":"a]b}c"}}]; // [trailing]"#;
    let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
    let read = String::from_utf8(reader.process_plugins(source, None).unwrap().unwrap().as_ref().to_vec()).unwrap();
    assert!(read.contains("a]b}c<#>"), "{read}");

    let tr = read.replace("a]b}c<#>", "a]b}c<#>x]y}z");
    let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
    let written = String::from_utf8(
        writer
            .process_plugins(source, Some(&tr))
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert!(written.contains("x]y}z"), "{written}");
    assert!(written.ends_with("; // [trailing]"), "{written}");
}

#[test]
fn empty_script_does_not_steal_same_named_script_section() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base, types::Scripts};

    let scripts = Scripts::new(
        vec![1, 2],
        vec!["# comment only\n".to_owned(), "msg = \"Hello world\"\n".to_owned()],
        vec!["Main".to_owned(), "Main".to_owned()],
    );
    let content = marshal_rs::dump(&Base::encode_scripts(&scripts));

    let mut reader = Base::new(Mode::read(), EngineType::VXAce);
    let initial = String::from_utf8(
        reader
            .process_scripts(&content, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    let translated = initial.replace("Hello world<#>", "Hello world<#>Bonjour<#>Hola");

    let mut appender = Base::new(
        Mode::Read {
            append: true,
            force: true,
        },
        EngineType::VXAce,
    );
    let after_append = String::from_utf8(
        appender
            .process_scripts(&content, Some(&translated))
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(after_append, translated);

    let mut writer = Base::new(Mode::Write, EngineType::VXAce);
    let written = writer.process_scripts(&content, Some(&translated)).unwrap().unwrap();
    let arena = marshal_rs::load(written.as_ref()).unwrap().into_owned();
    let decoded = Base::decode_scripts(&arena, arena.root(), None).unwrap();
    assert_eq!(decoded.contents[1], "msg = \"Hola\"\n");
}
