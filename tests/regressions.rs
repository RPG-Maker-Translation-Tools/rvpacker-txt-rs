mod audit_fixes {
    // Regressions for ways a run could lose or fail to apply a user's translations.

    use rvpacker_txt_rs_lib::{
        BaseFlags, DuplicateMode, EngineType, Error, FileFlags, Mode, ProcessedData, Processor, core::Base,
        parse_ignore,
    };
    use serde_json::{Value, json};
    use std::{
        fs::{create_dir_all, read_to_string, remove_dir_all, write},
        path::{Path, PathBuf},
    };

    const APPEND: Mode = Mode::Read {
        append: true,
        force: false,
    };
    const INFOS: &[u8] = br#"[null,{"id":1,"name":"Town","order":1}]"#;

    #[allow(clippy::needless_pass_by_value)]
    fn text(data: ProcessedData) -> String {
        String::from_utf8(data.as_ref().to_vec()).unwrap()
    }

    fn workspace(tag: &str) -> PathBuf {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/audit-fixes")
            .join(tag);

        let _ = remove_dir_all(&path);
        create_dir_all(&path).unwrap();
        path
    }

    fn map(lines: &[&str]) -> Vec<u8> {
        let list: Vec<Value> = lines
            .iter()
            .map(|line| json!({"code": 401, "parameters": [line]}))
            .collect();
        json!({"events": [null, {"id": 1, "name": "Guard", "x": 0, "y": 0, "pages": [{"list": list}]}]})
            .to_string()
            .into_bytes()
    }

    fn run_map(mode: Mode, map_events: bool, game: &[u8], translation: Option<&str>) -> String {
        let mut base = Base::new(mode, EngineType::MVMZ);
        base.map_events = map_events;
        base.begin_maps(INFOS, translation).unwrap();
        base.process_map("Map001.json", game).unwrap();
        text(base.finish_maps())
    }

    #[test]
    fn a_dialogue_translated_before_blank_lines_were_kept_keeps_its_row() {
        let game = map(&["Hello", "", "World"]);
        let read = run_map(Mode::read(), false, &game, None);
        assert!(read.contains(r"Hello\#\#World<#>"), "{read}");

        // The row an earlier version made, filled in.
        let old = read.replace(r"Hello\#\#World<#>", r"Hello\#World<#>Bonjour");

        for flags in [BaseFlags::empty(), BaseFlags::SkipObsolete] {
            let mut base = Base::new(APPEND, EngineType::MVMZ);
            base.flags = flags;
            base.begin_maps(INFOS, Some(&old)).unwrap();
            base.process_map("Map001.json", &game).unwrap();
            assert_eq!(text(base.finish_maps()), old, "{flags:?}");
        }

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(INFOS, Some(&old)).unwrap();
        let output = writer.process_map("Map001.json", &game).unwrap().unwrap();
        let data: Value = serde_json::from_slice(output.as_ref()).unwrap();
        assert_eq!(data["events"][1]["pages"][0]["list"][0]["parameters"][0], "Bonjour");
    }

    #[test]
    fn an_empty_duplicate_never_replaces_a_translation() {
        let game = br#"[null,{"id":1,"name":"Potion"},{"id":2,"name":"Potion"}]"#;
        let translation = "<!>ID<#>1\nPotion<#>Elixir\n<!>ID<#>2\nPotion<#>";
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Remove;
        let appended = text(
            base.process_other("Items.json", game, Some(translation))
                .unwrap()
                .unwrap(),
        );
        assert!(appended.contains("Potion<#>Elixir"), "{appended}");
    }

    #[test]
    fn appending_without_map_events_keeps_a_file_made_with_them() {
        let game = map(&["Hello"]);
        let filled = run_map(Mode::read(), true, &game, None).replace("Hello<#>", "Hello<#>Salut");
        assert_eq!(run_map(APPEND, false, &game, Some(&filled)), filled);
    }

    #[test]
    fn event_headers_do_not_pile_up_across_appends() {
        let first = run_map(Mode::read(), true, &map(&["Old", "Kept"]), None).replace("<#>\\#", "<#>");
        let mut translation = first.replace("Old\\#Kept<#>", "Old\\#Kept<#>Done");
        let game = map(&["New"]);

        translation = run_map(APPEND, true, &game, Some(&translation));
        for _ in 0..3 {
            let next = run_map(APPEND, true, &game, Some(&translation));
            assert_eq!(next, translation);
            translation = next;
        }
    }

    #[test]
    fn a_blank_line_does_not_erase_the_comments_above_the_first_entry() {
        let game =
            br#"{"displayName":"Town","events":[null,{"id":1,"pages":[{"list":[{"code":401,"parameters":["a"]}]}]}]}"#;
        let translation = "<!>ID<#>1\n<!>IN-GAME DISPLAYED NAME: Town<#>Ville\n\na<#>A";
        let appended = run_map(APPEND, false, game, Some(translation));
        assert!(appended.contains("Town<#>Ville"), "{appended}");
    }

    #[test]
    fn a_byte_order_mark_keeps_the_first_ignore_section() {
        let ignore = parse_ignore("\u{feff}<!>Ignore Entry<#>Items: 1\nTorch", DuplicateMode::Allow, true);
        assert!(ignore.values().next().is_some_and(|entry| entry.contains("Torch")));
    }

    #[test]
    fn a_failed_read_does_not_fail_the_next_file() {
        let mut base = Base::new(Mode::read(), EngineType::VXAce);
        assert!(base.process_other("Items.rvdata2", b"not marshal", None).is_err());
        base.engine_type = EngineType::MVMZ;
        base.process_other("Items.json", br#"[null,{"id":1,"name":"Potion"}]"#, None)
            .unwrap();
    }

    #[test]
    fn mz_speaker_names_are_read_and_written() {
        let game = br#"[null,{"id":1,"name":"","list":[{"code":101,"parameters":["",0,0,2,"Harold"]},{"code":401,"parameters":["Hi"]}]}]"#;
        let read = text(
            Base::new(Mode::read(), EngineType::MVMZ)
                .process_other("CommonEvents.json", game, None)
                .unwrap()
                .unwrap(),
        );
        assert!(read.contains("Harold<#>\nHi<#>"), "{read}");

        let filled = read.replace("Harold<#>", "Harold<#>Harald");
        let written = Base::new(Mode::Write, EngineType::MVMZ)
            .process_other("CommonEvents.json", game, Some(&filled))
            .unwrap()
            .unwrap();
        assert!(text(written).contains(r#""Harald""#));
    }

    #[test]
    fn a_failed_purge_records_what_it_already_removed() {
        let root = workspace("failed-purge");
        let (data, translation) = (root.join("data"), root.join("text"));
        create_dir_all(&data).unwrap();
        create_dir_all(&translation).unwrap();
        write(data.join("Items.json"), br#"[null,{"id":1,"name":"Potion"}]"#).unwrap();
        write(data.join("System.json"), "broken").unwrap();
        write(translation.join("items.txt"), "<!>ID<#>1\nPotion<#>").unwrap();
        write(translation.join("system.txt"), "<!>ID<#>x").unwrap();

        let mut processor = Processor {
            mode: Mode::Purge,
            file_flags: FileFlags::Items | FileFlags::System,
            flags: BaseFlags::CreateIgnore,
            ..Default::default()
        };
        assert!(processor.process(EngineType::MVMZ, &data, &translation, None).is_err());
        assert!(
            read_to_string(translation.join(".rvpacker-ignore"))
                .unwrap()
                .contains("Potion")
        );
    }

    #[test]
    fn a_malformed_translation_file_is_named() {
        let root = workspace("named-error");
        write(root.join("Items.json"), br"[null]").unwrap();
        write(root.join("items.txt"), "<!>ID<#>x").unwrap();

        let result = Processor {
            file_flags: FileFlags::Items,
            ..Processor::new(APPEND)
        }
        .process(EngineType::MVMZ, &root, &root, None);

        assert!(
            matches!(&result, Err(Error::InFile { file, source }) if file == "items.txt"
                && matches!(**source, Error::InvalidTranslation(1))),
            "{result:?}"
        );
    }

    #[test]
    fn script_exports_keep_every_script_despite_a_byte_order_mark_or_another_name() {
        use rvpacker_txt_rs_lib::json::{generate_file, write as write_json};

        let root = workspace("script-bom");
        let (ruby, output) = (root.join("ruby"), root.join("out"));
        create_dir_all(&ruby).unwrap();
        write(
            ruby.join("Scripts_old.rb"),
            "\u{feff}<!>SCRIPT<#>1<#>First\nputs 1\n<!>SCRIPT<#>2<#>Last\nputs 2\n",
        )
        .unwrap();
        write_json(&ruby, &output, EngineType::XP, None).unwrap();

        let back = std::fs::read(output.join("Scripts_old.rxdata")).unwrap();
        let back = generate_file(&back, "Scripts.rxdata", None).unwrap();
        assert!(back.contains("First") && back.contains("Last"), "{back}");

        write(ruby.join("Scripts_old.rb"), "puts 0\n<!>SCRIPT<#>1<#>First\n").unwrap();
        assert!(write_json(&ruby, &output, EngineType::XP, None).is_err());
    }

    #[cfg(feature = "serde-xml")]
    #[test]
    fn xml_import_rejects_a_file_that_is_not_whole() {
        use rvpacker_txt_rs_lib::serde::{export_xml, import_xml};

        let xml = export_xml("a<#>1\nb<#>2").unwrap();
        assert!(import_xml(&xml[..xml.len() / 2]).is_err());
        assert!(import_xml("hello world").is_err());
        assert!(import_xml("").is_err());
        assert_eq!(import_xml("<entries/>").unwrap(), "");
    }

    #[cfg(feature = "serde-csv")]
    #[test]
    fn csv_rejects_extra_cells_and_skips_empty_rows() {
        use rvpacker_txt_rs_lib::serde::import_csv;

        let header = "type,source,translation_count,translation_1,translation_2\n";
        assert!(import_csv(&format!("{header}translation,a,1,old,new\n")).is_err());
        assert_eq!(
            import_csv(&format!("{header},,,,\ntranslation,a,1,old,\n")).unwrap(),
            "a<#>old"
        );
    }

    #[test]
    fn a_file_that_is_not_a_save_is_rejected() {
        use rvpacker_txt_rs_lib::save::{dump, get_save_summary};

        let actors = include_bytes!("RMVXACE/Data/Actors.rvdata2");
        for content in [&actors[..], b""] {
            assert!(matches!(
                get_save_summary(content, EngineType::VXAce, None),
                Err(Error::InvalidSave)
            ));
        }
        assert!(matches!(
            get_save_summary(dump("{}").as_bytes(), EngineType::MVMZ, None),
            Err(Error::InvalidSave)
        ));
    }
}

mod audit_followups {
    // Regressions for silently lost translations, ignored input and unnamed errors.

    use rvpacker_txt_rs_lib::{
        BaseFlags, DuplicateMode, EngineType, Error, FileFlags, Mode, ProcessedData, Processor, RPGMFileType,
        core::Base, json,
    };
    use std::{
        fs::{create_dir_all, read_to_string, remove_dir_all, write},
        path::PathBuf,
    };

    const APPEND: Mode = Mode::Read {
        append: true,
        force: false,
    };

    fn text(data: &ProcessedData) -> String {
        String::from_utf8(AsRef::<[u8]>::as_ref(data).to_vec()).expect("output is UTF-8")
    }

    fn items(base: &mut Base, game: &str, translation: &str) -> String {
        let data = base.process_other("Items.json", game.as_bytes(), Some(translation));
        text(&data.unwrap().expect("a translation file"))
    }

    /// A fresh directory under the target one.
    fn directory(name: &str) -> PathBuf {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = remove_dir_all(&path);
        create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_duplicated_line_keeps_its_translation_and_both_comments() {
        let game = r#"[null,{"id":1,"name":"","description":"Potion"}]"#;
        let translation = "<!>ID<#>1\nPotion<#>Elixir\n<!> again\nPotion<#>\n";

        for mode in [APPEND, Mode::Purge] {
            let output = items(&mut Base::new(mode, EngineType::MVMZ), game, translation);

            assert!(output.contains("<!> again\nPotion<#>Elixir"), "{output}");
        }
    }

    #[test]
    fn the_callers_title_is_written_without_a_translated_title_line() {
        let game = r#"{"gameTitle":"Old","currencyUnit":"G"}"#;

        for translation in ["<!>ID<#>8\nOld<#>\n", "<!>ID<#>7\nG<#>Z\n<!>ID<#>8\nOld<#>\n"] {
            let mut base = Base::new(Mode::Write, EngineType::MVMZ);
            base.set_game_title("New");
            let data = base
                .process_system(game.as_bytes(), Some(translation))
                .unwrap()
                .unwrap();

            assert!(text(&data).contains(r#""gameTitle":"New""#), "{}", text(&data));
        }

        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.set_game_title("New");
        base.skip_events.entry(RPGMFileType::System).or_default().insert(8);

        assert!(base.process_system(game.as_bytes(), Some("")).unwrap().is_none());
    }

    #[test]
    fn a_removed_maps_name_translated_in_an_earlier_column_is_kept() {
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.begin_maps(
            b"[null]",
            Some("<!>ID<#>2\n<!>IN-GAME DISPLAYED NAME: Town<#>Ville<#>\n"),
        )
        .unwrap();

        assert!(text(&base.finish_maps()).contains("Town<#>Ville<#>"));
    }

    #[test]
    fn changing_the_engine_changes_the_field_names() {
        // `{@game_title: "T"}` as a VX Ace system object would hold it.
        let system = b"\x04\x08o:\x10RPG::System\x06:\x10@game_title\"\x06T";
        let mut base = Base::default();
        base.engine_type = EngineType::VXAce;

        let data = base.process_system(system, None).unwrap().unwrap();

        assert!(text(&data).contains("T<#>"));
    }

    #[test]
    fn a_scripts_file_without_an_array_is_rejected() {
        let result = Base::new(Mode::read(), EngineType::VXAce).process_scripts(b"\x04\x08i\x06", None);

        assert!(matches!(result, Err(Error::InvalidScripts(_))));
    }

    #[test]
    fn a_name_with_a_line_break_stays_on_its_comment_line() {
        let game = r#"[null,{"id":1,"name":"","description":"D"},{"id":2,"name":"a\nb","description":"E"}]"#;
        let output = text(
            &Base::new(Mode::read(), EngineType::MVMZ)
                .process_other("Items.json", game.as_bytes(), None)
                .unwrap()
                .unwrap(),
        );

        assert!(output.contains(r"<!>NAME<#>a\#b"), "{output}");

        let plugins = br#"var $plugins = [{"name":"a\nb","parameters":{"Text":"Hello"}}];"#;
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        let read = text(&base.process_plugins(plugins, None).unwrap().unwrap());
        let translation = read.replace("Hello<#>", "Hello<#>Salut");

        base.mode = Mode::Write;
        let written = base.process_plugins(plugins, Some(&translation)).unwrap().unwrap();

        assert!(text(&written).contains("Salut"), "{translation}");
    }

    #[test]
    fn a_skipped_entrys_lines_are_not_repeated_elsewhere() {
        let game = r#"[null,{"id":1,"name":"","description":"Hello"},{"id":2,"name":"","description":"Hello"}]"#;
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Remove;
        base.skip_events.entry(RPGMFileType::Items).or_default().insert(1);

        let output = items(&mut base, game, "<!>ID<#>1\nHello<#>Salut\n");

        assert_eq!(output.matches("Hello<#>").count(), 1, "{output}");
        assert!(output.contains("Hello<#>Salut"), "{output}");
    }

    #[test]
    fn a_deduplicated_purge_keeps_event_headers() {
        let mut base = Base::new(Mode::Purge, EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Remove;
        base.begin_maps(
            b"[null]",
            Some("<!>ID<#>1\n<!>EVENT ID<#>3\n<!>EVENT NAME<#>Guard\nHi<#>Salut\n"),
        )
        .unwrap();
        let _ = base.process_map("Map001.json", b"{}");

        // The map is unknown to `MapInfos`, so only the purge's final pass sees its section.
        let output = text(&base.finish_maps());

        assert!(output.contains("<!>EVENT NAME<#>Guard"), "{output}");
    }

    #[test]
    fn a_kind_skipped_twice_skips_both_lists() {
        let root = directory("skip-twice");
        write(
            root.join("Items.json"),
            r#"[null,{"id":1,"name":"","description":"A"},{"id":2,"name":"","description":"B"},{"id":3,"name":"","description":"C"}]"#,
        )
        .unwrap();

        let mut processor = Processor {
            file_flags: FileFlags::Items,
            flags: BaseFlags::empty(),
            skip_events: vec![(RPGMFileType::Items, vec![1]), (RPGMFileType::Items, vec![2])],
            ..Default::default()
        };
        processor.process(EngineType::MVMZ, &root, &root, None).unwrap();

        let output = read_to_string(root.join("items.txt")).unwrap();
        assert!(
            !output.contains("A<#>") && !output.contains("B<#>") && output.contains("C<#>"),
            "{output}"
        );
    }

    #[test]
    fn json_conversion_accepts_a_byte_order_mark_and_names_a_broken_file() {
        let marshal = b"\x04\x08i\x06";
        let converted = json::generate_file(marshal, "Actors.rvdata2", None).unwrap();

        assert_eq!(json::write_file(&format!("\u{feff}{converted}")).unwrap(), marshal);

        let root = directory("broken-data");
        write(root.join("Actors.rvdata2"), "broken").unwrap();
        let result = json::generate(&root, root.join("json"), true, None);

        assert!(matches!(result, Err(Error::InFile { file, .. }) if file == "Actors.rvdata2"));
    }

    #[cfg(feature = "serde-csv")]
    #[test]
    fn a_translation_typed_into_a_comment_row_is_an_error() {
        let csv = "type,source,translation_count,translation_1\ncomment,<!>ID<#>1,0,Town\n";

        assert!(rvpacker_txt_rs_lib::serde::import_csv(csv).is_err());
    }

    #[cfg(feature = "serde-xlsx")]
    #[test]
    fn spreadsheet_booleans_and_numbers_are_not_imported_as_translations() {
        for cell in [true, false] {
            let mut workbook = rust_xlsxwriter::Workbook::new();
            let sheet = workbook.add_worksheet();

            for (column, value) in ["type", "source", "translation_count", "translation_1"]
                .into_iter()
                .enumerate()
            {
                sheet.write_string(0, column as u16, value).unwrap();
            }

            for (column, value) in ["translation", "Yes", "1"].into_iter().enumerate() {
                sheet.write_string(1, column as u16, value).unwrap();
            }

            // `007` typed into a cell that isn't text arrives as the number 7.
            if cell {
                sheet.write_boolean(1, 3, true).unwrap();
            } else {
                sheet.write_number(1, 3, 7.0).unwrap();
            }

            assert!(rvpacker_txt_rs_lib::serde::import_xlsx(&workbook.save_to_buffer().unwrap()).is_err());
        }
    }

    #[cfg(feature = "serde-xml")]
    #[test]
    fn xml_text_that_would_be_dropped_is_an_error() {
        use rvpacker_txt_rs_lib::serde::import_xml;

        let misspelled = "<entries><entry><source>a</source><translaton>b</translaton></entry></entries>";
        let stray = "<entries><entry><source>a</source>b</entry></entries>";

        assert!(import_xml(misspelled).is_err());
        assert!(import_xml(stray).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn writing_to_a_symlink_skips_it() {
        use std::{fs::symlink_metadata, os::unix::fs::symlink};

        let root = directory("linked");
        let (source, output, target) = (root.join("json"), root.join("out"), root.join("target.rvdata2"));
        create_dir_all(&source).unwrap();
        create_dir_all(&output).unwrap();
        write(&target, "old").unwrap();
        symlink(&target, output.join("Actors.rvdata2")).unwrap();
        // The input is a link too, which has to be read.
        write(
            root.join("real.json"),
            json::generate_file(b"\x04\x08i\x06", "Actors", None).unwrap(),
        )
        .unwrap();
        symlink(root.join("real.json"), source.join("Actors.json")).unwrap();

        json::write(&source, &output, EngineType::VXAce, None).unwrap();

        assert!(symlink_metadata(output.join("Actors.rvdata2")).unwrap().is_symlink());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");

        // A linked data file counts as one.
        let (data, converted) = (root.join("data"), root.join("converted"));
        create_dir_all(&data).unwrap();
        let real_marshal = root.join("real.rvdata2");
        write(&real_marshal, b"\x04\x08i\x06").unwrap();
        symlink(&real_marshal, data.join("Actors.rvdata2")).unwrap();
        json::generate(&data, &converted, true, None).unwrap();

        assert!(converted.join("Actors.json").exists());
    }
}

mod audit_regressions {
    use rvpacker_txt_rs_lib::{EngineType, Error, FileFlags, Mode, ProcessedData, Processor, core::Base};

    const APPEND: Mode = Mode::Read {
        append: true,
        force: false,
    };
    const INFOS: &[u8] = br#"[null,{"id":1,"name":"Town","order":1}]"#;

    #[allow(clippy::needless_pass_by_value)]
    fn text(data: ProcessedData) -> String {
        String::from_utf8(data.as_ref().to_vec()).unwrap()
    }

    #[test]
    fn append_and_purge_preserve_completed_variants_and_removed_sections() {
        let game = br#"[null,{"id":1,"name":"Potion"}]"#;
        let variants = "Potion<#>First draft<#>Final";
        let input = format!("<!>ID<#>1\n{variants}\n<!>ID<#>2\nRemoved item<#>Kept\nUnfilled<#><#>");
        let appended = Base::new(APPEND, EngineType::MVMZ)
            .process_other("Items.json", game, Some(&input))
            .unwrap()
            .unwrap();
        assert!(text(appended).contains(variants));

        let purged = Base::new(Mode::Purge, EngineType::MVMZ)
            .process_other("Items.json", b"[null]", Some(&input))
            .unwrap()
            .unwrap();
        let purged = text(purged);
        assert!(purged.contains(variants), "{purged}");
        assert!(purged.contains("<!>ID<#>2\nRemoved item<#>Kept"), "{purged}");
        assert!(!purged.contains("Unfilled"), "{purged}");
    }

    #[test]
    fn event_translations_survive_append_and_write_in_their_own_context() {
        let game = br#"{"events":[null,
            {"id":1,"name":"One","pages":[{"list":[{"code":401,"parameters":["Hello"]}]}]},
            {"id":2,"name":"Two","pages":[{"list":[{"code":401,"parameters":["Hello"]}]}]}
        ]}"#;
        let input = "<!>ID<#>1\n<!>EVENT ID<#>1\nHello<#>First event\n<!>EVENT ID<#>2\nHello<#>Second event";
        let mut reader = Base::new(APPEND, EngineType::MVMZ);
        reader.map_events = true;
        reader.begin_maps(INFOS, Some(input)).unwrap();
        reader.process_map("Map001.json", game).unwrap();
        let appended = text(reader.finish_maps());
        assert_eq!(appended.matches("<!>EVENT ID<#>1").count(), 1);
        assert_eq!(appended.matches("<!>EVENT ID<#>2").count(), 1);

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(INFOS, Some(&appended)).unwrap();
        let output = writer.process_map("Map001.json", game).unwrap().unwrap();
        let data: serde_json::Value = serde_json::from_slice(output.as_ref()).unwrap();
        assert_eq!(data["events"][1]["pages"][0]["list"][0]["parameters"][0], "First event");
        assert_eq!(
            data["events"][2]["pages"][0]["list"][0]["parameters"][0],
            "Second event"
        );
    }

    #[test]
    fn a_multiline_title_survives_a_read_and_write() {
        let game = br#"{"gameTitle":"North\r\nSouth"}"#;
        let raw = Base::new(Mode::read(), EngineType::MVMZ)
            .process_system(game, None)
            .unwrap()
            .unwrap();
        let filled = text(raw).replace(r"North\#South<#>", "North\\#South<#>New title");
        let rebuilt = Base::new(Mode::Write, EngineType::MVMZ)
            .process_system(game, Some(&filled))
            .unwrap()
            .unwrap();
        assert_eq!(text(rebuilt), r#"{"gameTitle":"New title"}"#);
    }

    #[test]
    fn display_name_only_maps_round_trip() {
        let game = br#"{"displayName":"Town","events":false}"#;
        let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
        reader.begin_maps(INFOS, None).unwrap();
        reader.process_map("Map001.json", game).unwrap();
        let filled = text(reader.finish_maps()).replace("Town<#>", "Town<#>Village");
        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(INFOS, Some(&filled)).unwrap();
        assert_eq!(
            text(writer.process_map("Map001.json", game).unwrap().unwrap()),
            r#"{"displayName":"Village","events":false}"#
        );
    }

    #[test]
    fn vx_ace_write_encoding_rejects_unmappable_text() {
        let mut writer = Base::new(Mode::Write, EngineType::VXAce);
        writer.set_write_encoding(Some(encoding_rs::WINDOWS_1252)).unwrap();
        writer
            .begin_maps(
                include_bytes!("fixtures/vxace-text/MapInfos.rvdata2"),
                Some("<!>ID<#>1\nHello there.<#>Hello 😀"),
            )
            .unwrap();
        assert!(matches!(
            writer.process_map("Map001.rvdata2", include_bytes!("fixtures/vxace-text/Map001.rvdata2")),
            Err(Error::UnmappableText { .. })
        ));
    }

    #[test]
    fn write_does_not_advance_extraction_hashes_and_catalog_changes_refresh_maps() {
        use std::fs::{create_dir_all, read_to_string, write};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/audit-regressions/cache");
        let (source, translation, output) = (root.join("data"), root.join("text"), root.join("out"));
        create_dir_all(&source).unwrap();
        write(source.join("Items.json"), br#"[null,{"id":1,"name":"Potion"}]"#).unwrap();
        write(source.join("MapInfos.json"), INFOS).unwrap();
        write(source.join("Map001.json"), br#"{"displayName":"Town","events":[]}"#).unwrap();

        let mut processor = Processor {
            mode: Mode::Read {
                append: false,
                force: true,
            },
            file_flags: FileFlags::Items | FileFlags::Map,
            ..Default::default()
        };
        processor
            .process(EngineType::MVMZ, &source, &translation, None)
            .unwrap();
        write(
            source.join("Items.json"),
            br#"[null,{"id":1,"name":"Potion","description":"New text"}]"#,
        )
        .unwrap();
        write(
            source.join("MapInfos.json"),
            br#"[null,{"id":1,"name":"Renamed","order":2}]"#,
        )
        .unwrap();

        processor.mode = Mode::Write;
        processor
            .process(EngineType::MVMZ, &source, &translation, Some(&output))
            .unwrap();
        processor.mode = APPEND;
        processor
            .process(EngineType::MVMZ, &source, &translation, None)
            .unwrap();

        assert!(
            read_to_string(translation.join("items.txt"))
                .unwrap()
                .contains("New text<#>")
        );
        assert!(
            read_to_string(translation.join("maps.txt"))
                .unwrap()
                .contains("<!>NAME<#>Renamed\n<!>ORDER<#>2")
        );
    }

    #[test]
    fn extraction_keeps_both_uses_of_a_shared_marshal_string() {
        let mut arena = marshal_rs::Arena::builder();
        let shared = arena.push_string("First line".to_owned());
        let params = arena.push_array(&[shared]).unwrap();
        let code = arena.push_fixnum(401);
        let fields = [(b"@code".to_vec(), code), (b"@parameters".to_vec(), params)];
        let first = arena.push_object(b"RPG::EventCommand".to_vec(), &fields).unwrap();
        let second = arena.push_object(b"RPG::EventCommand".to_vec(), &fields).unwrap();
        let list = arena.push_array(&[first, second]).unwrap();
        let id = arena.push_fixnum(1);
        let event = arena
            .push_object(
                b"RPG::CommonEvent".to_vec(),
                &[(b"@id".to_vec(), id), (b"@list".to_vec(), list)],
            )
            .unwrap();
        let nil = arena.push_nil();
        let root = arena.push_array(&[nil, event]).unwrap();
        arena.set_root(root);
        let source = marshal_rs::dump(&arena);

        let extracted = Base::new(Mode::read(), EngineType::VXAce)
            .process_other("CommonEvents.rvdata2", &source, None)
            .unwrap()
            .unwrap();
        assert!(text(extracted).contains(r"First line\#First line<#>"));
    }

    #[test]
    fn scripts_write_error_keeps_existing_output() {
        use std::fs::{create_dir_all, read_to_string, write};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/audit-regressions/conversion-scripts");
        let (source, output) = (root.join("source"), root.join("out"));
        create_dir_all(&source).unwrap();
        create_dir_all(&output).unwrap();
        write(source.join("Scripts.rb"), "puts 'hello'\n").unwrap();
        write(output.join("Scripts.rxdata"), "previous output").unwrap();
        assert!(matches!(
            rvpacker_txt_rs_lib::json::write(&source, &output, EngineType::XP, None),
            Err(Error::InFile { source, .. }) if matches!(*source, Error::InvalidScripts(_))
        ));
        assert_eq!(
            read_to_string(output.join("Scripts.rxdata")).unwrap(),
            "previous output"
        );
    }

    #[test]
    fn generate_rm2k_skips_existing_json_without_force() {
        use std::fs::{create_dir_all, read_to_string, write};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/audit-regressions/conversion-rm2k");
        let (source, output) = (root.join("source"), root.join("out"));
        create_dir_all(&source).unwrap();
        create_dir_all(&output).unwrap();
        write(source.join("RPG_RT.ldb"), []).unwrap();
        write(output.join("RPG_RT.ldb.json"), "existing export").unwrap();
        rvpacker_txt_rs_lib::json::generate_rm2k(&source, &output, false).unwrap();
        assert_eq!(
            read_to_string(output.join("RPG_RT.ldb.json")).unwrap(),
            "existing export"
        );
    }

    #[test]
    fn rm2k_purge_preserves_translations_when_no_map_files_remain() {
        use std::fs::{create_dir_all, read_to_string, write};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/audit-regressions/rm2k-empty-maps");
        let (source, translation) = (root.join("source"), root.join("text"));
        create_dir_all(&source).unwrap();
        create_dir_all(&translation).unwrap();
        write(source.join("RPG_RT.ldb"), include_bytes!("RM2K/RPG_RT.ldb")).unwrap();
        write(source.join("RPG_RT.lmt"), include_bytes!("RM2K/RPG_RT.lmt")).unwrap();
        write(
            translation.join("maps.txt"),
            "<!>ID<#>1\nOld dialogue<#>Completed\nUnfilled<#>",
        )
        .unwrap();

        let mut processor = Processor {
            mode: Mode::Purge,
            file_flags: FileFlags::Map,
            ..Default::default()
        };
        processor
            .process(EngineType::RM2K, &source, &translation, None)
            .unwrap();
        assert_eq!(
            read_to_string(translation.join("maps.txt")).unwrap(),
            "<!>ID<#>1\nOld dialogue<#>Completed"
        );
    }

    #[test]
    fn cached_append_keeps_translation_owned_by_an_unchanged_map() {
        use rvpacker_txt_rs_lib::{BaseFlags, DuplicateMode};
        use std::fs::{create_dir_all, read_to_string, write};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/audit-regressions/shared-cache");
        let (source, translations) = (root.join("data"), root.join("text"));
        create_dir_all(&source).unwrap();
        write(source.join("MapInfos.json"), br#"[null,{"name":"One"},{"name":"Two"}]"#).unwrap();
        let map = |line: &str| {
            serde_json::json!({"events": [null, {"id": 1, "pages": [{"list": [{"code": 401, "parameters": [line]}]}]}]})
                .to_string()
        };

        write(source.join("Map001.json"), map("Shared text")).unwrap();
        write(source.join("Map002.json"), map("Shared text")).unwrap();

        let mut processor = Processor {
            mode: Mode::Read {
                append: false,
                force: true,
            },
            file_flags: FileFlags::Map,
            duplicate_mode: DuplicateMode::Remove,
            flags: BaseFlags::SkipObsolete,
            ..Default::default()
        };
        processor
            .process(EngineType::MVMZ, &source, &translations, None)
            .unwrap();
        let file = translations.join("maps.txt");
        let translation = read_to_string(&file).unwrap();
        assert_eq!(translation.matches("Shared text<#>").count(), 1);
        let filled = translation.replace("Shared text<#>", "Shared text<#>Still needed") + "\n";
        write(&file, &filled).unwrap();
        processor.mode = APPEND;
        processor
            .process(EngineType::MVMZ, &source, &translations, None)
            .unwrap();
        assert_eq!(read_to_string(&file).unwrap(), filled);
        write(source.join("Map001.json"), map("New line")).unwrap();
        processor
            .process(EngineType::MVMZ, &source, &translations, None)
            .unwrap();

        let result = read_to_string(file).unwrap();
        let (_, second) = result.split_once("<!>ID<#>2").unwrap();
        assert!(second.contains("Shared text<#>Still needed"), "{result}");
    }

    #[test]
    fn purge_refuses_to_replace_an_unreadable_ignore_file() {
        use rvpacker_txt_rs_lib::BaseFlags;
        use std::fs::{create_dir_all, read, write};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/audit-regressions/unreadable-ignore");
        let translations = root.join("text");
        create_dir_all(&translations).unwrap();
        let file = translations.join(".rvpacker-ignore");
        let original = b"<!>Ignore Entry<#>Items: 1\n\xff";
        write(&file, original).unwrap();

        let mut processor = Processor {
            mode: Mode::Purge,
            file_flags: FileFlags::Items,
            flags: BaseFlags::CreateIgnore,
            ..Default::default()
        };
        let result = processor.process(EngineType::MVMZ, &root, &translations, None);
        assert!(
            matches!(result, Err(Error::Io(path, err)) if path == file && err.kind() == std::io::ErrorKind::InvalidData)
        );
        assert_eq!(read(file).unwrap(), original);
    }

    #[test]
    fn translated_battle_messages_keep_their_original_leading_spacing() {
        let game = br#"[null,{"id":1,"message1":"%1 falls!"},{"id":2,"message1":" suffers!"},{"id":3,"message1":" attacks!"}]"#;
        let translation =
            "<!>ID<#>1\n%1 falls!<#>%1 falls down!\n<!>ID<#>2\nsuffers!<#>is hurt!\n<!>ID<#>3\nattacks!<#> hits!";
        let output = Base::new(Mode::Write, EngineType::MVMZ)
            .process_other("States.json", game, Some(translation))
            .unwrap()
            .unwrap();
        let output: serde_json::Value = serde_json::from_slice(output.as_ref()).unwrap();
        assert_eq!(output[1]["message1"], "%1 falls down!");
        assert_eq!(output[2]["message1"], " is hurt!");
        assert_eq!(output[3]["message1"], " hits!");
    }

    #[test]
    fn empty_source_entries_keep_their_separator_on_append_and_purge() {
        let game = br#"[null,{"id":1,"name":"Potion","description":"Heals"}]"#;
        let translation = "<!>ID<#>1\n<!>NAME<#>Potion\nPotion<#>\n<#>Stray";

        let purged = text(
            Base::new(Mode::Purge, EngineType::MVMZ)
                .process_other("Items.json", game, Some(translation))
                .unwrap()
                .unwrap(),
        );
        assert_eq!(purged, "<!>ID<#>1\n<!>NAME<#>Potion\n<#>Stray");

        let appended = text(
            Base::new(APPEND, EngineType::MVMZ)
                .process_other("Items.json", game, Some(translation))
                .unwrap()
                .unwrap(),
        );
        assert!(appended.contains("<#>Stray"), "{appended}");

        let mapinfos = br#"[null,{"id":1,"name":"Town","order":1}]"#;
        let map = br#"{"displayName":"","events":[null,{"id":1,"name":"Ev1","x":0,"y":0,"pages":[{"list":[{"code":0,"parameters":[]}]}]},{"id":2,"name":"Ev2","x":1,"y":1,"pages":[{"list":[{"code":101,"parameters":[""]},{"code":401,"parameters":["Hi"]},{"code":0,"parameters":[]}]}]}]}"#;
        let map_translation = "<!>ID<#>1\n<!>NAME<#>Town\n<!>ORDER<#>1\n<#>LostLine\n<!>EVENT ID<#>2\nHi<#>Privet";

        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.map_events = true;
        base.begin_maps(mapinfos, Some(map_translation)).unwrap();
        base.process_map("Map001.json", map).unwrap();
        let map_appended = text(base.finish_maps());
        assert!(map_appended.contains("<#>LostLine"), "{map_appended}");
        assert!(map_appended.contains("Hi<#>Privet"), "{map_appended}");
    }

    #[test]
    fn reordered_skip_lists_reuse_append_hashes() {
        use std::fs::{create_dir_all, remove_dir_all, write};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/audit-regressions/skip-order-cache");
        let _ = remove_dir_all(&root);
        let (source, translation) = (root.join("data"), root.join("text"));
        create_dir_all(&source).unwrap();
        create_dir_all(&translation).unwrap();
        write(
            source.join("Items.json"),
            br#"[null,{"id":1,"name":"Potion"},{"id":2,"name":"Ether"}]"#,
        )
        .unwrap();

        let mut first = Processor {
            mode: Mode::read(),
            file_flags: FileFlags::Items,
            skip_maps: vec![2, 1],
            skip_events: vec![(rvpacker_txt_rs_lib::RPGMFileType::Items, vec![2, 1])],
            ..Default::default()
        };
        first.process(EngineType::MVMZ, &source, &translation, None).unwrap();
        let initial_hashes = first.hashes.clone();

        // Corrupt `items.txt` on disk: if the append misses the hash cache it will rewrite it.
        write(translation.join("items.txt"), "sentinel").unwrap();

        let mut second = Processor {
            mode: APPEND,
            file_flags: FileFlags::Items,
            hashes: initial_hashes,
            skip_maps: vec![1, 2],
            skip_events: vec![
                (rvpacker_txt_rs_lib::RPGMFileType::Items, vec![1]),
                (rvpacker_txt_rs_lib::RPGMFileType::Items, vec![2]),
            ],
            ..Default::default()
        };
        second.process(EngineType::MVMZ, &source, &translation, None).unwrap();
        assert_eq!(
            std::fs::read_to_string(translation.join("items.txt")).unwrap(),
            "sentinel"
        );
    }
}

mod fuzz_regressions {
    // Inputs that crashed the fuzz targets, replayed through the same code as `fuzz/fuzz_targets/`. Those targets only run
    // under libFuzzer, so each body is copied here: they keep the crashes from coming back in a plain `cargo test`.

    use rvpacker_txt_rs_lib::{
        DuplicateMode, EngineType, Mode, core::Base, get_ini_title, get_ini_title_rm2k, get_system_title, parse_ignore,
    };

    /// `fuzz/fuzz_targets/process.rs`.
    fn replay_process(input: &[u8]) {
        const ENGINES: [EngineType; 4] = [EngineType::MVMZ, EngineType::VXAce, EngineType::VX, EngineType::XP];
        const OTHER_NAMES: [&str; 4] = ["Actors", "CommonEvents", "Troops", "Items"];

        let [selector, len_lo, len_hi, rest @ ..] = input else {
            return;
        };
        let engine = ENGINES[(selector & 3) as usize];
        let kind = (selector >> 2) & 7;
        let mode = [Mode::read(), Mode::Write, Mode::Purge][((selector >> 5) % 3) as usize];

        let (data, translation) = rest.split_at(usize::from(u16::from_le_bytes([*len_lo, *len_hi])).min(rest.len()));
        let Ok(translation) = std::str::from_utf8(translation) else {
            return;
        };

        let ext = match engine {
            EngineType::MVMZ => "json",
            EngineType::VXAce => "rvdata2",
            EngineType::VX => "rvdata",
            _ => "rxdata",
        };
        let other_name = format!("{}.{ext}", OTHER_NAMES[usize::from(kind) % OTHER_NAMES.len()]);
        let map_name = format!("Map001.{ext}");

        let run = |base: &mut Base, translation: Option<&str>| {
            let _ = match kind {
                0..=3 => base.process_other(&other_name, data, translation),
                4 => base.process_system(data, translation),
                5 => base.process_scripts(data, translation),
                6 => base.process_plugins(data, translation),
                _ => base
                    .begin_maps(data, translation)
                    .and_then(|()| base.process_map(&map_name, data)),
            };
        };

        let mut base = Base::new(mode, engine);
        run(&mut base, (!mode.is_read()).then_some(translation));

        // Whatever reads must also write back from its own translation.
        if mode.is_read() && kind <= 5 {
            let mut reader = Base::new(Mode::read(), engine);
            let produced = match kind {
                0..=3 => reader.process_other(&other_name, data, None),
                4 => reader.process_system(data, None),
                _ => reader.process_scripts(data, None),
            };
            if let Ok(Some(produced)) = produced
                && let Ok(text) = std::str::from_utf8(produced.as_ref())
            {
                run(&mut Base::new(Mode::Write, engine), Some(text));
            }
        }
    }

    /// `fuzz/fuzz_targets/text.rs`.
    fn replay_text(input: &[u8]) {
        let _ = get_ini_title(input);
        let _ = get_ini_title_rm2k(input);

        if let Ok(text) = std::str::from_utf8(input) {
            let _ = get_system_title(text);
            for mode in [DuplicateMode::Allow, DuplicateMode::Remove] {
                for read in [false, true] {
                    let _ = parse_ignore(text, mode, read);
                }
            }
        }
    }

    /// A crash input of the process target.
    #[test]
    fn process_input_does_not_panic() {
        replay_process(include_bytes!(
            "fixtures/fuzz/process-0032b60ab9b9fad293d0a3c0d8a1d23a9ecd42ce.bin"
        ));
    }

    /// A crash input of the text target.
    #[test]
    fn text_input_does_not_panic() {
        replay_text(include_bytes!(
            "fixtures/fuzz/text-2e678a71c6eac8b55faf78e57b71bec10b9e18ae.bin"
        ));
    }
}

mod mvmz_script_lines {
    // MV/MZ command 655 continues a Script command (355), so it is code, not text.

    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    #[test]
    fn script_continuation_is_not_extracted() {
        let events = br#"[null,{"id":1,"list":[
            {"code":355,"indent":0,"parameters":["var x = 1;"]},
            {"code":655,"indent":0,"parameters":["$gameVariables.setValue(3, x + 4);"]},
            {"code":401,"indent":0,"parameters":["Hello there"]},
            {"code":0,"indent":0,"parameters":[]}],"name":"ev","switchId":1,"trigger":0}]"#;

        let mut base = Base::new(
            Mode::Read {
                append: false,
                force: true,
            },
            EngineType::MVMZ,
        );
        let data = base.process_other("CommonEvents.json", events, None).unwrap().unwrap();
        let text = String::from_utf8(data.as_ref().to_vec()).unwrap();

        assert!(text.contains("Hello there"));
        assert!(!text.contains("setValue"), "{text}");
    }
}

mod user_comments {
    // A comment that only starts with the letters of a metadata marker is still a comment.

    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    #[test]
    fn a_comment_beginning_like_a_marker_does_not_fail_the_file() {
        let game = r#"[null,{"id":1,"name":"Reid","description":""}]"#;
        let translation =
            "<!>ID<#>1\n<!>IDEAS: check this name\n<!>NAMES are provisional\n<!>NAME<#>Reid\nReid<#>Reed\n";

        let written = Base::new(Mode::Write, EngineType::MVMZ)
            .process_other("Actors.json", game.as_bytes(), Some(translation))
            .unwrap()
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(written.as_ref()).unwrap();
        assert_eq!(json[1]["name"], "Reed");

        let mut base = Base::new(
            Mode::Read {
                append: true,
                force: false,
            },
            EngineType::MVMZ,
        );
        let appended = base
            .process_other("Actors.json", game.as_bytes(), Some(translation))
            .unwrap()
            .unwrap();
        let text = String::from_utf8(appended.as_ref().to_vec()).unwrap();
        assert!(text.contains("<!>IDEAS: check this name\n"), "{text}");
        assert!(text.contains("<!>NAMES are provisional\n"), "{text}");
    }

    #[test]
    fn cleared_entry_name_drops_stale_name_header_on_append() {
        let v1 = br#"[null,{"id":1,"name":"OldName","nickname":"","description":"Bio","note":""}]"#;
        let v2 = br#"[null,{"id":1,"name":"","nickname":"","description":"Bio","note":""}]"#;

        let initial = Base::new(Mode::read(), EngineType::MVMZ)
            .process_other("Actors.json", v1, None)
            .unwrap()
            .unwrap();
        let initial = String::from_utf8(initial.as_ref().to_vec()).unwrap();

        let appended = Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::MVMZ,
        )
        .process_other("Actors.json", v2, Some(&initial))
        .unwrap()
        .unwrap();
        let text = String::from_utf8(appended.as_ref().to_vec()).unwrap();

        assert!(!text.contains("<!>NAME<#>OldName"), "{text}");
    }

    #[test]
    fn untranslated_plugins_write_does_not_create_empty_js_dir() {
        let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("empty_js_dir");
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("game");
        let data = game.join("data");
        let js = game.join("js");
        let txt = root.join("text");
        let out = root.join("out");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&js).unwrap();
        std::fs::create_dir_all(&txt).unwrap();
        std::fs::write(
            js.join("plugins.js"),
            br#"var $plugins = [{"name":"P","status":true,"description":"","parameters":{"msg":"Hello"}}];"#,
        )
        .unwrap();
        std::fs::write(txt.join("plugins.txt"), "<!>ID<#>1\n<!>NAME<#>P\nHello<#>\n").unwrap();

        let mut processor = rvpacker_txt_rs_lib::Processor {
            mode: Mode::Write,
            file_flags: rvpacker_txt_rs_lib::FileFlags::Scripts,
            ..Default::default()
        };
        processor.process(EngineType::MVMZ, &data, &txt, Some(&out)).unwrap();

        assert!(!out.join("js").exists());
        assert!(!out.join("data").exists());
    }

    #[test]
    fn multiline_message_write_keeps_blank_translated_lines_empty() {
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        let states = br#"[null,{"id":1,"name":"","message1":" attacks!\n  hard!"}]"#;
        let out = base
            .process_other(
                "States.json",
                states,
                Some("<!>ID<#>1\nattacks!\\#hard!<#>ataca!\\#\\#fuerte!"),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            std::str::from_utf8(out.as_ref()).unwrap(),
            r#"[null,{"id":1,"name":"","message1":" ataca!\n\nfuerte!"}]"#
        );
    }

    #[test]
    fn rm2k_map_write_skips_unchanged_translations() {
        let lmt = std::fs::read("tests/RM2K/RPG_RT.lmt").unwrap();
        let map = std::fs::read("tests/RM2K/Map0002.lmu").unwrap();
        let tree = rm2k::file::load_tree_map(&lmt).unwrap().value;

        let mut reader = Base::new(Mode::read(), EngineType::RM2K);
        reader.begin_rm2k_maps(None).unwrap();
        reader.process_rm2k_map("Map0002.lmu", &map, &tree).unwrap();
        let extracted = String::from_utf8(reader.finish_rm2k_maps().as_ref().to_vec()).unwrap();
        let unchanged = extracted
            .lines()
            .map(|line| {
                if !line.starts_with("<!>")
                    && let Some((src, _)) = line.split_once("<#>")
                {
                    return format!("{src}<#>{src}");
                }
                line.to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");

        let mut writer = Base::new(Mode::Write, EngineType::RM2K);
        writer.begin_rm2k_maps(Some(&unchanged)).unwrap();
        assert!(writer.process_rm2k_map("Map0002.lmu", &map, &tree).unwrap().is_none());
    }

    #[test]
    fn ruby_version_matches_engine_marshal_rules() {
        // Ruby 1.8.1 (XP/VX) accepts bare non-ASCII symbols that Ruby 1.9.2 (VX Ace) rejects.
        let non_ascii_symbol = b"\x04\x08:\x0acaf\xc3\xa9";
        assert!(rvpacker_txt_rs_lib::json::generate_file(non_ascii_symbol, "Actors.rxdata", None).is_ok());
        assert!(rvpacker_txt_rs_lib::json::generate_file(non_ascii_symbol, "Actors.rvdata", None).is_ok());
        assert!(matches!(
            rvpacker_txt_rs_lib::json::generate_file(non_ascii_symbol, "Actors.rvdata2", None),
            Err(rvpacker_txt_rs_lib::Error::MarshalLoad(_))
        ));

        let actor_bytes = b"\x04\x08[\x070:\x0acaf\xc3\xa9";
        assert!(
            Base::new(Mode::read(), EngineType::XP)
                .process_other("Actors.rxdata", actor_bytes, None)
                .is_ok()
        );
        assert!(
            Base::new(Mode::read(), EngineType::VX)
                .process_other("Actors.rvdata", actor_bytes, None)
                .is_ok()
        );
        assert!(matches!(
            Base::new(Mode::read(), EngineType::VXAce).process_other("Actors.rvdata2", actor_bytes, None),
            Err(rvpacker_txt_rs_lib::Error::MarshalLoad(_))
        ));
    }

    #[test]
    fn append_with_skip_obsolete_on_empty_other_file_returns_output() {
        let mut base = Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::MVMZ,
        );
        base.flags = rvpacker_txt_rs_lib::BaseFlags::SkipObsolete;

        let out = base
            .process_other("Items.json", br"[null]", Some("<!>ID<#>1\nPotion<#>Потион"))
            .unwrap()
            .expect("append+SkipObsolete on emptied data file must return output");
        assert_eq!(std::str::from_utf8(out.as_ref()).unwrap(), "");
    }
}

mod map_hash_and_choice_audit {
    use rvpacker_txt_rs_lib::{BaseFlags, EngineType, FileFlags, Mode, ProcessedData, Processor, core::Base};
    use std::{
        fs::{create_dir_all, read_to_string, remove_dir_all, remove_file, write},
        path::PathBuf,
    };

    const APPEND: Mode = Mode::Read {
        append: true,
        force: false,
    };

    #[allow(clippy::needless_pass_by_value)]
    fn text(data: ProcessedData) -> String {
        String::from_utf8(data.as_ref().to_vec()).unwrap()
    }

    #[test]
    fn restored_map_is_reextracted_under_allow_duplicates_after_skip_obsolete() {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("restored-map-allow-dup");
        let _ = remove_dir_all(&root);
        let (source, translation) = (root.join("data"), root.join("translation"));
        create_dir_all(&source).unwrap();

        let infos = br#"[null,{"id":1,"name":"One","order":1},{"id":2,"name":"Two","order":2}]"#;
        let map1 = br#"{"events":[null,{"id":1,"pages":[{"list":[{"code":401,"parameters":["First"]}]}]}]}"#;
        let map2 = br#"{"events":[null,{"id":1,"pages":[{"list":[{"code":401,"parameters":["Second"]}]}]}]}"#;

        write(source.join("MapInfos.json"), infos).unwrap();
        write(source.join("Map001.json"), map1).unwrap();
        write(source.join("Map002.json"), map2).unwrap();

        let mut processor = Processor {
            mode: Mode::read(),
            file_flags: FileFlags::Map,
            flags: BaseFlags::SkipObsolete,
            ..Default::default()
        };
        processor
            .process(EngineType::MVMZ, &source, &translation, None)
            .unwrap();
        assert!(
            read_to_string(translation.join("maps.txt"))
                .unwrap()
                .contains("Second<#>")
        );

        remove_file(source.join("Map002.json")).unwrap();
        processor.mode = APPEND;
        processor
            .process(EngineType::MVMZ, &source, &translation, None)
            .unwrap();
        assert!(
            !read_to_string(translation.join("maps.txt"))
                .unwrap()
                .contains("Second<#>")
        );

        write(source.join("Map002.json"), map2).unwrap();
        processor
            .process(EngineType::MVMZ, &source, &translation, None)
            .unwrap();
        assert!(
            read_to_string(translation.join("maps.txt"))
                .unwrap()
                .contains("Second<#>")
        );
    }

    #[test]
    fn choice_branch_labels_are_not_extracted_on_read() {
        let game = br#"[null,{"id":1,"name":"","list":[
            {"code":102,"parameters":[["Choice A"],0]},
            {"code":402,"parameters":[0,"Stale Choice Label"]},
            {"code":402,"parameters":[0,"Choice A"]}
        ]}]"#;

        let extracted = text(
            Base::new(Mode::read(), EngineType::MVMZ)
                .process_other("CommonEvents.json", game, None)
                .unwrap()
                .unwrap(),
        );
        assert!(extracted.contains("Choice A<#>"), "{extracted}");
        assert!(!extracted.contains("Stale Choice Label"), "{extracted}");

        let translated = extracted.replace("Choice A<#>", "Choice A<#>Choix A");
        let written = text(
            Base::new(Mode::Write, EngineType::MVMZ)
                .process_other("CommonEvents.json", game, Some(&translated))
                .unwrap()
                .unwrap(),
        );
        let json: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert_eq!(json[1]["list"][0]["parameters"][0][0], "Choix A");
        assert_eq!(json[1]["list"][2]["parameters"][1], "Choix A");
    }

    #[test]
    fn trailing_whitespace_on_event_id_preserves_event_scoping() {
        let infos = br#"[null,{"id":1,"name":"Town","order":1}]"#;
        let game = br#"{"events":[
            null,
            {"id":1,"name":"E1","x":0,"y":0,"pages":[{"list":[{"code":401,"parameters":["Hello"]}]}]},
            {"id":2,"name":"E2","x":1,"y":0,"pages":[{"list":[{"code":401,"parameters":["Hello"]}]}]}
        ]}"#;
        let translation = "<!>ID<#>1\n<!>EVENT ID<#>1 \nHello<#>First\n<!>EVENT ID<#>2\t\nHello<#>Second";

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(infos, Some(translation)).unwrap();
        let written = text(writer.process_map("Map001.json", game).unwrap().unwrap());
        let json: serde_json::Value = serde_json::from_str(&written).unwrap();

        assert_eq!(json["events"][1]["pages"][0]["list"][0]["parameters"][0], "First");
        assert_eq!(json["events"][2]["pages"][0]["list"][0]["parameters"][0], "Second");
    }

    #[test]
    fn u32_max_section_id_keeps_header() {
        // u32::MAX keeps its <!>ID header.
        let mut other = Base::new(Mode::read(), EngineType::MVMZ);
        let out = text(
            other
                .process_other("Actors.json", br#"[null, {"id": 4294967295, "name": "MaxHero"}]"#, None)
                .unwrap()
                .unwrap(),
        );
        assert!(out.contains("<!>ID<#>4294967295"), "{out:?}");
        assert!(out.contains("MaxHero<#>"), "{out:?}");

        // `finish_purge` also preserves `<!>ID<#>4294967295`.
        let mut purge = Base::new(Mode::Purge, EngineType::MVMZ);
        let purged = text(
            purge
                .process_other(
                    "Actors.json",
                    br#"[null, {"id": 4294967295, "name": "MaxHero"}]"#,
                    Some("<!>ID<#>4294967295\nMaxHero<#>Translated"),
                )
                .unwrap()
                .unwrap(),
        );
        assert!(purged.contains("<!>ID<#>4294967295"), "{purged:?}");
        assert!(purged.contains("MaxHero<#>Translated"), "{purged:?}");
    }

    #[test]
    fn ruby_end_comment_line_with_apostrophe_does_not_swallow_following_strings() {
        use flate2::{Compression, write::ZlibEncoder};
        use std::io::Write;

        let ruby = "=begin\nsome doc\n=end don't edit\nputs \"Hello world\"\n";
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(ruby.as_bytes()).unwrap();
        let compressed = encoder.finish().unwrap();

        let marshal_str = |bytes: &[u8]| -> Vec<u8> {
            let mut out = vec![b'"'];
            let len = bytes.len();
            if len <= 122 {
                out.push((len + 5) as u8);
            } else {
                let b = len.to_le_bytes();
                let n = (1..=4).rev().find(|&k| b[k - 1] != 0).unwrap_or(1);
                out.push(n as u8);
                out.extend_from_slice(&b[..n]);
            }
            out.extend_from_slice(bytes);
            out
        };

        let mut scripts = vec![0x04, 0x08, b'[', 6, b'[', 8, b'i', 6];
        scripts.extend_from_slice(&marshal_str(b"Main"));
        scripts.extend_from_slice(&marshal_str(&compressed));

        let mut reader = Base::new(Mode::read(), EngineType::VXAce);
        let extracted = text(reader.process_scripts(&scripts, None).unwrap().unwrap());
        assert!(extracted.contains("Hello world<#>"), "{extracted:?}");

        let mut writer = Base::new(Mode::Write, EngineType::VXAce);
        let translated = extracted.replace("Hello world<#>", "Hello world<#>Bonjour monde");
        let rebuilt = writer.process_scripts(&scripts, Some(&translated)).unwrap().unwrap();
        let mut reread = Base::new(Mode::read(), EngineType::VXAce);
        let after = text(reread.process_scripts(rebuilt.as_ref(), None).unwrap().unwrap());
        assert!(after.contains("Bonjour monde<#>"), "{after:?}");
    }
}

#[test]
fn purge_skips_reading_corrupt_source_files() {
    use rvpacker_txt_rs_lib::{EngineType, FileFlags, Mode, Processor};

    let root = std::env::temp_dir().join(format!("rvpacker_purge_corrupt_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (source, translation) = (root.join("source"), root.join("translation"));
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&translation).unwrap();

    std::fs::write(source.join("Actors.json"), b"{not valid json").unwrap();
    std::fs::write(source.join("System.json"), b"{not valid json").unwrap();
    std::fs::write(translation.join("actors.txt"), "<!>ID<#>1\nHero<#>Héros\nDrop<#>\n").unwrap();
    std::fs::write(translation.join("system.txt"), "<!>ID<#>1\nSword<#>Épée\nDrop<#>\n").unwrap();

    Processor {
        mode: Mode::Purge,
        file_flags: FileFlags::Actors | FileFlags::System,
        ..Default::default()
    }
    .process(EngineType::MVMZ, &source, &translation, None)
    .unwrap();

    let actors = std::fs::read_to_string(translation.join("actors.txt")).unwrap();
    let system = std::fs::read_to_string(translation.join("system.txt")).unwrap();
    assert!(
        actors.contains("Hero<#>Héros") && !actors.contains("Drop<#>"),
        "{actors}"
    );
    assert!(
        system.contains("Sword<#>Épée") && !system.contains("Drop<#>"),
        "{system}"
    );

    // MapInfos.json purge
    std::fs::write(source.join("MapInfos.json"), b"{not valid json").unwrap();
    std::fs::write(translation.join("maps.txt"), "<!>ID<#>1\nHello<#>Bonjour\nDrop<#>\n").unwrap();
    Processor {
        mode: Mode::Purge,
        file_flags: FileFlags::Map,
        ..Default::default()
    }
    .process(EngineType::MVMZ, &source, &translation, None)
    .unwrap();
    let maps = std::fs::read_to_string(translation.join("maps.txt")).unwrap();
    assert!(maps.contains("Hello<#>Bonjour") && !maps.contains("Drop<#>"), "{maps}");

    // RM2K corrupt RPG_RT.ldb and RPG_RT.lmt purge
    let (rm2k_src, rm2k_tr) = (root.join("rm2k_src"), root.join("rm2k_tr"));
    std::fs::create_dir_all(&rm2k_src).unwrap();
    std::fs::create_dir_all(&rm2k_tr).unwrap();
    std::fs::write(rm2k_src.join("RPG_RT.ldb"), b"CORRUPT").unwrap();
    std::fs::write(rm2k_src.join("RPG_RT.lmt"), b"CORRUPT").unwrap();
    std::fs::write(rm2k_tr.join("actors.txt"), "<!>ID<#>1\nHero<#>Héros\nDrop<#>\n").unwrap();
    std::fs::write(rm2k_tr.join("maps.txt"), "<!>ID<#>1\nLine<#>Ligne\nDrop<#>\n").unwrap();
    Processor {
        mode: Mode::Purge,
        file_flags: FileFlags::Actors | FileFlags::Map,
        ..Default::default()
    }
    .process(EngineType::RM2K, &rm2k_src, &rm2k_tr, None)
    .unwrap();
    let rm2k_actors = std::fs::read_to_string(rm2k_tr.join("actors.txt")).unwrap();
    let rm2k_maps = std::fs::read_to_string(rm2k_tr.join("maps.txt")).unwrap();
    assert!(
        rm2k_actors.contains("Hero<#>Héros") && !rm2k_actors.contains("Drop<#>"),
        "{rm2k_actors}"
    );
    assert!(
        rm2k_maps.contains("Line<#>Ligne") && !rm2k_maps.contains("Drop<#>"),
        "{rm2k_maps}"
    );

    // Wolf corrupt BasicData purge
    let (wolf_src, wolf_tr) = (root.join("wolf_src"), root.join("wolf_tr"));
    std::fs::create_dir_all(wolf_src.join("BasicData")).unwrap();
    std::fs::create_dir_all(&wolf_tr).unwrap();
    std::fs::write(wolf_src.join("BasicData/CommonEvent.dat"), b"CORRUPT").unwrap();
    std::fs::write(wolf_tr.join("commonevents.txt"), "<!>ID<#>1\nHero<#>Héros\nDrop<#>\n").unwrap();
    Processor {
        mode: Mode::Purge,
        file_flags: FileFlags::CommonEvents,
        ..Default::default()
    }
    .process(EngineType::Wolf, &wolf_src, &wolf_tr, None)
    .unwrap();
    let wolf_ce = std::fs::read_to_string(wolf_tr.join("commonevents.txt")).unwrap();
    assert!(
        wolf_ce.contains("Hero<#>Héros") && !wolf_ce.contains("Drop<#>"),
        "{wolf_ce}"
    );

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn empty_rm2k_write_does_not_create_output_dir() {
    use rvpacker_txt_rs_lib::{EngineType, FileFlags, Mode, Processor};

    let root = std::env::temp_dir().join(format!("rvpacker_rm2k_empty_write_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (translation, output) = (root.join("translation"), root.join("output"));
    std::fs::create_dir_all(&translation).unwrap();

    Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Actors,
        ..Default::default()
    }
    .process(
        EngineType::RM2K,
        std::path::Path::new("tests/RM2K"),
        &translation,
        Some(&output),
    )
    .unwrap();

    assert!(!output.exists());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn multiline_state_message_preserves_per_line_indentation() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    let states = br#"[null,{"id":1,"name":"Poison","message1":" line1\n\tline2"}]"#;
    let mut base = Base::new(Mode::read(), EngineType::MVMZ);
    let extracted = String::from_utf8(
        base.process_other("States.json", states, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    let tr = extracted.replace(r"line1\#line2<#>", r"line1\#line2<#>l1\#l2");
    base.mode = Mode::Write;
    let written = String::from_utf8(
        base.process_other("States.json", states, Some(&tr))
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert!(written.contains(r" l1\n\tl2"), "{written}");
}

#[test]
fn process_system_append_preserves_output_when_all_sections_skipped() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, RPGMFileType, core::Base};

    let sys = br#"{"armorTypes":["","A"],"elements":["","E"],"skillTypes":["","S"],"weaponTypes":["","W"],"equipTypes":["","Q"],"terms":{"basic":["HP"],"commands":["Fight"],"params":["MaxHP"],"messages":{}},"currencyUnit":"G","gameTitle":"MyGame"}"#;
    let existing = "<!>ID<#>1\n<!>NAME<#>Armor Types\nA<#>ArmorA\n";
    let mut base = Base::new(
        Mode::Read {
            append: true,
            force: false,
        },
        EngineType::MVMZ,
    );
    base.skip_events.insert(RPGMFileType::System, (1..=8).collect());
    let out = base.process_system(sys, Some(existing)).unwrap();
    let text = String::from_utf8(out.expect("expected preserved output").as_ref().to_vec()).unwrap();
    assert!(text.contains("A<#>ArmorA"), "{text}");
}

#[test]
fn battle_message_does_not_double_partial_leading_spaces() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    let states = br#"[null,{"id":1,"name":"Poison","message1":"  attacks!","message2":"","message3":"","message4":"","note":""}]"#;
    let tr = "<!>ID<#>1\n<!>NAME<#>Poison\nattacks!<#> hits!\n";
    let mut base = Base::new(Mode::Write, EngineType::MVMZ);
    let written = String::from_utf8(
        base.process_other("States.json", states, Some(tr))
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert!(written.contains("\" hits!\""), "{written}");
}

#[test]
fn shop_talk_supports_single_quoted_ruby_literals() {
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    let mut arena = marshal_rs::Arena::builder();
    let make_cmd = |arena: &mut marshal_rs::Arena<'static>, text: &str| {
        let code = arena.push_fixnum(655);
        let indent = arena.push_fixnum(0);
        let line = arena.push_string(text.to_owned());
        let params = arena.push_array(&[line]).unwrap();
        arena
            .push_object(
                b"RPG::EventCommand".to_vec(),
                &[
                    (b"@code".to_vec(), code),
                    (b"@indent".to_vec(), indent),
                    (b"@parameters".to_vec(), params),
                ],
            )
            .unwrap()
    };
    let c1 = make_cmd(&mut arena, "shop_talk = 'Welcome.'");
    let c2 = make_cmd(&mut arena, "shop_talk = 'Don\\'t go'");
    let list = arena.push_array(&[c1, c2]).unwrap();
    let id = arena.push_fixnum(1);
    let name = arena.push_string("Shop".to_owned());
    let ev = arena
        .push_object(
            b"RPG::CommonEvent".to_vec(),
            &[
                (b"@id".to_vec(), id),
                (b"@name".to_vec(), name),
                (b"@list".to_vec(), list),
            ],
        )
        .unwrap();
    let nil = arena.push_nil();
    let root = arena.push_array(&[nil, ev]).unwrap();
    arena.set_root(root);
    let bytes = marshal_rs::dump(&arena);

    let mut base = Base::new(Mode::read(), EngineType::VXAce);
    let out = String::from_utf8(
        base.process_other("CommonEvents.rvdata2", &bytes, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert!(out.contains("Welcome.<#>"), "{out}");
    assert!(out.contains("Don\\'t go<#>"), "{out}");

    let tr = out
        .replace("Welcome.<#>", "Welcome.<#>Bienvenido.")
        .replace("Don\\'t go<#>", "Don\\'t go<#>No te vayas");
    base.mode = Mode::Write;
    let written = base
        .process_other("CommonEvents.rvdata2", &bytes, Some(&tr))
        .unwrap()
        .unwrap();
    let reloaded = marshal_rs::load(written.as_ref()).unwrap();
    let events = marshal_rs::ValueRef::root(&reloaded);
    let list = events.at(1).unwrap().get("list").unwrap();
    assert_eq!(
        list.at(0).unwrap().get("parameters").unwrap().at(0).unwrap().as_str(),
        Some("shop_talk = 'Bienvenido.'")
    );
    assert_eq!(
        list.at(1).unwrap().get("parameters").unwrap().at(0).unwrap().as_str(),
        Some("shop_talk = 'No te vayas'")
    );
}
