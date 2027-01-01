use rm2k::{engine::Engine, field::DbStr, rpg::enums::EventCommandCode as Code};
use rvpacker_txt_rs_lib::{BaseFlags, EngineType, Error, FileFlags, Mode, Processor};
use std::{
    fs::{copy, create_dir_all, read, read_dir, read_to_string, remove_dir_all, remove_file, write},
    path::{Path, PathBuf},
};

fn workspace(tag: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/processor_errors")
        .join(tag);

    let _ = remove_dir_all(&path);
    create_dir_all(&path).expect("could not create the workspace");
    path
}

fn mv_data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RMMV/data").join(name)
}

#[test]
fn a_broken_data_file_is_named_and_the_hashes_are_left_alone() {
    let workspace = workspace("broken-map");
    let (source, translation) = (workspace.join("source"), workspace.join("translation"));
    create_dir_all(&source).unwrap();

    copy(mv_data("MapInfos.json"), source.join("MapInfos.json")).unwrap();
    copy(mv_data("Map001.json"), source.join("Map001.json")).unwrap();
    write(source.join("Actors.json"), "[null, {\"id\": ").unwrap();

    let mut processor = Processor {
        file_flags: FileFlags::Actors | FileFlags::Map,
        ..Default::default()
    };

    let error = processor
        .process(EngineType::MVMZ, &source, &translation, None)
        .expect_err("a truncated actors file must fail the run");

    assert!(
        matches!(&error, Error::InFile { file, .. } if file == "Actors.json"),
        "the failing file is not named: {error}"
    );
    assert!(processor.hashes.is_empty(), "a failed run recorded hashes");
}

#[test]
fn no_file_flags_means_nothing_is_done() {
    let workspace = workspace("no-flags");
    let translation = workspace.join("translation");

    let mut processor = Processor {
        file_flags: FileFlags::empty(),
        ..Default::default()
    };

    processor
        .process(EngineType::MVMZ, mv_data(""), &translation, None)
        .expect("nothing to do is not an error");

    assert!(!translation.exists() || read_dir(&translation).unwrap().next().is_none());
}

/// An output file that can't be moved into place is an error, not a silent skip.
#[test]
fn a_write_that_cannot_land_its_file_fails() {
    let workspace = workspace("rename-fails");
    let (source, translation, output) = (
        workspace.join("source"),
        workspace.join("translation"),
        workspace.join("output"),
    );
    create_dir_all(&source).unwrap();
    copy(mv_data("Actors.json"), source.join("Actors.json")).unwrap();

    let mut reader = Processor {
        file_flags: FileFlags::Actors,
        ..Default::default()
    };
    reader.process(EngineType::MVMZ, &source, &translation, None).unwrap();

    let actors = translation.join("actors.txt");
    write(
        &actors,
        read_to_string(&actors).unwrap().replace("Harold<#>", "Harold<#>Hal"),
    )
    .unwrap();

    // The target name is taken by a directory, which a file can't replace.
    create_dir_all(output.join("data/Actors.json")).unwrap();

    let mut writer = Processor {
        mode: Mode::Write,
        file_flags: FileFlags::Actors,
        ..Default::default()
    };

    let result = writer.process(EngineType::MVMZ, &source, &translation, Some(&output));
    assert!(matches!(result, Err(Error::Io(..))), "{result:?}");
    assert!(
        read_dir(output.join("data"))
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().contains("tmp")),
        "the temporary file was left behind"
    );
}

#[test]
fn backup_maps_are_ignored_and_real_aliases_are_rejected() {
    let root = workspace("map-aliases");
    let source = root.join("data");
    let translation = root.join("text");
    create_dir_all(&source).unwrap();
    copy(mv_data("MapInfos.json"), source.join("MapInfos.json")).unwrap();
    copy(mv_data("Map001.json"), source.join("Map001.json")).unwrap();
    write(source.join("Map001 backup.json"), b"This backup should never be parsed").unwrap();

    let mut processor = Processor {
        mode: Mode::Read {
            append: false,
            force: true,
        },
        file_flags: FileFlags::Map,
        ..Default::default()
    };
    processor
        .process(EngineType::MVMZ, &source, &translation, None)
        .unwrap();
    let previous = read_to_string(translation.join("maps.txt")).unwrap();

    copy(mv_data("Map001.json"), source.join("Map0001.json")).unwrap();
    assert!(matches!(
        processor.process(EngineType::MVMZ, &source, &translation, None),
        Err(Error::DuplicateMap(1))
    ));
    assert_eq!(read_to_string(translation.join("maps.txt")).unwrap(), previous);
}

const APPEND: Mode = Mode::Read {
    append: true,
    force: true,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(name)
}

/// Runs `processor` expecting a failure that names `file`.
fn failure_names(mut processor: Processor, engine: EngineType, source: &Path, translation: &Path, file: &str) {
    let output = translation.join("output");
    let result = processor.process(engine, source, translation, Some(&output));

    assert!(
        matches!(&result, Err(Error::InFile { file: named, .. } | Error::InvalidText { file: named, .. }) if named == file),
        "expected an error naming {file}, got {result:?}"
    );
}

#[test]
#[allow(clippy::default_trait_access)]
fn every_unreadable_input_is_named() {
    let root = workspace("named");
    let rm2k = fixture("RM2K");

    // MV: a broken catalog, a broken `maps.txt` and a broken `plugins.js`.
    let source = root.join("mv/data");
    create_dir_all(&source).unwrap();
    create_dir_all(root.join("mv/js")).unwrap();
    write(root.join("mv/js/plugins.js"), "var $plugins = [").unwrap();
    write(source.join("MapInfos.json"), "[").unwrap();
    let maps = |mode| Processor {
        mode,
        file_flags: FileFlags::Map,
        ..Default::default()
    };
    let text = root.join("mv-text");
    failure_names(maps(Mode::read()), EngineType::MVMZ, &source, &text, "MapInfos.json");

    write(text.join("maps.txt"), "<!>ID<#>x\n").unwrap();
    copy(mv_data("MapInfos.json"), source.join("MapInfos.json")).unwrap();
    failure_names(maps(APPEND), EngineType::MVMZ, &source, &text, "maps.txt");

    let plugins = Processor {
        file_flags: FileFlags::Scripts,
        ..Default::default()
    };
    failure_names(plugins, EngineType::MVMZ, &source, &text, "plugins.js");

    // RM2K: the same for its maps file, a section of the database and the map tree.
    let text = root.join("rm2k-text");
    create_dir_all(&text).unwrap();
    for name in ["maps.txt", "actors.txt"] {
        write(text.join(name), "<!>ID<#>x\n").unwrap();
    }
    failure_names(maps(APPEND), EngineType::RM2K, &rm2k, &text, "maps.txt");
    let actors = Processor {
        mode: APPEND,
        file_flags: FileFlags::Actors,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };
    failure_names(actors, EngineType::RM2K, &rm2k, &text, "actors.txt");

    // The fixture is in a legacy codepage, so reading it as UTF-8 fails in the database.
    let terms = Processor {
        file_flags: FileFlags::Database,
        ..Default::default()
    };
    failure_names(terms, EngineType::RM2K, &rm2k, &root.join("rm2k-utf8"), "RPG_RT.ldb");

    // The same in a map, whose first line is given a byte UTF-8 never holds.
    let source = root.join("rm2k-map");
    create_dir_all(&source).unwrap();
    for name in ["RPG_RT.ldb", "RPG_RT.lmt"] {
        copy(rm2k.join(name), source.join(name)).unwrap();
    }
    let bytes = read(rm2k.join("Map0002.lmu")).unwrap();
    let loaded = rm2k::file::load_map(&bytes).unwrap();
    let header = loaded.header;
    let mut map = loaded.value;
    map.events
        .0
        .iter_mut()
        .flat_map(|event| event.pages.0.iter_mut())
        .flat_map(|page| page.event_commands.0.iter_mut())
        .find(|command| command.code == Code::SHOW_MESSAGE.0)
        .expect("map 2 has a message")
        .string = DbStr::from_vec(b"caf\xff".to_vec());
    let broken = rm2k::file::to_vec(|out| rm2k::file::save_map(&map, out, Engine::R2K, Default::default(), header));
    write(source.join("Map0002.lmu"), broken).unwrap();
    failure_names(
        maps(Mode::read()),
        EngineType::RM2K,
        &source,
        &root.join("rm2k-map-text"),
        "Map0002.lmu",
    );

    let source = root.join("rm2k-tree");
    create_dir_all(&source).unwrap();
    copy(rm2k.join("RPG_RT.ldb"), source.join("RPG_RT.ldb")).unwrap();
    write(source.join("RPG_RT.lmt"), "broken").unwrap();
    failure_names(
        maps(Mode::read()),
        EngineType::RM2K,
        &source,
        &root.join("rm2k-tree-text"),
        "RPG_RT.lmt",
    );
}

#[test]
fn an_overlong_rm2k_message_names_its_map() {
    let root = workspace("rm2k-overlong");
    let source = fixture("RM2K");
    let mut processor = Processor {
        file_flags: FileFlags::Map,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };
    processor.process(EngineType::RM2K, &source, &root, None).unwrap();

    // Every row of map 2 gets five lines, which no message box holds.
    let maps = root.join("maps.txt");
    let mut section = String::new();
    let translated: Vec<String> = read_to_string(&maps)
        .unwrap()
        .lines()
        .map(|line| {
            if let Some(id) = line.strip_prefix("<!>ID<#>") {
                id.clone_into(&mut section);
            }
            if section == "2" && !line.starts_with("<!>") {
                format!(r"{line}1\#2\#3\#4\#5")
            } else {
                line.to_owned()
            }
        })
        .collect();
    write(&maps, translated.join("\n")).unwrap();

    processor.mode = Mode::Write;
    failure_names(processor, EngineType::RM2K, &source, &root, "Map0002.lmu");
}

#[test]
fn undecodable_map_text_names_its_map() {
    let root = workspace("xp-text");
    let source = root.join("data");
    create_dir_all(&source).unwrap();
    for name in ["MapInfos.rxdata", "Map001.rxdata", "Map002.rxdata"] {
        copy(fixture("RMXP/Data").join(name), source.join(name)).unwrap();
    }
    let mut processor = Processor {
        file_flags: FileFlags::Map,
        ..Default::default()
    };
    processor
        .process(EngineType::XP, &source, root.join("first"), None)
        .unwrap();

    // Corrupt the first byte of the first extracted line, wherever it is stored.
    let extracted = read_to_string(root.join("first/maps.txt")).unwrap();
    let line = extracted
        .lines()
        .filter(|line| !line.starts_with("<!>"))
        .find_map(|line| line.strip_suffix("<#>").filter(|line| !line.contains('\\')))
        .expect("the fixture maps have text");
    let name = ["Map001.rxdata", "Map002.rxdata"]
        .into_iter()
        .find(|name| {
            let path = source.join(name);
            let mut bytes = read(&path).unwrap();
            let Some(at) = bytes.windows(line.len()).position(|window| window == line.as_bytes()) else {
                return false;
            };
            bytes[at] = 0xff;
            write(path, bytes).unwrap();
            true
        })
        .expect("no map holds the line");

    failure_names(processor, EngineType::XP, &source, &root.join("second"), name);
}

/// Runs `processor` expecting an I/O error on `path`.
fn io_failure(mut processor: Processor, source: &Path, translation: &Path, output: &Path, path: &Path) {
    let result = processor.process(EngineType::MVMZ, source, translation, Some(output));

    assert!(
        matches!(&result, Err(Error::Io(failed, _)) if failed == path),
        "expected an I/O error on {}, got {result:?}",
        path.display()
    );
}

#[test]
fn io_failures_name_the_path() {
    let root = workspace("io");
    let source = root.join("data");
    create_dir_all(&source).unwrap();
    for name in ["MapInfos.json", "Map001.json", "Actors.json"] {
        copy(mv_data(name), source.join(name)).unwrap();
    }
    let run = |mode, file_flags| Processor {
        mode,
        file_flags,
        ..Default::default()
    };
    let output = root.join("out");

    // The translation directory is a file.
    let blocked = root.join("blocked");
    write(&blocked, "").unwrap();
    io_failure(
        run(Mode::read(), FileFlags::Actors),
        &source,
        &blocked,
        &output,
        &blocked,
    );

    let text = root.join("text");
    let missing = root.join("missing");
    io_failure(run(Mode::read(), FileFlags::Actors), &missing, &text, &output, &missing);

    // Applying an ignore file that doesn't exist is fine: there is nothing to ignore.
    let mut ignoring = run(Mode::read(), FileFlags::Actors);
    ignoring.flags = BaseFlags::Ignore;
    ignoring.process(EngineType::MVMZ, &source, &text, None).unwrap();
    remove_file(text.join("actors.txt")).unwrap();

    // A translation file that isn't UTF-8 is left as it is.
    let maps = text.join("maps.txt");
    write(&maps, b"<!>ID<#>1\n\xff<#>x").unwrap();
    io_failure(run(APPEND, FileFlags::Map), &source, &text, &output, &maps);
    assert_eq!(read(&maps).unwrap(), b"<!>ID<#>1\n\xff<#>x");

    // A map's output path is a directory.
    let maps_text = root.join("maps-text");
    run(Mode::read(), FileFlags::Map)
        .process(EngineType::MVMZ, &source, &maps_text, None)
        .unwrap();
    let maps = maps_text.join("maps.txt");
    let translated = read_to_string(&maps).unwrap().replace("<#>\n", "<#>T\n");
    write(&maps, translated).unwrap();
    let taken = output.join("data").join("Map001.json");
    create_dir_all(&taken).unwrap();
    io_failure(run(Mode::Write, FileFlags::Map), &source, &maps_text, &output, &taken);
}

/// A temporary file a crashed run left behind is neither overwritten nor in the way.
#[test]
fn a_leftover_temporary_file_is_not_overwritten() {
    let root = workspace("stale-temporary");
    // The names this process could try first.
    let stale: Vec<PathBuf> = (0..256)
        .map(|serial| root.join(format!("actors.txt.{}.{serial}.tmp", std::process::id())))
        .collect();
    for path in &stale {
        write(path, "stale").unwrap();
    }

    Processor {
        file_flags: FileFlags::Actors,
        ..Default::default()
    }
    .process(EngineType::MVMZ, mv_data(""), &root, None)
    .unwrap();

    assert!(read_to_string(root.join("actors.txt")).unwrap().contains("<#>"));
    assert!(stale.iter().all(|path| read_to_string(path).unwrap() == "stale"));
}

/// Folders that happen to be named like data files are not data.
#[test]
fn a_directory_named_like_a_data_file_is_skipped() {
    let root = workspace("directories");
    let source = root.join("data");
    create_dir_all(source.join("Items.json")).unwrap();
    create_dir_all(source.join("Map002.json")).unwrap();
    for name in ["MapInfos.json", "Map001.json", "Actors.json"] {
        copy(mv_data(name), source.join(name)).unwrap();
    }
    Processor {
        file_flags: FileFlags::Map | FileFlags::Actors | FileFlags::Items,
        ..Default::default()
    }
    .process(EngineType::MVMZ, &source, root.join("text"), None)
    .unwrap();
    assert!(root.join("text/actors.txt").exists() && !root.join("text/items.txt").exists());

    let source = root.join("rm2k");
    create_dir_all(source.join("Map0001.lmu")).unwrap();
    for name in ["RPG_RT.ldb", "RPG_RT.lmt", "Map0002.lmu"] {
        copy(fixture("RM2K").join(name), source.join(name)).unwrap();
    }
    Processor {
        file_flags: FileFlags::Map,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    }
    .process(EngineType::RM2K, &source, root.join("rm2k-text"), None)
    .unwrap();
    assert!(
        read_to_string(root.join("rm2k-text/maps.txt"))
            .unwrap()
            .contains("<!>ID<#>2\n")
    );
}

#[test]
fn purge_with_create_ignore_does_not_create_empty_ignore_file() {
    let root = workspace("empty-ignore-on-purge");
    let (source, translation) = (root.join("source"), root.join("translation"));
    create_dir_all(&source).unwrap();
    create_dir_all(&translation).unwrap();

    write(
        source.join("Items.json"),
        r#"[null,{"id":1,"name":"Potion","description":"","note":""}]"#,
    )
    .unwrap();
    write(translation.join("items.txt"), "Potion<#>Поушен\n").unwrap();

    Processor {
        mode: Mode::Purge,
        flags: BaseFlags::CreateIgnore,
        file_flags: FileFlags::Items,
        ..Default::default()
    }
    .process(EngineType::MVMZ, &source, &translation, None)
    .unwrap();

    assert!(
        !translation.join(".rvpacker-ignore").exists(),
        "CreateIgnore must not create an empty .rvpacker-ignore when nothing is purged"
    );
}

#[test]
fn purge_with_create_ignore_rewrites_existing_ignore_when_nothing_new_is_purged() {
    let root = workspace("rewrite-existing-ignore-on-purge");
    let (source, translation) = (root.join("source"), root.join("translation"));
    create_dir_all(&source).unwrap();
    create_dir_all(&translation).unwrap();

    write(
        source.join("Items.json"),
        r#"[null,{"id":1,"name":"Potion","description":"","note":""}]"#,
    )
    .unwrap();
    write(translation.join("items.txt"), "Potion<#>Поушен\n").unwrap();
    write(
        translation.join(".rvpacker-ignore"),
        "<!>Ignore Entry<#>Items: 1\nOldLine\n\n",
    )
    .unwrap();

    Processor {
        mode: Mode::Purge,
        flags: BaseFlags::CreateIgnore,
        file_flags: FileFlags::Items,
        ..Default::default()
    }
    .process(EngineType::MVMZ, &source, &translation, None)
    .unwrap();

    let ignore_text = read_to_string(translation.join(".rvpacker-ignore")).unwrap();
    assert_eq!(ignore_text, "<!>Ignore Entry<#>Items: 1\nOldLine\n");
}

mod threads {
    // `Processor` promises the same output on any number of threads. Maps are loaded in chunks of
    // `current_num_threads()`, so these use more maps than threads and a line shared between maps,
    // which makes the chunk boundaries and the duplicate removal order visible.

    use rvpacker_txt_rs_lib::{EngineType, FileFlags, Mode, Processor};
    use std::{
        fs::{create_dir_all, read_to_string, remove_dir_all, write},
        path::{Path, PathBuf},
    };

    const MAP_COUNT: usize = 9;

    fn scratch(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("threads")
            .join(tag);
        let _ = remove_dir_all(&dir);
        create_dir_all(&dir).unwrap();
        dir
    }

    fn project(root: &Path) -> PathBuf {
        let data = root.join("data");
        create_dir_all(&data).unwrap();

        let mut infos = String::from("[null");

        for id in 1..=MAP_COUNT {
            use std::fmt::Write as _;
            write!(infos, r#",{{"id":{id},"name":"Map {id}","order":{id},"parentId":0}}"#).unwrap();

            // "Shared line." repeats in every map; the other line is unique to it.
            let map = format!(
                r#"{{"displayName":"Name {id}","events":[null,{{"id":1,"name":"EV","x":1,"y":2,"pages":[{{"list":[
    {{"code":401,"parameters":["Shared line."]}},{{"code":401,"parameters":["Only in map {id}."]}},{{"code":0,"parameters":[]}}]}}]}}]}}"#
            );

            write(data.join(format!("Map{id:03}.json")), map).unwrap();
        }

        infos.push(']');
        write(data.join("MapInfos.json"), infos).unwrap();
        data
    }

    fn read_maps(threads: usize, tag: &str) -> String {
        let root = scratch(tag);
        let source = project(&root);
        let translation = root.join("translation");

        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();

        pool.install(|| {
            Processor {
                mode: Mode::Read {
                    append: false,
                    force: true,
                },
                file_flags: FileFlags::Map,
                ..Default::default()
            }
            .process(EngineType::MVMZ, &source, &translation, None)
            .unwrap();
        });

        read_to_string(translation.join("maps.txt")).unwrap()
    }

    #[test]
    fn reading_maps_gives_the_same_output_on_any_thread_count() {
        let single = read_maps(1, "one");

        assert!(single.contains("Only in map 9."));
        assert_eq!(single, read_maps(4, "four"));
        assert_eq!(single, read_maps(MAP_COUNT + 3, "many"));
    }

    /// Reads, then writes back unchanged, the RM2K fixture's maps. Returns `maps.txt` and every written map's bytes.
    fn rm2k_maps(threads: usize, tag: &str) -> (String, Vec<(String, Vec<u8>)>) {
        let root = scratch(tag);
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K");
        let translation = root.join("translation");
        let output = root.join("output");

        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();

        let run = |mode| {
            pool.install(|| {
                Processor {
                    mode,
                    file_flags: FileFlags::Map,
                    map_events: true,
                    read_encoding: Some(encoding_rs::WINDOWS_1252),
                    ..Default::default()
                }
                .process(EngineType::RM2K, &source, &translation, Some(&output))
                .unwrap();
            });
        };

        run(Mode::Read {
            append: false,
            force: true,
        });

        // Untranslated maps are not written back, so every entry gets a translation.
        let maps_file = translation.join("maps.txt");
        let filled: String = read_to_string(&maps_file)
            .unwrap()
            .lines()
            .map(|line| {
                if line.ends_with("<#>") && !line.starts_with("<!>") {
                    format!("{line}translated\n")
                } else {
                    format!("{line}\n")
                }
            })
            .collect();
        std::fs::write(&maps_file, filled).unwrap();

        run(Mode::Write);

        let mut written: Vec<_> = std::fs::read_dir(&output)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                (
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&path).unwrap(),
                )
            })
            .collect();
        written.sort();

        (read_to_string(translation.join("maps.txt")).unwrap(), written)
    }

    #[test]
    fn rm2k_maps_give_the_same_output_on_any_thread_count() {
        let single = rm2k_maps(1, "rm2k-one");

        assert!(!single.1.is_empty());
        assert_eq!(single, rm2k_maps(4, "rm2k-four"));
    }
}

mod properties {
    // Properties of the public byte and text APIs: the save codec round-trips text, and the decoders never panic on input
    // they didn't write.
    use proptest::{collection::vec, prelude::*, sample::select, test_runner::Config as ProptestConfig};
    use rvpacker_txt_rs_lib::{json, save};

    const FILE_NAMES: [&str; 3] = ["Actors.json", "Map001.rvdata2", "Scripts.rxdata"];

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(if cfg!(miri) { 4 } else { 256 }))]

        // Compressing and then decompressing gives back the same text, for any text with at least one character. Empty text
        // is left out, since `load` makes no promise about decoding an empty stream.
        #[test]
        fn save_dump_then_load_restores_any_text(text in "(?s).{1,512}") {
            prop_assert_eq!(save::load(&save::dump(&text)), Some(text));
        }

        // The save decoder rejects what it can't read, and never panics.
        #[test]
        fn save_load_never_panics(input in any::<String>()) {
            let _ = save::load(&input);
        }

        // The game-file reader rejects arbitrary bytes, whichever file they are given as, and never panics.
        #[test]
        fn generate_file_never_panics(mut bytes in vec(any::<u8>(), 0..512), name in select(FILE_NAMES.to_vec())) {
            let mut marshal = vec![4, 8];
            marshal.append(&mut bytes);
            let _ = json::generate_file(&marshal, name, None);
        }

        // The JSON writer rejects arbitrary text, and never panics.
        #[test]
        fn write_file_never_panics(body in "[ -~\\n]{0,256}") {
            let json_shaped = format!("[null,{{\"name\":\"{body}\"}}]");
            let _ = json::write_file(&json_shaped);
        }
    }
}

#[test]
fn innermost_sees_through_file_wrappers() {
    let error = Error::InFile {
        file: "maps.txt".to_owned(),
        source: Box::new(Error::InFile {
            file: "Map001.json".to_owned(),
            source: Box::new(Error::InvalidTranslation(3)),
        }),
    };

    assert!(matches!(error.innermost(), Error::InvalidTranslation(3)));
    assert!(matches!(Error::DuplicateMap(1).innermost(), Error::DuplicateMap(1)));
}

#[test]
fn write_translation_file_on_missing_parent_returns_io() {
    let missing = workspace("missing-parent").join("missing/items.txt");
    let result = rvpacker_txt_rs_lib::processors::write_translation_file(&missing, b"x");
    assert!(matches!(result, Err(Error::Io(..))), "{result:?}");
}

#[test]
fn plain_read_without_force_skips_existing_translation_file() {
    let root = workspace("skip-existing-read");
    let source = root.join("data");
    let translation = root.join("text");
    create_dir_all(&source).unwrap();
    create_dir_all(&translation).unwrap();
    copy(mv_data("Items.json"), source.join("Items.json")).unwrap();
    write(translation.join("items.txt"), "keep me").unwrap();

    let mut processor = Processor {
        mode: Mode::Read {
            append: false,
            force: false,
        },
        file_flags: FileFlags::Items,
        ..Default::default()
    };
    processor
        .process(EngineType::MVMZ, &source, &translation, None)
        .unwrap();
    assert_eq!(read_to_string(translation.join("items.txt")).unwrap(), "keep me");
}

#[test]
fn plugins_relative_single_component_and_dot_paths_resolve_parent_lexically() {
    let root = workspace("plugins-relative-paths");
    for (tag, source, expected_prefix) in [
        ("single", Path::new("data"), Path::new(".")),
        ("dot", Path::new("."), Path::new("./..")),
    ] {
        let translation = root.join(tag);
        let mut processor = Processor {
            mode: Mode::read(),
            file_flags: FileFlags::Scripts,
            ..Default::default()
        };
        let result = processor.process(EngineType::MVMZ, source, &translation, None);
        let expected_path = expected_prefix.join("js").join("plugins.js");
        assert!(
            matches!(result, Err(Error::Io(ref path, _)) if path == &expected_path),
            "expected Io({expected_path:?}), got {result:?}"
        );
    }
}

#[test]
fn write_translation_file_skips_symlink_target() {
    let root = workspace("symlink-skip");
    let target = root.join("real.txt");
    let link = root.join("link.txt");
    write(&target, "original").unwrap();

    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    if let Err(err) = std::os::windows::fs::symlink_file(&target, &link) {
        // Unprivileged Windows without Developer Mode refuses symlink creation (ERROR_PRIVILEGE_NOT_HELD = 1314).
        if err.raw_os_error() == Some(1314) {
            return;
        }
        panic!("symlink_file failed: {err}");
    }

    rvpacker_txt_rs_lib::processors::write_translation_file(&link, b"overwritten").unwrap();
    assert!(link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(read_to_string(&target).unwrap(), "original");
    assert!(
        read_dir(&root)
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().contains(".tmp"))
    );
}

#[test]
fn append_mode_propagates_io_error_when_map_cannot_be_read() {
    let root = workspace("unreadable-map-append");
    let source = root.join("data");
    let translation = root.join("text");
    create_dir_all(&source).unwrap();
    copy(mv_data("MapInfos.json"), source.join("MapInfos.json")).unwrap();
    let map_path = source.join("Map001.json");
    copy(mv_data("Map001.json"), &map_path).unwrap();

    let mut processor = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::Map,
        duplicate_mode: rvpacker_txt_rs_lib::DuplicateMode::Remove,
        ..Default::default()
    };
    processor
        .process(EngineType::MVMZ, &source, &translation, None)
        .unwrap();

    processor.mode = Mode::Read {
        append: true,
        force: false,
    };

    #[cfg(windows)]
    let _lock = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&map_path)
            .unwrap()
    };
    #[cfg(unix)]
    let _restore = {
        use std::os::unix::fs::PermissionsExt;

        struct Restore(PathBuf, std::fs::Permissions);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, self.1.clone());
            }
        }

        let orig = std::fs::metadata(&map_path).unwrap().permissions();
        let mut perms = orig.clone();
        perms.set_mode(0o000);
        std::fs::set_permissions(&map_path, perms).unwrap();
        Restore(map_path.clone(), orig)
    };

    let result = processor.process(EngineType::MVMZ, &source, &translation, None);
    assert!(
        matches!(&result, Err(Error::Io(path, _)) if path == &map_path),
        "expected Io({map_path:?}), got {result:?}"
    );
}

#[test]
fn purge_wraps_malformed_translation_with_filename() {
    let root = workspace("purge-in-translation");
    let source = root.join("src");
    create_dir_all(&source).unwrap();
    let bad = "<!>ID<#>1\n<!>ID<#>1\n";

    let cases = [
        (EngineType::MVMZ, FileFlags::Map, "maps.txt"),
        (EngineType::MVMZ, FileFlags::Actors, "actors.txt"),
        (EngineType::Wolf, FileFlags::Database, "database.txt"),
        (EngineType::RM2K, FileFlags::Database, "terms.txt"),
    ];

    for (engine, file_flags, filename) in cases {
        let translation = root.join(format!("{engine:?}-{filename}"));
        create_dir_all(&translation).unwrap();
        write(translation.join(filename), bad).unwrap();

        let mut processor = Processor {
            mode: Mode::Purge,
            file_flags,
            ..Default::default()
        };
        let err = processor
            .process(engine, &source, &translation, None)
            .expect_err("duplicate section id should fail purge");
        assert!(
            matches!(&err, Error::InFile { file, .. } if file == filename),
            "{engine:?} {filename}: expected InFile({filename}), got {err:?}"
        );
    }
}

#[test]
fn wolf_non_dir_source_skips_cleanly() {
    let root = workspace("wolf-non-dir");
    let single_file = root.join("not_a_dir.bin");
    let tr_dir = root.join("wolf-file-tr");
    write(&single_file, b"").unwrap();
    let mut wolf = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::Map,
        ..Default::default()
    };
    wolf.process(EngineType::Wolf, &single_file, &tr_dir, None).unwrap();
    assert!(!tr_dir.join("maps.txt").exists());
}

fn write_wolf_data_without_project(wolf_data: &Path) {
    use fenriir::rpg::{
        bytes::Bytes,
        database::{Database, Field, Row, Type},
        map::{Event, Map, Page},
    };

    create_dir_all(wolf_data.join("MapData")).unwrap();
    create_dir_all(wolf_data.join("BasicData")).unwrap();
    let map = Map {
        is_utf8: false,
        legacy: false,
        version: 0x64,
        unknown2: 0x65,
        unknown3: Bytes::from(b"none".to_vec()),
        tileset_id: 0,
        width: 1,
        height: 1,
        unknown4: None,
        layers: 3,
        tiles: Bytes::from(vec![0; 12]),
        events: vec![Event {
            id: 1,
            name: Bytes::from(b"EV1".to_vec()),
            x: 0,
            y: 0,
            pages: vec![Page {
                unknown1: 0,
                graphic_name: Bytes::default(),
                graphic_direction: 2,
                graphic_frame: 1,
                graphic_opacity: 255,
                graphic_render_mode: 0,
                conditions: Bytes::from(vec![0; 37]),
                movement: Bytes::from(vec![0; 4]),
                flags: 0,
                route_flags: 0,
                route: Vec::new(),
                commands: vec![fenriir::rpg::command::Command {
                    kind: fenriir::rpg::command::CommandKind::Message,
                    args: Vec::new(),
                    string_args: vec![Bytes::from(b"Hello".to_vec())],
                    indent: 0,
                    move_route: None,
                    terminator: 0,
                    v35_unknown: Bytes::default(),
                }],
                features: 0,
                shadow_graphic_num: 0,
                collision_width: 1,
                collision_height: 1,
                page_transfer: None,
            }],
        }],
    };
    write(wolf_data.join("MapData/001.mps"), map.dump()).unwrap();
    let db = Database {
        is_utf8: false,
        version: 0xC4,
        types: vec![Type {
            name: Bytes::from(b"items".to_vec()),
            description: Bytes::default(),
            fields: vec![Field {
                name: Bytes::from(b"label".to_vec()),
                kind: 1,
                unknown1: Bytes::default(),
                string_args: Vec::new(),
                args: Vec::new(),
                default_value: 0,
                index_info: 0x07D0,
            }],
            rows: vec![Row {
                name: Bytes::from(b"r".to_vec()),
                int_values: Vec::new(),
                string_values: vec![Bytes::from(b"Item".to_vec())],
            }],
            trailing_row_names: Vec::new(),
            extra_index_info: Vec::new(),
            field_type_list_size: 100,
            unknown1: 0,
            unknown2: None,
            fields_size: 1,
        }],
    };
    // Write .dat without .project: WolfDatabase should skip cleanly.
    write(wolf_data.join("BasicData/DataBase.dat"), db.dump_dat(false)).unwrap();
}

#[test]
fn wolf_missing_project_skips_database_and_caches_maps() {
    let root = workspace("wolf-missing-proj-cache");
    let wolf_data = root.join("wolf-data");
    write_wolf_data_without_project(&wolf_data);
    let wolf_tr = root.join("wolf-tr");
    let mut wolf = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::Map | FileFlags::Database,
        ..Default::default()
    };
    wolf.process(EngineType::Wolf, &wolf_data, &wolf_tr, None).unwrap();
    let maps_txt = wolf_tr.join("maps.txt");
    assert!(maps_txt.is_file());
    assert!(!wolf_tr.join("database.txt").exists());

    // Re-read unchanged with a sentinel in maps.txt: hash cache must skip rewriting.
    let sentinel = format!("{}\n<!>SENTINEL\n", read_to_string(&maps_txt).unwrap());
    write(&maps_txt, &sentinel).unwrap();
    wolf.mode = Mode::Read {
        append: true,
        force: false,
    };
    wolf.process(EngineType::Wolf, &wolf_data, &wolf_tr, None).unwrap();
    assert_eq!(read_to_string(&maps_txt).unwrap(), sentinel);
    assert!(!wolf_tr.join("database.txt").exists());
}

#[test]
fn rm2k3_empty_battle_commands_skips_battlecommands_txt() {
    let root = workspace("rm2k3-empty-battlecommands");
    let rm2k3_dir = root.join("rm2k3");
    create_dir_all(&rm2k3_dir).unwrap();
    let ldb_bytes = read(fixture("RM2K/RPG_RT.ldb")).unwrap();
    let mut rm2k_db = rm2k::file::load_database(&ldb_bytes).unwrap();
    rm2k_db.value.system.ldb_id = 2003;
    rm2k_db.value.battlecommands.commands.0.clear();
    let bytes = rm2k::file::to_vec(|out| {
        rm2k::file::save_database(
            &rm2k_db.value,
            out,
            Engine::R2K3,
            rm2k::SaveOpt::default(),
            rm2k_db.header,
        )
    });
    write(rm2k3_dir.join("RPG_RT.ldb"), bytes).unwrap();
    let rm2k3_tr = root.join("rm2k3-tr");
    let mut rm2k_proc = Processor {
        mode: Mode::read(),
        file_flags: FileFlags::Database,
        read_encoding: Some(encoding_rs::WINDOWS_1252),
        ..Default::default()
    };
    rm2k_proc
        .process(EngineType::RM2K, &rm2k3_dir, &rm2k3_tr, None)
        .unwrap();
    assert!(rm2k3_tr.join("terms.txt").is_file());
    assert!(!rm2k3_tr.join("battlecommands.txt").exists());
}
