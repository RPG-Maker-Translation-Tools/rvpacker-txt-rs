use crate::{EngineType, Mode, Processor};
use fenriir::rpg::{
    bytes::Bytes,
    coder::{Decoded, FileType},
    command::{Command, CommandKind},
    database::{Database, Field, Row, Type},
    map::{Event, Map, Page},
};
use std::fs;

fn bytes(text: &str) -> Bytes<'static> {
    Bytes::from(text.as_bytes().to_vec())
}

fn command(kind: CommandKind, text: &str) -> Command<'static> {
    Command {
        kind,
        args: Vec::new(),
        string_args: vec![bytes(text)],
        indent: 0,
        move_route: None,
        terminator: 0,
        v35_unknown: Bytes::default(),
    }
}

fn a_map() -> Map<'static> {
    Map {
        is_utf8: false,
        legacy: false,
        version: 0x64,
        unknown2: 0x65,
        unknown3: bytes("none"),
        tileset_id: 0,
        width: 1,
        height: 1,
        unknown4: None,
        layers: 3,
        tiles: Bytes::from(vec![0; 12]),
        events: vec![Event {
            id: 1,
            name: bytes("EV001"),
            x: 0,
            y: 0,
            pages: vec![Page {
                unknown1: 0,
                graphic_name: bytes(""),
                graphic_direction: 2,
                graphic_frame: 1,
                graphic_opacity: 255,
                graphic_render_mode: 0,
                conditions: Bytes::from(vec![0; 37]),
                movement: Bytes::from(vec![0; 4]),
                flags: 0,
                route_flags: 0,
                route: Vec::new(),
                commands: vec![
                    command(CommandKind::Message, "Hello there\r\nTraveler"),
                    // Logic, not text: translating it could break the game
                    command(CommandKind::SetString, "flag name"),
                ],
                features: 0,
                shadow_graphic_num: 0,
                collision_width: 1,
                collision_height: 1,
                page_transfer: None,
            }],
        }],
    }
}

fn a_database() -> Database<'static> {
    let row = |text: &str| Row {
        name: bytes("row"),
        int_values: Vec::new(),
        string_values: vec![bytes(text)],
    };

    Database {
        is_utf8: false,
        version: 0xC4,
        types: vec![Type {
            name: bytes("items"),
            description: bytes(""),
            fields: vec![Field {
                name: bytes("label"),
                kind: 1,
                unknown1: Bytes::default(),
                string_args: Vec::new(),
                args: Vec::new(),
                default_value: 0,
                index_info: 0x07D0,
            }],
            rows: vec![
                row("Potion"),
                row("Graphics/potion.png"),
                row("SE/use.ogg\r\n90\r\n100"),
            ],
            trailing_row_names: Vec::new(),
            extra_index_info: Vec::new(),
            field_type_list_size: 100,
            unknown1: 0,
            unknown2: None,
            fields_size: 1,
        }],
    }
}

#[test]
fn text_is_extracted_and_written_back() {
    let root = std::env::temp_dir().join(format!("rvpacker_wolf_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (data, translation, output) = (root.join("Data"), root.join("translation"), root.join("output"));
    fs::create_dir_all(data.join("MapData")).unwrap();
    fs::create_dir_all(data.join("BasicData")).unwrap();

    let database = a_database();
    fs::write(data.join("MapData/001.mps"), a_map().dump()).unwrap();
    fs::write(data.join("BasicData/DataBase.dat"), database.dump_dat(false)).unwrap();
    fs::write(data.join("BasicData/DataBase.project"), database.dump_project()).unwrap();

    // The map is the second row of the map settings, so its id is 1
    let mut settings = a_database();
    settings.types[0].rows[0].string_values[0] = bytes("");
    settings.types[0].rows[1].string_values[0] = bytes("MapData/001.mps");
    fs::write(data.join("BasicData/SysDatabase.dat"), settings.dump_dat(false)).unwrap();
    fs::write(data.join("BasicData/SysDatabase.project"), settings.dump_project()).unwrap();

    let mut processor = Processor {
        mode: Mode::Read {
            append: false,
            force: false,
        },
        ..Default::default()
    };
    processor.process(EngineType::Wolf, &data, &translation, None).unwrap();

    let maps = fs::read_to_string(translation.join("maps.txt")).unwrap();
    assert!(maps.starts_with("<!>ID<#>1\n"), "{maps}");
    assert!(maps.contains("Hello there\\#Traveler<#>"), "{maps}");
    assert!(!maps.contains("flag name"), "{maps}");

    let items = fs::read_to_string(translation.join("database.txt")).unwrap();
    assert!(items.contains("Potion<#>"), "{items}");
    assert!(!items.contains("potion.png"), "{items}");
    assert!(!items.contains("use.ogg"), "{items}");

    fs::write(
        translation.join("maps.txt"),
        maps.replace("Traveler<#>", "Traveler<#>Bonjour\\#Voyageur"),
    )
    .unwrap();

    let mut skipping = Processor {
        mode: Mode::Write,
        skip_maps: vec![1],
        ..Default::default()
    };
    skipping
        .process(EngineType::Wolf, &data, &translation, Some(&output))
        .unwrap();
    assert!(!output.join("Data/MapData/001.mps").exists());

    let mut processor = Processor {
        mode: Mode::Write,
        ..Default::default()
    };
    processor
        .process(EngineType::Wolf, &data, &translation, Some(&output))
        .unwrap();

    let written = fs::read(output.join("Data/MapData/001.mps")).unwrap();
    let decoded = Decoded::load(&written, FileType::Map, None).unwrap();
    let mut expected = a_map();
    expected.events[0].pages[0].commands[0].string_args[0] = bytes("Bonjour\r\nVoyageur");
    assert_eq!(Map::parse(&mut decoded.cursor()).unwrap(), expected);

    // Nothing in the database was translated, so it isn't written
    assert!(!output.join("Data/BasicData/DataBase.dat").exists());

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn common_events_round_trip() {
    use crate::FileFlags;
    use fenriir::rpg::common_events::{CommonEvent, CommonEvents, EventTail};

    let root = std::env::temp_dir().join(format!("rvpacker_wolf_ce_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (data, translation, output) = (root.join("Data"), root.join("translation"), root.join("output"));
    fs::create_dir_all(data.join("BasicData")).unwrap();

    let events = CommonEvents {
        is_utf8: true,
        legacy: false,
        version: 0x5A,
        events: vec![CommonEvent {
            id: 1,
            unknown1: 0,
            unknown2: Bytes::from(vec![0; 7]),
            name: bytes("Intro"),
            commands: vec![command(CommandKind::Message, "Welcome")],
            unknown11: bytes(""),
            description: bytes("Opening event"),
            unknown3: Vec::new(),
            unknown4: Bytes::default(),
            unknown5: Vec::new(),
            unknown6: Vec::new(),
            tail: EventTail::Modern {
                unknown7: Bytes::from(vec![0; 29]),
                unknown8: Box::new(std::array::from_fn(|_| Bytes::default())),
                unknown9: bytes(""),
                extra: None,
            },
        }],
        terminator: 0x89,
    };
    fs::write(data.join("BasicData/CommonEvent.dat"), events.dump()).unwrap();

    let mut reader = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::CommonEvents,
        ..Default::default()
    };
    reader.process(EngineType::Wolf, &data, &translation, None).unwrap();

    let ce_txt = fs::read_to_string(translation.join("commonevents.txt")).unwrap();
    assert!(ce_txt.contains("Welcome<#>"), "{ce_txt}");
    fs::write(
        translation.join("commonevents.txt"),
        ce_txt.replace("Welcome<#>", "Welcome<#>Bienvenue"),
    )
    .unwrap();

    let mut writer = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::CommonEvents,
        ..Default::default()
    };
    writer
        .process(EngineType::Wolf, &data, &translation, Some(&output))
        .unwrap();

    let written_ce = fs::read(output.join("Data/BasicData/CommonEvent.dat")).unwrap();
    let decoded_ce = Decoded::load(&written_ce, FileType::CommonEvent, None).unwrap();
    let parsed_ce = CommonEvents::parse(&mut decoded_ce.cursor()).unwrap();
    assert_eq!(parsed_ce.events[0].commands[0].string_args[0], bytes("Bienvenue"));

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn game_dat_round_trip() {
    use crate::FileFlags;
    use fenriir::rpg::game_dat::GameDat;

    let root = std::env::temp_dir().join(format!("rvpacker_wolf_game_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (data, translation, output) = (root.join("Data"), root.join("translation"), root.join("output"));
    fs::create_dir_all(data.join("BasicData")).unwrap();

    let mut game = GameDat {
        is_utf8: true,
        unknown1: Bytes::default(),
        string_count: 8,
        title: bytes("Old"),
        magic_string: bytes("magic"),
        decrypt_key: Bytes::default(),
        font: bytes(""),
        sub_fonts: [bytes(""), bytes(""), bytes("")],
        default_pc_graphic: bytes(""),
        title_plus: None,
        road_img: None,
        gauge_img: None,
        start_up_msg: None,
        title_msg: None,
        unknown_string14: None,
        file_size: 0,
        unknown_size: 0,
        unknown_word_data: Bytes::default(),
        int_offset1: 100,
        int_offset2: 200,
        unknown2: Bytes::default(),
        parsed_len: 0,
    };
    let initial = game.dump(false);
    game.file_size = (initial.len() - 1) as u32;
    game.parsed_len = initial.len() as u32;
    fs::write(data.join("BasicData/Game.dat"), game.dump(false)).unwrap();

    let mut reader = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::System,
        ..Default::default()
    };
    reader.process(EngineType::Wolf, &data, &translation, None).unwrap();

    let sys_txt = fs::read_to_string(translation.join("system.txt")).unwrap();
    assert!(sys_txt.contains("Old<#>"), "{sys_txt}");
    fs::write(
        translation.join("system.txt"),
        sys_txt.replace("Old<#>", "Old<#>Much Longer Title"),
    )
    .unwrap();

    let mut writer = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::System,
        ..Default::default()
    };
    writer
        .process(EngineType::Wolf, &data, &translation, Some(&output))
        .unwrap();

    let written_game = fs::read(output.join("Data/BasicData/Game.dat")).unwrap();
    let decoded_game = Decoded::load(&written_game, FileType::GameDat, None).unwrap();
    let parsed_game = GameDat::parse(&mut decoded_game.cursor(), false).unwrap();
    assert_eq!(parsed_game.title, bytes("Much Longer Title"));
    assert_eq!(parsed_game.file_size, (written_game.len() - 1) as u32);
    assert!(parsed_game.int_offset1 > 100);
    assert!(parsed_game.int_offset2 > 200);

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn wolf_append_purge_and_encoding_selection() {
    use crate::{BaseFlags, FileFlags};

    let root = std::env::temp_dir().join(format!("rvpacker_wolf_skip_enc_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (data, translation) = (root.join("Data"), root.join("translation"));
    fs::create_dir_all(data.join("MapData")).unwrap();
    fs::create_dir_all(data.join("BasicData")).unwrap();
    fs::create_dir_all(&translation).unwrap();

    // Map 1 has no strings and is skipped; Map 2 has Shift-JIS text.
    let empty_map = Map {
        events: Vec::new(),
        ..a_map()
    };
    let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("こんにちは");
    let mut text_map = a_map();
    text_map.events[0].pages[0].commands = vec![command(CommandKind::Message, "")];
    text_map.events[0].pages[0].commands[0].string_args[0] = Bytes::from(sjis.into_owned());

    let row = |s: &str| Row {
        name: bytes("r"),
        int_values: Vec::new(),
        string_values: vec![bytes(s)],
    };
    let settings = Database {
        is_utf8: false,
        version: 0xC4,
        types: vec![Type {
            name: bytes("maps"),
            description: bytes(""),
            fields: vec![Field {
                name: bytes("f"),
                kind: 1,
                unknown1: Bytes::default(),
                string_args: Vec::new(),
                args: Vec::new(),
                default_value: 0,
                index_info: 0x07D0,
            }],
            rows: vec![row(""), row("MapData/001.mps"), row("MapData/002.mps")],
            trailing_row_names: Vec::new(),
            extra_index_info: Vec::new(),
            field_type_list_size: 100,
            unknown1: 0,
            unknown2: None,
            fields_size: 1,
        }],
    };
    fs::write(data.join("MapData/001.mps"), empty_map.dump()).unwrap();
    fs::write(data.join("MapData/002.mps"), text_map.dump()).unwrap();
    fs::write(data.join("BasicData/SysDataBase.dat"), settings.dump_dat(false)).unwrap();
    fs::write(data.join("BasicData/SysDataBase.project"), settings.dump_project()).unwrap();

    fs::write(
        translation.join("maps.txt"),
        "<!>ID<#>1\n<!>NAME<#>MapData/001.mps\nOldLine<#>OldTr\n<!>ID<#>2\n<!>NAME<#>002.mps\nこんにちは<#>Hello\nUntranslated<#>\nStale<#>Gone",
    )
    .unwrap();

    // Append with SkipObsolete keeps skipped empty Map 1 and drops stale line from Map 2.
    // Explicit UTF-8 read/write encodings are ignored for Wolf 2.x (legacy falls back to Shift-JIS).
    let mut append = Processor {
        mode: Mode::Read {
            append: true,
            force: false,
        },
        file_flags: FileFlags::Map,
        flags: BaseFlags::SkipObsolete,
        skip_maps: vec![1],
        read_encoding: Some(encoding_rs::UTF_8),
        write_encoding: Some(encoding_rs::UTF_8),
        ..Default::default()
    };
    append.process(EngineType::Wolf, &data, &translation, None).unwrap();
    let after_append = fs::read_to_string(translation.join("maps.txt")).unwrap();
    assert!(after_append.contains("OldLine<#>OldTr"), "{after_append}");
    assert!(after_append.contains("こんにちは<#>Hello"), "{after_append}");
    assert!(!after_append.contains("Stale<#>Gone"), "{after_append}");

    // Ensure an untranslated row exists before purging.
    fs::write(translation.join("maps.txt"), format!("{after_append}\nDropMe<#>\n")).unwrap();

    // Purge keeps translated rows and drops untranslated ones.
    let mut purge = Processor {
        mode: Mode::Purge,
        file_flags: FileFlags::Map,
        ..Default::default()
    };
    purge.process(EngineType::Wolf, &data, &translation, None).unwrap();
    let after_purge = fs::read_to_string(translation.join("maps.txt")).unwrap();
    assert!(after_purge.contains("こんにちは<#>Hello"), "{after_purge}");
    assert!(!after_purge.contains("DropMe<#>"), "{after_purge}");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn wolf_extracts_message_ending_in_txt() {
    let mut map = a_map();
    map.is_utf8 = true;
    map.events[0].pages[0].commands = vec![command(CommandKind::Message, "Check readme.txt")];

    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let (map_out, _) = base
        .fuzz_wolf_files(
            crate::RPGMFileType::WolfMap,
            &[("MapData/001.mps".to_owned(), map.dump())],
            None,
            None,
        )
        .unwrap();
    let map_txt = String::from_utf8(map_out.unwrap().as_ref().to_vec()).unwrap();
    assert!(map_txt.contains("Check readme.txt<#>"), "{map_txt}");
}

#[test]
fn wolf_write_crlf_translation_does_not_double_cr() {
    let mut map = a_map();
    map.is_utf8 = true;
    map.events[0].pages[0].commands = vec![
        command(CommandKind::Message, "Check readme.txt"),
        command(CommandKind::Message, "Hello\r\nWorld"),
    ];

    let tr = "<!>ID<#>30000\nHello\\#World<#>Bonjour\r\\#Monde\n";
    let mut write_map = crate::core::Base::new(Mode::Write, EngineType::Wolf);
    let (_, written) = write_map
        .fuzz_wolf_files(
            crate::RPGMFileType::WolfMap,
            &[("MapData/001.mps".to_owned(), map.dump())],
            Some(tr),
            None,
        )
        .unwrap();
    assert_eq!(written.len(), 1);
    let dec = Decoded::load(&written[0].1, FileType::Map, None).unwrap();
    let parsed = Map::parse(&mut dec.cursor()).unwrap();
    assert_eq!(
        parsed.events[0].pages[0].commands[1].string_args[0].as_ref(),
        b"Bonjour\r\nMonde"
    );
}

#[test]
fn wolf_write_ignores_invalid_editor_type_name_and_translates_txt_prose() {
    let mut db = a_database();
    db.is_utf8 = true;
    db.types[0].name = Bytes::from(vec![0xff, 0xfe]);
    db.types[0].rows[0].string_values[0] = bytes("Writes to log.txt");

    let db_tr = "<!>ID<#>0\nWrites to log.txt<#>Journal\n";
    let mut write_db = crate::core::Base::new(Mode::Write, EngineType::Wolf);
    let (_, db_written) = write_db
        .fuzz_wolf_files(
            crate::RPGMFileType::WolfDatabase,
            &[
                ("BasicData/DataBase.dat".to_owned(), db.dump_dat(false)),
                ("BasicData/DataBase.project".to_owned(), db.dump_project()),
            ],
            Some(db_tr),
            None,
        )
        .unwrap();
    assert_eq!(db_written.len(), 1);
    let proj_bytes = db.dump_project();
    let decoded_dat = Decoded::load(&db_written[0].1, FileType::DataBase, None).unwrap();
    let decoded_proj = Decoded::load(&proj_bytes, FileType::Project, None).unwrap();
    let written_db = Database::parse(&mut decoded_dat.cursor(), &mut decoded_proj.cursor(), false).unwrap();
    assert!(
        written_db.types[0]
            .rows
            .iter()
            .any(|row| row.string_values.iter().any(|val| val == &bytes("Journal"))),
        "expected translated database value 'Journal'"
    );
}

#[test]
fn wolf_common_events_write_skips_untouched_source() {
    use fenriir::rpg::common_events::{CommonEvent, CommonEvents};

    // WolfCommonEvents uses per-source write_hits delta (untouched second source isn't rewritten).
    let ce_bytes = CommonEvents {
        is_utf8: true,
        legacy: false,
        version: 0xC8,
        terminator: 0x89,
        events: vec![CommonEvent {
            id: 0,
            unknown1: 0,
            unknown2: Bytes::from(vec![0; 7]),
            name: bytes("Ev"),
            commands: vec![command(CommandKind::Message, "Hello")],
            unknown11: bytes(""),
            description: bytes(""),
            unknown3: Vec::new(),
            unknown4: Bytes::default(),
            unknown5: Vec::new(),
            unknown6: Vec::new(),
            tail: fenriir::rpg::common_events::EventTail::Modern {
                unknown7: Bytes::from(vec![0; 0x1D]),
                unknown8: Box::new(std::array::from_fn(|_| bytes(""))),
                unknown9: bytes(""),
                extra: None,
            },
        }],
    };
    let untouched = CommonEvents {
        is_utf8: true,
        legacy: false,
        version: 0xC8,
        terminator: 0x89,
        events: Vec::new(),
    };
    let mut write_ce = crate::core::Base::new(Mode::Write, EngineType::Wolf);
    let (_, ce_written) = write_ce
        .fuzz_wolf_files(
            crate::RPGMFileType::WolfCommonEvents,
            &[
                ("BasicData/CE1.dat".to_owned(), ce_bytes.dump()),
                ("BasicData/CE2.dat".to_owned(), untouched.dump()),
            ],
            Some("<!>ID<#>0\nHello<#>Hola\n"),
            None,
        )
        .unwrap();
    assert_eq!(ce_written.len(), 1);
    assert_eq!(ce_written[0].0, 0);
}

#[test]
fn wolf_map_lookup_normalizes_backslashes() {
    let mut map = a_map();
    map.is_utf8 = true;

    let mut sys_db = a_database();
    sys_db.is_utf8 = true;
    sys_db.types[0].name = bytes("MapList");
    sys_db.types[0].rows = vec![Row {
        name: bytes("row0"),
        int_values: Vec::new(),
        string_values: vec![bytes("MapData/001.mps")],
    }];

    let sources = vec![
        ("MapData\\001.mps".to_owned(), map.dump()),
        ("BasicData/SysDatabase.dat".to_owned(), sys_db.dump_dat(false)),
        ("BasicData/SysDatabase.project".to_owned(), sys_db.dump_project()),
    ];
    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let (data, _) = base
        .fuzz_wolf_files(crate::RPGMFileType::WolfMap, &sources, None, None)
        .unwrap();
    let txt = String::from_utf8(data.unwrap().as_ref().to_vec()).unwrap();
    assert!(txt.contains("<!>ID<#>0\n"), "{txt:?}");
}

#[test]
fn wolf_database_ignores_out_of_bounds_file_field_slot() {
    let mut db = a_database();
    db.types[0].fields[0].index_info = 0xFFFF_FFFF;
    let sources = vec![
        ("BasicData/DataBase.dat".to_owned(), db.dump_dat(false)),
        ("BasicData/DataBase.project".to_owned(), db.dump_project()),
    ];
    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let (data, _) = base
        .fuzz_wolf_files(crate::RPGMFileType::WolfDatabase, &sources, None, None)
        .unwrap();
    let txt = String::from_utf8(data.unwrap().as_ref().to_vec()).unwrap();
    assert!(txt.contains("Potion<#>"), "{txt:?}");
}

#[test]
fn wolf_legacy_map_filename_stays_utf8() {
    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    for path in ["MapData/町.mps", "MapData/語.mps"] {
        let sources = vec![(path.to_owned(), a_map().dump())];
        let (data, _) = base
            .fuzz_wolf_files(crate::RPGMFileType::WolfMap, &sources, None, None)
            .unwrap();
        let txt = String::from_utf8(data.unwrap().as_ref().to_vec()).unwrap();
        let name = path.rsplit('/').next().unwrap();
        assert!(txt.contains(&format!("<!>NAME<#>{name}\n")), "{txt:?}");
    }
}

#[test]
fn wolf_empty_common_events_rewrites_on_append_with_skip_obsolete() {
    use crate::BaseFlags;
    use fenriir::rpg::common_events::CommonEvents;

    let empty = CommonEvents {
        is_utf8: false,
        legacy: false,
        version: 0xC8,
        terminator: 0x89,
        events: Vec::new(),
    };
    let sources = vec![("BasicData/CommonEvent.dat".to_owned(), empty.dump())];
    let mut base = crate::core::Base::new(
        Mode::Read {
            append: true,
            force: true,
        },
        EngineType::Wolf,
    );
    base.flags = BaseFlags::SkipObsolete;
    let (data, _) = base
        .fuzz_wolf_files(
            crate::RPGMFileType::WolfCommonEvents,
            &sources,
            Some("<!>ID<#>1\nOld<#>Viejo"),
            None,
        )
        .unwrap();
    let out = data.expect("empty wolf file should rewrite on append with SkipObsolete");
    assert!(out.as_ref().is_empty(), "{:?}", String::from_utf8_lossy(out.as_ref()));
}

#[test]
fn wolf_write_preserves_lone_cr_line_breaks() {
    let mut map = a_map();
    map.events[0].pages[0].commands[0].string_args[0] = bytes("A\rB");
    let sources = vec![("MapData/001.mps".to_owned(), map.dump())];

    let mut reader = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let (out, _) = reader
        .fuzz_wolf_files(crate::RPGMFileType::WolfMap, &sources, None, None)
        .unwrap();
    let tr = String::from_utf8(out.unwrap().as_ref().to_vec())
        .unwrap()
        .replace(r"A\#B<#>", r"A\#B<#>C\#D");

    let mut writer = crate::core::Base::new(Mode::Write, EngineType::Wolf);
    let (_, written) = writer
        .fuzz_wolf_files(crate::RPGMFileType::WolfMap, &sources, Some(&tr), None)
        .unwrap();
    let decoded = Decoded::load(&written[0].1, FileType::Map, None).unwrap();
    let parsed = Map::parse(&mut decoded.cursor()).unwrap();
    assert_eq!(parsed.events[0].pages[0].commands[0].string_args[0], bytes("C\rD"));
}

#[test]
fn wolf_map_ids_skips_unrelated_invalid_columns() {
    let mut settings = a_database();
    settings.is_utf8 = true;
    let second_field = fenriir::rpg::database::Field {
        index_info: 0x07D1,
        ..settings.types[0].fields[0].clone()
    };
    settings.types[0].fields.push(second_field);
    settings.types[0].fields_size = 2;
    settings.types[0].rows = vec![Row {
        name: bytes("row"),
        int_values: Vec::new(),
        string_values: vec![bytes("MapData/001.mps"), Bytes::from(vec![0xff, 0xfe])],
    }];
    let sources = vec![
        ("MapData/001.mps".to_owned(), a_map().dump()),
        ("BasicData/SysDatabase.dat".to_owned(), settings.dump_dat(false)),
        ("BasicData/SysDatabase.project".to_owned(), settings.dump_project()),
    ];

    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let (out, _) = base
        .fuzz_wolf_files(crate::RPGMFileType::WolfMap, &sources, None, Some(encoding_rs::UTF_8))
        .unwrap();
    let text = String::from_utf8(out.unwrap().as_ref().to_vec()).unwrap();
    assert!(text.starts_with("<!>ID<#>0\n"), "{text}");
}

#[test]
fn wolf_database_matches_backslash_paths() {
    let mut db = a_database();
    db.is_utf8 = true;
    let sources = vec![
        ("BasicData\\CDataBase.dat".to_owned(), db.dump_dat(false)),
        ("BasicData\\CDataBase.project".to_owned(), db.dump_project()),
    ];
    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let (out, _) = base
        .fuzz_wolf_files(crate::RPGMFileType::WolfDatabase, &sources, None, None)
        .unwrap();
    let text = String::from_utf8(out.unwrap().as_ref().to_vec()).unwrap();
    assert!(text.starts_with("<!>ID<#>10000\n"), "{text}");
}

#[test]
fn wolf_identity_translation_skips_write_and_normalizes_lf_crlf() {
    let mut db = a_database();
    db.is_utf8 = true;
    db.types[0].rows = vec![Row {
        name: bytes("row"),
        int_values: Vec::new(),
        string_values: vec![bytes("A\nB")],
    }];
    let sources = vec![
        ("BasicData/DataBase.dat".to_owned(), db.dump_dat(false)),
        ("BasicData/DataBase.project".to_owned(), db.dump_project()),
    ];

    let mut writer = crate::core::Base::new(Mode::Write, EngineType::Wolf);
    let tr_ident = "<!>ID<#>0\n<!>NAME<#>items\nA\\#B<#>A\\#B\n";
    let (_, written) = writer
        .fuzz_wolf_files(crate::RPGMFileType::WolfDatabase, &sources, Some(tr_ident), None)
        .unwrap();
    assert!(written.is_empty());

    let tr_crlf = "<!>ID<#>0\n<!>NAME<#>items\nA\\#B<#>C\r\\#D\n";
    let (_, written) = writer
        .fuzz_wolf_files(crate::RPGMFileType::WolfDatabase, &sources, Some(tr_crlf), None)
        .unwrap();
    let dec_dat = Decoded::load(&written[0].1, FileType::DataBase, None).unwrap();
    let dec_proj = Decoded::load(&sources[1].1, FileType::Project, dec_dat.proj_key()).unwrap();
    let parsed = Database::parse(&mut dec_dat.cursor(), &mut dec_proj.cursor(), false).unwrap();
    assert_eq!(parsed.types[0].rows[0].string_values[0].as_ref(), b"C\nD");
}

#[test]
fn wolf_is_asset_path_handles_prose_and_paths() {
    for (text, expected) in [
        ("Graphics/potion.png", true),
        ("SE/use.ogg", true),
        ("Picture/背景.png", true),
        ("Graphics/hero.png", true),
        ("設定はconfig.txt", false),
        ("セーブはsave.sav", false),
        ("foo.xyz", false),
        ("hello world.png", false),
        ("dialogue,here.txt", false),
        ("noextension", false),
    ] {
        assert_eq!(super::is_asset_path(text), expected, "{text}");
    }
}

#[test]
fn wolf_restores_base_encodings_after_legacy_file() {
    let db = a_database(); // is_utf8 = false -> sets SHIFT_JIS internally
    let sources = vec![
        ("BasicData/DataBase.dat".to_owned(), db.dump_dat(false)),
        ("BasicData/DataBase.project".to_owned(), db.dump_project()),
    ];
    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    base.set_read_encoding(Some(encoding_rs::UTF_8));
    base.set_write_encoding(Some(encoding_rs::UTF_8)).unwrap();
    base.fuzz_wolf_files(crate::RPGMFileType::WolfDatabase, &sources, None, None)
        .unwrap();
    assert_eq!(base.read_encoding, Some(encoding_rs::UTF_8));
    assert_eq!(base.write_encoding, Some(encoding_rs::UTF_8));
}

#[test]
fn wolf_duplicate_mode_remove_round_trips() {
    let mut map = a_map();
    let msg = command(CommandKind::Message, "Hello again");
    map.events[0].pages[0].commands = vec![msg.clone(), msg];
    let sources = vec![("MapData/001.mps".to_owned(), map.dump())];

    let mut reader = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    reader.duplicate_mode = crate::DuplicateMode::Remove;
    let (out, _) = reader
        .fuzz_wolf_files(crate::RPGMFileType::WolfMap, &sources, None, None)
        .unwrap();
    let text = String::from_utf8(out.unwrap().as_ref().to_vec()).unwrap();
    assert_eq!(text.matches("Hello again<#>").count(), 1, "{text}");

    let tr = text.replace("Hello again<#>", "Hello again<#>Bonjour");
    let mut writer = crate::core::Base::new(Mode::Write, EngineType::Wolf);
    writer.duplicate_mode = crate::DuplicateMode::Remove;
    let (_, written) = writer
        .fuzz_wolf_files(crate::RPGMFileType::WolfMap, &sources, Some(&tr), None)
        .unwrap();
    let decoded = Decoded::load(&written[0].1, FileType::Map, None).unwrap();
    let parsed = Map::parse(&mut decoded.cursor()).unwrap();
    assert_eq!(parsed.events[0].pages[0].commands[0].string_args[0], bytes("Bonjour"));
    assert_eq!(parsed.events[0].pages[0].commands[1].string_args[0], bytes("Bonjour"));
}

#[test]
fn shift_jis_file_field_with_ascii_trail_byte_is_skipped() {
    let mut db = a_database();
    // 0x89 0x41 is Shift-JIS '陰' (trail byte 0x41 = 'A').
    db.types[0].rows = vec![Row {
        name: bytes("row"),
        int_values: Vec::new(),
        string_values: vec![Bytes::from(b"\x89A.ogg\r\n90\r\n100".to_vec())],
    }];
    let sources = vec![
        ("BasicData/DataBase.dat".to_owned(), db.dump_dat(false)),
        ("BasicData/DataBase.project".to_owned(), db.dump_project()),
    ];
    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let (out, _) = base
        .fuzz_wolf_files(crate::RPGMFileType::WolfDatabase, &sources, None, None)
        .unwrap();
    assert!(out.is_none(), "expected sound asset path to be skipped");
}

#[test]
fn corrupt_project_error_blames_project_file() {
    let db = a_database();
    let sources = vec![
        ("BasicData/DataBase.dat".to_owned(), db.dump_dat(false)),
        ("BasicData/DataBase.project".to_owned(), b"bad".to_vec()),
    ];
    let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let err = base
        .fuzz_wolf_files(crate::RPGMFileType::WolfDatabase, &sources, None, None)
        .err()
        .unwrap();
    assert!(err.to_string().contains("DataBase.project"), "{err}");
}

#[test]
fn corrupt_wolf_files_report_in_file_error_for_every_kind() {
    let cases = [
        (
            crate::RPGMFileType::WolfMap,
            vec![("MapData/Broken.mps".to_owned(), b"bad".to_vec())],
            "MapData/Broken.mps",
        ),
        (
            crate::RPGMFileType::WolfCommonEvents,
            vec![("BasicData/CommonEvent.dat".to_owned(), b"bad".to_vec())],
            "BasicData/CommonEvent.dat",
        ),
        (
            crate::RPGMFileType::WolfDatabase,
            vec![
                ("BasicData/DataBase.dat".to_owned(), b"bad".to_vec()),
                ("BasicData/DataBase.project".to_owned(), b"bad".to_vec()),
            ],
            "BasicData/DataBase.dat",
        ),
        (
            crate::RPGMFileType::WolfSystem,
            vec![("BasicData/Game.dat".to_owned(), b"bad".to_vec())],
            "BasicData/Game.dat",
        ),
    ];

    for (kind, sources, expected_path) in cases {
        let mut base = crate::core::Base::new(Mode::read(), EngineType::Wolf);
        let err = base.fuzz_wolf_files(kind, &sources, None, None).err().unwrap();
        assert!(
            matches!(&err, crate::Error::InFile { file, .. } if file == expected_path),
            "{kind:?}: expected InFile({expected_path}), got {err:?}"
        );
    }
}

#[test]
fn wolf_db_file_field_skips_multiline_sound_value() {
    let mut db = a_database();
    db.types[0].fields.push(Field {
        name: bytes("slot1_file"),
        kind: super::FILE_FIELD,
        unknown1: Bytes::default(),
        string_args: Vec::new(),
        args: Vec::new(),
        default_value: 0,
        index_info: 0x07D1,
    });
    // Multi-line sound asset value is only skipped by `FILE_FIELD` + `picks_file`, not bare `is_asset_path`.
    db.types[0].rows[0].string_values = vec![bytes("Potion"), bytes("icon.ogg\r\n90\r\n100")];
    for row in &mut db.types[0].rows[1..] {
        row.string_values.resize(2, bytes(""));
    }
    db.types[0].fields_size = 2;

    let sources = vec![
        ("BasicData/DataBase.dat".to_owned(), db.dump_dat(false)),
        ("BasicData/DataBase.project".to_owned(), db.dump_project()),
    ];

    let mut reader = crate::core::Base::new(Mode::read(), EngineType::Wolf);
    let (out, _) = reader
        .fuzz_wolf_files(crate::RPGMFileType::WolfDatabase, &sources, None, None)
        .unwrap();
    let txt = String::from_utf8(out.unwrap().as_ref().to_vec()).unwrap();
    assert!(txt.contains("Potion<#>"), "{txt}");
    assert!(!txt.contains("icon.ogg"), "{txt}");
}
