use rvpacker_txt_rs_lib::{
    DuplicateMode, EngineType, Error, FileFlags, Mode, RPGMFileType, core::Base, filter_other, get_ini_title,
    get_system_title, parse_ignore,
};
use std::str::FromStr;

mod ignore_file {
    use super::*;

    const TWO_ITEM_SECTIONS: &str = "\
<!>Ignore Entry<#>Items: 1
Torch
<!>Ignore Entry<#>Items: 2
Flashlight
";

    #[test]
    fn removing_duplicates_collapses_a_file_into_one_section() {
        let map = parse_ignore(TWO_ITEM_SECTIONS, DuplicateMode::Remove, true);

        assert_eq!(map.len(), 1);

        let entry = map.get("<!>Ignore Entry<#>Items").expect("collapsed section missing");
        assert!(entry.contains("Torch"));
        assert!(entry.contains("Flashlight"));
    }

    #[test]
    fn allowing_duplicates_keys_each_section_on_its_id() {
        let map = parse_ignore(TWO_ITEM_SECTIONS, DuplicateMode::Allow, true);

        assert_eq!(map.len(), 2);
        assert!(
            map.get("<!>Ignore Entry<#>Items: 1")
                .expect("first section missing")
                .contains("Torch")
        );
        assert!(
            map.get("<!>Ignore Entry<#>Items: 2")
                .expect("second section missing")
                .contains("Flashlight")
        );
    }

    #[test]
    fn purging_never_collapses() {
        // Purge writes entries back per id, so the key has to stay whole.
        let map = parse_ignore(TWO_ITEM_SECTIONS, DuplicateMode::Remove, false);
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn single_section_files_keep_their_ids() {
        // System, Scripts, Plugins and Rm2kTerms have one section each; there is nothing to
        // collapse, so their keys are left alone.
        let content = "\
<!>Ignore Entry<#>System: 1
Fight
<!>Ignore Entry<#>Scripts: 1
Yanfly
<!>Ignore Entry<#>Plugins: 1
plugin text
<!>Ignore Entry<#>Rm2kTerms: 1
Term
";
        let map = parse_ignore(content, DuplicateMode::Remove, true);

        assert_eq!(map.len(), 4);
        assert!(map.contains_key("<!>Ignore Entry<#>System: 1"));
        assert!(map.contains_key("<!>Ignore Entry<#>Scripts: 1"));
        assert!(map.contains_key("<!>Ignore Entry<#>Plugins: 1"));
        assert!(map.contains_key("<!>Ignore Entry<#>Rm2kTerms: 1"));
    }

    #[test]
    fn a_header_without_an_id_is_accepted() {
        let map = parse_ignore("<!>Ignore Entry<#>Items\nTorch\n", DuplicateMode::Remove, true);

        assert_eq!(map.len(), 1);
        assert!(
            map.get("<!>Ignore Entry<#>Items")
                .expect("section missing")
                .contains("Torch")
        );
    }

    #[test]
    fn lines_before_the_first_header_are_dropped() {
        let map = parse_ignore(
            "orphan\n<!>Ignore Entry<#>Items: 1\nTorch\n",
            DuplicateMode::Allow,
            true,
        );

        assert_eq!(map.len(), 1);
        assert!(map.values().all(|entry| !entry.contains("orphan")));
    }

    #[test]
    fn globs_survive_parsing() {
        let map = parse_ignore(
            "<!>Ignore Entry<#>Items: 1\n<!>Glob<#>*soul\n",
            DuplicateMode::Allow,
            true,
        );

        let entry = map.get("<!>Ignore Entry<#>Items: 1").expect("section missing");
        assert!(entry.contains("Rotten soul"));
        assert!(!entry.contains("Torch"));
    }

    #[test]
    fn the_shipped_example_parses() {
        let content = include_str!("../examples/.rvpacker-ignore");
        let map = parse_ignore(content, DuplicateMode::Allow, true);

        let headers: Vec<&str> = content
            .lines()
            .filter(|line| line.starts_with("<!>Ignore Entry"))
            .collect();
        assert_eq!(map.len(), headers.len());
        for header in headers {
            let entries = map.get(header).unwrap_or_else(|| panic!("{header} missing"));
            assert!(!entries.is_empty(), "{header} has no entries");
        }
    }

    #[test]
    fn non_header_lines_sharing_the_ignore_prefix_are_not_treated_as_headers() {
        let map = parse_ignore(
            "<!>Ignore Entry<#>Items: 1\n<!>Ignore EntryFoo\nTorch\n",
            DuplicateMode::Allow,
            true,
        );

        assert_eq!(map.len(), 1);
        let entry = map.get("<!>Ignore Entry<#>Items: 1").expect("section missing");
        assert!(entry.contains("<!>Ignore EntryFoo"));
        assert!(entry.contains("Torch"));
    }
}

mod filenames {
    use super::*;

    #[test]
    fn file_type_groups() {
        assert!(RPGMFileType::Items.is_other());
        assert!(RPGMFileType::Items.is_main());
        assert!(RPGMFileType::Map.is_main());
        assert!(!RPGMFileType::Map.is_other());
        assert!(RPGMFileType::System.is_misc());
        assert!(RPGMFileType::Scripts.is_misc());
        assert!(RPGMFileType::WolfMap.is_any_map());
        assert!(RPGMFileType::WolfMap.is_main());
        assert!(!RPGMFileType::WolfMap.is_other());
        assert!(RPGMFileType::WolfCommonEvents.is_other());
        assert!(RPGMFileType::WolfCommonEvents.is_main());
        assert!(RPGMFileType::WolfDatabase.is_other());
        assert!(RPGMFileType::WolfDatabase.is_main());
        assert!(RPGMFileType::WolfSystem.is_misc());
    }

    #[test]
    fn map_ids_are_parsed_past_three_digits_and_never_overflow() {
        for (filename, id) in [
            ("Map001.rvdata2", 1),
            ("Map042.json", 42),
            // A game may have more than 999 maps.
            ("Map1024.rvdata2", 1024),
            ("Map070000.json", 70_000),
            ("Map99999999999999.json", u32::MAX),
            ("Ma", 0),
        ] {
            assert_eq!(Base::parse_map_id(filename), id, "{filename}");
        }
    }
}

mod titles {
    use super::*;

    #[test]
    fn ini_titles_are_read_as_raw_bytes() {
        // Not necessarily UTF-8, so the title comes back as bytes.
        let ini = b"[Game]\r\nRTP=RPGVXAce\r\nTitle=Game \xff\xfe\r\nScripts=Data\r\n";
        assert_eq!(get_ini_title(ini).unwrap(), b"Game \xff\xfe");
    }

    #[test]
    fn the_ini_key_is_case_insensitive_and_the_value_trimmed() {
        assert_eq!(get_ini_title(b"title =  Spaced  \n").unwrap(), b"Spaced");
    }

    #[test]
    fn a_longer_key_starting_with_the_name_is_not_the_title() {
        assert_eq!(get_ini_title(b"TitleFont=Arial\nTitle=Game\n").unwrap(), b"Game");
        assert!(matches!(get_ini_title(b"TitleFont=Arial\n"), Err(Error::NoTitle)));
    }

    #[test]
    fn ini_titles_are_read_past_a_leading_bom() {
        assert_eq!(get_ini_title(b"\xef\xbb\xbfTitle=Quest\n").unwrap(), b"Quest");
        assert_eq!(
            rvpacker_txt_rs_lib::core::get_ini_title_rm2k(b"\xef\xbb\xbfGameTitle=Quest\n").unwrap(),
            b"Quest"
        );
    }

    #[test]
    fn system_titles_are_read_past_the_byte_order_mark() {
        assert_eq!(get_system_title(r#"{"gameTitle":"Some Game"}"#).unwrap(), "Some Game");
        assert_eq!(
            get_system_title("\u{feff}{\"gameTitle\":\"Some Game\"}").unwrap(),
            "Some Game"
        );
    }

    #[test]
    fn a_system_file_without_a_title_errors() {
        assert!(matches!(get_system_title("{}"), Err(Error::NoTitle)));
        assert!(matches!(get_system_title("not json"), Err(Error::JsonParse(_))));
    }
}

mod modes {
    use super::*;

    const ALL_MODES: [Mode; 6] = [
        Mode::Read {
            append: false,
            force: false,
        },
        Mode::Read {
            append: false,
            force: true,
        },
        Mode::Read {
            append: true,
            force: false,
        },
        // This one used to collide with `Write`.
        Mode::Read {
            append: true,
            force: true,
        },
        Mode::Write,
        Mode::Purge,
    ];

    #[test]
    fn every_mode_survives_the_byte_encoding() {
        for mode in ALL_MODES {
            let byte = u8::from(mode);
            let back = Mode::try_from(byte).expect("valid byte rejected");
            assert_eq!(u8::from(back), byte, "{mode:?} did not round trip");
        }

        // All encodings are distinct.
        let mut bytes: Vec<u8> = ALL_MODES.into_iter().map(u8::from).collect();
        bytes.sort_unstable();
        bytes.dedup();
        assert_eq!(bytes.len(), ALL_MODES.len());

        // Every byte the decoding accepts encodes back to itself, whatever modes exist.
        for byte in (0..=u8::MAX).filter(|&byte| Mode::try_from(byte).is_ok()) {
            assert_eq!(
                u8::from(Mode::try_from(byte).unwrap()),
                byte,
                "byte {byte} did not round trip"
            );
        }
    }

    #[test]
    fn out_of_range_bytes_are_rejected() {
        let valid_bytes: Vec<u8> = ALL_MODES.into_iter().map(u8::from).collect();
        assert!((0..=u8::MAX).all(|byte| valid_bytes.contains(&byte) || Mode::try_from(byte).is_err()));
    }

    #[test]
    fn mode_names_parse() {
        assert!(Mode::from_str("default").unwrap().is_default_default());
        assert!(Mode::from_str("append").unwrap().is_append_default());
        assert!(Mode::from_str("force").unwrap().is_default());
        assert!(Mode::from_str("force-append").unwrap().is_append());
        assert!(Mode::from_str("write").unwrap().is_write());
        assert!(Mode::from_str("purge").unwrap().is_purge());
        assert!(Mode::from_str("nonsense").is_err());
    }
}

mod file_flags {
    use super::*;

    #[test]
    fn other_is_everything_but_maps_system_scripts_and_database() {
        // `Database` isn't part of `other()` even though it plays the same role
        // for RM2K: it's a single `RPG_RT.ldb` covering what `other()` and
        // `system()` cover separately for MV/VX, so it stays its own bit.
        let rest = FileFlags::Map | FileFlags::System | FileFlags::Scripts | FileFlags::Database;
        assert_eq!(FileFlags::other() | rest, FileFlags::all());
        assert!(!FileFlags::other().intersects(rest));
    }
}

#[test]
fn other_files_must_be_named_exactly() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/filter-other");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Only the exact stems count: `Statistics` and `Items_backup` start like game data but aren't.
    for name in [
        "Items.json",
        "Items_backup.json",
        "Statistics.json",
        "CommonEvents.json",
        "Items.rxdata",
    ] {
        std::fs::write(dir.join(name), "").unwrap();
    }

    let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
    let mut names: Vec<String> = filter_other(entries.iter(), "json")
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();

    assert_eq!(names, ["CommonEvents.json", "Items.json"]);
}

#[test]
fn base_and_processor_both_default_to_allow_duplicates() {
    assert!(Base::new(Mode::read(), EngineType::MVMZ).duplicate_mode.is_allow());
    assert!(rvpacker_txt_rs_lib::Processor::default().duplicate_mode.is_allow());
}

mod types {
    // The small parsers and converters of `types`: what a caller's strings, extensions and numbers turn into.

    use rvpacker_txt_rs_lib::{BaseFlags, DuplicateMode, EngineType, Error, FileFlags, RPGMFileType};
    use std::str::FromStr;

    #[test]
    fn duplicate_mode_parses_its_two_names_only() {
        assert!(matches!(DuplicateMode::from_str("allow"), Ok(DuplicateMode::Allow)));
        assert!(matches!(DuplicateMode::from_str("remove"), Ok(DuplicateMode::Remove)));
        assert!(DuplicateMode::from_str("Allow").is_err());
        assert!(DuplicateMode::from_str("").is_err());
    }

    #[test]
    fn engines_and_extensions_map_both_ways() {
        // Literal pairs: a round trip through `extension()` alone would pass if both directions swapped two names.
        for (engine, extension) in [
            (EngineType::MVMZ, "json"),
            (EngineType::VXAce, "rvdata2"),
            (EngineType::VX, "rvdata"),
            (EngineType::XP, "rxdata"),
        ] {
            assert_eq!(engine.extension(), extension);
            assert_eq!(EngineType::from_extension(extension), Some(engine));
        }

        for extension in ["lmu", "ldb", "lmt", "LMU", "LDB", "LMT"] {
            assert_eq!(EngineType::from_extension(extension), Some(EngineType::RM2K));
        }

        for extension in ["mps", "MPS"] {
            assert_eq!(EngineType::from_extension(extension), Some(EngineType::Wolf));
        }

        assert_eq!(EngineType::from_extension("JSON"), Some(EngineType::MVMZ));
        assert_eq!(EngineType::from_extension("RXDATA"), Some(EngineType::XP));
        assert_eq!(EngineType::from_extension("txt"), None);
        assert_eq!(EngineType::from_extension(""), None);
    }

    #[test]
    fn display_is_the_display_name() {
        assert_eq!(EngineType::VXAce.to_string(), "VX Ace");
        assert_eq!(EngineType::VX.to_string(), "VX");
        assert_eq!(EngineType::MVMZ.to_string(), "MV/MZ");
        assert_eq!(EngineType::XP.to_string(), "XP");
        assert_eq!(EngineType::RM2K.to_string(), "RPG Maker 2000/2003");
        assert_eq!(EngineType::Wolf.to_string(), "Wolf RPG");
    }

    #[test]
    #[should_panic(expected = "RM2K")]
    fn rm2k_has_no_single_extension() {
        let _ = EngineType::RM2K.extension();
    }

    #[test]
    #[should_panic(expected = "Wolf")]
    fn wolf_has_no_single_extension() {
        let _ = EngineType::Wolf.extension();
    }

    #[test]
    fn file_types_come_from_the_name_prefix() {
        for (name, expected) in [
            ("Scripts.rvdata2", RPGMFileType::Scripts),
            ("plugins.js", RPGMFileType::Plugins),
            ("System.json", RPGMFileType::System),
            ("battlecommands", RPGMFileType::Rm2kBattleCommands),
            ("ACTORS.json", RPGMFileType::Actors),
            ("Map012.json", RPGMFileType::Map),
            ("CommonEvents", RPGMFileType::Events),
            ("Unknown", RPGMFileType::Invalid),
            ("マップ", RPGMFileType::Invalid),
            ("ab", RPGMFileType::Invalid),
            ("readme.txt", RPGMFileType::Invalid),
            // Byte 3 sits inside a multibyte character: must not panic.
            ("ab日本", RPGMFileType::Invalid),
        ] {
            assert_eq!(RPGMFileType::from_str(name).unwrap(), expected, "{name}");
        }
    }

    #[test]
    fn file_flags_parse_from_names() {
        assert_eq!("Actors.json".parse(), Ok(FileFlags::Actors));
        assert_eq!("Scripts.rvdata2".parse(), Ok(FileFlags::Scripts));
        assert_eq!("plugins".parse(), Ok(FileFlags::Scripts));
        assert_eq!("CommonEvents".parse(), Ok(FileFlags::CommonEvents));
        assert_eq!("System.json".parse(), Ok(FileFlags::System));
        assert_eq!("Map001.json".parse(), Ok(FileFlags::Map));
        assert_eq!("battlecommands".parse(), Ok(FileFlags::Database));
        assert!("Unknown".parse::<FileFlags>().is_err());
        assert_eq!("DATABASE".parse(), Ok(FileFlags::Database));
        assert_eq!("database".parse(), Ok(FileFlags::Database));
        assert!("nonsense".parse::<FileFlags>().is_err());
    }

    #[test]
    fn flags_convert_to_bits_and_back_dropping_unknown_bits() {
        assert_eq!(FileFlags::try_from(u16::from(FileFlags::all())), Ok(FileFlags::all()));
        assert_eq!(FileFlags::try_from(u16::MAX), Ok(FileFlags::all()));
        assert_eq!(BaseFlags::try_from(u8::MAX), Ok(BaseFlags::all()));
        assert_eq!(BaseFlags::try_from(0), Ok(BaseFlags::empty()));
        assert_eq!(u8::from(BaseFlags::Ignore | BaseFlags::SkipObsolete), 0b101);
    }

    #[test]
    fn an_error_serializes_as_its_message() {
        let error = Error::UnsupportedEngine("XP");

        assert_eq!(
            serde_json::to_string(&error).unwrap(),
            format!("{:?}", error.to_string())
        );
    }
}

mod entity {
    // Reading single values out of a raw data file by path, and the RM2K entry
    // names a message code needs.

    use rvpacker_txt_rs_lib::{
        EngineType, Error,
        core::{PathSegment, Rm2kEntity, get_entity_values, get_rm2k_entity_name},
    };

    use PathSegment::{Index, Key};
    use marshal_rs::arena::Arena;

    const SYSTEM: &[u8] = include_bytes!("RMMV/data/System.json");
    const ACTORS: &[u8] = include_bytes!("RMMV/data/Actors.json");
    const VX_ACE_ACTORS: &[u8] = include_bytes!("RMVXACE/Data/Actors.rvdata2");
    const LDB: &[u8] = include_bytes!("RM2K/RPG_RT.ldb");

    #[test]
    fn values_are_read_from_the_root_of_a_json_file() {
        let values = get_entity_values(
            SYSTEM,
            EngineType::MVMZ,
            None,
            &[],
            &[Key("gameTitle"), Key("optDisplayTp"), Key("startMapId")],
        )
        .unwrap();

        assert_eq!(values, ["Project1", "true", "1"]);
    }

    #[test]
    fn values_are_read_from_a_nested_object() {
        let values = get_entity_values(
            SYSTEM,
            EngineType::MVMZ,
            None,
            &[Key("ship")],
            &[Key("startMapId"), Key("characterName")],
        )
        .unwrap();

        assert_eq!(values, ["0", "Vehicle"]);
    }

    #[test]
    fn values_are_read_from_an_array_element() {
        let values = get_entity_values(ACTORS, EngineType::MVMZ, None, &[Index(1)], &[Key("name"), Key("id")]).unwrap();

        assert_eq!(values, ["Harold", "1"]);
    }

    #[test]
    fn values_are_read_from_a_marshal_object() {
        let values = get_entity_values(VX_ACE_ACTORS, EngineType::VXAce, None, &[Index(1)], &[Key("name")]).unwrap();

        assert_eq!(values, ["Eric"]);
    }

    #[test]
    fn a_path_that_does_not_resolve_is_invalid() {
        assert!(matches!(
            get_entity_values(SYSTEM, EngineType::MVMZ, None, &[Key("nope")], &[Key("gameTitle")]),
            Err(Error::InvalidPath(path)) if path == "nope"
        ));
        assert!(matches!(
            get_entity_values(ACTORS, EngineType::MVMZ, None, &[Index(999)], &[Key("name")]),
            Err(Error::InvalidPath(path)) if path == "999"
        ));
        assert!(matches!(
            get_entity_values(SYSTEM, EngineType::MVMZ, None, &[], &[Key("nope")]),
            Err(Error::InvalidPath(_))
        ));
    }

    #[test]
    fn a_leaf_that_is_not_a_scalar_is_invalid() {
        // Actor 1 carries a `traits` array, which is not a boolean, number or string.
        assert!(matches!(
            get_entity_values(ACTORS, EngineType::MVMZ, None, &[Index(1)], &[Key("traits")]),
            Err(Error::InvalidPath(_))
        ));
    }

    #[test]
    fn content_that_is_not_a_data_file_is_rejected() {
        assert!(matches!(
            get_entity_values(b"not a data file", EngineType::MVMZ, None, &[], &[]),
            Err(Error::JsonParse(_))
        ));
        // RM2K's database is a binary file of its own, not Marshal.
        assert!(matches!(
            get_entity_values(LDB, EngineType::RM2K, None, &[], &[]),
            Err(Error::MarshalLoad(_))
        ));
    }

    #[test]
    fn a_missing_rm2k_entry_names_its_list_and_id() {
        assert!(matches!(
            get_rm2k_entity_name(LDB, Rm2kEntity::Variables, i32::MAX, None),
            Err(Error::InvalidPath(path)) if path == "variables[2147483647]"
        ));
    }

    #[test]
    fn untagged_text_is_decoded_in_the_read_encoding() {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("勇者");

        let mut arena = Arena::builder();
        let name = arena.push_bytes(bytes.into_owned());
        let actor = arena
            .push_object(b"RPG::Actor".to_vec(), &[(b"@name".to_vec(), name)])
            .unwrap();
        arena.set_root(actor);
        let content = marshal_rs::dump(&arena);

        let read = |encoding| get_entity_values(&content, EngineType::XP, encoding, &[], &[Key("@name")]);

        assert!(matches!(read(None), Err(Error::InvalidText { .. })));
        assert_eq!(read(Some(encoding_rs::SHIFT_JIS)).unwrap(), ["勇者"]);
    }

    #[test]
    fn values_are_read_without_truncating_64bit_integers() {
        let json = br#"{"big":2147483648,"neg":-2147483649}"#;
        assert_eq!(
            get_entity_values(json, EngineType::MVMZ, None, &[], &[Key("big"), Key("neg")]).unwrap(),
            ["2147483648", "-2147483649"]
        );
    }
}
