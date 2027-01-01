use super::*;
use crate::archive::tests::{files_under, write_test_archive};
use encoding_rs::{SHIFT_JIS, UTF_8};
use rpgmad_lib::Engine;
use std::fs::write;
use tempfile::tempdir;

fn parse_cli(input: &Path, extra: &[&str]) -> Cli {
    let input = input.display().to_string();
    let mut args = vec!["rvpacker-txt-rs", "-i", input.as_str()];
    args.extend_from_slice(extra);
    Cli::parse_from(args)
}

/// An MV/MZ `www` folder with an empty `data/System.json`.
fn mv_game(root: &Path) -> PathBuf {
    let input = root.join("www");
    create_dir_all(input.join("data")).unwrap();
    write(input.join("data/System.json"), "{}").unwrap();
    input
}

/// An XP game whose only content is `Game.rgssad`, holding `entries`.
fn archive_game(root: &Path, entries: &[(&[u8], &[u8])]) -> PathBuf {
    let input = root.join("game");
    create_dir_all(&input).unwrap();
    write_test_archive(&input.join("Game.rgssad"), entries, Engine::Older);
    input
}

#[test]
fn parse_indices_expands_values_and_ranges() {
    assert_eq!(parse_indices("0,1,5-8").unwrap(), [0, 1, 5, 6, 7, 8]);
    assert_eq!(parse_indices(" 2 , 4 - 5 ,, ").unwrap(), [2, 4, 5]);
    assert!(parse_indices("").unwrap().is_empty());
}

#[test]
fn parse_indices_rejects_malformed_and_reversed_input() {
    for bad in ["5-2", "x", "1-x", "-1", "1.5"] {
        assert!(parse_indices(bad).is_err(), "{bad}");
    }
}

#[test]
fn parse_indices_caps_each_index_at_max_index() {
    assert_eq!(parse_indices(&MAX_INDEX.to_string()).unwrap(), [MAX_INDEX]);
    assert_eq!(
        parse_indices(&format!("0-{MAX_INDEX}")).unwrap().len(),
        MAX_INDEX as usize + 1
    );

    let over = MAX_INDEX + 1;
    for bad in [
        format!("{over}"),
        format!("{over}-{}", over + 1),
        format!("0-{over}"),
        "0-4294967295".to_string(),
    ] {
        let err = parse_indices(&bad).unwrap_err();
        assert!(err.contains(&MAX_INDEX.to_string()), "{bad}: {err}");
    }
}

#[test]
fn skip_events_splits_sections_and_indices() {
    let parsed = SkipEvents::from_str(" actors : 0, 1 ; ;items:2 ").unwrap();

    assert_eq!(
        parsed.0,
        [("actors".to_string(), vec![0, 1]), ("items".to_string(), vec![2])]
    );
    assert!(SkipEvents::from_str("actors").is_err());
    assert!(SkipEvents::from_str("").unwrap().0.is_empty());
}

#[test]
fn skip_files_names_resolve_case_insensitively_and_reject_typos() {
    let names = [
        ("actors", FileFlags::Actors),
        ("armors", FileFlags::Armors),
        ("classes", FileFlags::Classes),
        ("commonevents", FileFlags::CommonEvents),
        ("database", FileFlags::Database),
        ("enemies", FileFlags::Enemies),
        ("items", FileFlags::Items),
        ("map", FileFlags::Map),
        ("plugins", FileFlags::Scripts),
        ("scripts", FileFlags::Scripts),
        ("skills", FileFlags::Skills),
        ("states", FileFlags::States),
        ("system", FileFlags::System),
        ("troops", FileFlags::Troops),
        ("weapons", FileFlags::Weapons),
    ];
    for (name, flag) in names {
        assert_eq!(FFlags::from_str(name).unwrap().0, flag, "{name}");
    }
    assert_eq!(
        FFlags::from_str(" MAP , items ").unwrap().0,
        FileFlags::Map | FileFlags::Items
    );
    assert!(FFlags::from_str("").unwrap().0.is_empty());

    let err = FFlags::from_str("actress").unwrap_err();
    assert!(err.contains("actress"), "{err}");
}

#[test]
fn skip_event_kinds_resolves_names_and_rejects_unknown_ones() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    let mut cli = parse_cli(&input, &["read"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();

    let kinds = session
        .skip_event_kinds(SkipEvents::from_str("actors:0,1").unwrap())
        .unwrap();
    assert_eq!(kinds.len(), 1);
    assert_eq!(
        std::mem::discriminant(&kinds[0].0),
        std::mem::discriminant(&RPGMFileType::Actors)
    );
    assert_eq!(kinds[0].1, [0, 1]);

    let err = session
        .skip_event_kinds(SkipEvents::from_str("actors:0; bogus:2").unwrap())
        .unwrap_err();
    assert!(err.to_string().contains("bogus"), "{err}");
}

#[allow(clippy::needless_pass_by_value)]
fn is_variant(result: Result<RPGMFileType, String>, expected: RPGMFileType) -> bool {
    matches!(result, Ok(file) if std::mem::discriminant(&file) == std::mem::discriminant(&expected))
}

#[test]
fn resolve_file_type_maps_names_per_engine() {
    let mvmz = [
        ("Actors", RPGMFileType::Actors),
        ("armors", RPGMFileType::Armors),
        ("classes", RPGMFileType::Classes),
        ("commonevents", RPGMFileType::Events),
        ("enemies", RPGMFileType::Enemies),
        ("items", RPGMFileType::Items),
        ("skills", RPGMFileType::Skills),
        ("states", RPGMFileType::States),
        ("troops", RPGMFileType::Troops),
        ("weapons", RPGMFileType::Weapons),
    ];
    for (name, expected) in mvmz {
        assert!(
            is_variant(resolve_file_type(name, EngineType::MVMZ), expected),
            "{name}"
        );
    }

    let rm2k = [
        ("actors", RPGMFileType::Rm2kActors),
        ("battlecommands", RPGMFileType::Rm2kBattleCommands),
        ("classes", RPGMFileType::Rm2kClasses),
        ("commonevents", RPGMFileType::Rm2kCommonEvents),
        ("enemies", RPGMFileType::Rm2kEnemies),
        ("items", RPGMFileType::Rm2kItems),
        ("skills", RPGMFileType::Rm2kSkills),
        ("states", RPGMFileType::Rm2kStates),
        ("terms", RPGMFileType::Rm2kTerms),
        ("troops", RPGMFileType::Rm2kTroops),
    ];
    for (name, expected) in rm2k {
        assert!(
            is_variant(resolve_file_type(name, EngineType::RM2K), expected),
            "{name}"
        );
    }

    for (name, engine) in [
        ("acts", EngineType::MVMZ),
        ("terms", EngineType::MVMZ),
        ("armors", EngineType::RM2K),
        ("weapons", EngineType::RM2K),
    ] {
        assert!(resolve_file_type(name, engine).is_err(), "{name}");
    }
}

#[test]
fn parse_encoding_requires_an_ascii_compatible_codepage() {
    assert!(parse_encoding("shift_jis").is_ok());
    assert!(parse_encoding("utf-16le").is_err());
    assert!(parse_encoding("iso-2022-jp").is_err());
    assert!(parse_encoding("not-a-codepage").is_err());
}

#[test]
fn resolve_encoding_maps_labels_and_ignores_unknown_ones() {
    assert!(resolve_encoding(None).is_none());
    assert!(resolve_encoding(Some("bogus-codepage")).is_none());
    assert_eq!(resolve_encoding(Some("Shift_JIS")), Some(SHIFT_JIS));
}

#[test]
fn metadata_round_trips_and_writes_hashes_sorted() {
    let mut hashes = HashMap::default();
    hashes.insert("Map002.txt".to_string(), 2);
    hashes.insert("Actors.txt".to_string(), 1);
    let metadata = Metadata {
        duplicate_mode: DuplicateMode::Remove,
        line_separator: Some("<#>".into()),
        line_break: None,
        comment_prefix: Some("<!>".into()),
        read_encoding: Some("Shift_JIS".into()),
        map_events: true,
        use_ini_title: false,
        hashes: Some(hashes),
    };

    let json = to_string(&metadata).unwrap();
    assert!(json.find("Actors.txt").unwrap() < json.find("Map002.txt").unwrap());

    let back: Metadata = from_str(&json).unwrap();
    assert!(matches!(back.duplicate_mode, DuplicateMode::Remove));
    assert_eq!(back.line_separator.as_deref(), Some("<#>"));
    assert_eq!(back.line_break, None);
    assert_eq!(back.comment_prefix.as_deref(), Some("<!>"));
    assert_eq!(back.read_encoding.as_deref(), Some("Shift_JIS"));
    assert!(back.map_events);
    let hashes = back.hashes.unwrap();
    assert_eq!(hashes["Actors.txt"], 1);
    assert_eq!(hashes["Map002.txt"], 2);
}

#[test]
fn metadata_without_hashes_writes_null_and_reads_none() {
    let json = to_string(&Metadata::default()).unwrap();

    assert!(json.contains("\"hashes\":null"));
    assert!(from_str::<Metadata>(&json).unwrap().hashes.is_none());
}

#[test]
fn metadata_without_map_events_reads_as_off() {
    let parsed: Metadata = from_str(r#"{"duplicateMode":0}"#).unwrap();

    assert!(!parsed.map_events);
}

#[test]
fn metadata_without_duplicate_mode_defaults_to_allow() {
    let parsed: Metadata = from_str("{}").unwrap();
    assert!(matches!(parsed.duplicate_mode, DuplicateMode::Allow));

    let parsed: Metadata = from_str(r#"{"duplicateMode":1}"#).unwrap();
    assert!(matches!(parsed.duplicate_mode, DuplicateMode::Remove));
}

fn merge(
    extra: &[&str],
    duplicate_mode: Option<DuplicateMode>,
    map_events: bool,
    recorded: Option<Metadata>,
) -> Metadata {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    let mut cli = parse_cli(&input, extra);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();

    session.merge_metadata(duplicate_mode, map_events, recorded)
}

#[test]
fn merge_metadata_prefers_cli_then_record_then_defaults() {
    let mut hashes = HashMap::default();
    hashes.insert("Actors.txt".to_string(), 7);
    let recorded = || Metadata {
        duplicate_mode: DuplicateMode::Remove,
        line_separator: Some("recorded".into()),
        map_events: true,
        hashes: Some(hashes.clone()),
        ..Metadata::default()
    };

    let merged = merge(&["read"], None, false, Some(recorded()));
    assert!(matches!(merged.duplicate_mode, DuplicateMode::Remove));
    assert_eq!(merged.line_separator.as_deref(), Some("recorded"));
    assert!(merged.map_events, "a recorded map_events stays on");
    assert_eq!(merged.hashes.unwrap()["Actors.txt"], 7);

    let merged = merge(
        &["--line-separator", "cli", "read"],
        Some(DuplicateMode::Allow),
        false,
        Some(recorded()),
    );
    assert!(matches!(merged.duplicate_mode, DuplicateMode::Allow));
    assert_eq!(merged.line_separator.as_deref(), Some("cli"));

    let merged = merge(&["read"], None, false, None);
    assert!(matches!(merged.duplicate_mode, DuplicateMode::Allow));
    assert_eq!(merged.line_separator, None);
    assert!(!merged.map_events);
    assert!(merged.hashes.is_none());

    assert!(merge(&["read"], None, true, None).map_events);
}

#[test]
fn session_rejects_missing_input_missing_output_and_unknown_engine() {
    let root = tempdir().unwrap();
    let mut start = Instant::now();

    let mut cli = parse_cli(&root.path().join("missing"), &["read"]);
    let err = Session::new(&mut cli, &mut start).err().unwrap();
    assert!(err.to_string().contains("Input directory does not exist"), "{err}");

    let missing = root.path().join("missing-out").display().to_string();
    let mut cli = parse_cli(root.path(), &["-o", &missing, "read"]);
    let err = Session::new(&mut cli, &mut start).err().unwrap();
    assert!(err.to_string().contains("Output directory does not exist"), "{err}");

    let mut cli = parse_cli(root.path(), &["read"]);
    let err = Session::new(&mut cli, &mut start).err().unwrap();
    assert!(err.to_string().contains("Couldn't determine game engine"), "{err}");
}

/// Creates empty `files` under a fresh root and returns the engine the session detects.
fn detected_engine(files: &[&str]) -> EngineType {
    let root = tempdir().unwrap();
    for file in files {
        let path = root.path().join(file);
        create_dir_all(path.parent().unwrap()).unwrap();
        write(path, b"").unwrap();
    }
    let mut cli = parse_cli(root.path(), &["read"]);
    let mut start = Instant::now();

    Session::new(&mut cli, &mut start).unwrap().engine_type
}

#[test]
fn session_detects_each_engine_from_its_files() {
    let cases: [(&[&str], EngineType); 7] = [
        (&["RPG_RT.ldb", "Data/System.rvdata2"], EngineType::RM2K),
        (&["Data/System.json"], EngineType::MVMZ),
        (&["Data/System.rvdata2", "Game.rgss3a"], EngineType::VXAce),
        (&["Data/System.rvdata2"], EngineType::VXAce),
        (&["Data/System.rvdata"], EngineType::VX),
        (&["Data/System.rxdata"], EngineType::XP),
        (&["Game.rgssad"], EngineType::XP),
    ];
    for (files, expected) in cases {
        assert!(detected_engine(files) == expected, "{files:?}");
    }
}

#[test]
fn session_output_defaults_to_input_with_translation_folder() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    let mut cli = parse_cli(&input, &["read"]);
    let mut start = Instant::now();

    let session = Session::new(&mut cli, &mut start).unwrap();

    assert_eq!(session.output_dir, input);
    assert_eq!(session.translation_path, input.join("translation"));
    assert_eq!(
        session.source_path.canonicalize().unwrap(),
        input.join("data").canonicalize().unwrap()
    );
}

#[test]
fn ini_title_prefers_game_ini_and_falls_back_to_rm2k_ini() {
    let root = tempdir().unwrap();
    let xp = root.path().join("xp");
    create_dir_all(xp.join("Data")).unwrap();
    write(xp.join("Data/System.rxdata"), b"").unwrap();
    write(xp.join("Game.ini"), "[Game]\nTitle=Hero\n").unwrap();
    write(xp.join("RPG_RT.ini"), "[RPG_RT]\nGameTitle=Other\n").unwrap();
    let mut cli = parse_cli(&xp, &["read"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();
    assert_eq!(session.ini_game_title(true, Some(UTF_8)), "Hero");

    let rm2k = root.path().join("rm2k");
    create_dir_all(&rm2k).unwrap();
    write(rm2k.join("RPG_RT.ldb"), b"").unwrap();
    write(rm2k.join("RPG_RT.ini"), "[RPG_RT]\nGameTitle=Old\n").unwrap();
    let mut cli = parse_cli(&rm2k, &["read"]);
    let session = Session::new(&mut cli, &mut start).unwrap();
    assert_eq!(session.ini_game_title(true, Some(UTF_8)), "Old");
}

#[test]
fn ini_title_is_empty_when_off_unencoded_or_missing() {
    let root = tempdir().unwrap();
    let mv = mv_game(root.path());
    let mut cli = parse_cli(&mv, &["read"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();

    assert!(
        session.read_ini_title().is_err(),
        "MV/MZ carries its title in System.json"
    );
    assert_eq!(session.ini_game_title(true, Some(SHIFT_JIS)), "");

    let xp = root.path().join("xp");
    create_dir_all(xp.join("Data")).unwrap();
    write(xp.join("Data/System.rxdata"), b"").unwrap();
    let mut cli = parse_cli(&xp, &["read"]);
    let session = Session::new(&mut cli, &mut start).unwrap();

    assert!(
        session.read_ini_title().is_err(),
        "neither Game.ini nor RPG_RT.ini exists"
    );
    assert_eq!(session.ini_game_title(true, Some(UTF_8)), "");
    write(xp.join("Game.ini"), "[Game]\nTitle=Hero\n").unwrap();
    assert_eq!(session.ini_game_title(false, Some(UTF_8)), "");
    assert_eq!(session.ini_game_title(true, None), "");
}

#[test]
fn extract_archive_skips_undecodable_names_and_keeps_forward_slashes() {
    let root = tempdir().unwrap();
    let input = archive_game(
        root.path(),
        &[
            (&b"\xff\\bad.png"[..], &b"bad"[..]),
            (&b"Data/Actors.rvdata2"[..], &b"actors"[..]),
        ],
    );
    let mut cli = parse_cli(&input, &["read"]);
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();

    session.extract_archive(None).unwrap();

    assert_eq!(files_under(&input), ["Data/Actors.rvdata2", "Game.rgssad"]);
}

#[test]
fn extract_archive_is_a_no_op_when_the_system_file_exists() {
    let root = tempdir().unwrap();
    let input = archive_game(root.path(), &[(&b"Data\\Actors.rvdata2"[..], &b"actors"[..])]);
    create_dir_all(input.join("Data")).unwrap();
    write(input.join("Data/System.rxdata"), b"").unwrap();
    let mut cli = parse_cli(&input, &["read"]);
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();

    session.extract_archive(None).unwrap();

    assert!(!input.join("Data/Actors.rvdata2").exists());
}

#[test]
fn append_refuses_unreadable_metadata() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    create_dir_all(input.join("translation")).unwrap();
    write(input.join("translation").join(RVPACKER_METADATA_FILE), "{not json").unwrap();
    let mut cli = parse_cli(&input, &["read", "--mode", "append"]);
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(args) = cli.command else {
        unreachable!()
    };

    assert!(session.execute_read(args, std::io::empty()).is_err());
}

#[test]
fn write_requires_the_translation_folder() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    let mut start = Instant::now();

    let mut cli = parse_cli(&input, &["write"]);
    let session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Write(args) = cli.command else {
        unreachable!()
    };
    assert!(session.execute_write(args).is_err());
}

#[test]
fn serde_requires_the_translation_folder() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    let mut start = Instant::now();

    let mut cli = parse_cli(&input, &["read"]);
    let session = Session::new(&mut cli, &mut start).unwrap();
    assert!(
        session
            .execute_serde(&SerdeSubcommand::Export {
                format: SerdeFormat::Json
            })
            .is_err()
    );
}

#[test]
fn serde_export_then_import_restores_translation_text_in_every_format() {
    // Every variant, so a format added later is round-tripped too.
    for format in SerdeFormat::value_variants() {
        let root = tempdir().unwrap();
        let input = mv_game(root.path());
        create_dir_all(input.join("translation")).unwrap();
        let translation = input.join("translation/Actors.txt");
        // Import writes lines back without a trailing newline, so the fixture uses that canonical form.
        let text = "Hello<#>Bonjour";
        write(&translation, text).unwrap();
        write(input.join("translation/notes.md"), "not translation text").unwrap();
        let mut cli = parse_cli(&input, &["read"]);
        let mut start = Instant::now();
        let session = Session::new(&mut cli, &mut start).unwrap();

        session
            .execute_serde(&SerdeSubcommand::Export { format: *format })
            .unwrap();
        assert!(!input.join(format!("serde/notes.{}", format.extension())).exists());
        write(&translation, "edited elsewhere").unwrap();
        session
            .execute_serde(&SerdeSubcommand::Import { format: *format })
            .unwrap();

        assert_eq!(read_to_string(&translation).unwrap(), text, "{}", format.extension());
    }
}

#[test]
fn ini_title_with_undecodable_bytes_is_kept_with_replacements() {
    let root = tempdir().unwrap();
    let xp = root.path().join("xp");
    create_dir_all(xp.join("Data")).unwrap();
    write(xp.join("Data/System.rxdata"), b"").unwrap();
    write(xp.join("Game.ini"), b"[Game]\nTitle=Bad\xff\n").unwrap();
    let mut cli = parse_cli(&xp, &["read"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();

    let title = session.ini_game_title(true, Some(UTF_8));

    assert!(title.starts_with("Bad") && title.contains('\u{fffd}'), "{title:?}");
}

#[test]
fn serde_import_with_a_broken_file_writes_nothing() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    create_dir_all(input.join("translation")).unwrap();
    let translation = input.join("translation/Actors.txt");
    write(&translation, "Hello<#>Bonjour\n").unwrap();
    let mut cli = parse_cli(&input, &["read"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();
    session
        .execute_serde(&SerdeSubcommand::Export {
            format: SerdeFormat::Json,
        })
        .unwrap();
    write(input.join("serde/Broken.json"), "{ not json").unwrap();
    write(&translation, "kept").unwrap();

    let result = session.execute_serde(&SerdeSubcommand::Import {
        format: SerdeFormat::Json,
    });

    assert!(result.is_err());
    assert_eq!(read_to_string(&translation).unwrap(), "kept");
}

#[test]
fn serde_import_with_no_matching_file_fails_and_names_the_format() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    create_dir_all(input.join("translation")).unwrap();
    write(input.join("translation/Actors.txt"), "Hello<#>Bonjour\n").unwrap();
    let mut cli = parse_cli(&input, &["read"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();
    session
        .execute_serde(&SerdeSubcommand::Export {
            format: SerdeFormat::Json,
        })
        .unwrap();

    let err = session
        .execute_serde(&SerdeSubcommand::Import {
            format: SerdeFormat::Csv,
        })
        .unwrap_err();

    assert!(err.to_string().contains("csv"), "{err}");
}

#[test]
fn plain_read_preserves_hashes_of_existing_skipped_files() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    write(
        input.join("data/Actors.json"),
        r#"[null,{"id":1,"name":"Harold","nickname":"","note":""}]"#,
    )
    .unwrap();
    write(
        input.join("data/Items.json"),
        r#"[null,{"id":1,"name":"Potion","description":"","note":""}]"#,
    )
    .unwrap();

    let skip = "map,armors,classes,commonevents,enemies,plugins,skills,states,system,troops,weapons";
    let mut start = Instant::now();
    let mut cli = parse_cli(&input, &["read", "-s", skip]);
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(args) = cli.command else {
        unreachable!()
    };
    session.execute_read(args, std::io::empty()).unwrap();

    std::fs::remove_file(input.join("translation/items.txt")).unwrap();

    let mut cli = parse_cli(&input, &["read", "-s", skip]);
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(args) = cli.command else {
        unreachable!()
    };
    session.execute_read(args, std::io::empty()).unwrap();

    let metadata = parse_metadata(&input.join("translation").join(RVPACKER_METADATA_FILE))
        .unwrap()
        .unwrap();
    let hashes = metadata.hashes.unwrap();
    assert!(hashes.contains_key("actors"), "{hashes:?}");
    assert!(hashes.contains_key("items"), "{hashes:?}");
}

#[test]
fn force_read_aborts_unless_confirmed() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    let mut cli = parse_cli(&input, &["read", "--mode", "force"]);
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(args) = cli.command else {
        unreachable!()
    };

    let result = session.execute_read(args, &b"n\n"[..]);

    assert!(result.is_err());
    assert!(!input.join("translation").exists());
}

#[test]
fn serde_import_requires_an_export_first() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    create_dir_all(input.join("translation")).unwrap();
    let mut cli = parse_cli(&input, &["read"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();

    assert!(
        session
            .execute_serde(&SerdeSubcommand::Import {
                format: SerdeFormat::Json
            })
            .is_err()
    );
}

#[test]
fn append_without_ignore_updates_translations() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    write(
        input.join("data/Actors.json"),
        r#"[null,{"id":1,"name":"Harold","nickname":"","note":""}]"#,
    )
    .unwrap();
    let mut start = Instant::now();

    let skip = "map,armors,classes,commonevents,enemies,items,plugins,skills,states,system,troops,weapons";
    let mut cli = parse_cli(&input, &["read", "-s", skip]);
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(args) = cli.command else {
        unreachable!()
    };
    session.execute_read(args, std::io::empty()).unwrap();

    let actors_txt = input.join("translation/actors.txt");
    assert!(read_to_string(&actors_txt).unwrap().contains("Harold<#>"));
    assert!(!input.join("translation/.rvpacker-ignore").exists());

    let mut cli = parse_cli(&input, &["read", "-s", skip, "--mode", "append"]);
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(args) = cli.command else {
        unreachable!()
    };
    session.execute_read(args, std::io::empty()).unwrap();

    assert!(read_to_string(&actors_txt).unwrap().contains("Harold<#>"));
}

#[test]
fn purge_requires_the_translation_folder() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    let mut start = Instant::now();

    let mut cli = parse_cli(&input, &["purge"]);
    let session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Purge(args) = cli.command else {
        unreachable!()
    };

    assert!(session.execute_purge(args).is_err());
    assert!(!input.join("translation").exists());
}

#[test]
fn resolve_encoding_rejects_non_ascii_compatible_labels() {
    assert!(resolve_encoding(Some("utf-16le")).is_none());
    assert!(resolve_encoding(Some("iso-2022-jp")).is_none());
    assert!(resolve_encoding(Some("shift_jis")).is_some());
}

#[test]
fn apply_format_overrides_rejects_invalid_and_equal_markers() {
    let empty = String::new();
    let newline = "a\nb".to_owned();
    let cr = "a\rb".to_owned();
    let eq = "||".to_owned();
    let default_break = r"\#".to_owned();

    assert!(apply_format_overrides(Some(&empty), None, None).is_err());
    assert!(apply_format_overrides(None, Some(&newline), None).is_err());
    assert!(apply_format_overrides(None, None, Some(&cr)).is_err());
    assert!(apply_format_overrides(Some(&eq), Some(&eq), None).is_err());
    assert!(apply_format_overrides(Some(&default_break), None, None).is_err());
}

#[test]
fn extract_archive_updates_paths_for_lowercase_data_dir() {
    let root = tempdir().unwrap();
    let input = archive_game(root.path(), &[(&b"data/System.rxdata"[..], &b"sys"[..])]);
    let mut cli = parse_cli(&input, &["read"]);
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();

    session.extract_archive(None).unwrap();

    assert!(session.source_path.exists());
    assert!(session.system_file_path.exists());
}

#[test]
fn archive_read_encoding_overrides_read_encoding() {
    let root = tempdir().unwrap();
    let (jp_name, _, _) = SHIFT_JIS.encode("Data/テスト.rxdata");
    let input = archive_game(root.path(), &[(jp_name.as_ref(), b"test")]);
    let mut cli = parse_cli(
        &input,
        &[
            "--archive-read-encoding",
            "shift_jis",
            "--read-encoding",
            "windows-1252",
            "read",
        ],
    );
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();

    session.extract_archive(Some(encoding_rs::WINDOWS_1252)).unwrap();

    assert!(session.source_path.join("テスト.rxdata").exists());
}

#[test]
fn write_rm2k_title_rejects_bad_titles_and_missing_key() {
    use std::fs;

    let root = tempdir().unwrap();
    let game = root.path().join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(game.join("RPG_RT.ldb"), b"").unwrap();
    fs::write(game.join("RPG_RT.lmt"), b"").unwrap();
    let ini = game.join("RPG_RT.ini");
    fs::write(&ini, b"GameTitle=Old\n").unwrap();

    let mut cli = parse_cli(&game, &["--write-encoding", "shift_jis", "write"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();
    let out = root.path().join("out");

    for bad in ["a\nb", "a\rb", "a\0b", "Café"] {
        assert!(session.write_rm2k_title(&out, bad).is_err(), "{bad:?}");
    }

    fs::write(&ini, b"OtherKey=Value\n").unwrap();
    assert!(session.write_rm2k_title(&out, "Valid").is_err());
}

#[test]
fn write_rm2k_title_preserves_utf8_bom() {
    use std::fs;

    let root = tempdir().unwrap();
    let game = root.path().join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(game.join("RPG_RT.ldb"), b"").unwrap();
    fs::write(game.join("RPG_RT.lmt"), b"").unwrap();
    fs::write(game.join("RPG_RT.ini"), b"\xef\xbb\xbfGameTitle=Old\n").unwrap();

    let mut cli = parse_cli(&game, &["write"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    session.write_rm2k_title(&out, "New").unwrap();
    assert_eq!(
        fs::read(out.join("RPG_RT.ini")).unwrap(),
        b"\xef\xbb\xbfGameTitle=New\n"
    );
}

#[test]
fn write_rm2k_title_strips_utf8_bom_for_legacy_encoding() {
    use std::fs;

    let root = tempdir().unwrap();
    let game = root.path().join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(game.join("RPG_RT.ldb"), b"").unwrap();
    fs::write(game.join("RPG_RT.lmt"), b"").unwrap();
    fs::write(game.join("RPG_RT.ini"), b"\xef\xbb\xbf[RPG_RT]\r\nGameTitle=Old\r\n").unwrap();

    let mut cli = parse_cli(&game, &["write", "--write-encoding", "windows-1252"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    session.write_rm2k_title(&out, "Café").unwrap();
    assert_eq!(
        fs::read(out.join("RPG_RT.ini")).unwrap(),
        b"[RPG_RT]\r\nGameTitle=Caf\xe9\r\n"
    );
}

#[test]
fn reject_encoding_flags_rejects_inapplicable_subcommands() {
    let root = tempdir().unwrap();
    let game = mv_game(root.path());

    for args in [
        &["read", "--write-encoding", "shift-jis"][..],
        &["write", "--archive-read-encoding", "shift-jis"][..],
        &["purge", "--read-encoding", "shift-jis"][..],
        &["purge", "--write-encoding", "shift-jis"][..],
        &["purge", "--archive-read-encoding", "shift-jis"][..],
        &["json", "generate", "--write-encoding", "shift-jis"][..],
        &["json", "write", "--read-encoding", "shift-jis"][..],
        &["json", "write", "--archive-read-encoding", "shift-jis"][..],
        &["serde", "export", "json", "--read-encoding", "shift-jis"][..],
        &["serde", "export", "json", "--write-encoding", "shift-jis"][..],
        &["serde", "export", "json", "--archive-read-encoding", "shift-jis"][..],
    ] {
        let cli = parse_cli(&game, args);
        assert!(reject_encoding_flags(&cli).is_err(), "{args:?}");
    }

    for args in [
        &[
            "read",
            "--read-encoding",
            "shift-jis",
            "--archive-read-encoding",
            "shift-jis",
        ][..],
        &["write", "--read-encoding", "shift-jis", "--write-encoding", "shift-jis"][..],
        &[
            "json",
            "generate",
            "--read-encoding",
            "shift-jis",
            "--archive-read-encoding",
            "shift-jis",
        ][..],
        &["json", "write", "--write-encoding", "shift-jis"][..],
    ] {
        let cli = parse_cli(&game, args);
        assert!(reject_encoding_flags(&cli).is_ok(), "{args:?}");
    }
}

#[test]
fn read_force_validates_markers_before_prompting() {
    let root = tempdir().unwrap();
    let game = mv_game(root.path());

    let mut cli = parse_cli(&game, &["read", "-r", "force", "--line-separator", ""]);
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(args) = cli.command else {
        unreachable!()
    };

    let err = session.execute_read(args, &b"N\n"[..]).unwrap_err();
    assert!(!err.to_string().contains("Aborted"), "{err:#}");
}

#[test]
fn read_encoding_utf8_matches_saved_default_utf8() {
    let root = tempdir().unwrap();
    let input = mv_game(root.path());
    std::fs::write(
        input.join("data/Items.json"),
        r#"[null,{"id":1,"name":"Potion","description":"","note":""}]"#,
    )
    .unwrap();
    let skip = "map,actors,armors,classes,commonevents,enemies,plugins,skills,states,system,troops,weapons";
    let mut first_cli = parse_cli(&input, &["read", "-s", skip]);
    let mut start = Instant::now();
    let mut first = Session::new(&mut first_cli, &mut start).unwrap();
    let Command::Read(first_args) = first_cli.command else {
        unreachable!()
    };
    first.execute_read(first_args, std::io::empty()).unwrap();

    let mut second_cli = parse_cli(&input, &["--read-encoding", "utf-8", "read", "-s", skip]);
    let mut second = Session::new(&mut second_cli, &mut start).unwrap();
    let Command::Read(second_args) = second_cli.command else {
        unreachable!()
    };
    second.execute_read(second_args, std::io::empty()).unwrap();
}

#[test]
fn reject_session_flags_blocks_global_flags_on_archive_and_asset() {
    let root = tempdir().unwrap();
    for (sub, args) in [
        (
            "archive",
            ["--read-encoding", "shift-jis", "archive", "decrypt"].as_slice(),
        ),
        ("archive", ["--line-separator", ":", "archive", "decrypt"].as_slice()),
        (
            "asset",
            ["--archive-read-encoding", "shift-jis", "asset", "decrypt"].as_slice(),
        ),
        ("asset", ["--comment-prefix", "##", "asset", "decrypt"].as_slice()),
    ] {
        let cli = parse_cli(root.path(), args);
        assert!(reject_session_flags(&cli, sub).is_err(), "{sub}: {args:?}");
    }
    let clean = parse_cli(root.path(), &["archive", "decrypt"]);
    assert!(reject_session_flags(&clean, "archive").is_ok());
}

#[test]
fn rm2k_json_rejects_encoding_flags() {
    let root = tempdir().unwrap();
    let game = root.path().join("rm2k");
    std::fs::create_dir_all(&game).unwrap();
    std::fs::write(game.join("RPG_RT.ldb"), b"").unwrap();
    std::fs::write(game.join("RPG_RT.lmt"), b"").unwrap();

    for args in [
        &["json", "generate", "--read-encoding", "shift-jis"][..],
        &["json", "generate", "--archive-read-encoding", "shift-jis"][..],
        &["json", "write", "--write-encoding", "windows-1251"][..],
    ] {
        let mut cli = parse_cli(&game, args);
        let mut start = Instant::now();
        let mut session = Session::new(&mut cli, &mut start).unwrap();
        let Command::Json { subcommand } = cli.command else {
            unreachable!()
        };
        assert!(session.execute_json(&subcommand).is_err(), "{args:?}");
    }
}

#[test]
fn archive_decrypt_rejects_empty_file_segments() {
    for value in ["", "Data/Actors.rvdata2:"] {
        assert!(
            Cli::try_parse_from(["rvpacker-txt-rs", "archive", "decrypt", "-d", value]).is_err(),
            "{value:?}"
        );
    }
}

#[test]
fn read_ini_title_handles_missing_rm2k_ini_and_non_rm2k_fallback() {
    let root = tempdir().unwrap();

    // RM2K with missing RPG_RT.ini.
    let rm2k_dir = root.path().join("rm2k");
    create_dir_all(&rm2k_dir).unwrap();
    write(rm2k_dir.join("RPG_RT.ldb"), b"").unwrap();
    write(rm2k_dir.join("RPG_RT.lmt"), b"").unwrap();
    let mut cli = parse_cli(&rm2k_dir, &["read"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();
    let err = session.read_ini_title().unwrap_err();
    assert!(err.to_string().contains("RPG_RT.ini"), "{err:#}");

    // Non-RM2K engine (XP) without Game.ini falls back to RPG_RT.ini.
    let xp_dir = root.path().join("xp");
    create_dir_all(xp_dir.join("Data")).unwrap();
    write(xp_dir.join("Data/System.rxdata"), b"").unwrap();
    write(xp_dir.join("RPG_RT.ini"), b"[RPG_RT]\nGameTitle=Fallback\n").unwrap();
    let mut cli = parse_cli(&xp_dir, &["read"]);
    let session = Session::new(&mut cli, &mut start).unwrap();
    assert_eq!(session.read_ini_title().unwrap(), b"Fallback");
}

#[test]
fn map_events_allowed_on_append_read_mode() {
    let root = tempdir().unwrap();
    let game = mv_game(root.path());
    write(
        game.join("data/Items.json"),
        r#"[null,{"id":1,"name":"Potion","description":"","note":""}]"#,
    )
    .unwrap();
    let skip = "map,actors,armors,classes,commonevents,enemies,plugins,skills,states,system,troops,weapons";

    let mut cli = parse_cli(&game, &["read", "-s", skip]);
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(args) = cli.command else {
        unreachable!()
    };
    session.execute_read(args, std::io::empty()).unwrap();

    // Passing --map-events with `-r append` must succeed even though initial read had map_events = false.
    let mut cli2 = parse_cli(&game, &["read", "-r", "append", "--map-events", "-s", skip]);
    let mut session2 = Session::new(&mut cli2, &mut start).unwrap();
    let Command::Read(args2) = cli2.command else {
        unreachable!()
    };
    session2.execute_read(args2, std::io::empty()).unwrap();
}

#[test]
fn rm2k_write_reports_context_when_ini_title_update_fails() {
    let root = tempdir().unwrap();
    let rm2k_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/RM2K");
    let game = root.path().join("rm2k");
    create_dir_all(&game).unwrap();
    for name in ["RPG_RT.ldb", "RPG_RT.lmt"] {
        std::fs::copy(rm2k_src.join(name), game.join(name)).unwrap();
    }
    write(game.join("RPG_RT.ini"), b"[RPG_RT]\r\nGameTitle=OldTitle\r\n").unwrap();

    let mut cli = parse_cli(
        &game,
        &[
            "--read-encoding",
            "windows-1252",
            "read",
            "--use-ini-title",
            "-s",
            "map,actors,classes,commonevents,enemies,items,skills,states,troops",
        ],
    );
    let mut start = Instant::now();
    let mut session = Session::new(&mut cli, &mut start).unwrap();
    let Command::Read(read_args) = cli.command else {
        unreachable!()
    };
    session.execute_read(read_args, std::io::empty()).unwrap();

    let terms_path = session.translation_path.join("terms.txt");
    let terms = std::fs::read_to_string(&terms_path).unwrap();
    // Inject a newline in the translated title so `write_rm2k_title` rejects it after game files were written.
    write(&terms_path, terms.replace("OldTitle<#>", r"OldTitle<#>New\#Line")).unwrap();

    let mut write_cli = parse_cli(
        &game,
        &[
            "--read-encoding",
            "windows-1252",
            "write",
            "-s",
            "map,actors,classes,commonevents,enemies,items,skills,states,troops",
        ],
    );
    let write_session = Session::new(&mut write_cli, &mut start).unwrap();
    let Command::Write(write_args) = write_cli.command else {
        unreachable!()
    };
    let err = write_session.execute_write(write_args).unwrap_err();
    assert!(err.to_string().contains("game files were already written"), "{err:#}");
}

#[test]
fn serde_export_names_malformed_file_and_skips_dirs_and_wrong_ext() {
    let root = tempdir().unwrap();
    let game = mv_game(root.path());
    let mut cli = parse_cli(&game, &["serde", "export", "json"]);
    let mut start = Instant::now();
    let session = Session::new(&mut cli, &mut start).unwrap();
    create_dir_all(&session.translation_path).unwrap();
    create_dir_all(session.translation_path.join("subdir.txt")).unwrap();
    write(session.translation_path.join("notes.md"), "ignored").unwrap();
    let bad = session.translation_path.join("broken.txt");
    write(&bad, "<!>ID<#>1\nA<#>1<#>2\n").unwrap();

    // `export_json` treats lines generically, so verify `collect_serde_files` skips dir/wrong ext and wraps errors.
    let visited = std::cell::RefCell::new(Vec::new());
    collect_serde_files(
        &session.translation_path,
        "txt",
        &session.output_dir.join("serde"),
        "json",
        |path| {
            visited.borrow_mut().push(path.to_path_buf());
            Ok(Vec::new())
        },
    )
    .unwrap();
    assert_eq!(visited.into_inner(), vec![bad.clone()]);

    let err = collect_serde_files(
        &session.translation_path,
        "txt",
        &session.output_dir.join("serde"),
        "json",
        |path| Err(anyhow!("{}: bad input", path.display())),
    )
    .unwrap_err();
    assert!(err.to_string().contains("broken.txt"), "{err:#}");

    // Also exercise `execute_serde` export on a non-UTF-8 `.txt` file to hit line 1265 error context.
    write(&bad, b"\xff\xfe").unwrap();
    let Command::Serde { subcommand } = cli.command else {
        unreachable!()
    };
    let err = session.execute_serde(&subcommand).unwrap_err();
    assert!(err.to_string().contains("broken.txt"), "{err:#}");
}
