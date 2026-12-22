mod mapping {
    use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, Mode, core::Base};
    use serde_json::{Value as Json, from_slice};

    /// `MapInfos` is a sparse array indexed by map id, with `null` for the ids that aren't maps. Maps 1, 4 and 7 are in it,
    /// with `order` disagreeing with id order.
    const MAPINFOS: &str = r#"[null,
    {"id":1,"name":"Town","order":3,"parentId":0},
    null,null,
    {"id":4,"name":"Cave","order":1,"parentId":0},
    null,null,
    {"id":7,"name":"Castle","order":2,"parentId":0}]"#;

    /// A map with one event that says `dialogue`.
    fn map_file(place: &str, dialogue: &str) -> String {
        format!(
            r#"{{"displayName":"{place}","events":[null,
    {{"id":1,"name":"EV001","x":5,"y":7,"pages":[
    {{"list":[{{"code":101,"parameters":["",0,0,2]}},
    {{"code":401,"parameters":["{dialogue}"]}},
    {{"code":0,"parameters":[]}}]}}]}}]}}"#
        )
    }

    fn three_maps() -> Vec<(&'static str, String)> {
        vec![
            ("Map001.json", map_file("Town", "Hello Town.")),
            ("Map004.json", map_file("Cave", "Hello Cave.")),
            ("Map007.json", map_file("Castle", "Hello Castle.")),
        ]
    }

    /// Reads `files` into a translation file.
    fn read_maps(files: &[(&str, String)], duplicates: DuplicateMode, map_events: bool) -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.duplicate_mode = duplicates;
        base.map_events = map_events;
        base.begin_maps(MAPINFOS.as_bytes(), None).expect("begin_maps failed");

        for (name, content) in files {
            base.process_map(name, content.as_bytes()).expect("map read failed");
        }

        String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8")
    }

    /// Writes `files` with `translation`, returning each map's new JSON, or `None` for a map that wasn't written.
    fn write_maps(files: &[(&str, String)], duplicates: DuplicateMode, translation: &str) -> Vec<Option<Json>> {
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.duplicate_mode = duplicates;
        base.begin_maps(MAPINFOS.as_bytes(), Some(translation))
            .expect("begin_maps failed");

        files
            .iter()
            .map(|(name, content)| {
                base.process_map(name, content.as_bytes())
                    .expect("map write failed")
                    .map(|data| from_slice(data.as_ref()).expect("not valid JSON"))
            })
            .collect()
    }

    /// Fills the translation column of each entry with `translate(section id, source)`; `None` leaves that entry untranslated.
    fn fill(text: &str, translate: impl Fn(u32, &str) -> Option<String>) -> String {
        const DISPLAY_NAME: &str = "<!>IN-GAME DISPLAYED NAME: ";

        let mut id = 0;
        let mut output = String::with_capacity(text.len() * 2);

        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("<!>ID<#>") {
                id = rest.trim().parse().expect("section id is not a number");
            }

            output.push_str(line);

            if let Some(source) = line.strip_suffix("<#>").filter(|source| !source.is_empty()) {
                let source = source.strip_prefix(DISPLAY_NAME).unwrap_or(source);

                if let Some(translation) = translate(id, source) {
                    output.push_str(&translation);
                }
            }

            output.push('\n');
        }

        output
    }

    /// The text of section `id`, up to the next section.
    fn section(text: &str, id: u32) -> &str {
        let start = text
            .find(&format!("<!>ID<#>{id}\n"))
            .or_else(|| text.find(&format!("<!>ID<#>{id}\r\n")))
            .unwrap_or_else(|| panic!("section {id} is missing"));
        let rest = &text[start..];
        let end = rest[1..].find("<!>ID<#>").map_or(rest.len(), |next| next + 1);

        &rest[..end]
    }

    /// The first line of dialogue (code 401) of event `event`'s first page.
    fn dialogue(map: &Json, event: usize) -> &Json {
        let list = map["events"][event]["pages"][0]["list"]
            .as_array()
            .expect("event has no command list");
        let line = list
            .iter()
            .find(|command| command["code"] == 401)
            .expect("event has no dialogue");

        &line["parameters"][0]
    }

    mod by_id {
        use super::*;

        #[test]
        fn gapped_ids_write_each_translation_to_its_own_map() {
            let files = three_maps();
            let text = read_maps(&files, DuplicateMode::Remove, false);
            let translated = fill(&text, |_, source| Some(format!("[{source}]")));

            let written = write_maps(&files, DuplicateMode::Remove, &translated);

            for (index, place) in [(0, "Town"), (1, "Cave"), (2, "Castle")] {
                let map = written[index].as_ref().expect("a translated map must be written");

                assert_eq!(map["displayName"], format!("[{place}]"), "map {index}");
                assert_eq!(dialogue(map, 1), &format!("[Hello {place}.]"), "map {index}");
            }
        }

        #[test]
        fn an_untranslated_map_in_the_middle_leaves_the_others_alone() {
            let files = three_maps();
            let text = read_maps(&files, DuplicateMode::Remove, false);
            // Map 4 gets no translations at all; 1 and 7 are translated.
            let translated = fill(&text, |id, source| (id != 4).then(|| format!("[{source}]")));

            let written = write_maps(&files, DuplicateMode::Remove, &translated);

            let town = written[0].as_ref().expect("map 1 must be written");
            let castle = written[2].as_ref().expect("map 7 must be written");
            assert_eq!(town["displayName"], "[Town]");
            assert_eq!(dialogue(town, 1), "[Hello Town.]");
            assert_eq!(castle["displayName"], "[Castle]");
            assert_eq!(dialogue(castle, 1), "[Hello Castle.]");

            // Map 4 may be left out or written back untranslated, but no other map's text may land in it.
            if let Some(cave) = &written[1] {
                let text = cave.to_string();
                assert!(!text.contains("[Town]") && !text.contains("[Castle]"), "{text}");
            }
        }

        #[test]
        fn allowed_duplicates_are_translated_per_map() {
            // The same line in two maps gets a different translation in each: each map's own section decides.
            let files = [
                ("Map001.json", map_file("Town", "Yes.")),
                ("Map007.json", map_file("Castle", "Yes.")),
            ];
            let text = read_maps(&files, DuplicateMode::Allow, false);
            let translated = fill(&text, |id, source| (source == "Yes.").then(|| format!("[{id}]")));

            let written = write_maps(&files, DuplicateMode::Allow, &translated);

            assert_eq!(dialogue(written[0].as_ref().unwrap(), 1), "[1]");
            assert_eq!(dialogue(written[1].as_ref().unwrap(), 1), "[7]");
        }

        #[test]
        fn removed_duplicates_are_translated_in_every_map_they_appear_in() {
            // With duplicates removed, the line is listed once, under the first map that has it. The second map has to find
            // that translation too, or it would be left untranslated.
            let files = [
                ("Map001.json", map_file("Town", "Yes.")),
                ("Map007.json", map_file("Castle", "Yes.")),
            ];
            let text = read_maps(&files, DuplicateMode::Remove, false);
            assert_eq!(
                text.matches("Yes.<#>").count(),
                1,
                "the duplicate was not removed:\n{text}"
            );

            // Display names are translated, as they are in a real project; only the shared line is the shared one.
            let translated = fill(&text, |_, source| {
                Some(if source == "Yes." {
                    "[shared]".to_owned()
                } else {
                    format!("[{source}]")
                })
            });
            let written = write_maps(&files, DuplicateMode::Remove, &translated);

            assert_eq!(dialogue(written[0].as_ref().unwrap(), 1), "[shared]");
            assert_eq!(dialogue(written[1].as_ref().unwrap(), 1), "[shared]");
        }

        #[test]
        fn a_map_with_nothing_translated_is_still_not_written() {
            // Map 7 has a section of its own, with an untranslated line that no other map shares: it must stay unwritten.
            let files = [
                ("Map001.json", map_file("Town", "Hello Town.")),
                ("Map007.json", map_file("", "Only here.")),
            ];
            let text = read_maps(&files, DuplicateMode::Remove, false);
            let translated = fill(&text, |id, source| (id == 1).then(|| format!("[{source}]")));

            let written = write_maps(&files, DuplicateMode::Remove, &translated);

            assert_eq!(
                dialogue(written[0].as_ref().expect("map 1 must be written"), 1),
                "[Hello Town.]"
            );
            assert!(written[1].is_none(), "a map with nothing translated was written");
        }

        /// A map whose only text is a line shared with an earlier map, and which has no display name of its own. Its section
        /// is empty once the duplicate is removed, but the line is translated in the earlier map's section, so the map must
        /// be written with it.
        #[test]
        fn a_map_whose_only_text_is_shared_with_an_earlier_map_is_still_translated() {
            let files = [
                ("Map001.json", map_file("Town", "Yes.")),
                ("Map007.json", map_file("", "Yes.")),
            ];
            let text = read_maps(&files, DuplicateMode::Remove, false);
            let translated = fill(&text, |_, source| (source == "Yes.").then(|| "[shared]".to_owned()));

            let written = write_maps(&files, DuplicateMode::Remove, &translated);

            assert_eq!(
                dialogue(written[1].as_ref().expect("map 7 must be written"), 1),
                "[shared]"
            );
        }

        #[test]
        fn events_with_gapped_ids_keep_their_own_dialogue() {
            // `events` holds nulls where ids 2, 3, 5 and 6 would be: event 4 is the fourth slot, not the second entry.
            let map = r#"{"displayName":"Town","events":[null,
    {"id":1,"name":"EV001","x":1,"y":1,"pages":[{"list":[{"code":401,"parameters":["Hello."]},{"code":0,"parameters":[]}]}]},
    null,null,
    {"id":4,"name":"EV004","x":2,"y":2,"pages":[{"list":[{"code":401,"parameters":["Hello."]},{"code":0,"parameters":[]}]}]},
    null,null,
    {"id":7,"name":"EV007","x":3,"y":3,"pages":[{"list":[{"code":401,"parameters":["Hello."]},{"code":0,"parameters":[]}]}]}]}"#;
            let files = [("Map001.json", map.to_owned())];

            let text = read_maps(&files, DuplicateMode::Allow, true);
            let count = std::sync::atomic::AtomicUsize::new(0);
            let translated = fill(&text, |_, source| {
                if source == "Hello." {
                    let n = count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    Some(format!("[E{n}]"))
                } else {
                    Some(format!("[{source}]"))
                }
            });
            let written = write_maps(&files, DuplicateMode::Allow, &translated);

            let written = written[0].as_ref().expect("the map must be written");
            assert_eq!(dialogue(written, 1), "[E1]");
            assert_eq!(dialogue(written, 4), "[E2]");
            assert_eq!(dialogue(written, 7), "[E3]");
        }

        #[test]
        fn items_with_gapped_ids_are_written_by_id() {
            let items = r#"[null,
    {"id":1,"name":"Potion","description":"Restores HP.","note":""},
    null,null,
    {"id":4,"name":"Ether","description":"Restores MP.","note":""},
    null,null,
    {"id":7,"name":"Elixir","description":"Restores all.","note":""}]"#;

            let mut base = Base::new(Mode::read(), EngineType::MVMZ);
            let data = base
                .process_other("Items.json", items.as_bytes(), None)
                .expect("read failed")
                .expect("nothing was processed");
            let text = String::from_utf8(data.as_ref().to_vec()).expect("not UTF-8");

            // Translate items 1 and 7, leave 4 untranslated.
            let translated = fill(&text, |_, source| {
                (!matches!(source, "Ether" | "Restores MP.")).then(|| format!("[{source}]"))
            });

            let mut base = Base::new(Mode::Write, EngineType::MVMZ);
            let data = base
                .process_other("Items.json", items.as_bytes(), Some(&translated))
                .expect("write failed")
                .expect("nothing was processed");
            let json: Json = from_slice(data.as_ref()).expect("not valid JSON");

            assert_eq!(json[1]["name"], "[Potion]");
            assert_eq!(json[1]["description"], "[Restores HP.]");
            assert_eq!(json[4]["name"], "Ether");
            assert_eq!(json[4]["description"], "Restores MP.");
            assert_eq!(json[7]["name"], "[Elixir]");
            assert_eq!(json[7]["description"], "[Restores all.]");
        }

        #[test]
        fn appending_a_map_between_translated_ones_keeps_their_translations() {
            let all = three_maps();
            let first = read_maps(&[all[0].clone(), all[2].clone()], DuplicateMode::Remove, false);
            let first = fill(&first, |_, source| Some(format!("[{source}]")));

            // Map 4 is new: reading all three in append mode must add it without disturbing 1 and 7.
            let mut base = Base::new(
                Mode::Read {
                    append: true,
                    force: false,
                },
                EngineType::MVMZ,
            );
            base.begin_maps(MAPINFOS.as_bytes(), Some(&first))
                .expect("begin_maps failed");
            for (name, content) in &all {
                base.process_map(name, content.as_bytes()).expect("map read failed");
            }
            let appended = String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8");

            assert!(section(&appended, 1).contains("<#>[Hello Town.]"), "{appended}");
            assert!(section(&appended, 7).contains("<#>[Hello Castle.]"), "{appended}");
            assert!(section(&appended, 4).contains("Hello Cave."), "{appended}");
            assert!(!section(&appended, 4).contains("[Hello Cave.]"), "{appended}");
        }

        #[test]
        fn a_translation_file_with_crlf_line_endings_writes_clean_text() {
            let files = three_maps();
            let text = read_maps(&files, DuplicateMode::Remove, false);
            let translated = fill(&text, |_, source| Some(format!("[{source}]"))).replace('\n', "\r\n");

            let written = write_maps(&files, DuplicateMode::Remove, &translated);

            let town = written[0].as_ref().expect("map 1 must be written");
            assert_eq!(town["displayName"], "[Town]");
            assert_eq!(dialogue(town, 1), "[Hello Town.]");
        }

        #[test]
        fn a_translation_file_with_a_byte_order_mark_still_writes_every_map() {
            // Notepad saves UTF-8 with a BOM. The first section's id line then doesn't start where the parser looks for it,
            // which silently drops that section.
            let files = three_maps();
            let text = read_maps(&files, DuplicateMode::Remove, false);
            let translated = format!("\u{feff}{}", fill(&text, |_, source| Some(format!("[{source}]"))));

            let written = write_maps(&files, DuplicateMode::Remove, &translated);

            let town = written[0]
                .as_ref()
                .expect("map 1 must be written even with a BOM in front of the file");
            assert_eq!(dialogue(town, 1), "[Hello Town.]");
        }

        #[test]
        fn marshal_map_info_without_name_and_order_defaults_to_empty_and_zero() {
            let mut infos_arena = marshal_rs::arena::Arena::builder();
            let info_obj = infos_arena.push_object(b"RPG::MapInfo".to_vec(), &[]).unwrap();
            let key = infos_arena.push_fixnum(1);
            let infos_hash = infos_arena.push_hash(&[(key, info_obj)], None).unwrap();
            infos_arena.set_root(infos_hash);
            let mapinfos = marshal_rs::dump(&infos_arena);

            let mut map_arena = marshal_rs::arena::Arena::builder();
            let code = map_arena.push_fixnum(401);
            let line = map_arena.push_string("Hello.".to_owned());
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
            let ev_key = map_arena.push_fixnum(1);
            let events = map_arena.push_hash(&[(ev_key, event)], None).unwrap();
            let map_root = map_arena
                .push_object(b"RPG::Map".to_vec(), &[(b"@events".to_vec(), events)])
                .unwrap();
            map_arena.set_root(map_root);
            let map_bytes = marshal_rs::dump(&map_arena);

            let mut base = Base::new(Mode::read(), EngineType::VXAce);
            base.begin_maps(&mapinfos, None).unwrap();
            base.process_map("Map001.rvdata2", &map_bytes).unwrap();
            let extracted = String::from_utf8(base.finish_maps().as_ref().to_vec()).unwrap();

            assert!(extracted.contains("<!>ID<#>1\n"), "{extracted}");
            assert!(extracted.contains("<!>ORDER<#>0\n"), "{extracted}");
            assert!(!extracted.contains("<!>NAME<#>"), "{extracted}");
            assert!(extracted.contains("Hello.<#>"), "{extracted}");
        }
    }
}

mod cache {
    // When a read leaves `maps.txt` alone, and when it must rebuild it: with duplicates removed the map set is one cache
    // unit, so removing or renaming a map re-reads every map.

    use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, FileFlags, Mode, Processor};
    use std::{
        fs::{create_dir_all, read_to_string, remove_dir_all, remove_file, rename, write},
        path::{Path, PathBuf},
    };

    const FORCE: Mode = Mode::Read {
        append: false,
        force: true,
    };
    const APPEND: Mode = Mode::Read {
        append: true,
        force: false,
    };

    fn workspace(tag: &str) -> PathBuf {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("map_cache").join(tag);
        let _ = remove_dir_all(&path);
        create_dir_all(&path).unwrap();
        path
    }

    /// Two maps sharing a line, and a catalog that also lists a third map no file exists for yet.
    fn translated_game(tag: &str) -> (PathBuf, PathBuf, Processor) {
        let root = workspace(tag);
        let (source, text) = (root.join("data"), root.join("text"));
        create_dir_all(&source).unwrap();
        write(
            source.join("MapInfos.json"),
            r#"[null,{"id":1,"name":"M1","order":1},{"id":2,"name":"M2","order":2},{"id":3,"name":"M3","order":3}]"#,
        )
        .unwrap();

        for (id, line) in [(1, "One"), (2, "Two")] {
            let map = serde_json::json!({"events": [null, {"id": 1, "pages": [
                {"list": [{"code": 401, "parameters": ["Shared"]}]},
                {"list": [{"code": 401, "parameters": [line]}]}
            ]}]});
            write(source.join(format!("Map{id:03}.json")), map.to_string()).unwrap();
        }

        let mut processor = Processor {
            mode: FORCE,
            file_flags: FileFlags::Map,
            duplicate_mode: DuplicateMode::Remove,
            ..Default::default()
        };
        processor.process(EngineType::MVMZ, &source, &text, None).unwrap();

        let file = text.join("maps.txt");
        let mut translation = read_to_string(&file).unwrap();
        for line in ["Shared", "One", "Two"] {
            translation = translation.replace(&format!("{line}<#>"), &format!("{line}<#>[{line}]"));
        }
        write(&file, translation).unwrap();
        processor.mode = APPEND;

        (source, text, processor)
    }

    #[test]
    fn removing_a_map_moves_its_shared_line_to_the_map_that_still_has_it() {
        let (source, text, mut processor) = translated_game("removed");
        remove_file(source.join("Map001.json")).unwrap();
        processor.process(EngineType::MVMZ, &source, &text, None).unwrap();

        assert_eq!(
            read_to_string(text.join("maps.txt")).unwrap(),
            concat!(
                "<!>ID<#>2\n<!>NAME<#>M2\n<!>ORDER<#>2\nShared<#>[Shared]\nTwo<#>[Two]\n",
                "<!>ID<#>1\n<!>NAME<#>M1\n<!>ORDER<#>1\nOne<#>[One]"
            )
        );
    }

    #[test]
    fn renaming_a_map_file_rereads_the_set_and_keeps_every_translation() {
        let (source, text, mut processor) = translated_game("renamed");
        // The same number of maps, one of them under a name that was never hashed.
        rename(source.join("Map002.json"), source.join("Map003.json")).unwrap();
        processor.process(EngineType::MVMZ, &source, &text, None).unwrap();

        let output = read_to_string(text.join("maps.txt")).unwrap();
        let (_, third) = output.split_once("<!>ID<#>3").expect("map 3 was not read");
        assert!(third.contains("Two<#>[Two]"), "{output}");

        for line in ["Shared<#>[Shared]", "One<#>[One]", "Two<#>[Two]"] {
            assert_eq!(output.matches(line).count(), 1, "{line}:\n{output}");
        }
    }

    #[test]
    fn an_rm2k_append_over_unchanged_maps_leaves_the_file_alone() {
        let text = workspace("rm2k-unchanged").join("text");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K");
        let mut processor = Processor {
            mode: FORCE,
            file_flags: FileFlags::Map,
            duplicate_mode: DuplicateMode::Remove,
            read_encoding: Some(encoding_rs::WINDOWS_1252),
            ..Default::default()
        };
        processor.process(EngineType::RM2K, &source, &text, None).unwrap();

        // Any rewrite would normalise the file, dropping the blank line.
        let file = text.join("maps.txt");
        let edited = format!("{}\n\n", read_to_string(&file).unwrap());
        write(&file, &edited).unwrap();

        processor.mode = APPEND;
        processor.process(EngineType::RM2K, &source, &text, None).unwrap();

        assert_eq!(read_to_string(&file).unwrap(), edited);
    }

    #[test]
    fn a_plain_rm2k_read_does_not_overwrite_the_maps_file() {
        let text = workspace("rm2k-plain").join("text");
        create_dir_all(&text).unwrap();
        let file = text.join("maps.txt");
        write(&file, "my translation").unwrap();

        Processor {
            file_flags: FileFlags::Map,
            read_encoding: Some(encoding_rs::WINDOWS_1252),
            ..Default::default()
        }
        .process(
            EngineType::RM2K,
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K"),
            &text,
            None,
        )
        .unwrap();

        assert_eq!(read_to_string(&file).unwrap(), "my translation");
    }
}

mod display_name {
    // A map's display name is written back only when it has a translation: translating a map's text must not blank the
    // name the player sees.

    use rvpacker_txt_rs_lib::{EngineType, Error, Mode, core::Base};
    use serde_json::{Value as Json, from_slice};

    const MAP: &str = r#"{"displayName":"Town","events":[null,
    {"id":1,"name":"EV001","x":5,"y":7,"pages":[
    {"list":[{"code":101,"parameters":["",0,0,2]},
    {"code":401,"parameters":["Hello there."]},
    {"code":0,"parameters":[]}]}]}]}"#;

    const MAPINFOS: &str = r#"[null,{"id":1,"name":"Town","order":1,"parentId":0}]"#;

    fn read() -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), None).expect("begin_maps failed");
        base.process_map("Map001.json", MAP.as_bytes()).expect("read failed");

        String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8")
    }

    fn write(text: &str) -> Json {
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), Some(text))
            .expect("begin_maps failed");

        let data = base
            .process_map("Map001.json", MAP.as_bytes())
            .expect("write failed")
            .expect("the map was not written");

        from_slice(data.as_ref()).expect("not valid JSON")
    }

    #[test]
    fn an_untranslated_display_name_is_left_as_it_is() {
        let text = read().replace("Hello there.<#>", "Hello there.<#>Hi there.");
        let json = write(&text);

        assert_eq!(json["displayName"], "Town", "{text}");
    }

    #[test]
    fn a_map_before_begin_maps_is_an_error() {
        let result = Base::new(Mode::read(), EngineType::MVMZ).process_map("Map001.json", b"{}");

        assert!(matches!(result, Err(Error::MapsNotBegun)));
    }

    #[test]
    fn a_map_after_another_file_kind_without_begin_maps_is_an_error() {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.begin_maps(br#"[null,{"id":1,"name":"Town","order":1}]"#, None)
            .unwrap();
        base.process_other("Actors.json", b"[null]", None).unwrap();

        let result = base.process_map("Map001.json", b"{}");

        assert!(matches!(result, Err(Error::MapsNotBegun)));
    }

    #[test]
    fn a_map_with_nothing_to_translate_is_neither_listed_nor_written() {
        let infos = br#"[null,{"id":1,"name":"Town","order":1}]"#;
        let game = br#"{"displayName":"","events":false}"#;

        let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
        reader.begin_maps(infos, None).unwrap();
        reader.process_map("Map001.json", game).unwrap();
        assert!(reader.finish_maps().as_ref().is_empty());

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(infos, Some("<!>ID<#>1\nHi<#>Salut")).unwrap();
        assert!(writer.process_map("Map001.json", game).unwrap().is_none());
    }

    #[test]
    fn a_display_name_line_without_a_translation_column_leaves_the_name() {
        let infos = br#"[null,{"id":1,"name":"Two\nlines","order":1}]"#;
        let game =
            br#"{"displayName":"Town","events":[null,{"id":1,"pages":[{"list":[{"code":401,"parameters":["Hi"]}]}]}]}"#;

        let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
        reader.begin_maps(infos, None).unwrap();
        reader.process_map("Map001.json", game).unwrap();
        let extracted = String::from_utf8(reader.finish_maps().as_ref().to_vec()).unwrap();
        // A map name holding a line break stays on its comment line.
        assert!(extracted.contains("<!>NAME<#>Two\\#lines\n"), "{extracted}");

        let translation = "<!>ID<#>1\n<!>IN-GAME DISPLAYED NAME: Town\nHi<#>Salut";
        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(infos, Some(translation)).unwrap();
        let written = writer.process_map("Map001.json", game).unwrap().unwrap();

        assert_eq!(
            written.as_ref(),
            String::from_utf8_lossy(game).replace("\"Hi\"", "\"Salut\"").as_bytes()
        );
    }

    #[test]
    fn a_stale_display_name_translation_does_not_write_an_unchanged_map() {
        let infos = br#"[null,{"id":1,"name":"Town","order":1}]"#;
        let game =
            br#"{"displayName":"Town","events":[null,{"id":1,"pages":[{"list":[{"code":401,"parameters":["Hi"]}]}]}]}"#;
        let translation = "<!>ID<#>1\n<!>IN-GAME DISPLAYED NAME: OldTown<#>NewTown\nHi<#>";

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(infos, Some(translation)).unwrap();
        assert!(writer.process_map("Map001.json", game).unwrap().is_none());
    }
}

mod display_name_encoding {
    // A map's display name is untagged text like any other, so it is read in the read encoding.

    use marshal_rs::arena::Arena;
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    fn map_with_display_name(display_name: Vec<u8>) -> Vec<u8> {
        let mut arena = Arena::builder();

        let code = arena.push_fixnum(0);
        let params = arena.push_array(&[]).unwrap();
        let end = arena
            .push_object(
                b"RPG::EventCommand".to_vec(),
                &[(b"@code".to_vec(), code), (b"@parameters".to_vec(), params)],
            )
            .unwrap();
        let list = arena.push_array(&[end]).unwrap();
        let page = arena
            .push_object(b"RPG::Event::Page".to_vec(), &[(b"@list".to_vec(), list)])
            .unwrap();
        let pages = arena.push_array(&[page]).unwrap();

        let event_id = arena.push_fixnum(1);
        let event_name = arena.push_string("EV001".to_owned());
        let event = arena
            .push_object(
                b"RPG::Event".to_vec(),
                &[
                    (b"@id".to_vec(), event_id),
                    (b"@name".to_vec(), event_name),
                    (b"@pages".to_vec(), pages),
                ],
            )
            .unwrap();
        let key = arena.push_fixnum(1);
        let events = arena.push_hash(&[(key, event)], None).unwrap();

        let name = arena.push_bytes(display_name);
        let map = arena
            .push_object(
                b"RPG::Map".to_vec(),
                &[(b"@events".to_vec(), events), (b"@display_name".to_vec(), name)],
            )
            .unwrap();
        arena.set_root(map);

        marshal_rs::dump(&arena)
    }

    fn mapinfos(name: Vec<u8>, encoding: &[u8]) -> Vec<u8> {
        let mut arena = Arena::builder();

        let name = arena.push_str_with_encoding_name(name, encoding);
        let order = arena.push_fixnum(1);
        let info = arena
            .push_object(
                b"RPG::MapInfo".to_vec(),
                &[(b"@name".to_vec(), name), (b"@order".to_vec(), order)],
            )
            .unwrap();
        let key = arena.push_fixnum(1);
        let root = arena.push_hash(&[(key, info)], None).unwrap();
        arena.set_root(root);

        marshal_rs::dump(&arena)
    }

    #[test]
    fn a_display_name_is_read_in_the_read_encoding() {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("勇者の町");
        let content = map_with_display_name(bytes.into_owned());

        let mut base = Base::new(Mode::read(), EngineType::XP);
        base.set_read_encoding(Some(encoding_rs::SHIFT_JIS));
        base.begin_maps(&mapinfos(b"Town".to_vec(), b"UTF-8"), None)
            .expect("begin_maps failed");
        base.process_map("Map001.rxdata", &content).expect("read failed");

        let text = String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8");
        assert!(text.contains("勇者の町"), "{text}");
    }

    #[test]
    fn vx_ace_catalog_names_use_their_tag_and_report_errors_against_mapinfos() {
        let name = "勇者の町";
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(name);
        let map = map_with_display_name(b"Town".to_vec());

        let mut base = Base::new(Mode::read(), EngineType::VXAce);
        base.set_read_encoding(Some(encoding_rs::WINDOWS_1252));
        base.begin_maps(&mapinfos(bytes.into_owned(), b"Windows-31J"), None)
            .unwrap();
        base.process_map("Map001.rvdata2", &map).unwrap();
        let text = String::from_utf8(base.finish_maps().as_ref().to_vec()).unwrap();
        assert!(text.contains(&format!("<!>NAME<#>{name}")));

        base.begin_maps(&mapinfos(vec![0xff], b"UTF-8"), None).unwrap();
        let result = base.process_map("Map001.rvdata2", &map);
        assert!(
            matches!(result, Err(rvpacker_txt_rs_lib::Error::InvalidText { file, .. }) if file == "MapInfos.rvdata2")
        );
    }
}

mod skipped {
    // Maps listed in `skip_maps` or `skip_events` are carried over by purge and append: their sections stay as they are,
    // and with duplicates removed their lines are neither dropped nor repeated under another map.

    use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, FileFlags, Mode, Processor, RPGMFileType};
    use std::{
        fs::{create_dir_all, read, read_dir, read_to_string, remove_dir_all, write},
        path::{Path, PathBuf},
    };

    const APPEND: Mode = Mode::Read {
        append: true,
        force: true,
    };
    const FORCE: Mode = Mode::Read {
        append: false,
        force: true,
    };

    fn workspace(tag: &str) -> PathBuf {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("skipped_maps").join(tag);
        let _ = remove_dir_all(&path);
        create_dir_all(&path).unwrap();
        path
    }

    /// Three maps; the first two share a line.
    fn mv_game(root: &Path) -> PathBuf {
        let source = root.join("data");
        create_dir_all(&source).unwrap();
        write(
            source.join("MapInfos.json"),
            r#"[null,{"id":1,"name":"M1","order":1},{"id":2,"name":"M2","order":2},{"id":3,"name":"M3","order":3}]"#,
        )
        .unwrap();

        for (id, lines) in [(1, &["Shared", "One"][..]), (2, &["Shared", "Two"]), (3, &["Three"])] {
            let pages: Vec<_> = lines
                .iter()
                .map(|line| serde_json::json!({"list": [{"code": 401, "parameters": [line]}]}))
                .collect();
            let map = serde_json::json!({"events": [null, {"id": 1, "pages": pages}]});
            write(source.join(format!("Map{id:03}.json")), map.to_string()).unwrap();
        }

        source
    }

    /// A `maps.txt` with the given rows under each map's header.
    fn maps_txt(sections: [&[&str]; 3]) -> String {
        sections
            .iter()
            .zip(1..)
            .map(|(rows, id)| {
                let header = format!("<!>ID<#>{id}\n<!>NAME<#>M{id}\n<!>ORDER<#>{id}");
                std::iter::once(header.as_str())
                    .chain(rows.iter().copied())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The two ways of naming map `id` as skipped.
    fn skipping(mut processor: Processor, kind: RPGMFileType, id: u32, through_events: bool) -> Processor {
        if through_events {
            processor.skip_events = vec![(kind, vec![id])];
        } else {
            processor.skip_maps = vec![id];
        }

        processor
    }

    /// Runs `mode` over `translation` for the MV game with map `skipped` skipped, returning the new `maps.txt`.
    fn rewrite(
        tag: &str,
        mode: Mode,
        duplicates: DuplicateMode,
        skipped: u32,
        through_events: bool,
        translation: &str,
    ) -> String {
        let root = workspace(tag);
        let source = mv_game(&root);
        let text = root.join("text");
        create_dir_all(&text).unwrap();
        write(text.join("maps.txt"), translation).unwrap();

        let processor = Processor {
            mode,
            file_flags: FileFlags::Map,
            duplicate_mode: duplicates,
            ..Default::default()
        };
        skipping(processor, RPGMFileType::Map, skipped, through_events)
            .process(EngineType::MVMZ, &source, &text, None)
            .unwrap();

        read_to_string(text.join("maps.txt")).unwrap()
    }

    #[test]
    fn a_purge_leaves_a_skipped_maps_section_untouched() {
        let translation = maps_txt([&["Shared<#>S1", "One<#>"], &["Shared<#>", "Two<#>D"], &["Three<#>"]]);
        let purged = concat!(
            "<!>ID<#>1\n<!>NAME<#>M1\n<!>ORDER<#>1\nShared<#>S1\n",
            "<!>ID<#>2\n<!>NAME<#>M2\n<!>ORDER<#>2\nShared<#>\nTwo<#>D",
        );

        for through_events in [false, true] {
            for duplicates in [DuplicateMode::Allow, DuplicateMode::Remove] {
                assert_eq!(
                    rewrite("purge", Mode::Purge, duplicates, 2, through_events, &translation),
                    purged,
                    "{duplicates:?}, through skip_events: {through_events}"
                );
            }
        }
    }

    #[test]
    fn a_deduplicated_append_does_not_repeat_a_skipped_maps_lines() {
        // The shared line is listed under the skipped map 1, so map 2 must not list it again.
        let translation = maps_txt([&["Shared<#>S", "One<#>O"], &["Two<#>D"], &["Three<#>H"]]);

        for through_events in [false, true] {
            assert_eq!(
                rewrite("held", APPEND, DuplicateMode::Remove, 1, through_events, &translation),
                translation,
                "through skip_events: {through_events}"
            );
        }
    }

    #[test]
    fn a_deduplicated_append_keeps_a_translation_outside_the_skipped_map() {
        // The skipped map lists the shared line untranslated; map 2's section holds the translation, which must survive.
        let translation = maps_txt([&["Shared<#>", "One<#>O"], &["Shared<#>T", "Two<#>D"], &["Three<#>H"]]);

        for through_events in [false, true] {
            assert_eq!(
                rewrite(
                    "elsewhere",
                    APPEND,
                    DuplicateMode::Remove,
                    1,
                    through_events,
                    &translation
                ),
                translation,
                "through skip_events: {through_events}"
            );
        }
    }

    /// Runs a read, an append, a purge and a write of the RM2K fixture with map 2 skipped, returning `maps.txt` after each
    /// of the first three and the written files.
    fn rm2k_lifecycle(through_events: bool) -> (Vec<String>, Vec<(String, Vec<u8>)>) {
        let root = workspace(if through_events { "rm2k-events" } else { "rm2k-maps" });
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K");
        let (text, output) = (root.join("text"), root.join("out"));
        let maps_path = text.join("maps.txt");
        let processor = Processor {
            file_flags: FileFlags::Map,
            read_encoding: Some(encoding_rs::WINDOWS_1252),
            write_encoding: Some(encoding_rs::WINDOWS_1252),
            ..Default::default()
        };
        let mut processor = skipping(processor, RPGMFileType::Rm2kMap, 2, through_events);
        let mut snapshots = Vec::new();
        let mut run = |mode: Mode| {
            processor.mode = mode;
            processor
                .process(EngineType::RM2K, &source, &text, Some(&output))
                .unwrap();
            read_to_string(&maps_path).unwrap()
        };

        let first = run(FORCE);
        assert!(!first.contains("<!>ID<#>2\n"), "the skipped map was read");
        snapshots.push(first);

        // A section for the skipped map, which every later run has to carry over.
        let translated = std::iter::once("<!>ID<#>2\nHeld<#>Tenu\nBlank<#>".to_owned())
            .chain(snapshots[0].lines().map(|line| {
                if line.ends_with("<#>") {
                    format!("{line}T")
                } else {
                    line.to_owned()
                }
            }))
            .collect::<Vec<_>>()
            .join("\n");
        write(&maps_path, translated).unwrap();

        snapshots.push(run(APPEND));
        snapshots.push(run(Mode::Purge));
        run(Mode::Write);

        let mut written: Vec<_> = read_dir(&output)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (name, read(path).unwrap())
            })
            .collect();
        written.sort();

        (snapshots, written)
    }

    #[test]
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    fn rm2k_maps_skipped_through_skip_events_behave_like_skip_maps() {
        let (maps, written) = rm2k_lifecycle(false);
        let (events, written_through_events) = rm2k_lifecycle(true);

        for snapshot in &maps[1..] {
            assert!(
                snapshot.contains("<!>ID<#>2\nHeld<#>Tenu\nBlank<#>\n"),
                "the skipped section changed:\n{snapshot}"
            );
        }
        assert_eq!(events, maps);

        assert!(
            written.iter().any(|(name, _)| name.ends_with(".lmu")),
            "nothing was written"
        );
        assert!(
            written.iter().all(|(name, _)| name != "Map0002.lmu"),
            "the skipped map was written"
        );
        assert_eq!(written_through_events, written);
    }

    #[test]
    fn a_deduplicated_append_with_map_events_omits_empty_headers_for_skipped_lines() {
        use rvpacker_txt_rs_lib::core::Base;

        let mapinfos = br#"[null,{"id":1,"name":"M1","order":1},{"id":2,"name":"M2","order":2}]"#;
        let map1 = br#"{"displayName":"","events":[null,{"id":1,"name":"E1","x":1,"y":1,"pages":[{"list":[{"code":401,"parameters":["Shared"]}]}]}]}"#;
        let map2 = br#"{"displayName":"","events":[null,{"id":1,"name":"Npc1","x":2,"y":3,"pages":[{"list":[{"code":401,"parameters":["Shared"]}]}]}]}"#;

        let initial = "<!>ID<#>1\n<!>NAME<#>M1\n<!>ORDER<#>1\nShared<#>";
        let mut base = Base::new(APPEND, EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Remove;
        base.map_events = true;
        base.skip_maps.insert(1);
        base.begin_maps(mapinfos, Some(initial)).unwrap();
        base.process_map("Map001.json", map1).unwrap();
        base.process_map("Map002.json", map2).unwrap();

        let text = String::from_utf8(base.finish_maps().as_ref().to_vec()).unwrap();
        assert!(!text.contains("<!>ID<#>2"), "{text}");
        assert!(!text.contains("<!>EVENT ID<#>"), "{text}");
    }

    #[test]
    fn cleared_display_name_is_dropped_from_metadata_on_append() {
        use rvpacker_txt_rs_lib::core::Base;

        let mapinfos = br#"[null,{"id":1,"name":"M1","order":1}]"#;
        let v1 = br#"{"displayName":"Village","events":[null,{"id":1,"name":"E","x":0,"y":0,"pages":[{"list":[{"code":401,"parameters":["Hi"]}]}]}]}"#;
        let v2 = br#"{"displayName":"","events":[null,{"id":1,"name":"E","x":0,"y":0,"pages":[{"list":[{"code":401,"parameters":["Hi"]}]}]}]}"#;

        let mut initial_base = Base::new(Mode::read(), EngineType::MVMZ);
        initial_base.begin_maps(mapinfos, None).unwrap();
        initial_base.process_map("Map001.json", v1).unwrap();
        let initial = String::from_utf8(initial_base.finish_maps().as_ref().to_vec())
            .unwrap()
            .replace("Village<#>", "Village<#>Villaggio");

        let mut append_base = Base::new(APPEND, EngineType::MVMZ);
        append_base.begin_maps(mapinfos, Some(&initial)).unwrap();
        append_base.process_map("Map001.json", v2).unwrap();
        let appended = String::from_utf8(append_base.finish_maps().as_ref().to_vec()).unwrap();

        assert!(!appended.contains("IN-GAME DISPLAYED NAME"), "{appended}");
    }

    #[test]
    fn allow_duplicate_append_skips_rewriting_unchanged_maps_txt() {
        let root = workspace("allow_noop");
        let source = mv_game(&root);
        let text = root.join("text");
        let maps_txt_path = text.join("maps.txt");

        let mut processor = Processor {
            mode: Mode::Read {
                append: false,
                force: false,
            },
            file_flags: FileFlags::Map,
            ..Default::default()
        };
        processor.process(EngineType::MVMZ, &source, &text, None).unwrap();

        // Marker left in maps.txt stays untouched when append finds no changed catalog or map files.
        let untouched = format!("{}\n# sentinel", read_to_string(&maps_txt_path).unwrap());
        write(&maps_txt_path, &untouched).unwrap();

        processor.mode = Mode::Read {
            append: true,
            force: false,
        };
        processor.process(EngineType::MVMZ, &source, &text, None).unwrap();

        assert_eq!(read_to_string(&maps_txt_path).unwrap(), untouched);
    }

    #[test]
    fn dedup_append_without_map_events_preserves_event_headers() {
        let map_infos = br#"[null, {"id": 1, "name": "Town"}]"#;
        let map_json = br#"{
            "displayName": "",
            "events": [null, {
                "id": 1, "name": "Guard", "x": 2, "y": 3,
                "pages": [{"list": [{"code": 401, "indent": 0, "parameters": ["Hello!"]}]}]
            }]
        }"#;

        let mut b1 = rvpacker_txt_rs_lib::core::Base::new(Mode::read(), EngineType::MVMZ);
        b1.map_events = true;
        b1.begin_maps(map_infos, None).unwrap();
        b1.process_map("Map001.json", map_json).unwrap();
        let initial = String::from_utf8(b1.finish_maps().as_ref().to_vec()).unwrap();
        assert!(initial.contains("<!>EVENT ID<#>1"), "{initial}");

        let mut b2 = rvpacker_txt_rs_lib::core::Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::MVMZ,
        );
        b2.duplicate_mode = DuplicateMode::Remove;
        b2.map_events = false;
        b2.begin_maps(map_infos, Some(&initial)).unwrap();
        b2.process_map("Map001.json", map_json).unwrap();
        let after = String::from_utf8(b2.finish_maps().as_ref().to_vec()).unwrap();
        assert!(after.contains("<!>EVENT ID<#>1"), "{after}");
        assert!(after.contains("<!>EVENT NAME<#>Guard"), "{after}");
        assert!(after.contains("<!>EVENT POS<#>2,3"), "{after}");
    }

    #[test]
    fn begin_maps_does_not_permanently_mutate_map_events() {
        let map_infos = br#"[null, {"id": 1, "name": "Town"}]"#;
        let map_json = br#"{
            "displayName": "",
            "events": [null, {
                "id": 1, "name": "Guard", "x": 2, "y": 3,
                "pages": [{"list": [{"code": 401, "indent": 0, "parameters": ["Hello"]}]}]
            }]
        }"#;
        let existing = "<!>ID<#>1\n<!>EVENT ID<#>1\n<!>EVENT NAME<#>Guard\n<!>EVENT POS<#>2,3\nHello<#>\n";

        let mut base = rvpacker_txt_rs_lib::core::Base::new(
            Mode::Read {
                append: true,
                force: true,
            },
            EngineType::MVMZ,
        );
        base.map_events = false;
        base.begin_maps(map_infos, Some(existing)).unwrap();
        assert!(!base.map_events);

        base.mode = Mode::read();
        base.begin_maps(map_infos, None).unwrap();
        base.process_map("Map001.json", map_json).unwrap();
        let out = String::from_utf8(base.finish_maps().as_ref().to_vec()).unwrap();
        assert!(!out.contains("<!>EVENT ID"), "{out}");
    }
}

#[test]
fn marshal_mapinfos_nil_entry_is_skipped_as_unused() {
    use marshal_rs::Arena;
    use rvpacker_txt_rs_lib::{EngineType, Mode};

    let mut mi = Arena::builder();
    let k1 = mi.push_fixnum(1);
    let nil = mi.push_nil();
    let hash = mi.push_hash(&[(k1, nil)], None).unwrap();
    mi.set_root(hash);
    let mi_bytes = marshal_rs::dump(&mi);

    let mut map = Arena::builder();
    let name = map.push_string("Hidden".to_owned());
    let root = map
        .push_object(b"RPG::Map".to_vec(), &[(b"@display_name".to_vec(), name)])
        .unwrap();
    map.set_root(root);
    let map_bytes = marshal_rs::dump(&map);

    let mut base = rvpacker_txt_rs_lib::core::Base::new(Mode::read(), EngineType::VXAce);
    base.begin_maps(&mi_bytes, None).unwrap();
    base.process_map("Map001.rvdata2", &map_bytes).unwrap();
    let out = String::from_utf8(base.finish_maps().as_ref().to_vec()).unwrap();
    assert!(!out.contains("Hidden"), "{out}");
}
