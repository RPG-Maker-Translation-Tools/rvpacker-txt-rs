use rvpacker_txt_rs_lib::{
    EngineType, Error,
    save::{dump, get_save_summary, load},
};

/// Output of `LZString.compressToBase64` (lz-string 1.5.0), the reference implementation MV uses.
const REFERENCE: &[(&str, &str)] = &[
    ("", "Q==="),
    ("a", "IZA="),
    ("hello", "BYUwNmD2Q==="),
    ("hello hello hello hello", "BYUwNmD2AEoTcq3FIA=="),
    (
        "Привет, мир! 日本語 😀",
        "vgggEQQcIITCCKwghCIANAAkDwgYQEIGFPTQNOaDyohgvBuAAe0A",
    ),
];

#[test]
fn dump_matches_lz_string() {
    for &(plain, compressed) in REFERENCE {
        assert_eq!(dump(plain), compressed, "dump({plain:?})");
    }
}

#[test]
fn load_matches_lz_string() {
    for &(plain, compressed) in REFERENCE {
        assert_eq!(load(compressed).as_deref(), Some(plain), "load({compressed:?})");
    }
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of thousands of bytes or more take Miri hours")]
fn lz_string_round_trips_large_input() {
    let repetitive = r#"{"a":1,"b":[1,2,3,null,"x"]}"#.repeat(5000);
    let zeros = "0".repeat(100_000);
    let mixed: String = (0u32..20_000)
        .map(|i| char::from_u32((i * 7919) % 0xD000).unwrap_or('?'))
        .collect();

    for plain in [&repetitive, &zeros, &mixed] {
        assert_eq!(load(&dump(plain)).as_deref(), Some(plain.as_str()));
    }
}

#[test]
fn load_rejects_garbage() {
    assert_eq!(load(""), None);
    assert_eq!(load("not base64!"), None);
    // Valid alphabet, but ends before the end-of-stream marker.
    assert_eq!(load(&dump("hello world")[..4]), None);
}

#[test]
fn mvmz_summary() {
    let json = r#"{
        "system": {"_framesOnSave": 7260},
        "map": {"_mapId": 12},
        "switches": {"_data": [null, true, false]},
        "variables": {"_data": {"@a": [null, 5, 7]}},
        "actors": {"_data": [null, {"_actorId": 1, "_name": "Harold", "_nickname": "Hero", "_classId": 3, "_level": 9,
                                    "_hp": 40, "_mp": 12, "_tp": 5},
                             {"_actorId": 2, "_name": "Marsha", "_nickname": "", "_classId": 4, "_level": 2,
                              "_hp": 1, "_mp": 2, "_tp": 3}]},
        "party": {"_gold": 99, "_actors": [2, 1], "_items": {"1": 3}, "_weapons": {"4": 1}, "_armors": {}}
    }"#;

    let summary = get_save_summary(dump(json).as_bytes(), EngineType::MVMZ, None).unwrap();

    assert_eq!(summary.frames, 7260);
    assert_eq!(summary.map_id, 12);
    assert_eq!(summary.gold, 99);
    assert_eq!(summary.party, [2, 1]);
    assert_eq!(summary.actors.len(), 2);
    assert_eq!(summary.actors[0].name, "Harold");
    assert_eq!(summary.actors[0].tp, 5);
    assert_eq!((summary.items[0].id, summary.items[0].count), (1, 3));
    assert_eq!(summary.weapons[0].id, 4);
    assert_eq!(summary.switches, [false, true, false]);
    assert_eq!(summary.variables, [0, 5, 7]);
}

#[test]
fn summary_rejects_garbage() {
    let summary = |engine| get_save_summary(b"not a save", engine, None).map(|_| ());
    assert!(matches!(summary(EngineType::MVMZ), Err(Error::InvalidSave)));
    assert!(matches!(summary(EngineType::VXAce), Err(Error::MarshalLoad(_))));
    assert!(matches!(summary(EngineType::RM2K), Err(Error::Rm2kLoad(_))));
}

/// Written by `tests/fixtures/saves/generate.rb`, which holds the values the tests below expect.
const VX_ACE_SAVE: &[u8] = include_bytes!("fixtures/saves/vxace.rvdata2");
const XP_SAVE: &[u8] = include_bytes!("fixtures/saves/xp.rxdata");

#[test]
fn a_vx_ace_save_is_summarized() {
    let summary = get_save_summary(VX_ACE_SAVE, EngineType::VXAce, None).unwrap();

    // The playtime comes from the header stream, in seconds.
    assert_eq!(summary.frames, 1234 * 60);
    assert_eq!(summary.map_id, 12);
    assert_eq!(summary.gold, 99);
    assert_eq!(summary.party, [2, 1]);
    assert_eq!(summary.actors.len(), 2);
    assert_eq!(summary.actors[0].name, "Harold");
    assert_eq!(summary.actors[0].nickname, "Hero");
    assert_eq!(summary.actors[0].mp, 12);
    assert_eq!(summary.actors[0].tp, 5);
    assert_eq!(summary.actors[1].name, "Marsha");
    assert_eq!((summary.items[0].id, summary.items[0].count), (1, 3));
    assert_eq!(summary.weapons[0].id, 4);
    assert!(summary.armors.is_empty());
    assert_eq!(summary.switches, [false, true, false]);
    assert_eq!(summary.variables, [0, 5, 7]);
}

#[test]
fn an_xp_save_is_summarized() {
    let summary = get_save_summary(XP_SAVE, EngineType::XP, None).unwrap();

    // The frame count is the first stream, a bare integer.
    assert_eq!(summary.frames, 5400);
    assert_eq!(summary.map_id, 7);
    assert_eq!(summary.gold, 150);
    assert_eq!(summary.party, [2, 1]);
    // Harold comes from `Game_Actors`; the party's copy of him is not added twice.
    assert_eq!(summary.actors.len(), 2);
    assert_eq!(summary.actors[0].name, "Harold");
    assert_eq!(summary.actors[1].name, "Marsha");
    // XP calls the magic points SP, and stores no nickname or TP.
    assert_eq!(summary.actors[1].mp, 8);
    assert!(summary.actors[1].nickname.is_empty());
    assert_eq!(summary.actors[1].tp, 0);
    assert!(summary.switches.is_empty());
}

#[test]
fn a_mvmz_payload_that_is_not_json_is_a_parse_error() {
    assert!(matches!(
        get_save_summary(dump("not json").as_bytes(), EngineType::MVMZ, None),
        Err(Error::JsonParse(_))
    ));
}

#[test]
fn a_mvmz_save_with_odd_values_is_read_leniently() {
    // Each malformed value falls back to its default or is skipped, and the rest of the save still reads.
    let json = r#"{
        "system": {"_framesOnSave": -3},
        "switches": {"_data": ["yes"]},
        "variables": {"_data": 5},
        "actors": {"_data": [null, {"_name": "Solo"}]},
        "party": {"_actors": [1, "x"], "_items": {"oops": 1, "2": 4}}
    }"#;

    let summary = get_save_summary(dump(json).as_bytes(), EngineType::MVMZ, None).unwrap();

    assert_eq!(summary.frames, 0);
    assert_eq!(summary.party, [1]);
    assert_eq!(summary.gold, 0);
    assert_eq!(
        summary
            .items
            .iter()
            .map(|stack| (stack.id, stack.count))
            .collect::<Vec<_>>(),
        [(2, 4)]
    );
    assert_eq!(summary.switches, [false]);
    assert!(summary.variables.is_empty());
    assert_eq!(summary.actors.len(), 1);
    assert_eq!(summary.actors[0].name, "Solo");
    assert_eq!(summary.actors[0].actor_id, 0);
}

#[test]
fn a_marshal_save_with_missing_or_odd_fields_gets_defaults() {
    // `Game_Map` with no ivars at all.
    let map = get_save_summary(b"\x04\x08o:\x0dGame_Map\x00", EngineType::VXAce, None).unwrap();
    assert_eq!((map.map_id, map.gold, map.frames), (0, 0, 0));
    assert!(map.actors.is_empty() && map.items.is_empty());

    // `Game_Actors` holding one `Game_Actor` whose `@name` is an integer, not a string.
    let actors = b"\x04\x08o:\x10Game_Actors\x06:\x0a@data[\x06o:\x0fGame_Actor\x06:\x0a@namei\x06";
    let summary = get_save_summary(actors, EngineType::VXAce, None).unwrap();
    assert_eq!(summary.actors.len(), 1);
    assert!(summary.actors[0].name.is_empty());
    assert_eq!(summary.actors[0].actor_id, 0);
}

#[test]
fn the_playtime_header_is_read_in_seconds_and_clamped() {
    // `{:playtime_s => 10}`, then `{:playtime_s => -5}`: the first one found wins.
    let header = |seconds: &[u8]| [&b"\x04\x08{\x06:\x0fplaytime_s"[..], seconds].concat();

    assert_eq!(
        get_save_summary(&header(b"i\x0f"), EngineType::VXAce, None)
            .unwrap()
            .frames,
        600
    );
    assert_eq!(
        get_save_summary(&header(b"i\xfb"), EngineType::VXAce, None)
            .unwrap()
            .frames,
        0
    );
    // A negative frame count in an XP stream is clamped too.
    assert_eq!(
        get_save_summary(b"\x04\x08i\xfb", EngineType::XP, None).unwrap().frames,
        0
    );
}

#[test]
fn mz_summary_decodes_the_runtime_zlib_string() {
    // Independent zlib level-one output, mapped byte for byte into the UTF-8 string MZ writes.
    let save: String = [
        0x78, 0x01, 0xab, 0x56, 0x2a, 0x48, 0x2c, 0x2a, 0xa9, 0x54, 0xb2, 0xaa, 0x56, 0x8a, 0x4f, 0xcf, 0xcf, 0x49,
        0x51, 0xb2, 0x32, 0x37, 0xae, 0xd5, 0x51, 0xca, 0x4d, 0x2c, 0x00, 0x0b, 0x01, 0x69, 0x4f, 0xa0, 0x98, 0xa1,
        0x51, 0x6d, 0x2d, 0x00, 0x2a, 0x9b, 0x0d, 0x97,
    ]
    .into_iter()
    .map(char::from)
    .collect();
    let summary = get_save_summary(save.as_bytes(), EngineType::MVMZ, None).unwrap();
    assert_eq!((summary.gold, summary.map_id), (73, 12));
}

#[test]
fn a_marshal_actor_name_that_does_not_decode_is_reported() {
    // `Game_Actors` holding one `Game_Actor` whose untagged `@name` is the single byte `0xFF`.
    let actors = b"\x04\x08o:\x10Game_Actors\x06:\x0a@data[\x06o:\x0fGame_Actor\x06:\x0a@name\"\x06\xff";

    assert!(matches!(
        get_save_summary(actors, EngineType::XP, None),
        Err(Error::InvalidText { .. })
    ));
}

#[test]
fn a_damaged_mvmz_payload_is_invalid() {
    for (what, save) in [
        ("not utf-8", &[0xff, 0xfe][..]),
        // MZ writes every byte as the code point of the same value, so none is above U+00FF.
        ("a character that is not a byte", "x\u{100}".as_bytes()),
        ("corrupt zlib data", b"x\x01garbage"),
    ] {
        assert!(
            matches!(get_save_summary(save, EngineType::MVMZ, None), Err(Error::InvalidSave)),
            "{what}"
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "hundreds of thousands of bytes or more take Miri hours")]
#[allow(clippy::similar_names)]
fn mz_save_rejects_decompressed_payload_exceeding_limit() {
    use std::io::Write;

    let oversize = vec![b' '; (2 * (128 << 20)) + 1];
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&oversize).unwrap();
    let compressed = encoder.finish().unwrap();
    let encoded: String = compressed.into_iter().map(char::from).collect();
    assert!(encoded.starts_with('x'));

    assert!(matches!(
        get_save_summary(encoded.as_bytes(), EngineType::MVMZ, None),
        Err(Error::InvalidSave)
    ));
}

mod rm2k {
    // RM2K/2003 save summaries (`SaveNN.lsd`). The saves are built here with rm2k-lib's own writer, so no game file is needed:
    // a save holding only the magic header loads with every field at its default, and the test sets the fields it reads.

    use rm2k::{
        engine::{Engine, SaveOpt},
        field::{BitArray, Packed},
    };
    use rvpacker_txt_rs_lib::{EngineType, Error, save::get_save_summary};

    /// The LSD magic, as written: its length as a varint, then `LcfSaveData`.
    const LSD_MAGIC: &[u8] = b"\x0bLcfSaveData";

    fn lsd(build: impl FnOnce(&mut rm2k::rpg::Save<'static>)) -> Vec<u8> {
        let mut save = rm2k::file::load_save(LSD_MAGIC)
            .expect("the magic is a valid header")
            .value;
        build(&mut save);

        let mut out = Vec::new();
        rm2k::file::save_save(&save, &mut out, Engine::R2K, SaveOpt::default(), &[]).expect("writing into a Vec");
        out
    }

    #[test]
    fn an_rm2k_save_is_summarized() {
        let bytes = lsd(|save| {
            save.system.frame_count = 5400;
            save.party_location.map_id = 7;
            save.inventory.gold = 150;
            save.inventory.party = Packed(vec![2, 1]);
            save.inventory.item_ids = Packed(vec![3]);
            save.inventory.item_counts = Packed(vec![4]);
            // One byte per switch: switch 1 on, switch 2 off.
            save.system.switches = BitArray::from_vec(vec![1, 0]);
            save.system.variables = Packed(vec![5, 7]);
        });

        let summary = get_save_summary(&bytes, EngineType::RM2K, None).unwrap();

        assert_eq!(summary.frames, 5400);
        assert_eq!(summary.map_id, 7);
        assert_eq!(summary.gold, 150);
        assert_eq!(summary.party, [2, 1]);
        assert_eq!((summary.items[0].id, summary.items[0].count), (3, 4));
        // Switch and variable 1 come first in the file, and index 0 is unused.
        assert_eq!(summary.switches, [false, true, false]);
        assert_eq!(summary.variables, [0, 5, 7]);
    }

    #[test]
    fn a_file_that_is_not_an_rm2k_save_is_rejected() {
        assert!(get_save_summary(b"not a save", EngineType::RM2K, None).is_err());
        assert!(matches!(
            get_save_summary(b"\x0bNotLcfData!", EngineType::RM2K, None),
            Err(Error::Rm2kLoad(_) | Error::InvalidSave)
        ));
    }

    /// An actor the save holds. Every field the summary doesn't read keeps a neutral default, since serde needs them all.
    fn actor(
        id: i32,
        name: &str,
        title: &str,
        class_id: i32,
        level: i32,
        hp: i32,
        sp: i32,
    ) -> rm2k::rpg::SaveActor<'static> {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": name,
            "title": title,
            "sprite_name": "",
            "sprite_id": 0,
            "transparency": 0,
            "face_name": "",
            "face_id": 0,
            "level": level,
            "exp": 0,
            "hp_mod": 0,
            "sp_mod": 0,
            "attack_mod": 0,
            "defense_mod": 0,
            "spirit_mod": 0,
            "agility_mod": 0,
            "skills": [],
            "equipped": [0, 0, 0, 0, 0],
            "current_hp": hp,
            "current_sp": sp,
            "battle_commands": [],
            "status": [],
            "changed_battle_commands": false,
            "class_id": class_id,
            "row": 0,
            "two_weapon": false,
            "lock_equipment": false,
            "auto_battle": false,
            "super_guard": false,
            "battler_animation": 0,
        }))
        .expect("the actor should deserialize")
    }

    #[test]
    fn an_rm2k_save_summarizes_its_actors() {
        let bytes = lsd(|save| {
            save.actors = rm2k::field::List(vec![actor(1, "Hero", "The Brave", 2, 7, 30, 8)]);
        });

        let summary = get_save_summary(&bytes, EngineType::RM2K, None).unwrap();
        let hero = &summary.actors[0];

        assert_eq!(
            (hero.actor_id, hero.name.as_str(), hero.nickname.as_str()),
            (1, "Hero", "The Brave")
        );
        assert_eq!((hero.class_id, hero.level, hero.hp, hero.mp), (2, 7, 30, 8));
    }

    #[test]
    fn a_name_the_game_never_changed_is_empty_in_the_summary() {
        // LCF stores `\x01` for a name the game never changed, so the summary leaves it empty.
        let bytes = lsd(|save| {
            save.actors = rm2k::field::List(vec![actor(2, "\u{1}", "\u{1}", 0, 1, 0, 0)]);
        });

        let summary = get_save_summary(&bytes, EngineType::RM2K, None).unwrap();

        assert_eq!(
            (summary.actors[0].name.as_str(), summary.actors[0].nickname.as_str()),
            ("", "")
        );
    }

    #[test]
    fn an_actor_name_that_does_not_decode_is_reported() {
        let mut bytes = lsd(|save| {
            save.actors = rm2k::field::List(vec![actor(1, "Hero", "", 0, 1, 0, 0)]);
        });
        // `0xFF` is never valid UTF-8, which is what names are read as without a read encoding.
        let name = bytes
            .windows(4)
            .position(|window| window == b"Hero")
            .expect("the name is stored as it is");
        bytes[name] = 0xff;

        assert!(matches!(
            get_save_summary(&bytes, EngineType::RM2K, None),
            Err(Error::InvalidText { .. })
        ));
    }
}

#[test]
fn marshal_save_skips_nil_party_members() {
    // `Game_Party` with `@actors = [nil]` must not fabricate actor 0.
    let mut party = vec![0x04, 0x08, b'o', b':', 10 + 5];
    party.extend_from_slice(b"Game_Party");
    party.extend_from_slice(&[6, b':', 7 + 5]);
    party.extend_from_slice(b"@actors");
    party.extend_from_slice(&[b'[', 6, b'0']);
    let summary = get_save_summary(&party, EngineType::XP, None).unwrap();
    assert!(summary.party.is_empty(), "{:?}", summary.party);
    assert!(summary.actors.is_empty(), "{:?}", summary.actors);
}
