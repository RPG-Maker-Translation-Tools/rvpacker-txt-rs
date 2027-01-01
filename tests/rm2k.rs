use rm2k::{
    engine::Engine,
    field::DbStr,
    raw::{EventCommand, EventCommandList},
    rpg::enums::EventCommandCode as Code,
};
use rvpacker_txt_rs_lib::{
    BaseFlags, DuplicateMode, EngineType, Error, FileFlags, Mode, Processor,
    core::Base,
    json::{generate_rm2k, generate_rm2k_database_file, write_rm2k},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{create_dir_all, read, read_dir, read_to_string, remove_dir_all},
    path::{Path, PathBuf},
};

fn source_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K")
}

fn workspace(tag: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/rm2k_smoke")
        .join(tag);

    let _ = remove_dir_all(&path);
    create_dir_all(&path).expect("could not create the workspace");
    path
}

fn txt_files(dir: &Path) -> Vec<PathBuf> {
    read_dir(dir)
        .expect("no translation directory")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "txt"))
        .collect()
}

#[test]
fn rm2k_read_write_round_trip() {
    let translation_dir = workspace("read_write").join("translation");
    let output_dir = workspace("read_write").join("output");

    let mut processor = Processor {
        mode: Mode::Read {
            append: false,
            force: true,
        },
        file_flags: FileFlags::all(),
        flags: BaseFlags::empty(),
        duplicate_mode: DuplicateMode::Allow,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };

    processor
        .process(EngineType::RM2K, source_dir(), &translation_dir, None)
        .expect("read should not fail");

    let files = txt_files(&translation_dir);
    assert!(!files.is_empty(), "read produced no translation files");
    assert!(translation_dir.join("maps.txt").exists());
    assert!(translation_dir.join("actors.txt").exists());

    for path in &files {
        let text = read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(!text.is_empty(), "{} is empty", path.display());

        for (number, line) in text.lines().enumerate() {
            assert!(!line.is_empty(), "{}:{number} is blank", path.display());
            assert!(
                line.starts_with("<!>") || line.contains("<#>"),
                "{}:{number} is neither metadata nor an entry: {line}",
                path.display()
            );
        }
    }

    // Translate every source line by tagging it, then write the project back
    // out and make sure the rebuilt files parse.
    let translated_dir = workspace("translated");

    for path in &files {
        let text = read_to_string(path).unwrap();
        let name = path.file_name().unwrap();

        let translated: String = text
            .lines()
            .map(|line| {
                if let Some((source, translation)) = line.split_once("<#>") {
                    if translation.is_empty() {
                        format!("{source}<#>[TR] {source}\n")
                    } else {
                        format!("{line}\n")
                    }
                } else {
                    format!("{line}\n")
                }
            })
            .collect();

        std::fs::write(translated_dir.join(name), translated).unwrap();
    }

    processor.mode = Mode::Write;

    processor
        .process(EngineType::RM2K, source_dir(), &translated_dir, Some(&output_dir))
        .expect("write should not fail");

    let rebuilt_ldb = output_dir.join("RPG_RT.ldb");
    assert!(rebuilt_ldb.exists());

    let ldb_content = std::fs::read(&rebuilt_ldb).unwrap();
    let database = rm2k::file::load_database(&ldb_content).expect("rebuilt database should still parse");
    assert!(!database.value.actors.0.is_empty(), "rebuilt database lost its actors");
    assert!(
        ldb_content.windows(4).any(|window| window == b"[TR]"),
        "rebuilt database carries no translation"
    );

    let rebuilt_maps: Vec<PathBuf> = read_dir(&output_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "lmu"))
        .collect();
    assert!(!rebuilt_maps.is_empty(), "write produced no rebuilt maps");

    let mut has_translated_map = false;
    for path in &rebuilt_maps {
        let bytes = std::fs::read(path).unwrap();
        rm2k::file::load_map(&bytes).unwrap_or_else(|e| panic!("{}: rebuilt map does not parse: {e}", path.display()));
        if bytes.windows(4).any(|window| window == b"[TR]") {
            has_translated_map = true;
        }
    }
    assert!(has_translated_map, "rebuilt maps carry no translation");
}

/// A title set through `Processor::game_title` should show up in `terms.txt` on
/// read as its own `<!>ID`/`<!>Name` section - the same shape `system.rs` gives
/// every other engine's game title, not an untagged extra line inside `Terms`.
/// This is the only place RM2K can surface a translated title at all, since
/// `RPG_RT.ldb` has no field for one.
#[test]
fn rm2k_game_title_is_its_own_terms_section() {
    let translation_dir = workspace("game_title").join("translation");

    let mut processor = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::Database,
        flags: BaseFlags::empty(),
        duplicate_mode: DuplicateMode::Allow,
        game_title: "My Game".to_owned(),
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };

    processor
        .process(EngineType::RM2K, source_dir(), &translation_dir, None)
        .expect("read should not fail");

    let terms_text = read_to_string(translation_dir.join("terms.txt")).expect("terms.txt should exist");
    let lines: Vec<&str> = terms_text.lines().collect();
    let id_line = lines.len().checked_sub(3).map(|i| lines[i]);
    let name_line = lines.len().checked_sub(2).map(|i| lines[i]);
    let last_line = lines.last().copied();

    assert_eq!(
        id_line,
        Some("<!>ID<#>2"),
        "game title should get its own <!>ID section"
    );
    assert_eq!(
        name_line,
        Some("<!>NAME<#>Game Title"),
        "game title's section should be named, like every other engine's"
    );
    assert_eq!(
        last_line,
        Some("My Game<#>"),
        "game title should be the last line of terms.txt"
    );
}

/// The directory-batch counterpart of `rm2k-lib`'s `serde_tier` round-trip: every `.ldb`/`.lmt`/
/// `.lmu` file in a real project directory should survive `generate_rm2k` and
/// `write_rm2k` byte-identically, including the engine (2000 vs. 2003) getting
/// threaded from `RPG_RT.ldb.json` into every map/tree file.
#[test]
fn rm2k_batch_json_round_trips() {
    let json_dir = workspace("batch_json").join("json");
    let rebuilt_dir = workspace("batch_json").join("rebuilt");

    generate_rm2k(source_dir(), json_dir.clone(), false).expect("batch generate should not fail");

    assert!(json_dir.join("RPG_RT.ldb.json").exists());
    assert!(json_dir.join("RPG_RT.lmt.json").exists());
    assert!(json_dir.join("Map0001.lmu.json").exists());

    write_rm2k(json_dir, rebuilt_dir.clone()).expect("batch write should not fail");

    for name in ["RPG_RT.ldb", "RPG_RT.lmt"] {
        let original = read(source_dir().join(name)).unwrap();
        let rebuilt = read(rebuilt_dir.join(name)).unwrap_or_else(|e| panic!("{name} was not rebuilt: {e}"));
        assert_eq!(original, rebuilt, "{name} should round-trip byte-identically");
    }

    for entry in read_dir(source_dir()).unwrap().flatten() {
        let path = entry.path();

        if path.extension().is_none_or(|ext| ext != "lmu") {
            continue;
        }

        let name = path.file_name().unwrap();
        let original = read(&path).unwrap();
        let rebuilt = read(rebuilt_dir.join(name)).unwrap_or_else(|e| panic!("{name:?} was not rebuilt: {e}"));
        assert_eq!(original, rebuilt, "{name:?} should round-trip byte-identically");
    }
}

#[test]
fn rm2k_entity_names_come_from_the_database() {
    use rvpacker_txt_rs_lib::core::{Rm2kEntity, get_rm2k_entity_name};

    let content = read(source_dir().join("RPG_RT.ldb")).expect("no RPG_RT.ldb");
    let database = rm2k::file::load_database(&content).expect("RPG_RT.ldb does not parse");

    let actor = database.actors.0.first().expect("the project has no actors");
    let variable = database.variables.0.first().expect("the project has no variables");

    // The codepage of the project is unknown here; what matters is that the right entry is found and decoded.
    let decode = |bytes: &[u8]| encoding_rs::SHIFT_JIS.decode(bytes).0.into_owned();

    assert_eq!(
        get_rm2k_entity_name(&content, Rm2kEntity::Actors, actor.id, Some(encoding_rs::SHIFT_JIS)).unwrap(),
        decode(actor.name.as_bytes())
    );
    assert_eq!(
        get_rm2k_entity_name(
            &content,
            Rm2kEntity::Variables,
            variable.id,
            Some(encoding_rs::SHIFT_JIS)
        )
        .unwrap(),
        decode(variable.name.as_bytes())
    );
    assert!(get_rm2k_entity_name(&content, Rm2kEntity::Actors, i32::MAX, None).is_err());
}

#[test]
fn rm2k_system_graphic_name_comes_from_the_database() {
    use rvpacker_txt_rs_lib::core::get_rm2k_system_graphic_name;

    let content = read(source_dir().join("RPG_RT.ldb")).expect("no RPG_RT.ldb");
    let database = rm2k::file::load_database(&content).expect("RPG_RT.ldb does not parse");

    assert_eq!(
        get_rm2k_system_graphic_name(&content, Some(encoding_rs::SHIFT_JIS)).unwrap(),
        encoding_rs::SHIFT_JIS.decode(database.system.system_name.as_bytes()).0
    );
}

fn read_rm2k(file_flags: FileFlags, mode: Mode, map_events: bool, translation_dir: &Path) -> Processor {
    let mut processor = Processor {
        mode,
        file_flags,
        map_events,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };

    processor
        .process(EngineType::RM2K, source_dir(), translation_dir, None)
        .expect("read should not fail");

    processor
}

const FORCED_READ: Mode = Mode::Read {
    append: false,
    force: true,
};

/// An append whose hashes say no map changed must still carry every map's
/// translation into `maps.txt`, instead of rewriting it without them.
#[test]
fn rm2k_unchanged_maps_survive_append() {
    let translation_dir = workspace("unchanged_maps").join("translation");
    let mut first = read_rm2k(FileFlags::Map, FORCED_READ, false, &translation_dir);
    let maps_path = translation_dir.join("maps.txt");
    let raw = read_to_string(&maps_path).unwrap();
    let translated: String = raw
        .lines()
        .map(|line| {
            if let Some((source, tr)) = line.split_once("<#>")
                && tr.is_empty()
            {
                format!("{source}<#>[TR] {source}\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    std::fs::write(&maps_path, &translated).unwrap();
    let before = read_to_string(&maps_path).unwrap();

    let mut second = Processor {
        mode: Mode::Read {
            append: true,
            force: false,
        },
        file_flags: FileFlags::Map,
        hashes: std::mem::take(&mut first.hashes),
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };

    second
        .process(EngineType::RM2K, source_dir(), &translation_dir, None)
        .expect("append should not fail");

    let after = read_to_string(translation_dir.join("maps.txt")).unwrap();

    for line in before.lines() {
        assert!(after.lines().any(|kept| kept == line), "append dropped: {line}");
    }
}

/// Per-event headers must not suppress the map's own `<!>ID` line.
#[test]
fn rm2k_map_events_keep_map_ids() {
    let count_ids = |text: &str| text.lines().filter(|line| line.starts_with("<!>ID<#>")).count();

    let plain_dir = workspace("map_ids_plain").join("translation");
    read_rm2k(FileFlags::Map, FORCED_READ, false, &plain_dir);

    let events_dir = workspace("map_ids_events").join("translation");
    read_rm2k(FileFlags::Map, FORCED_READ, true, &events_dir);

    let plain = count_ids(&read_to_string(plain_dir.join("maps.txt")).unwrap());
    let with_events = count_ids(&read_to_string(events_dir.join("maps.txt")).unwrap());

    assert!(plain > 0, "no map ids at all");
    assert_eq!(plain, with_events, "map_events lost map ids");
}

/// A comment the user wrote under a section header survives repeated appends,
/// once, under the same section.
#[test]
fn user_comments_survive_appends() {
    const NOTE: &str = "<!> translator note";

    let translation_dir = workspace("user_comments").join("translation");
    read_rm2k(
        FileFlags::Database | FileFlags::Actors,
        FORCED_READ,
        false,
        &translation_dir,
    );

    let actors = translation_dir.join("actors.txt");
    let text = read_to_string(&actors).unwrap();
    let mut lines: Vec<&str> = text.lines().collect();
    let name_index = lines
        .iter()
        .position(|line| line.starts_with("<!>NAME"))
        .expect("no name comment");
    lines.insert(name_index + 1, NOTE);
    std::fs::write(&actors, lines.join("\n")).unwrap();

    let section_of_note = |text: &str| {
        let lines: Vec<&str> = text.lines().collect();
        let note = lines.iter().position(|line| *line == NOTE).expect("the note is gone");
        let id = lines[..note]
            .iter()
            .rev()
            .find(|line| line.starts_with("<!>ID"))
            .expect("note before any id");
        (lines.iter().filter(|line| **line == NOTE).count(), id.to_string())
    };

    let expected = section_of_note(&lines.join("\n"));

    for _ in 0..2 {
        read_rm2k(
            FileFlags::Database | FileFlags::Actors,
            Mode::Read {
                append: true,
                force: true,
            },
            false,
            &translation_dir,
        );

        assert_eq!(section_of_note(&read_to_string(&actors).unwrap()), expected);
    }
}

/// An RM2K message box holds at most four lines, so an entry with more is two boxes glued together.
#[test]
fn rm2k_message_boxes_stay_separate() {
    let mut base = rvpacker_txt_rs_lib::core::Base::new(FORCED_READ, EngineType::RM2K);
    base.set_read_encoding(Some(encoding_rs::WINDOWS_1252));
    base.begin_rm2k_maps(None).unwrap();
    let lmt_bytes = std::fs::read(source_dir().join("RPG_RT.lmt")).unwrap();
    let tree = rm2k::file::load_tree_map(&lmt_bytes).unwrap();
    base.process_rm2k_map("Map0001.lmu", &two_boxes(), &tree.value).unwrap();
    let text = String::from_utf8(base.finish_rm2k_maps().as_ref().to_vec()).unwrap();
    let rows: Vec<&str> = text.lines().filter(|line| !line.starts_with("<!>")).collect();
    assert_eq!(rows, [r"Hello\#\#World<#>", r"Untouched\#Too<#>"]);
}

/// RM2K keeps its title in `RPG_RT.ini` only, so a write hands the translated title back through the processor.
#[test]
fn rm2k_write_returns_translated_title() {
    let workspace = workspace("translated_title");
    let translation_dir = workspace.join("translation");

    let mut processor = Processor {
        mode: FORCED_READ,
        file_flags: FileFlags::Database,
        game_title: "My Game".to_owned(),
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };

    processor
        .process(EngineType::RM2K, source_dir(), &translation_dir, None)
        .expect("read should not fail");

    let terms = translation_dir.join("terms.txt");
    let text = read_to_string(&terms)
        .unwrap()
        .replace("My Game<#>", "My Game<#>Моя игра");
    std::fs::write(&terms, text).unwrap();

    processor.mode = Mode::Write;
    processor
        .process(
            EngineType::RM2K,
            source_dir(),
            &translation_dir,
            Some(&workspace.join("output")),
        )
        .expect("write should not fail");

    assert_eq!(processor.game_title, "Моя игра");
}

#[test]
fn an_untranslated_database_write_leaves_previous_output_alone() {
    let root = workspace("skipped_database_output");
    let output = root.join("output");
    let text = root.join("text");
    create_dir_all(&output).unwrap();
    let file = output.join("RPG_RT.ldb");
    std::fs::write(&file, b"previous translated database").unwrap();

    let mut processor = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Actors,
        ..Default::default()
    };
    processor
        .process(EngineType::RM2K, source_dir(), &text, Some(&output))
        .unwrap();
    assert_eq!(read(&file).unwrap(), b"previous translated database");

    // Existing translation files whose lines are all untranslated must not rewrite the database either.
    create_dir_all(&text).unwrap();
    std::fs::write(text.join("actors.txt"), "<!>ID<#>1\nThe Batter<#>\n").unwrap();
    processor
        .process(EngineType::RM2K, source_dir(), &text, Some(&output))
        .unwrap();
    assert_eq!(read(&file).unwrap(), b"previous translated database");
}

#[test]
#[allow(clippy::default_trait_access)]
fn a_database_with_a_cut_off_chunk_can_be_exported_but_not_rebuilt() {
    use rm2k::{field::LcfStruct, rpg::Database};

    let mut database = Database::defaults(Engine::R2K);
    database.terms.victory = rm2k::field::DbStr::from_vec(b"Victory".to_vec());
    let mut bytes =
        rm2k::file::to_vec(|out| rm2k::file::save_database(&database, out, Engine::R2K, Default::default(), b""));
    bytes.pop();
    assert!(generate_rm2k_database_file(&bytes).is_ok());

    let root = workspace("truncated_database");
    let file = root.join("RPG_RT.ldb");
    std::fs::write(&file, &bytes).unwrap();
    let translations = root.join("text");
    create_dir_all(&translations).unwrap();
    std::fs::write(translations.join("terms.txt"), "<!>ID<#>1\nVictory<#>Won").unwrap();
    let mut processor = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Database,
        ..Default::default()
    };
    assert!(
        processor
            .process(EngineType::RM2K, &root, &translations, Some(&root))
            .is_err()
    );
    assert_eq!(read(file).unwrap(), bytes);

    // Reading only needs the text, so a repaired load is enough.
    let mut reader = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::Database,
        ..Default::default()
    };
    reader
        .process(EngineType::RM2K, &root, root.join("extracted"), None)
        .unwrap();
}

#[test]
#[allow(clippy::default_trait_access)]
fn rpg_maker_2003_battle_command_names_round_trip() {
    use rm2k::{
        field::LcfStruct,
        rpg::{BattleCommand, Database},
    };

    let root = workspace("battle_command_names");
    let translations = root.join("text");
    let output = root.join("output");
    let mut database = Database::defaults(Engine::R2K3);
    database.system.ldb_id = 2003;
    database.battlecommands.commands.0.push(BattleCommand {
        id: 1,
        name: DbStr::from_vec(b"Special Magic".to_vec()),
        ..BattleCommand::defaults(Engine::R2K3)
    });
    let bytes =
        rm2k::file::to_vec(|out| rm2k::file::save_database(&database, out, Engine::R2K3, Default::default(), b""));
    std::fs::write(root.join("RPG_RT.ldb"), bytes).unwrap();

    let mut processor = Processor {
        file_flags: FileFlags::Database,
        ..Default::default()
    };
    processor.process(EngineType::RM2K, &root, &translations, None).unwrap();
    let file = translations.join("battlecommands.txt");
    let extracted = read_to_string(&file).unwrap();
    assert!(extracted.contains("Special Magic<#>"));
    std::fs::write(file, extracted.replace("Special Magic<#>", "Special Magic<#>Sorcery")).unwrap();

    processor.mode = Mode::Write;
    processor
        .process(EngineType::RM2K, &root, &translations, Some(&output))
        .unwrap();
    let bytes = read(output.join("RPG_RT.ldb")).unwrap();
    let database = rm2k::file::load_database(&bytes).unwrap();
    assert_eq!(database.value.battlecommands.commands[0].name.as_bytes(), b"Sorcery");

    // The section belongs to `Database`; a run without that flag leaves it out.
    let without = root.join("without");
    processor.mode = Mode::read();
    processor.file_flags = FileFlags::Actors;
    processor.process(EngineType::RM2K, &root, &without, None).unwrap();
    assert!(!without.join("battlecommands.txt").exists());
}

/// Every translation row of every file, keyed by file, section id and source.
fn rows(translation_dir: &Path) -> BTreeMap<(String, String, String), String> {
    let mut rows = BTreeMap::new();

    for path in txt_files(translation_dir) {
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut section = String::new();

        for line in read_to_string(&path).unwrap().lines() {
            if let Some(id) = line.strip_prefix("<!>ID<#>") {
                id.clone_into(&mut section);
            } else if !line.starts_with("<!>")
                && let Some((source, translation)) = line.split_once("<#>")
            {
                rows.insert(
                    (file.clone(), section.clone(), source.to_owned()),
                    translation.to_owned(),
                );
            }
        }
    }

    rows
}

#[test]
fn an_rm2k_purge_drops_untranslated_rows_and_remembers_them() {
    const TITLE: &str = "My Game";

    let root = workspace("purge");
    let translation_dir = root.join("translation");
    let mut processor = Processor {
        file_flags: FileFlags::all(),
        game_title: TITLE.to_owned(),
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        write_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };
    let mut run = |mode: Mode, flags: BaseFlags| {
        processor.mode = mode;
        processor.flags = flags;
        processor
            .process(
                EngineType::RM2K,
                source_dir(),
                &translation_dir,
                Some(&root.join("output")),
            )
            .unwrap_or_else(|e| panic!("{mode:?}: {e}"));
        processor.game_title.clone()
    };

    run(FORCED_READ, BaseFlags::empty());

    // Every other row gets a translation; the title never does.
    for path in txt_files(&translation_dir) {
        let mut row = 0;
        let translated: Vec<String> = read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| {
                if line.starts_with("<!>") || !line.ends_with("<#>") || line.starts_with(TITLE) {
                    return line.to_owned();
                }
                row += 1;
                if row % 2 == 0 {
                    line.to_owned()
                } else {
                    format!("{line}T")
                }
            })
            .collect();
        std::fs::write(&path, translated.join("\n")).unwrap();
    }

    let before = rows(&translation_dir);
    run(Mode::Purge, BaseFlags::CreateIgnore);
    let purged = rows(&translation_dir);

    let is_title = |key: &(String, String, String)| key.2 == TITLE;
    let (kept, dropped): (BTreeMap<_, _>, BTreeMap<_, _>) = before
        .into_iter()
        .partition(|(key, translation)| !translation.is_empty() || is_title(key));
    assert!(kept.keys().any(is_title), "the game title was not read");
    // The fixture has to cover maps, an entity list and the single-section terms.
    for file in ["maps.txt", "actors.txt", "terms.txt"] {
        assert!(dropped.keys().any(|key| key.0 == file), "nothing to purge in {file}");
    }
    assert_eq!(purged, kept);

    let ignored = read_to_string(translation_dir.join(".rvpacker-ignore")).unwrap();
    let ignored: BTreeSet<&str> = ignored.lines().collect();
    for (file, id, source) in dropped.keys() {
        assert!(
            ignored.contains(source.as_str()),
            "{file} {id}: {source} was not recorded"
        );
    }

    run(
        Mode::Read {
            append: true,
            force: true,
        },
        BaseFlags::Ignore,
    );
    assert_eq!(rows(&translation_dir), kept, "the append brought purged rows back");

    assert_eq!(
        run(Mode::Write, BaseFlags::empty()),
        TITLE,
        "an untranslated title changed on write"
    );
}

/// The fixture's second map reduced to one event holding a single page with `commands`.
#[allow(clippy::default_trait_access)]
fn map_with(commands: &[(i32, &[u8])]) -> Vec<u8> {
    let bytes = read(source_dir().join("Map0002.lmu")).unwrap();
    let loaded = rm2k::file::load_map(&bytes).unwrap();
    let header = loaded.header;
    let mut map = loaded.value;

    map.events.0.truncate(1);
    map.events.0[0].pages.0.truncate(1);
    map.events.0[0].pages.0[0].event_commands = EventCommandList(
        commands
            .iter()
            .map(|&(code, text)| EventCommand {
                code,
                string: DbStr::from_vec(text.to_vec()),
                ..Default::default()
            })
            .collect(),
    );

    rm2k::file::to_vec(|out| rm2k::file::save_map(&map, out, Engine::R2K, Default::default(), header))
}

fn strings(map: &[u8]) -> Vec<String> {
    rm2k::file::load_map(map).unwrap().value.events.0[0].pages.0[0]
        .event_commands
        .0
        .iter()
        .map(|command| String::from_utf8(command.string.as_bytes().to_vec()).unwrap())
        .collect()
}

fn write_map(map: &[u8], translation: &str) -> Result<Option<Vec<u8>>, Error> {
    let tree = read(source_dir().join("RPG_RT.lmt")).unwrap();
    let tree = rm2k::file::load_tree_map(&tree).unwrap();

    let mut base = Base::new(Mode::Write, EngineType::RM2K);
    base.begin_rm2k_maps(Some(translation))?;
    base.process_rm2k_map("Map0002.lmu", map, &tree.value)
        .map(|data| data.map(|data| data.as_ref().to_vec()))
}

/// Two message boxes, the first with a blank second line.
fn two_boxes() -> Vec<u8> {
    map_with(&[
        (Code::SHOW_MESSAGE.0, b"Hello"),
        (Code::SHOW_MESSAGE_2.0, b""),
        (Code::SHOW_MESSAGE_2.0, b"World"),
        (Code::SHOW_MESSAGE.0, b"Untouched"),
        (Code::SHOW_MESSAGE_2.0, b"Too"),
    ])
}

/// Older translation files listed a message without its blank lines.
#[test]
fn a_message_row_without_blank_lines_fills_only_the_filled_slots() {
    for (row, expected) in [
        (r"Hello\#World<#>Bonjour\#Monde", &["Bonjour", "", "Monde"][..]),
        // A third line becomes a continuation command of the same box.
        (r"Hello\#World<#>1\#2\#3", &["1", "", "2", "3"]),
        // The row that names the blank line wins over the older form, and fills every slot.
        ("Hello\\#World<#>old\nHello\\#\\#World<#>A\\#B\\#C", &["A", "B", "C"]),
    ] {
        let written = write_map(&two_boxes(), &format!("<!>ID<#>2\n{row}")).unwrap().unwrap();
        let expected: Vec<&str> = expected.iter().copied().chain(["Untouched", "Too"]).collect();

        assert_eq!(strings(&written), expected, "{row}");
    }
}

#[test]
fn a_message_row_without_blank_lines_cannot_overflow_the_box() {
    // Four lines fit a box, but not once the blank slot between them stays blank.
    let result = write_map(&two_boxes(), "<!>ID<#>2\nHello\\#World<#>1\\#2\\#3\\#4");

    assert!(
        matches!(result, Err(Error::Rm2kDialogueTooLong { lines: 5, .. })),
        "{result:?}"
    );
}

#[test]
fn rm2k_dialogue_too_long_leaves_event_commands_unchanged() {
    use rm2k::{
        Engine, LcfStruct,
        field::{DbStr, List},
        raw::{EventCommand, EventCommandList},
        rpg::CommonEvent,
    };

    let assert_unchanged = |commands: &[(i32, &[u8])], translation: &str| {
        let mut ce = CommonEvent::defaults(Engine::R2K);
        ce.id = 1;
        ce.name = DbStr::from_vec(b"CE1".to_vec());
        ce.event_commands = EventCommandList(
            commands
                .iter()
                .map(|&(code, bytes)| EventCommand {
                    code,
                    indent: 0,
                    string: DbStr::from_vec(bytes.to_vec()),
                    parameters: vec![],
                })
                .collect(),
        );
        let mut events = List(vec![ce]);
        let mut writer = Base::new(Mode::Write, EngineType::RM2K);
        let err = writer
            .process_rm2k_commonevents(&mut events, Some(translation))
            .err()
            .expect("should reject 5-line dialogue");
        assert!(matches!(err, Error::Rm2kDialogueTooLong { lines: 5, .. }), "{err:?}");
        let actual: Vec<&[u8]> = events.0[0]
            .event_commands
            .0
            .iter()
            .map(|cmd| cmd.string.as_bytes())
            .collect();
        let expected: Vec<&[u8]> = commands.iter().map(|&(_, bytes)| bytes).collect();
        assert_eq!(actual, expected);
    };

    assert_unchanged(
        &[
            (Code::SHOW_MESSAGE.0, b"Hello"),
            (Code::SHOW_MESSAGE_2.0, b""),
            (Code::SHOW_MESSAGE_2.0, b"World"),
        ],
        "<!>ID<#>1\nHello\\#World<#>1\\#2\\#3\\#4\n",
    );
    assert_unchanged(
        &[(Code::SHOW_MESSAGE.0, b"First"), (Code::SHOW_MESSAGE.0, b"Second")],
        "<!>ID<#>1\n<!>NAME<#>CE1\nFirst<#>TranslatedFirst\nSecond<#>L1\\#L2\\#L3\\#L4\\#L5\n",
    );
}

#[test]
fn rm2k_identity_translation_does_not_rewrite_database() {
    use rm2k::{
        Engine, LcfStruct,
        field::{DbStr, List},
        rpg::{Actor, Database},
    };

    let dir = workspace("rm2k-identity-no-rewrite");
    let source = dir.join("game");
    let tr_dir = dir.join("translation");
    let out = dir.join("out");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&tr_dir).unwrap();

    let mut actor = Actor::defaults(Engine::R2K);
    actor.id = 1;
    actor.name = DbStr::from_vec(b"Hero".to_vec());
    let mut db = Database::defaults(Engine::R2K);
    db.actors = List(vec![actor]);
    let mut raw_ldb = Vec::new();
    rm2k::file::save_database(&db, &mut raw_ldb, Engine::R2K, rm2k::engine::SaveOpt::default(), &[]).unwrap();
    std::fs::write(source.join("RPG_RT.ldb"), raw_ldb).unwrap();
    std::fs::write(tr_dir.join("actors.txt"), "<!>ID<#>1\nHero<#>Hero\n").unwrap();

    let mut processor = Processor::new(Mode::Write);
    processor.file_flags = FileFlags::Actors;
    processor
        .process(EngineType::RM2K, &source, &tr_dir, Some(&out))
        .unwrap();
    assert!(!out.join("RPG_RT.ldb").exists());
}

#[test]
fn process_rm2k_map_handles_different_tree_maps_without_panicking() {
    use rm2k::{
        Engine, LcfStruct,
        field::DbStr,
        rpg::{MapInfo, TreeMap},
    };

    let map = map_with(&[(Code::SHOW_MESSAGE.0, b"Hello")]);
    let mut tree_a = TreeMap::defaults(Engine::R2K);
    for idx in 0..=5 {
        let mut info = MapInfo::defaults(Engine::R2K);
        info.id = if idx == 5 { 1 } else { idx + 10 };
        info.name = DbStr::from_vec(b"A".to_vec());
        tree_a.maps.push(info);
    }
    let mut tree_b = TreeMap::defaults(Engine::R2K);
    let mut info = MapInfo::defaults(Engine::R2K);
    info.id = 2;
    info.name = DbStr::from_vec(b"B".to_vec());
    tree_b.maps.push(info);

    let mut base = Base::new(Mode::read(), EngineType::RM2K);
    base.begin_rm2k_maps(None).unwrap();
    base.process_rm2k_map("Map0001.lmu", &map, &tree_a).unwrap();
    base.process_rm2k_map("Map0002.lmu", &map, &tree_b).unwrap();
    let output = String::from_utf8(base.finish_rm2k_maps().as_ref().to_vec()).unwrap();
    assert!(output.contains("<!>NAME<#>A"), "{output:?}");
    assert!(output.contains("<!>NAME<#>B"), "{output:?}");
}

#[test]
fn rm2k_unmappable_text_reports_database_filename() {
    let dir = workspace("unmappable-ldb-name");
    let tr = dir.join("translation");
    let out = dir.join("output");
    std::fs::copy(source_dir().join("RPG_RT.ldb"), dir.join("RPG_RT.ldb")).unwrap();
    std::fs::copy(source_dir().join("RPG_RT.lmt"), dir.join("RPG_RT.lmt")).unwrap();

    let mut reader = Processor::new(Mode::read());
    reader.file_flags = FileFlags::Actors;
    reader.read_encoding = Some(encoding_rs::WINDOWS_1252);
    reader.process(EngineType::RM2K, &dir, &tr, None).unwrap();

    let actors = read_to_string(tr.join("actors.txt")).unwrap();
    std::fs::write(tr.join("actors.txt"), actors.replacen("<#>\n", "<#>😀\n", 1)).unwrap();

    let mut writer = Processor::new(Mode::Write);
    writer.file_flags = FileFlags::Actors;
    writer.read_encoding = Some(encoding_rs::WINDOWS_1252);
    writer.write_encoding = Some(encoding_rs::SHIFT_JIS);
    let err = writer.process(EngineType::RM2K, &dir, &tr, Some(&out)).unwrap_err();
    assert!(
        matches!(err.innermost(), Error::UnmappableText { file, .. } if file == "RPG_RT.ldb"),
        "{err:?}"
    );
}

#[test]
fn only_maps_with_something_to_write_are_written() {
    let translation = "<!>ID<#>2\nHello<#>Salut\n<!>ID<#>3\nHello<#>Coucou\n<!>ID<#>999\nHello<#>Salut";
    let map = map_with(&[(Code::SHOW_MESSAGE.0, b"Hello")]);
    let tree = read(source_dir().join("RPG_RT.lmt")).unwrap();
    let tree = rm2k::file::load_tree_map(&tree).unwrap();
    let mut writer = Base::new(Mode::Write, EngineType::RM2K);
    writer.begin_rm2k_maps(Some(translation)).unwrap();
    let mut write = |name: &str, map: &[u8]| {
        writer
            .process_rm2k_map(name, map, &tree.value)
            .unwrap()
            .map(|data| strings(data.as_ref()))
    };

    assert_eq!(write("Map0999.lmu", &map), None, "a map the tree does not list");
    assert_eq!(write("Map0002.lmu", &map_with(&[])), None, "a map without commands");
    assert_eq!(write("Map0004.lmu", &map), None, "a map without a translation");
    // The same base keeps the parsed translation for the later maps of the run.
    assert_eq!(write("Map0002.lmu", &map), Some(vec!["Salut".to_owned()]));
    assert_eq!(write("Map0003.lmu", &map), Some(vec!["Coucou".to_owned()]));

    // With duplicates removed such a map is walked for lines other maps share, and still not written without one.
    let mut writer = Base::new(Mode::Write, EngineType::RM2K);
    writer.duplicate_mode = DuplicateMode::Remove;
    writer.begin_rm2k_maps(Some(translation)).unwrap();
    let other = map_with(&[(Code::SHOW_MESSAGE.0, b"Other")]);
    let written = writer.process_rm2k_map("Map0004.lmu", &other, &tree.value).unwrap();

    assert!(written.is_none(), "a map with no line to translate");
}

#[test]
fn undecodable_map_text_fails_the_map() {
    let tree = read(source_dir().join("RPG_RT.lmt")).unwrap();
    let tree = rm2k::file::load_tree_map(&tree).unwrap();
    // `0xE9` alone is not UTF-8, which is what text is read as without a read encoding.
    let map = map_with(&[(Code::SHOW_MESSAGE.0, b"caf\xe9")]);

    for mode in [Mode::read(), Mode::Write] {
        let mut base = Base::new(mode, EngineType::RM2K);
        base.begin_rm2k_maps(Some("<!>ID<#>2\nx<#>y")).unwrap();
        let result = base.process_rm2k_map("Map0002.lmu", &map, &tree.value);

        assert!(matches!(result, Err(Error::InvalidText { .. })), "{mode:?}");
    }
}

#[test]
fn process_rm2k_map_without_begin_rm2k_maps_fails() {
    let tree = read(source_dir().join("RPG_RT.lmt")).unwrap();
    let tree = rm2k::file::load_tree_map(&tree).unwrap();
    let map = map_with(&[(Code::SHOW_MESSAGE.0, b"Hello")]);

    for mode in [Mode::read(), Mode::Write, Mode::Purge] {
        let mut base = Base::new(mode, EngineType::RM2K);
        let result = base.process_rm2k_map("Map0002.lmu", &map, &tree.value);
        assert!(matches!(result, Err(Error::MapsNotBegun)), "{mode:?}");
    }
}

#[test]
fn undecodable_tree_map_name_names_rpg_rt_lmt() {
    let raw_tree = read(source_dir().join("RPG_RT.lmt")).unwrap();
    let mut tree = rm2k::file::load_tree_map(&raw_tree).unwrap();
    let info = tree
        .value
        .maps
        .0
        .iter_mut()
        .find(|info| info.id == 2)
        .expect("Map 2 must exist in RPG_RT.lmt");
    info.name = DbStr::from_bytes(b"caf\xe9");

    let map = map_with(&[(Code::SHOW_MESSAGE.0, b"Hello")]);
    let mut base = Base::new(Mode::read(), EngineType::RM2K);
    base.begin_rm2k_maps(None).unwrap();
    let Err(err) = base.process_rm2k_map("Map0002.lmu", &map, &tree.value) else {
        panic!("expected Error::InFile for RPG_RT.lmt, got Ok");
    };

    assert!(
        matches!(&err, Error::InvalidText { file, .. } if file == "RPG_RT.lmt"),
        "expected Error::InvalidText for RPG_RT.lmt, got {err:?}"
    );
}

#[test]
#[allow(clippy::option_if_let_else)]
#[allow(clippy::default_trait_access)]
fn processor_handles_rm2k_2000_database_without_battle_commands() {
    let root = workspace("rm2k_2000_db");
    let (source, translation, output) = (root.join("source"), root.join("translation"), root.join("output"));
    create_dir_all(&source).unwrap();

    let ldb_bytes = read(source_dir().join("RPG_RT.ldb")).unwrap();
    let mut loaded = rm2k::file::load_database(&ldb_bytes).unwrap();
    loaded.value.system.ldb_id = 2000;
    let saved_2000 = rm2k::file::to_vec(|out| {
        rm2k::file::save_database(&loaded.value, out, Engine::R2K, Default::default(), loaded.header)
    });
    std::fs::write(source.join("RPG_RT.ldb"), saved_2000).unwrap();
    std::fs::copy(source_dir().join("RPG_RT.lmt"), source.join("RPG_RT.lmt")).unwrap();
    std::fs::copy(source_dir().join("Map0001.lmu"), source.join("Map0001.lmu")).unwrap();

    Processor {
        mode: FORCED_READ,
        file_flags: FileFlags::Database | FileFlags::Actors,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    }
    .process(EngineType::RM2K, &source, &translation, None)
    .unwrap();

    assert!(!translation.join("battlecommands.txt").exists());
    let actors_path = translation.join("actors.txt");
    let actors = read_to_string(&actors_path).unwrap();
    let translated_actors: String = actors
        .lines()
        .map(|line| {
            if let Some(source) = line.strip_suffix("<#>") {
                format!("{source}<#>TR {source}\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    std::fs::write(&actors_path, translated_actors).unwrap();

    Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Database | FileFlags::Actors,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    }
    .process(EngineType::RM2K, &source, &translation, Some(&output))
    .unwrap();

    let rebuilt_bytes = read(output.join("RPG_RT.ldb")).unwrap();
    let rebuilt = rm2k::file::load_database(&rebuilt_bytes).unwrap();
    assert_eq!(rebuilt.value.system.ldb_id, 2000);
    assert!(
        rebuilt
            .value
            .actors
            .0
            .iter()
            .any(|actor| actor.name.as_bytes().starts_with(b"TR ")),
        "expected translated actor name in rebuilt database"
    );
}

#[test]
fn rm2k_write_keeps_untranslated_game_title_when_section_exists() {
    let ldb_bytes = read(source_dir().join("RPG_RT.ldb")).unwrap();
    let mut loaded = rm2k::file::load_database(&ldb_bytes).unwrap();
    let mut base = Base::new(Mode::Write, EngineType::RM2K);
    base.set_game_title("Hero Quest");
    let terms = "<!>ID<#>2\n<!>NAME<#>Game Title\nOther<#>Другое";

    base.process_rm2k_terms(&mut loaded.value.terms, Some(terms)).unwrap();

    assert_eq!(base.game_title(), "Hero Quest");
}

#[test]
fn rm2k_whitespace_only_choice_option_is_skipped_on_read() {
    let tree = read(source_dir().join("RPG_RT.lmt")).unwrap();
    let tree = rm2k::file::load_tree_map(&tree).unwrap();
    let map = map_with(&[
        (Code::SHOW_CHOICE_OPTION.0, b"   "),
        (Code::SHOW_CHOICE_OPTION.0, b"Yes"),
    ]);

    let mut base = Base::new(Mode::read(), EngineType::RM2K);
    base.begin_rm2k_maps(None).unwrap();
    base.process_rm2k_map("Map0002.lmu", &map, &tree.value).unwrap();
    let extracted = String::from_utf8(base.finish_rm2k_maps().as_ref().to_vec()).unwrap();

    assert!(extracted.contains("Yes<#>"), "{extracted}");
    assert!(!extracted.contains("   <#>"), "{extracted}");
}

mod hero_names {
    // `Change Hero Name` and `Change Hero Title` each carry one string the player sees, so they are read and written back
    // like a choice option.

    use rm2k::{
        engine::Engine,
        field::{DbStr, LcfStruct, List},
        raw::{EventCommand, EventCommandList},
        rpg::{CommonEvent, enums::EventCommandCode as Code},
    };
    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    fn common_events() -> List<CommonEvent<'static>> {
        let command = |code: Code, text: &str| EventCommand {
            code: code.0,
            string: DbStr::from_vec(text.as_bytes().to_vec()),
            ..Default::default()
        };

        let mut event = CommonEvent::defaults(Engine::R2K);
        event.id = 1;
        event.name = DbStr::from_vec(b"Intro".to_vec());
        event.event_commands = EventCommandList(vec![
            command(Code::CHANGE_HERO_NAME, "Alex"),
            command(Code::CHANGE_HERO_TITLE, "Knight"),
        ]);

        List(vec![event])
    }

    #[test]
    fn hero_names_and_titles_are_read_and_written_back() {
        let mut base = Base::new(Mode::read(), EngineType::RM2K);
        let data = base
            .process_rm2k_commonevents(&mut common_events(), None)
            .unwrap()
            .unwrap();
        let text = String::from_utf8(data.as_ref().to_vec()).unwrap();

        assert!(text.contains("<!>NAME<#>Intro"), "{text}");
        assert!(!text.contains("Intro<#>"), "{text}");
        assert!(text.contains("Alex<#>"), "{text}");
        assert!(text.contains("Knight<#>"), "{text}");

        let translated = text
            .replace("Alex<#>", "Alex<#>Алекс")
            .replace("Knight<#>", "Knight<#>Рыцарь");
        let mut list = common_events();
        Base::new(Mode::Write, EngineType::RM2K)
            .process_rm2k_commonevents(&mut list, Some(&translated))
            .unwrap();

        let strings: Vec<&[u8]> = list[0]
            .event_commands
            .0
            .iter()
            .map(|command| command.string.as_bytes())
            .collect();
        assert_eq!(strings, ["Алекс".as_bytes(), "Рыцарь".as_bytes()]);
    }

    #[test]
    fn expanded_dialogue_uses_continuation_commands() {
        let mut events = common_events();
        let commands = &mut events[0].event_commands.0;
        commands.insert(
            0,
            EventCommand {
                code: Code::SHOW_MESSAGE.0,
                indent: 2,
                string: DbStr::from_vec(b"Opening".to_vec()),
                ..Default::default()
            },
        );

        let mut writer = Base::new(Mode::Write, EngineType::RM2K);
        let overflow = writer.process_rm2k_commonevents(
            &mut events,
            Some(
                r"<!>ID<#>1
Opening<#>One\#Two\#Three\#Four\#Five",
            ),
        );
        assert!(matches!(
            overflow,
            Err(rvpacker_txt_rs_lib::Error::Rm2kDialogueTooLong { lines: 5, .. })
        ));

        writer
            .process_rm2k_commonevents(
                &mut events,
                Some(
                    r"<!>ID<#>1
Opening<#>One\#\#Three",
                ),
            )
            .unwrap();
        let commands = &events[0].event_commands.0;
        assert_eq!(commands[0].string.as_bytes(), b"One");
        assert_eq!(commands[1].code, Code::SHOW_MESSAGE_2.0);
        assert_eq!(commands[1].indent, 2);
        assert!(commands[1].string.is_empty());
        assert_eq!(commands[2].code, Code::SHOW_MESSAGE_2.0);
        assert_eq!(commands[2].string.as_bytes(), b"Three");
        assert_eq!(commands[3].code, Code::CHANGE_HERO_NAME.0);
    }
}

mod map_shared {
    // An RM2K/2003 map whose only text is shared with an earlier map (with duplicates removed) must still be written with its
    // translations, as the MV/MZ and other-file cases are. Map 3 here is written from map 2's bytes, so every line of it is
    // shared with map 2's section.

    use encoding_rs::WINDOWS_1252;
    use rm2k::{engine::Engine, file::load_database, file::load_tree_map};
    use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, Mode, ProcessedData, core::Base};
    use std::{fs::read, path::Path};

    fn fixture(name: &str) -> Vec<u8> {
        read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K").join(name)).unwrap()
    }

    /// Appends `[T]` to every line of the translation file that has a source before its separator.
    fn translate_every_line(text: &str) -> String {
        let mut output = String::with_capacity(text.len() * 2);

        for line in text.lines() {
            output.push_str(line);

            if line.strip_suffix("<#>").is_some_and(|source| !source.is_empty()) {
                output.push_str("[T]");
            }

            output.push('\n');
        }

        output
    }

    #[test]
    fn an_rm2k_map_whose_only_text_is_shared_with_an_earlier_map_is_still_written() {
        let lmt = fixture("RPG_RT.lmt");
        let tree = load_tree_map(&lmt).expect("the tree map should load").value;
        let ldb = fixture("RPG_RT.ldb");
        let engine = Engine::from_ldb_id(
            load_database(&ldb)
                .expect("the database should load")
                .value
                .system
                .ldb_id,
        );

        // Map 1 has no text in this fixture, so map 2 is the source. Map 3 is written from the same bytes: all its lines are
        // shared with map 2's section.
        let map = fixture("Map0002.lmu");

        let mut reader = Base::new(Mode::read(), EngineType::RM2K);
        reader.duplicate_mode = DuplicateMode::Remove;
        reader.set_read_encoding(Some(WINDOWS_1252));
        reader.set_rm2k_engine(engine);
        reader.begin_rm2k_maps(None).unwrap();
        reader
            .process_rm2k_map("Map0002.lmu", &map, &tree)
            .expect("read failed");

        let ProcessedData::TranslationData(text) = reader.finish_rm2k_maps() else {
            unreachable!("read mode always returns translation data");
        };
        let translated = translate_every_line(std::str::from_utf8(text.as_ref()).expect("translation is not UTF-8"));

        let mut writer = Base::new(Mode::Write, EngineType::RM2K);
        writer.duplicate_mode = DuplicateMode::Remove;
        writer.set_read_encoding(Some(WINDOWS_1252));
        writer.set_write_encoding(Some(WINDOWS_1252)).unwrap();
        writer.set_rm2k_engine(engine);
        writer.begin_rm2k_maps(Some(&translated)).unwrap();

        let Some(ProcessedData::RPGMData(bytes)) = writer
            .process_rm2k_map("Map0003.lmu", &map, &tree)
            .expect("write failed")
        else {
            panic!("map 3 must be written");
        };

        let tagged = translated.matches("<#>[T]").count();
        let written = bytes.windows(3).filter(|window| *window == b"[T]").count();

        assert!(tagged > 0, "map 2 has no lines to share");
        assert!(
            written >= tagged,
            "map 3's shared lines must be translated: {written} of {tagged}"
        );
    }
}

mod options {
    // `Processor`'s per-entry options reach RPG Maker 2000/2003 too.

    use rvpacker_txt_rs_lib::{EngineType, FileFlags, Mode, Processor, RPGMFileType};
    use std::{
        fs::{create_dir_all, read_to_string, remove_dir_all},
        path::{Path, PathBuf},
    };

    const FORCED_READ: Mode = Mode::Read {
        append: false,
        force: true,
    };

    fn read_actors(tag: &str, skip: Vec<(RPGMFileType, Vec<u32>)>) -> String {
        let translation: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/rm2k_options")
            .join(tag);

        let _ = remove_dir_all(&translation);
        create_dir_all(&translation).expect("could not create the workspace");

        let mut processor = Processor {
            mode: FORCED_READ,
            file_flags: FileFlags::Database | FileFlags::Actors,
            skip_events: skip,
            read_encoding: Some(encoding_rs::WINDOWS_1252),
            ..Default::default()
        };

        processor
            .process(
                EngineType::RM2K,
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K"),
                &translation,
                None,
            )
            .expect("read should not fail");

        read_to_string(translation.join("actors.txt")).expect("no actors.txt")
    }

    #[test]
    fn skipped_entries_are_left_out_of_a_read() {
        let everything = read_actors("all", Vec::new());
        let id: u32 = everything
            .lines()
            .find_map(|line| line.strip_prefix("<!>ID<#>"))
            .and_then(|id| id.trim().parse().ok())
            .expect("the fixture has no actor section");

        let header = format!("<!>ID<#>{id}");
        let skipped = read_actors("skipped", Vec::from([(RPGMFileType::Rm2kActors, Vec::from([id]))]));

        assert!(everything.lines().any(|line| line == header));
        assert!(!skipped.lines().any(|line| line == header), "{skipped}");
    }

    #[test]
    fn purge_with_empty_rm2k_db_section_still_returns_output() {
        let mut base = rvpacker_txt_rs_lib::core::Base::new(Mode::Purge, EngineType::RM2K);
        let mut empty_actors = rm2k::field::List(Vec::new());
        let purged = base
            .process_rm2k_actors(&mut empty_actors, Some("<!>ID<#>999\nGone<#>Ушёл"))
            .unwrap();

        let bytes = purged.expect("purge must return output even when DB section has no entries");
        assert_eq!(String::from_utf8_lossy(bytes.as_ref()), "<!>ID<#>999\nGone<#>Ушёл");
    }
}

mod shared {
    // With duplicates removed, an RM2K entity whose name is shared with an earlier entity has no section of its own, and
    // must still be translated through that section, as the other file kinds are.

    use rm2k::{field::DbStr, file::load_database, rpg::Database};
    use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, Mode, core::Base};
    use std::{fs::read, path::Path};

    /// The fixture database reduced to two ASCII items, both with the same name and description. Item 2 has no text of its
    /// own. The rest of the fixture is French in a codepage this test doesn't set, so it's left out.
    fn with_shared_name(bytes: &[u8]) -> Database<'_> {
        let mut database = load_database(bytes).expect("fixture should load").value;

        assert!(database.items.0.len() >= 2, "fixture needs two items");

        database.items.0.truncate(2);

        for item in &mut database.items.0 {
            item.name = DbStr::from_bytes(b"Potion");
            item.description = DbStr::from_bytes(b"Heals.");
        }

        database
    }

    /// Translates the `Potion` line of every section.
    fn translate_potion(text: &str) -> String {
        let mut output = String::with_capacity(text.len() * 2);

        for line in text.lines() {
            output.push_str(line);

            if line.strip_suffix("<#>") == Some("Potion") {
                output.push_str("[Potion]");
            }

            output.push('\n');
        }

        output
    }

    #[test]
    fn an_item_whose_name_is_shared_with_an_earlier_item_is_still_translated() {
        let bytes = read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K/RPG_RT.ldb")).unwrap();

        let mut read_database = with_shared_name(&bytes);
        let mut read_base = Base::new(Mode::read(), EngineType::RM2K);
        read_base.duplicate_mode = DuplicateMode::Remove;

        let text = read_base
            .process_rm2k_items(&mut read_database.items, None)
            .expect("read failed")
            .expect("nothing was processed");
        let translated = translate_potion(std::str::from_utf8(text.as_ref()).expect("translation is not UTF-8"));

        let mut written_database = with_shared_name(&bytes);
        let mut write_base = Base::new(Mode::Write, EngineType::RM2K);
        write_base.duplicate_mode = DuplicateMode::Remove;

        write_base
            .process_rm2k_items(&mut written_database.items, Some(&translated))
            .expect("write failed");

        assert_eq!(written_database.items.0[0].name.as_bytes(), b"[Potion]");
        assert_eq!(
            written_database.items.0[1].name.as_bytes(),
            b"[Potion]",
            "item 2's name must be translated through item 1's section"
        );
    }

    /// Empty text and text that is only symbols are skipped on read, so they stay out of the translation file.
    #[test]
    fn empty_and_symbol_only_fields_are_not_read() {
        let bytes = read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K/RPG_RT.ldb")).unwrap();
        let mut database = load_database(&bytes).expect("fixture should load").value;

        database.items.0.truncate(1);
        database.items.0[0].name = DbStr::from_bytes(b"---");
        database.items.0[0].description = DbStr::from_bytes(b"");

        let mut base = Base::new(Mode::read(), EngineType::RM2K);
        base.set_read_encoding(Some(encoding_rs::WINDOWS_1252));
        base.set_rm2k_engine(rm2k::engine::Engine::from_ldb_id(database.system.ldb_id));

        let text = base
            .process_rm2k_items(&mut database.items, None)
            .expect("read failed")
            .expect("nothing was processed");
        let text = String::from_utf8(text.as_ref().to_vec()).expect("translation is not UTF-8");

        assert!(!text.contains("---"), "symbol-only text was read:\n{text}");
        assert!(
            !text.lines().any(|line| line == "<#>"),
            "an empty description was read:\n{text}"
        );
    }
}

#[test]
fn strict_mode_rejects_trailing_bytes_diagnostic() {
    let mut bytes = read(source_dir().join("RPG_RT.ldb")).unwrap();
    bytes.push(0x42);

    let root = workspace("strict_trailing_bytes");
    std::fs::write(root.join("RPG_RT.ldb"), &bytes).unwrap();
    let translations = root.join("text");
    create_dir_all(&translations).unwrap();
    std::fs::write(translations.join("terms.txt"), "<!>ID<#>1\nVictory<#>Won").unwrap();

    let mut processor = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Database,
        ..Default::default()
    };
    let err = processor
        .process(EngineType::RM2K, &root, &translations, Some(&root))
        .unwrap_err();
    assert!(
        matches!(
            &err,
            rvpacker_txt_rs_lib::Error::InFile { source, .. }
                if matches!(source.as_ref(), rvpacker_txt_rs_lib::Error::Rm2kLoad(rm2k::error::ReadError::Strict(_)))
        ),
        "expected ReadError::Strict, got: {err:?}"
    );
}

#[test]
fn map_only_write_skips_creating_translation_dir_and_non_strict_ldb() {
    let mut bytes = read(source_dir().join("RPG_RT.ldb")).unwrap();
    bytes.push(0x42);

    let root = workspace("map_only_write_missing_translation");
    std::fs::write(root.join("RPG_RT.ldb"), &bytes).unwrap();
    std::fs::copy(source_dir().join("RPG_RT.lmt"), root.join("RPG_RT.lmt")).unwrap();
    let missing_translations = root.join("nonexistent-translation");
    let output = root.join("output");

    let mut processor = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Map,
        ..Default::default()
    };
    processor
        .process(EngineType::RM2K, &root, &missing_translations, Some(&output))
        .expect("map-only write should not strict-fail on RPG_RT.ldb");
    assert!(
        !missing_translations.exists(),
        "write mode should not create missing translation directory"
    );
}

#[test]
fn write_allows_non_strict_rpg_rt_lmt() {
    let mut lmt = read(source_dir().join("RPG_RT.lmt")).unwrap();
    lmt.push(0x42);

    let root = workspace("write_non_strict_lmt");
    std::fs::copy(source_dir().join("RPG_RT.ldb"), root.join("RPG_RT.ldb")).unwrap();
    std::fs::write(root.join("RPG_RT.lmt"), &lmt).unwrap();
    std::fs::copy(source_dir().join("Map0001.lmu"), root.join("Map0001.lmu")).unwrap();

    let translation_dir = root.join("translation");
    let mut reader = read_rm2k(FileFlags::Map, Mode::read(), false, &translation_dir);
    reader
        .process(EngineType::RM2K, &root, &translation_dir, None)
        .expect("read should succeed with trailing bytes in RPG_RT.lmt");

    let mut writer = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Map,
        ..Default::default()
    };
    writer
        .process(EngineType::RM2K, &root, &translation_dir, Some(&root.join("output")))
        .expect("write should not strict-fail on RPG_RT.lmt");
}

#[test]
fn easyrpg_default_term_sentinel_is_skipped() {
    use rm2k::field::LcfStruct;

    let mut terms = rm2k::rpg::Terms::defaults(Engine::R2K3);
    terms.easyrpg_item_number_separator = DbStr::from_bytes(b"default_term");
    terms.easyrpg_skill_cost_separator = DbStr::from_bytes(b"MP Cost:");

    let extracted = Base::new(Mode::read(), EngineType::RM2K)
        .process_rm2k_terms(&mut terms, None)
        .unwrap()
        .unwrap();
    let text = std::str::from_utf8(extracted.as_ref()).unwrap();
    assert!(!text.contains("default_term<#>"), "{text}");
    assert!(text.contains("MP Cost:<#>"), "{text}");

    let mut written_terms = rm2k::rpg::Terms::defaults(Engine::R2K3);
    written_terms.easyrpg_item_number_separator = DbStr::from_bytes(b"default_term");
    written_terms.easyrpg_skill_cost_separator = DbStr::from_bytes(b"MP Cost:");
    let translation = format!(
        "{}\ndefault_term<#>ignored",
        text.replace("MP Cost:<#>", "MP Cost:<#>Coste PM:")
    );
    let written = Base::new(Mode::Write, EngineType::RM2K)
        .process_rm2k_terms(&mut written_terms, Some(&translation))
        .unwrap();
    assert!(written.is_none());
    assert_eq!(written_terms.easyrpg_item_number_separator.as_bytes(), b"default_term");
    assert_eq!(written_terms.easyrpg_skill_cost_separator.as_bytes(), b"Coste PM:");
}

#[test]
fn begin_rm2k_maps_handles_empty_runs_for_append_and_purge() {
    let existing = "<!>ID<#>2\nOld<#>Viejo";

    let mut append_base = Base::new(
        Mode::Read {
            append: true,
            force: true,
        },
        EngineType::RM2K,
    );
    append_base.begin_rm2k_maps(Some(existing)).unwrap();
    assert_eq!(
        std::str::from_utf8(append_base.finish_rm2k_maps().as_ref()).unwrap(),
        existing
    );

    let mut purge_base = Base::new(Mode::Purge, EngineType::RM2K);
    purge_base.begin_rm2k_maps(Some(existing)).unwrap();
    assert_eq!(
        std::str::from_utf8(purge_base.finish_rm2k_maps().as_ref()).unwrap(),
        existing
    );

    for mode in [Mode::Write, Mode::Purge] {
        let mut base = Base::new(mode, EngineType::RM2K);
        assert!(matches!(base.begin_rm2k_maps(None), Err(Error::NoTranslation)));
    }
}

#[test]
fn failed_rm2k_process_restores_game_title() {
    let root = workspace("restore_game_title");
    std::fs::write(root.join("RPG_RT.ini"), "[RPG_RT]\nGameTitle=Updated Title\n").unwrap();
    std::fs::write(root.join("RPG_RT.ldb"), b"not a valid ldb").unwrap();

    let mut processor = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::Actors,
        game_title: "Original Title".to_owned(),
        ..Default::default()
    };

    let result = processor.process(EngineType::RM2K, &root, root.join("translation"), None);
    assert!(result.is_err());
    assert_eq!(processor.game_title, "Original Title");
}

#[test]
fn empty_rm2k_map_in_tree_emits_no_section() {
    let root = workspace("empty_rm2k_map");
    let source = root.join("game");
    let translation = root.join("translation");
    create_dir_all(&source).unwrap();

    std::fs::copy(source_dir().join("RPG_RT.ldb"), source.join("RPG_RT.ldb")).unwrap();
    std::fs::copy(source_dir().join("RPG_RT.lmt"), source.join("RPG_RT.lmt")).unwrap();
    std::fs::write(source.join("Map0001.lmu"), map_with(&[])).unwrap();
    std::fs::copy(source_dir().join("Map0002.lmu"), source.join("Map0002.lmu")).unwrap();

    let mut processor = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::Map,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };
    processor
        .process(EngineType::RM2K, &source, &translation, None)
        .unwrap();

    let maps = read_to_string(translation.join("maps.txt")).unwrap();
    assert!(maps.contains("<!>ID<#>2"), "{maps}");
    assert!(!maps.contains("<!>ID<#>1"), "empty map emitted a section:\n{maps}");
}

#[test]
fn rm2k_strict_write_rejects_bad_magic_header() {
    let root = workspace("rm2k_bad_magic_write");
    let source = root.join("game");
    let translation = root.join("translation");
    let output = root.join("output");
    create_dir_all(&source).unwrap();
    create_dir_all(&translation).unwrap();

    let mut ldb = std::fs::read(source_dir().join("RPG_RT.ldb")).unwrap();
    assert_eq!(&ldb[1..12], b"LcfDataBase");
    ldb[4..12].copy_from_slice(b"WrongMag");
    std::fs::write(source.join("RPG_RT.ldb"), &ldb).unwrap();
    std::fs::write(translation.join("actors.txt"), "<!>ID<#>1\nA<#>B\n").unwrap();

    let mut processor = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Actors,
        ..Default::default()
    };
    assert!(
        processor
            .process(EngineType::RM2K, &source, &translation, Some(&output))
            .is_err()
    );
}

#[test]
fn rm2k_empty_list_rewrites_on_append_with_skip_obsolete() {
    let mut base = Base::new(
        Mode::Read {
            append: true,
            force: true,
        },
        EngineType::RM2K,
    );
    base.flags = BaseFlags::SkipObsolete;
    let out = base
        .process_rm2k_actors(&mut rm2k::field::List(Vec::new()), Some("<!>ID<#>1\nOld<#>Viejo"))
        .unwrap()
        .expect("empty RM2K list should rewrite on append with SkipObsolete");
    assert!(out.as_ref().is_empty(), "{:?}", String::from_utf8_lossy(out.as_ref()));
}

#[test]
fn rm2k_extracts_and_writes_easyrpg_skill_and_item_messages() {
    use rm2k::field::LcfStruct;

    let mut skill = rm2k::rpg::Skill::defaults(Engine::R2K);
    skill.id = 1;
    skill.name = b"Fire".as_slice().into();
    skill.easyrpg_battle2k3_message = b"casts a spell!".as_slice().into();

    let mut default_skill = rm2k::rpg::Skill::defaults(Engine::R2K);
    default_skill.id = 2;
    default_skill.name = b"Ice".as_slice().into();
    default_skill.easyrpg_battle2k3_message = b"default_message".as_slice().into();

    let mut skills = rm2k::field::List(vec![skill, default_skill]);
    let mut base = Base::new(Mode::read(), EngineType::RM2K);
    let s_txt = String::from_utf8(
        base.process_rm2k_skills(&mut skills, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert!(s_txt.contains("casts a spell!<#>"), "{s_txt}");
    assert!(!s_txt.contains("default_message"), "{s_txt}");

    let mut item = rm2k::rpg::Item::defaults(Engine::R2K);
    item.id = 1;
    item.name = b"Potion".as_slice().into();
    item.easyrpg_using_message = b"drinks it!".as_slice().into();

    let mut items = rm2k::field::List(vec![item]);
    let i_txt = String::from_utf8(
        base.process_rm2k_items(&mut items, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert!(i_txt.contains("drinks it!<#>"), "{i_txt}");

    let s_tr = s_txt.replace("casts a spell!<#>", "casts a spell!<#>lanza un hechizo!");
    let i_tr = i_txt.replace("drinks it!<#>", "drinks it!<#>lo bebe!");
    base.mode = Mode::Write;
    base.process_rm2k_skills(&mut skills, Some(&s_tr)).unwrap();
    base.process_rm2k_items(&mut items, Some(&i_tr)).unwrap();
    assert_eq!(skills.0[0].easyrpg_battle2k3_message.as_bytes(), b"lanza un hechizo!");
    assert_eq!(items.0[0].easyrpg_using_message.as_bytes(), b"lo bebe!");
}

#[test]
fn rm2k_troops_round_trip() {
    use rm2k::field::LcfStruct;

    let mut troop = rm2k::rpg::Troop::defaults(Engine::R2K);
    troop.id = 1;
    troop.name = b"Slimes".as_slice().into();
    let mut page = rm2k::rpg::TroopPage::defaults(Engine::R2K);
    page.id = 1;
    page.event_commands = EventCommandList(vec![EventCommand {
        code: Code::SHOW_MESSAGE.0,
        indent: 0,
        string: DbStr::from_bytes(b"Ambush!"),
        parameters: Vec::new(),
    }]);
    troop.pages.0.push(page);

    let mut troops = rm2k::field::List(vec![troop]);
    let mut base = Base::new(Mode::read(), EngineType::RM2K);
    let txt = String::from_utf8(
        base.process_rm2k_troops(&mut troops, None)
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec(),
    )
    .unwrap();
    assert!(txt.contains("Ambush!<#>"), "{txt}");

    let tr = txt.replace("Ambush!<#>", "Ambush!<#>Emboscada!");
    base.mode = Mode::Write;
    base.process_rm2k_troops(&mut troops, Some(&tr)).unwrap();
    assert_eq!(
        troops.0[0].pages.0[0].event_commands.0[0].string.as_bytes(),
        b"Emboscada!"
    );
}

#[test]
fn rm2k_write_respects_per_event_scoping() {
    let map_bytes = read(source_dir().join("Map0001.lmu")).unwrap();
    let tree_bytes = read(source_dir().join("RPG_RT.lmt")).unwrap();
    let mut loaded = rm2k::file::load_map(&map_bytes).unwrap();
    loaded.value.events.0.clear();
    for (id, name) in [(1, b"Ev1".as_slice()), (2, b"Ev2".as_slice())] {
        use rm2k::field::LcfStruct;
        let mut ev = rm2k::rpg::Event::defaults(Engine::R2K);
        ev.id = id;
        ev.name = name.into();
        let mut page = rm2k::rpg::EventPage::defaults(Engine::R2K);
        page.id = 1;
        page.event_commands = EventCommandList(vec![EventCommand {
            code: Code::SHOW_MESSAGE.0,
            indent: 0,
            string: DbStr::from_bytes(b"Hello"),
            parameters: Vec::new(),
        }]);
        ev.pages.0.push(page);
        loaded.value.events.0.push(ev);
    }
    let raw_map = rm2k::file::to_vec(|out| {
        rm2k::file::save_map(&loaded.value, out, Engine::R2K, rm2k::SaveOpt::default(), loaded.header)
    });
    let tree = rm2k::file::load_tree_map(&tree_bytes).unwrap();

    let mut base = Base::new(Mode::read(), EngineType::RM2K);
    base.map_events = true;
    base.begin_rm2k_maps(None).unwrap();
    base.process_rm2k_map("Map0001.lmu", &raw_map, &tree.value).unwrap();
    let txt = String::from_utf8(base.finish_rm2k_maps().as_ref().to_vec()).unwrap();
    let mut seen = 0;
    let tr: String = txt
        .lines()
        .map(|line| {
            if line == "Hello<#>" {
                seen += 1;
                if seen == 1 { "Hello<#>One\n" } else { "Hello<#>Two\n" }
            } else {
                // Keep header/other lines unchanged.
                return format!("{line}\n");
            }
            .to_owned()
        })
        .collect();

    base.mode = Mode::Write;
    base.begin_rm2k_maps(Some(&tr)).unwrap();
    let written = base
        .process_rm2k_map("Map0001.lmu", &raw_map, &tree.value)
        .unwrap()
        .unwrap();
    let parsed = rm2k::file::load_map(written.as_ref()).unwrap();
    assert_eq!(
        parsed.value.events.0[0].pages.0[0].event_commands.0[0]
            .string
            .as_bytes(),
        b"One"
    );
    assert_eq!(
        parsed.value.events.0[1].pages.0[0].event_commands.0[0]
            .string
            .as_bytes(),
        b"Two"
    );
}

#[test]
fn rm2k_legacy_dialogue_expansion_inserts_before_trailing_blanks() {
    use rm2k::LcfStruct as _;
    let mut ce = rm2k::rpg::CommonEvent::defaults(Engine::default());
    ce.id = 1;
    ce.name = DbStr::from_vec(b"CE1".to_vec());
    ce.event_commands = EventCommandList(vec![
        EventCommand {
            code: Code::SHOW_MESSAGE.0,
            indent: 0,
            string: DbStr::from_vec(b"A".to_vec()),
            parameters: vec![],
        },
        EventCommand {
            code: Code::SHOW_MESSAGE_2.0,
            indent: 0,
            string: DbStr::from_vec(b"".to_vec()),
            parameters: vec![],
        },
        EventCommand {
            code: Code::SHOW_MESSAGE_2.0,
            indent: 0,
            string: DbStr::from_vec(b"".to_vec()),
            parameters: vec![],
        },
    ]);
    let mut events = rm2k::List(vec![ce]);
    let tr = "<!>ID<#>1\n<!>NAME<#>CE1\nA<#>1\\#2\n";
    let mut base = Base::new(Mode::Write, EngineType::RM2K);
    base.process_rm2k_commonevents(&mut events, Some(tr)).unwrap();
    let lines: Vec<&[u8]> = events.0[0]
        .event_commands
        .0
        .iter()
        .map(|cmd| cmd.string.as_bytes())
        .collect();
    assert_eq!(lines, vec![b"1".as_slice(), b"2", b"", b""]);
}

#[test]
fn rm2k_purge_preserves_skipped_terms_and_game_title() {
    use rm2k::{Engine, LcfStruct, field::DbStr, rpg::Terms};

    let mut terms = Terms::defaults(Engine::R2K);
    terms.encounter = DbStr::from_vec(b"Encounter".to_vec());

    // Purge with both Terms (id=1) and Game Title (id=2) skipped.
    let mut purger = Base::new(Mode::Purge, EngineType::RM2K);
    purger.skip_events.insert(
        rvpacker_txt_rs_lib::RPGMFileType::Rm2kTerms,
        [1, 2].into_iter().collect(),
    );
    let terms_txt = "<!>ID<#>1\nEncounter<#>Rencontre\n<!>ID<#>2\n<!>NAME<#>Game Title\nMyGame<#>MonJeu\n";
    let output = purger.process_rm2k_terms(&mut terms, Some(terms_txt)).unwrap().unwrap();
    let output = str::from_utf8(output.as_ref()).unwrap();
    assert!(output.contains("Encounter<#>Rencontre"), "{output}");
    assert!(output.contains("MyGame<#>MonJeu"), "{output}");
}

#[test]
fn rm2k_purge_preserves_skipped_actor() {
    use rm2k::{
        Engine, LcfStruct,
        field::{DbStr, List},
        rpg::Actor,
    };

    let mut actor = Actor::defaults(Engine::R2K);
    actor.id = 1;
    actor.name = DbStr::from_vec(b"Hero".to_vec());
    let mut actors = List(vec![actor]);
    let mut actor_purger = Base::new(Mode::Purge, EngineType::RM2K);
    actor_purger.skip_events.insert(
        rvpacker_txt_rs_lib::RPGMFileType::Rm2kActors,
        std::iter::once(1).collect(),
    );
    let actor_txt = "<!>ID<#>1\n<!>NAME<#>Hero\nHero<#>Heros\n";
    let out = actor_purger
        .process_rm2k_actors(&mut actors, Some(actor_txt))
        .unwrap()
        .unwrap();
    assert!(
        String::from_utf8(out.as_ref().to_vec())
            .unwrap()
            .contains("Hero<#>Heros")
    );
}

#[test]
fn rm2k_write_keeps_untranslated_game_title_when_section_missing() {
    use rm2k::{Engine, LcfStruct, field::DbStr, rpg::Terms};

    let mut terms = Terms::defaults(Engine::R2K);
    terms.encounter = DbStr::from_vec(b"Encounter".to_vec());

    // Write RM2K terms with a set game title that has no section 2 entry: stays unchanged.
    let mut writer = Base::new(Mode::Write, EngineType::RM2K);
    writer.set_game_title("KeepTitle");
    writer
        .process_rm2k_terms(&mut terms, Some("<!>ID<#>1\nEncounter<#>Rencontre\n"))
        .unwrap();
    assert_eq!(writer.game_title(), "KeepTitle");
}
