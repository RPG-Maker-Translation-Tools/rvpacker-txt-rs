use rvpacker_txt_rs_lib::{EngineType, Error, Mode, core::Base};
use serde_json::{Value as Json, from_slice};

const ACTORS: &str = r#"[null,
{"id":1,"name":"Alice","nickname":"the Brave","description":"A girl from town.","note":""},
{"id":2,"name":"Bob","nickname":"","description":"Second line\nof two.","note":""}]"#;

const MAPINFOS: &str = r#"[null,{"id":1,"name":"Town","order":1,"parentId":0}]"#;

const MAP001: &str = r#"{"displayName":"Riverside","events":[null,
{"id":1,"name":"EV001","x":5,"y":7,"pages":[
{"list":[{"code":101,"parameters":["",0,0,2]},
{"code":401,"parameters":["Hello there."]},
{"code":401,"parameters":["Second page of text."]},
{"code":0,"parameters":[]}]}]}]}"#;

/// Reads a file into its translation text.
fn read_other(filename: &str, content: &str) -> String {
    let mut base = Base::new(Mode::read(), EngineType::MVMZ);
    let data = base
        .process_other(filename, content.as_bytes(), None)
        .expect("read failed")
        .expect("nothing was processed");

    String::from_utf8(data.as_ref().to_vec()).expect("translation is not UTF-8")
}

/// Writes a filled-in translation back into the file, returning the new JSON.
fn write_other(filename: &str, content: &str, translation: &str) -> Json {
    let mut base = Base::new(Mode::Write, EngineType::MVMZ);
    let data = base
        .process_other(filename, content.as_bytes(), Some(translation))
        .expect("write failed")
        .expect("nothing was processed");

    from_slice(data.as_ref()).expect("written file is not valid JSON")
}

/// Fills every entry's translation column by applying `translate` to the source.
///
/// The display name is a metadata line that carries its own translation after the
/// separator, so its marker is stripped before the source reaches `translate`.
fn translate_all(text: &str, translate: impl Fn(&str) -> String) -> String {
    const DISPLAY_NAME: &str = "<!>IN-GAME DISPLAYED NAME: ";

    let mut output = String::with_capacity(text.len() * 2);

    for line in text.lines() {
        if let Some(source) = line.strip_suffix("<#>")
            && !source.is_empty()
        {
            let source = source.strip_prefix(DISPLAY_NAME).unwrap_or(source);

            output.push_str(line);
            output.push_str(&translate(source));
        } else {
            output.push_str(line);
        }

        output.push('\n');
    }

    output
}

mod other_files {
    use super::*;

    #[test]
    fn reading_collects_every_translatable_field() {
        let text = read_other("Actors.json", ACTORS);

        // Each object opens with its id and name.
        assert!(text.contains("<!>ID<#>1"));
        assert!(text.contains("<!>NAME<#>Alice"));
        assert!(text.contains("<!>ID<#>2"));
        assert!(text.contains("<!>NAME<#>Bob"));

        // Every non-empty field becomes an untranslated entry.
        assert!(text.contains("Alice<#>\n"));
        assert!(text.contains("the Brave<#>\n"));
        assert!(text.contains("A girl from town.<#>\n"));

        // Empty fields are not entries.
        assert!(!text.lines().any(|line| line == "<#>"));

        // Line breaks are stored as the library's marker, not raw.
        assert!(text.contains(r"Second line\#of two.<#>"));
        assert!(!text.lines().any(str::is_empty));
    }

    #[test]
    fn writing_puts_the_translations_back() {
        let text = read_other("Actors.json", ACTORS);
        let translated = translate_all(&text, |source| format!("[{source}]"));

        let json = write_other("Actors.json", ACTORS, &translated);

        assert_eq!(json[1]["name"], "[Alice]");
        assert_eq!(json[1]["nickname"], "[the Brave]");
        assert_eq!(json[1]["description"], "[A girl from town.]");
        assert_eq!(json[2]["name"], "[Bob]");

        // The marker is turned back into a real line break, and the entry keeps
        // its shape across the round trip.
        assert_eq!(json[2]["description"], "[Second line\nof two.]");

        // Untouched fields stay untouched, ids included.
        assert_eq!(json[1]["id"], 1);
        assert_eq!(json[2]["nickname"], "");
    }

    #[test]
    fn a_wholly_untranslated_file_writes_nothing() {
        // Every entry is unused, so there is nothing to rewrite.
        let text = read_other("Actors.json", ACTORS);
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);

        let data = base
            .process_other("Actors.json", ACTORS.as_bytes(), Some(&text))
            .expect("write failed");

        assert!(data.is_none());
    }

    #[test]
    fn untranslated_fields_keep_their_original_text() {
        let text = read_other("Actors.json", ACTORS);
        // Only Alice's name is filled in.
        let translated = translate_all(&text, |source| {
            if source == "Alice" {
                "Алиса".to_owned()
            } else {
                String::new()
            }
        });

        let json = write_other("Actors.json", ACTORS, &translated);

        assert_eq!(json[1]["name"], "Алиса");
        assert_eq!(json[1]["nickname"], "the Brave");
        assert_eq!(json[2]["description"], "Second line\nof two.");
    }

    #[test]
    fn writing_without_a_translation_is_an_error() {
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        assert!(matches!(
            base.process_other("Actors.json", ACTORS.as_bytes(), None),
            Err(Error::NoTranslation)
        ));
    }
}

mod purging {
    use super::*;

    #[test]
    fn entries_without_a_translation_are_dropped() {
        let text = read_other("Actors.json", ACTORS);
        // Translate the first actor only.
        let translated = translate_all(&text, |source| {
            if source == "Alice" {
                "Алиса".to_owned()
            } else {
                String::new()
            }
        });

        let mut base = Base::new(Mode::Purge, EngineType::MVMZ);
        let data = base
            .process_other("Actors.json", ACTORS.as_bytes(), Some(&translated))
            .expect("purge failed")
            .expect("nothing was processed");
        let purged = String::from_utf8(data.as_ref().to_vec()).expect("not UTF-8");

        assert!(purged.contains("Alice<#>Алиса"));
        assert!(!purged.contains("the Brave"));
        assert!(!purged.contains("A girl from town."));
    }
}

mod maps {
    use super::*;

    fn read_maps() -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        // Event ids, names and positions are only emitted on request.
        base.map_events = true;
        base.begin_maps(MAPINFOS.as_bytes(), None).expect("begin_maps failed");
        base.process_map("Map001.json", MAP001.as_bytes())
            .expect("map read failed");

        let data = base.finish_maps();
        String::from_utf8(data.as_ref().to_vec()).expect("not UTF-8")
    }

    #[test]
    fn reading_collects_dialogue_and_map_metadata() {
        let text = read_maps();

        assert!(text.contains("<!>ID<#>1"));
        assert!(text.contains("<!>NAME<#>Town"));
        assert!(text.contains("<!>IN-GAME DISPLAYED NAME: Riverside"));
        assert!(text.contains("<!>EVENT ID<#>1"));

        // Consecutive 401 lines are one entry, joined by the break marker.
        assert!(text.contains(r"Hello there.\#Second page of text.<#>"));
    }

    #[test]
    fn writing_puts_the_dialogue_back() {
        let text = read_maps();
        let translated = translate_all(&text, |source| format!("[{source}]"));

        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), Some(&translated))
            .expect("begin_maps failed");
        let data = base
            .process_map("Map001.json", MAP001.as_bytes())
            .expect("map write failed")
            .expect("nothing was processed");

        let json: Json = from_slice(data.as_ref()).expect("not valid JSON");
        let list = &json["events"][1]["pages"][0]["list"];

        assert_eq!(list[1]["parameters"][0], "[Hello there.");
        assert_eq!(list[2]["parameters"][0], "Second page of text.]");
        assert_eq!(json["displayName"], "[Riverside]");
    }

    /// rpgmtranslate-qt#20: an untranslated map section used to leave the section id unchanged, so the map after it
    /// was parsed as part of it - the translation of map N ended up written to the first untranslated map before it.
    #[test]
    fn untranslated_maps_do_not_shift_the_translations_after_them() {
        const MAPINFOS: &str = r#"[null,
{"id":1,"name":"Town","order":1,"parentId":0},
{"id":2,"name":"Cave","order":2,"parentId":0},
{"id":3,"name":"Castle","order":3,"parentId":0}]"#;

        let maps = [
            ("Map001.json", "Town"),
            ("Map002.json", "Cave"),
            ("Map003.json", "Castle"),
        ]
        .map(|(name, place)| {
            let content = format!(
                r#"{{"displayName":"{place}","events":[null,
{{"id":1,"name":"EV001","x":5,"y":7,"pages":[
{{"list":[{{"code":101,"parameters":["",0,0,2]}},
{{"code":401,"parameters":["Hello {place}."]}},
{{"code":0,"parameters":[]}}]}}]}}]}}"#
            );
            (name, content)
        });

        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), None).expect("begin_maps failed");

        for (name, content) in &maps {
            base.process_map(name, content.as_bytes()).expect("map read failed");
        }

        let text = String::from_utf8(base.finish_maps().as_ref().to_vec()).expect("not UTF-8");

        // Translate every map but the second one.
        let mut translated = String::new();

        for (i, piece) in text.split("<!>ID<#>").enumerate() {
            if i == 0 {
                translated.push_str(piece);
                continue;
            }

            let section = format!("<!>ID<#>{piece}");

            if piece.starts_with("2\n") || piece.starts_with("2\r\n") {
                translated.push_str(&section);
            } else {
                translated.push_str(&translate_all(&section, |source| format!("[{source}]")));
            }
        }

        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), Some(&translated))
            .expect("begin_maps failed");

        let written = maps.map(|(name, content)| base.process_map(name, content.as_bytes()).expect("map write failed"));

        assert!(written[1].is_none(), "the untranslated map must not be written");

        for (index, place) in [(0, "Town"), (2, "Castle")] {
            let data = written[index].as_ref().expect("a translated map must be written");
            let json: Json = from_slice(data.as_ref()).expect("not valid JSON");

            assert_eq!(
                json["events"][1]["pages"][0]["list"][1]["parameters"][0],
                format!("[Hello {place}.]")
            );
            assert_eq!(json["displayName"], format!("[{place}]"));
        }
    }

    #[test]
    fn a_map_missing_from_mapinfos_is_skipped() {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.begin_maps(MAPINFOS.as_bytes(), None).expect("begin_maps failed");

        let data = base
            .process_map("Map009.json", MAP001.as_bytes())
            .expect("map read failed");

        assert!(data.is_none());
    }

    #[test]
    fn maps_round_trip_a_source_line_starting_with_nul() {
        let map = r#"{"displayName":"","events":[null,{"id":1,"name":"EV001","x":0,"y":0,"pages":[{"list":[{"code":101,"parameters":["",0,0,2]},{"code":401,"parameters":["\u00001\u0000hello"]},{"code":0,"parameters":[]}]}]}]}"#;

        let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
        reader.begin_maps(MAPINFOS.as_bytes(), None).unwrap();
        reader.process_map("Map001.json", map.as_bytes()).unwrap();
        let read_text = String::from_utf8(reader.finish_maps().as_ref().to_vec()).unwrap();
        assert!(read_text.contains("\x001\0hello<#>"), "{read_text}");

        let translated = translate_all(&read_text, |_| "translated".to_owned());

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(MAPINFOS.as_bytes(), Some(&translated)).unwrap();
        let written = writer
            .process_map("Map001.json", map.as_bytes())
            .unwrap()
            .expect("map should be written");
        let json: Json = from_slice(written.as_ref()).unwrap();
        assert_eq!(json["events"][1]["pages"][0]["list"][1]["parameters"][0], "translated");
    }

    #[test]
    fn unscoped_nul_prefixed_map_line_stays_unscoped_on_purge_and_append() {
        use rvpacker_txt_rs_lib::{BaseFlags, DuplicateMode};

        let map = r#"{"displayName":"","events":[null,{"id":1,"name":"EV001","x":0,"y":0,"pages":[{"list":[{"code":401,"indent":0,"parameters":["Hello"]}]}]}]}"#;
        let translation = "<!>ID<#>1\n<!>EVENT ID<#>1\n<!>EVENT NAME<#>EV001\n<!>EVENT POS<#>0,0\nHello<#>Salut\n<!>EVENT ID<#>\n\x001\x00hello<#>Unscoped\n";

        for mode in [
            Mode::Purge,
            Mode::Read {
                append: true,
                force: false,
            },
        ] {
            let mut base = Base::new(mode, EngineType::MVMZ);
            base.duplicate_mode = DuplicateMode::Allow;
            base.flags = BaseFlags::CreateIgnore;
            base.map_events = true;
            base.begin_maps(MAPINFOS.as_bytes(), Some(translation)).unwrap();
            base.process_map("Map001.json", map.as_bytes()).unwrap();
            let output = String::from_utf8(base.finish_maps().as_ref().to_vec()).unwrap();
            assert!(
                output.contains("<!>EVENT ID<#>\n\x001\x00hello<#>Unscoped"),
                "mode={mode:?}, output={output:?}"
            );
        }

        // Untranslated unscoped \01\0hello must keep its literal prefix in .rvpacker-ignore on purge.
        let untranslated = "<!>ID<#>1\n<!>EVENT ID<#>1\n<!>EVENT NAME<#>EV001\n<!>EVENT POS<#>0,0\nHello<#>Salut\n<!>EVENT ID<#>\n\x001\x00hello<#>\n";
        let mut purger = Base::new(Mode::Purge, EngineType::MVMZ);
        purger.duplicate_mode = DuplicateMode::Allow;
        purger.flags = BaseFlags::CreateIgnore;
        purger.map_events = true;
        purger.begin_maps(MAPINFOS.as_bytes(), Some(untranslated)).unwrap();
        purger.process_map("Map001.json", map.as_bytes()).unwrap();
        let _ = purger.finish_maps();
        let ignored: Vec<String> = purger
            .ignore
            .map
            .values()
            .flat_map(|entry| entry.lines().map(std::borrow::Cow::into_owned))
            .collect();
        assert_eq!(ignored, vec!["\x001\x00hello".to_owned()]);
    }

    #[test]
    fn malformed_display_name_metadata_leaves_display_name_unchanged_on_write() {
        let translation = "<!>ID<#>1\n<!>NAME<#>Town\n<!>IN-GAME DISPLAYED NAME: Riverside\nHello there.\\#Second \
                           page of text.<#>[Dialogue]\n";

        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(MAPINFOS.as_bytes(), Some(translation)).unwrap();
        let written = writer
            .process_map("Map001.json", MAP001.as_bytes())
            .unwrap()
            .expect("map should be written");
        let json: Json = from_slice(written.as_ref()).unwrap();
        assert_eq!(json["displayName"], "Riverside");
        assert_eq!(json["events"][1]["pages"][0]["list"][1]["parameters"][0], "[Dialogue]");
    }
}

mod system_file {
    use super::*;

    const SYSTEM: &str = r#"{"gameTitle":"Some Game",
"armorTypes":["","General Armor","Magic Armor"],
"skillTypes":["","Magic","Special"],
"weaponTypes":["","Dagger","Sword"],
"equipTypes":["","Weapon","Shield"],
"elements":["","Physical","Fire"],
"currencyUnit":"G",
"terms":{"basic":["Level","Lv","HP","HP"],"commands":["Fight","Escape"],
"params":["Max HP","Attack"],"messages":{"actionFailure":"There was no effect!"}}}"#;

    fn read_system() -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        let data = base
            .process_system(SYSTEM.as_bytes(), None)
            .expect("read failed")
            .expect("nothing was processed");

        String::from_utf8(data.as_ref().to_vec()).expect("not UTF-8")
    }

    #[test]
    fn reading_collects_every_section() {
        let text = read_system();

        for name in [
            "Armor Types",
            "Elements",
            "Skill Types",
            "Weapon Types",
            "Equip Types",
            "Terms",
            "Currency Unit",
            "Game Title",
        ] {
            assert!(text.contains(&format!("<!>NAME<#>{name}")), "{name} section missing");
        }

        assert!(text.contains("Magic Armor<#>"));
        assert!(text.contains("Fight<#>"));
        assert!(text.contains("Some Game<#>"));
        // The empty first slot of each type array is not an entry.
        assert!(!text.lines().any(|line| line == "<#>"));
    }

    #[test]
    fn writing_puts_the_sections_back() {
        let text = read_system();
        let translated = translate_all(&text, |source| format!("[{source}]"));

        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        let data = base
            .process_system(SYSTEM.as_bytes(), Some(&translated))
            .expect("write failed")
            .expect("nothing was processed");
        let json: Json = from_slice(data.as_ref()).expect("not valid JSON");

        assert_eq!(json["armorTypes"][1], "[General Armor]");
        assert_eq!(json["terms"]["commands"][0], "[Fight]");
        assert_eq!(json["currencyUnit"], "[G]");
        // The empty slot is untouched.
        assert_eq!(json["armorTypes"][0], "");
        // Without a title from the caller, the title is translated like any other line.
        assert_eq!(json["gameTitle"], "[Some Game]");
    }

    #[test]
    fn the_game_title_comes_from_the_caller() {
        let text = read_system();
        let translated = translate_all(&text, |source| format!("[{source}]"));

        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.set_game_title("Какая-то игра");

        let data = base
            .process_system(SYSTEM.as_bytes(), Some(&translated))
            .expect("write failed")
            .expect("nothing was processed");
        let json: Json = from_slice(data.as_ref()).expect("not valid JSON");

        assert_eq!(json["gameTitle"], "Какая-то игра");
    }
}

mod encoding {
    // VX Ace's Ruby 1.9+ Marshal format tags a `Str` with the `E`/`encoding`
    // ivar it actually declared - `Base::extract_string` is supposed to trust
    // that ivar on read. On write, translated text is always encoded per
    // `Base::set_write_encoding` (UTF-8 by default) rather than back into
    // whatever the source declared - preserving the source encoding would
    // silently corrupt any translation into a script that encoding can't
    // represent (Windows-1251 can't hold Japanese, `Shift_JIS` can't hold
    // Cyrillic, etc.). These build a fixture by hand (via
    // `marshal_rs::arena::Arena`, since no bundled fixture project uses a
    // non-UTF-8 declared encoding) and check both directions.

    use marshal_rs::arena::Arena;
    use rvpacker_txt_rs_lib::{EngineType, Error, Mode, core::Base};

    /// One `Actors.rvdata2`-shaped array:
    /// `[nil, {"id" => 1, "name" => "Actor1", "nickname" => <nickname>}]`, with
    /// `nickname` a `Str` tagged `encoding_name`.
    ///
    /// `name` stays plain ASCII on purpose: it doubles as this entry's `<!>NAME`
    /// comment header, read through a raw, non-encoding-aware accessor
    /// (`other.rs`'s `update_metadata` call) that is out of scope here - this
    /// fixture isolates the probing behavior to `nickname`, which only ever goes
    /// through `Base::extract_string`/`Base::write_translated`.
    fn actors_with_encoded_nickname(nickname_bytes: &[u8], encoding_name: &[u8]) -> Vec<u8> {
        let mut arena = Arena::builder();

        let name_id = arena.push_string("Actor1".to_owned());
        let nickname_id = arena.push_str_with_encoding_name(nickname_bytes.to_vec(), encoding_name);
        let id_id = arena.push_fixnum(1);
        let actor_id = arena.push_object(
            b"Object".to_vec(),
            &[
                (b"id".to_vec(), id_id),
                (b"name".to_vec(), name_id),
                (b"nickname".to_vec(), nickname_id),
            ],
        );

        let nil_id = arena.push_nil();
        let array_id = arena.push_array(&[nil_id, actor_id.unwrap()]).unwrap();
        arena.set_root(array_id);

        marshal_rs::dump(&arena)
    }

    /// Reads `content`, translates the given `nickname` source line to
    /// `translation`, and writes it back - returning the rebuilt bytes.
    fn translate_nickname(content: &[u8], nickname: &str, translation: &str) -> Vec<u8> {
        let mut read_base = Base::new(Mode::read(), EngineType::VXAce);
        let data = read_base
            .process_other("Actors.rvdata2", content, None)
            .expect("read should not fail")
            .expect("actors list is non-empty, so there should be output");
        let text = String::from_utf8(data.as_ref().to_vec()).unwrap();

        let source_line = format!("{nickname}<#>");
        assert!(
            text.contains(&source_line),
            "expected an untranslated {source_line:?} line in:\n{text}"
        );
        let translation_line = format!("{nickname}<#>{translation}");
        let translation_text = text.replace(&source_line, &translation_line);

        let mut write_base = Base::new(Mode::Write, EngineType::VXAce);
        let rewritten = write_base
            .process_other("Actors.rvdata2", content, Some(&translation_text))
            .expect("write should not fail")
            .expect("a translation was applied, so there should be output bytes");

        rewritten.as_ref().to_vec()
    }

    #[test]
    fn declared_encoding_is_trusted_over_a_guess_or_override_on_read() {
        let (windows_1251_bytes, _, _) = encoding_rs::WINDOWS_1251.encode("Иван");
        let content = actors_with_encoded_nickname(&windows_1251_bytes, b"Windows-1251");

        // Force a codepage that would mis-decode these bytes, to prove the
        // declared ivar wins over it rather than being ignored.
        let mut base = Base::new(Mode::read(), EngineType::VXAce);
        base.set_read_encoding(Some(encoding_rs::SHIFT_JIS));

        let data = base
            .process_other("Actors.rvdata2", &content, None)
            .expect("read should not fail")
            .expect("actors list is non-empty, so there should be output");

        let text = String::from_utf8(data.as_ref().to_vec()).unwrap();
        assert!(
            text.contains("Иван"),
            "expected the Windows-1251-decoded name in output:\n{text}"
        );
    }

    #[test]
    fn write_defaults_to_utf8_regardless_of_the_source_declared_encoding() {
        let (windows_1251_bytes, _, _) = encoding_rs::WINDOWS_1251.encode("Иван");
        let content = actors_with_encoded_nickname(&windows_1251_bytes, b"Windows-1251");

        // Translated into Japanese - a script Windows-1251 cannot represent at
        // all, so a "preserve the source encoding" write would have corrupted
        // this into numeric character references instead of failing loudly.
        let rewritten_bytes = translate_nickname(&content, "Иван", "山田");

        let reloaded = marshal_rs::load(&rewritten_bytes).unwrap();
        let root = marshal_rs::value::ValueRef::root(&reloaded);
        let nickname = root
            .at(1)
            .expect("actor entry")
            .get("nickname")
            .expect("nickname field");

        // Tagged UTF-8 - not left declaring Windows-1251 (impossible for this
        // text), and not left untagged/implicitly ASCII-8BIT either, which would
        // risk `Encoding::CompatibilityError` when VX Ace's own scripts
        // concatenate it against a real UTF-8 string at runtime.
        assert_eq!(nickname.encoding_name(), Some(b"UTF-8".as_slice()));
        assert_eq!(nickname.as_str(), Some("山田"));
    }

    #[test]
    fn write_encoding_is_independent_of_read_encoding() {
        let (windows_1251_bytes, _, _) = encoding_rs::WINDOWS_1251.encode("Иван");
        let content = actors_with_encoded_nickname(&windows_1251_bytes, b"Windows-1251");

        let mut read_base = Base::new(Mode::read(), EngineType::VXAce);
        let data = read_base
            .process_other("Actors.rvdata2", &content, None)
            .unwrap()
            .unwrap();
        let text = String::from_utf8(data.as_ref().to_vec()).unwrap();
        let translation_text = text.replace("Иван<#>", "Иван<#>Jean");

        // Forcing a *read* codepage that would mis-decode Windows-1251 bytes,
        // alongside a *write* codepage the translation actually fits in, proves
        // the two settings don't leak into each other.
        let mut write_base = Base::new(Mode::Write, EngineType::VXAce);
        write_base.set_read_encoding(Some(encoding_rs::SHIFT_JIS));
        write_base.set_write_encoding(Some(encoding_rs::WINDOWS_1252)).unwrap();

        let rewritten = write_base
            .process_other("Actors.rvdata2", &content, Some(&translation_text))
            .unwrap()
            .unwrap();

        let rewritten_bytes = rewritten.as_ref().to_vec();
        let reloaded = marshal_rs::load(&rewritten_bytes).unwrap();
        let root = marshal_rs::value::ValueRef::root(&reloaded);
        let nickname = root.at(1).unwrap().get("nickname").unwrap();

        assert_eq!(nickname.encoding_name(), Some(b"windows-1252".as_slice()));

        let (decoded, _, had_errors) = encoding_rs::WINDOWS_1252.decode(nickname.as_bytes().unwrap());
        assert!(!had_errors);
        assert_eq!(decoded, "Jean");
    }

    /// XP/VX strings carry no encoding, so they are read as UTF-8 unless told otherwise, and text that isn't fails the
    /// file instead of turning into replacement characters.
    #[test]
    fn untagged_text_is_utf8_unless_a_read_encoding_is_set() {
        let (shift_jis_bytes, _, _) = encoding_rs::SHIFT_JIS.encode("勇者");

        let mut arena = Arena::builder();
        let name_id = arena.push_string("Actor1".to_owned());
        let nickname_id = arena.push_bytes(shift_jis_bytes.into_owned());
        let id_id = arena.push_fixnum(1);
        let actor_id = arena.push_object(
            b"RPG::Actor".to_vec(),
            &[
                (b"@id".to_vec(), id_id),
                (b"@name".to_vec(), name_id),
                (b"@nickname".to_vec(), nickname_id),
            ],
        );
        let nil_id = arena.push_nil();
        let array_id = arena.push_array(&[nil_id, actor_id.unwrap()]).unwrap();
        arena.set_root(array_id);
        let content = marshal_rs::dump(&arena);

        let Err(error) = Base::new(Mode::read(), EngineType::XP).process_other("Actors.rxdata", &content, None) else {
            panic!("Shift-JIS bytes are not UTF-8, so the read should fail");
        };
        assert!(
            matches!(error, Error::InvalidText { encoding: "UTF-8", .. }),
            "unexpected error: {error}"
        );

        let mut base = Base::new(Mode::read(), EngineType::XP);
        base.set_read_encoding(Some(encoding_rs::SHIFT_JIS));
        let data = base
            .process_other("Actors.rxdata", &content, None)
            .expect("read should not fail")
            .expect("actors list is non-empty, so there should be output");

        assert!(String::from_utf8(data.as_ref().to_vec()).unwrap().contains("勇者"));
    }

    /// The bytes `C2 B1` are valid UTF-8 (`±`), but in Shift-JIS they are two half-width katakana. Untagged text is in the
    /// read encoding whether or not its bytes happen to validate as UTF-8, in a message box as well as in a plain field.
    #[test]
    fn untagged_text_that_is_also_valid_utf8_is_still_read_in_the_read_encoding() {
        let mut arena = Arena::builder();

        let line = arena.push_bytes(vec![0xC2, 0xB1]);
        let params = arena.push_array(&[line]).unwrap();
        let code = arena.push_fixnum(101);
        let message = arena
            .push_object(
                b"RPG::EventCommand".to_vec(),
                &[(b"@code".to_vec(), code), (b"@parameters".to_vec(), params)],
            )
            .unwrap();

        let end_code = arena.push_fixnum(0);
        let end_params = arena.push_array(&[]).unwrap();
        let end = arena
            .push_object(
                b"RPG::EventCommand".to_vec(),
                &[(b"@code".to_vec(), end_code), (b"@parameters".to_vec(), end_params)],
            )
            .unwrap();

        let list = arena.push_array(&[message, end]).unwrap();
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
            .unwrap();

        let nil = arena.push_nil();
        let root = arena.push_array(&[nil, event]).unwrap();
        arena.set_root(root);
        let content = marshal_rs::dump(&arena);

        let mut base = Base::new(Mode::read(), EngineType::XP);
        base.set_read_encoding(Some(encoding_rs::SHIFT_JIS));
        let data = base
            .process_other("CommonEvents.rxdata", &content, None)
            .expect("read should not fail")
            .expect("the event has text");
        let text = String::from_utf8(data.as_ref().to_vec()).unwrap();

        assert!(text.contains("ﾂｱ<#>"), "{text}");
        assert!(!text.contains('±'), "{text}");
    }

    /// An entry without a name loses only its header comment, not its text.
    #[test]
    fn an_entry_without_a_name_is_still_processed() {
        let mut arena = Arena::builder();
        let nickname_id = arena.push_string("The Nameless".to_owned());
        let id_id = arena.push_fixnum(1);
        let actor_id = arena.push_object(
            b"RPG::Actor".to_vec(),
            &[(b"@id".to_vec(), id_id), (b"@nickname".to_vec(), nickname_id)],
        );
        let nil_id = arena.push_nil();
        let array_id = arena.push_array(&[nil_id, actor_id.unwrap()]).unwrap();
        arena.set_root(array_id);

        let data = Base::new(Mode::read(), EngineType::VXAce)
            .process_other("Actors.rvdata2", &marshal_rs::dump(&arena), None)
            .expect("read should not fail")
            .expect("the actor has text, so there should be output");

        let text = String::from_utf8(data.as_ref().to_vec()).unwrap();

        assert!(text.contains("The Nameless<#>"), "{text}");
        assert!(!text.contains("<!>NAME"), "{text}");
    }

    /// A tagged string whose bytes also validate as UTF-8 is still in the encoding it declares: `C2 B1` is `±` in UTF-8,
    /// but two half-width katakana in `Shift_JIS`.
    #[test]
    fn a_declared_encoding_wins_over_bytes_that_validate_as_utf8() {
        let content = actors_with_encoded_nickname(&[0xC2, 0xB1], b"Shift_JIS");

        let data = Base::new(Mode::read(), EngineType::VXAce)
            .process_other("Actors.rvdata2", &content, None)
            .expect("read should not fail")
            .expect("actors list is non-empty, so there should be output");
        let text = String::from_utf8(data.as_ref().to_vec()).unwrap();

        let (expected, _, _) = encoding_rs::SHIFT_JIS.decode(&[0xC2, 0xB1]);
        assert!(text.contains(expected.as_ref()), "{text}");
        assert!(!text.contains('±'), "{text}");
    }

    #[test]
    fn an_encoding_that_cannot_be_written_is_rejected() {
        let mut base = Base::new(Mode::Write, EngineType::XP);

        assert!(matches!(
            base.set_write_encoding(Some(encoding_rs::UTF_16LE)),
            Err(Error::UnsupportedWriteEncoding { encoding: "UTF-16LE" })
        ));
        assert!(base.set_write_encoding(Some(encoding_rs::SHIFT_JIS)).is_ok());
        assert!(base.set_write_encoding(None).is_ok());
    }

    #[test]
    fn unrecognized_declared_encoding_falls_back_to_read_encoding() {
        // `0xC2 0xB1` is valid UTF-8 ("±") and valid Shift_JIS ("ﾂｱ").
        // Ruby tags raw binary strings with `"ASCII-8BIT"`, which is not a text encoding.
        let content = actors_with_encoded_nickname(&[0xC2, 0xB1], b"ASCII-8BIT");

        let mut sjis_base = Base::new(Mode::read(), EngineType::VXAce);
        sjis_base.set_read_encoding(Some(encoding_rs::SHIFT_JIS));
        let sjis_data = sjis_base
            .process_other("Actors.rvdata2", &content, None)
            .expect("read with Shift_JIS fallback should succeed")
            .expect("actors list is non-empty");
        let sjis_text = String::from_utf8(sjis_data.as_ref().to_vec()).unwrap();
        assert!(
            sjis_text.contains("ﾂｱ<#>"),
            "unrecognized encoding tag must fall back to read_encoding (expected `ﾂｱ`), got:\n{sjis_text}"
        );

        let mut utf8_base = Base::new(Mode::read(), EngineType::VXAce);
        let utf8_data = utf8_base
            .process_other("Actors.rvdata2", &content, None)
            .expect("read with default UTF-8 fallback should succeed")
            .expect("actors list is non-empty");
        let utf8_text = String::from_utf8(utf8_data.as_ref().to_vec()).unwrap();
        assert!(
            utf8_text.contains("±<#>"),
            "expected default UTF-8 fallback `±`, got:\n{utf8_text}"
        );
    }

    #[test]
    fn read_encoding_keeps_json_and_utf8_tagged_marshal_text_as_utf8() {
        let json = r#"[null,{"id":1,"name":"勇者","nickname":"Hero","note":""}]"#;
        let mut mvmz = Base::new(Mode::read(), EngineType::MVMZ);
        mvmz.set_read_encoding(Some(encoding_rs::SHIFT_JIS));
        let mvmz_data = mvmz
            .process_other("Actors.json", json.as_bytes(), None)
            .unwrap()
            .unwrap();
        let mvmz_text = String::from_utf8(mvmz_data.as_ref().to_vec()).unwrap();
        assert!(mvmz_text.contains("勇者<#>"), "{mvmz_text}");

        let marshal = actors_with_encoded_nickname("勇者".as_bytes(), b"UTF-8");
        let mut vxace = Base::new(Mode::read(), EngineType::VXAce);
        vxace.set_read_encoding(Some(encoding_rs::SHIFT_JIS));
        let vxace_data = vxace.process_other("Actors.rvdata2", &marshal, None).unwrap().unwrap();
        let vxace_text = String::from_utf8(vxace_data.as_ref().to_vec()).unwrap();
        assert!(vxace_text.contains("勇者<#>"), "{vxace_text}");
    }
}

mod shared_duplicates {
    // With duplicates removed, a line shared by several entries is stored once, in the first entry's section. An entry whose
    // text is all shared has no section of its own, and must still be written with its translations, as a map is.

    use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, Mode, core::Base};
    use serde_json::{Value as Json, from_slice};

    /// Actor 2 has nothing but text that actor 1 already has.
    const ACTORS: &str = r#"[null,
    {"id":1,"name":"Alice","nickname":"","description":"A girl from town.","note":""},
    {"id":2,"name":"Alice","nickname":"","description":"A girl from town.","note":""}]"#;

    /// Reads `content` with duplicates removed and returns the translation text.
    fn read_actors(content: &str) -> String {
        let mut base = Base::new(Mode::read(), EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Remove;

        let data = base
            .process_other("Actors.json", content.as_bytes(), None)
            .expect("read failed")
            .expect("nothing was processed");

        String::from_utf8(data.as_ref().to_vec()).expect("translation is not UTF-8")
    }

    /// Fills each entry's translation column with `translate(source)`; `None` leaves it untranslated.
    fn fill(text: &str, translate: impl Fn(&str) -> Option<String>) -> String {
        let mut output = String::with_capacity(text.len() * 2);

        for line in text.lines() {
            output.push_str(line);

            if let Some(source) = line.strip_suffix("<#>").filter(|source| !source.is_empty())
                && let Some(translation) = translate(source)
            {
                output.push_str(&translation);
            }

            output.push('\n');
        }

        output
    }

    /// Writes `ACTORS` with `translation` and returns the new JSON, or `None` if the file wasn't written.
    fn write_actors(translation: &str) -> Option<Json> {
        let mut base = Base::new(Mode::Write, EngineType::MVMZ);
        base.duplicate_mode = DuplicateMode::Remove;

        base.process_other("Actors.json", ACTORS.as_bytes(), Some(translation))
            .expect("write failed")
            .map(|data| from_slice(data.as_ref()).expect("written file is not valid JSON"))
    }

    #[test]
    fn an_actor_whose_only_text_is_shared_with_an_earlier_actor_is_still_translated() {
        let translated = fill(&read_actors(ACTORS), |source| match source {
            "Alice" => Some("[name]".to_owned()),
            "A girl from town." => Some("[shared]".to_owned()),
            _ => None,
        });

        let written = write_actors(&translated).expect("actors must be written");

        assert_eq!(written[1]["name"], "[name]");
        assert_eq!(written[2]["name"], "[name]", "actor 2's name must be translated");
        assert_eq!(
            written[2]["description"], "[shared]",
            "actor 2's shared description must be translated"
        );
    }

    #[test]
    fn a_file_with_no_section_for_its_entries_and_nothing_shared_is_not_written() {
        // The translation only has a section for actor 99, which the file doesn't have.
        const OTHER: &str = r#"[null,
    {"id":99,"name":"Zed","nickname":"","description":"Far away.","note":""}]"#;

        let translation = fill(&read_actors(OTHER), |source| Some(format!("[{source}]")));

        assert_eq!(write_actors(&translation), None);
    }
}
