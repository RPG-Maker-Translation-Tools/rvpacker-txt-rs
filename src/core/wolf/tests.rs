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
