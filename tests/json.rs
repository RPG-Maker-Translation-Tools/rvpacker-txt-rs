use rvpacker_txt_rs_lib::{
    EngineType, Error,
    json::{generate, generate_file, write},
};
use std::{
    fs::{create_dir_all, read, read_dir, read_to_string, remove_dir_all, write as write_file_to},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
struct Fixture {
    dir: &'static str,
    engine: EngineType,
}

impl Fixture {
    fn source(self) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join(self.dir)
            .join("Data")
    }
}

fn workspace(tag: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/json").join(tag);

    let _ = remove_dir_all(&path);
    create_dir_all(&path).expect("could not create the workspace");
    path
}

/// The same document with every `__id` dropped.
///
/// `__id` is the object's position in the Marshal link table, which shifts when
/// the file is re-encoded - the dumper tags strings with their encoding, and
/// that changes how many objects the table holds. It says nothing about the
/// data, so comparisons ignore it.
fn without_ids(json: &str) -> serde_json::Value {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(object) => {
                object.remove("__id");

                for (_, value) in object.iter_mut() {
                    strip(value);
                }
            }
            serde_json::Value::Array(array) => {
                for value in array {
                    strip(value);
                }
            }
            _ => {}
        }
    }

    let mut value: serde_json::Value = serde_json::from_str(json).expect("not valid JSON");
    strip(&mut value);
    value
}

/// The files in a directory, by name, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = read_dir(dir)
        .expect("no directory")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();

    names.sort();
    names
}

mod scenarios {
    use super::*;

    /// Every data file becomes a JSON document, and `Scripts` becomes Ruby.
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    pub fn generate_covers_the_project(fixture: Fixture, tag: &str) {
        let workspace = workspace(tag);
        let json = workspace.join("json");

        generate(fixture.source().as_path(), json.as_path(), true, None).expect("generate failed");

        let extension = fixture.engine.extension();
        let expected: Vec<String> = names(&fixture.source())
            .into_iter()
            .map(|name| {
                let stem = name.trim_end_matches(extension).trim_end_matches('.');

                if stem == "Scripts" {
                    format!("{stem}.rb")
                } else {
                    format!("{stem}.json")
                }
            })
            .collect();

        assert_eq!(names(&json), expected);

        for name in expected {
            let content = read_to_string(json.join(&name)).unwrap();
            assert!(!content.is_empty(), "{name} is empty");

            if name.ends_with(".json") {
                serde_json::from_str::<serde_json::Value>(&content)
                    .unwrap_or_else(|e| panic!("{name} is not valid JSON: {e}"));
            } else {
                assert!(content.starts_with("<!>SCRIPT<#>"), "{name} has no script header");
            }
        }
    }

    /// Writing the JSON back reproduces the data it came from.
    ///
    /// The comparison is at the data level, not byte for byte: the dumper
    /// always tags a string with its encoding, while RGSS1 and RGSS2 - Ruby
    /// 1.8 - wrote them plain, so a faithful reload of an XP or VX file does
    /// not reproduce the original bytes. Regenerating the JSON is what says
    /// whether anything was actually lost.
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    pub fn round_trip_is_lossless(fixture: Fixture, tag: &str) {
        let workspace = workspace(tag);
        let json = workspace.join("json");
        let output = workspace.join("output");
        let json_again = workspace.join("json-again");

        generate(fixture.source().as_path(), json.as_path(), true, None).expect("generate failed");
        write(json.as_path(), output.as_path(), fixture.engine, None).expect("write failed");

        assert_eq!(names(&output), names(&fixture.source()));

        generate(output.as_path(), json_again.as_path(), true, None).expect("the written files could not be read back");

        assert_eq!(names(&json_again), names(&json));

        for name in names(&json) {
            let before = read_to_string(json.join(&name)).unwrap();
            let after = read_to_string(json_again.join(&name)).unwrap();

            if name.ends_with(".rb") {
                assert!(before.contains("class "), "{name} carries no Ruby source");
                assert_eq!(after, before, "{name} changed across a round trip");
            } else {
                assert!(
                    without_ids(&before) == without_ids(&after),
                    "{name} lost data across a JSON round trip"
                );
            }
        }
    }

    /// Without `force`, an existing JSON file is left alone.
    pub fn generate_does_not_clobber(fixture: Fixture, tag: &str) {
        let workspace = workspace(tag);
        let json = workspace.join("json");

        generate(fixture.source().as_path(), json.as_path(), true, None).expect("generate failed");

        let subject = json.join("Actors.json");
        write_file_to(&subject, "edited by hand").unwrap();

        // The script file is `Scripts.rb`, so an edited one has to survive too.
        let script = json.join("Scripts.rb");
        assert!(script.exists(), "Scripts.rb was not generated");
        write_file_to(&script, "edited by hand").unwrap();

        generate(fixture.source().as_path(), json.as_path(), false, None).expect("generate failed");
        assert_eq!(read_to_string(&subject).unwrap(), "edited by hand");
        assert_eq!(read_to_string(&script).unwrap(), "edited by hand");

        generate(fixture.source().as_path(), json.as_path(), true, None).expect("generate failed");
        assert_ne!(read_to_string(&subject).unwrap(), "edited by hand");
        assert_ne!(read_to_string(&script).unwrap(), "edited by hand");
    }
}

macro_rules! engines {
    ($($name:ident => ($dir:literal, $engine:expr)),* $(,)?) => {
        $(
            mod $name {
                use super::*;

                const FIXTURE: Fixture = Fixture {
                    dir: $dir,
                    engine: $engine,
                };

                #[test]
                fn generate_covers_the_project() {
                    scenarios::generate_covers_the_project(
                        FIXTURE,
                        concat!($dir, "-generate"),
                    );
                }

                #[test]
                fn round_trip_is_lossless() {
                    scenarios::round_trip_is_lossless(
                        FIXTURE,
                        concat!($dir, "-round-trip"),
                    );
                }
            }
        )*
    };
}

engines! {
    vxace => ("RMVXACE", EngineType::VXAce),
    vx => ("RMVX", EngineType::VX),
    xp => ("RMXP", EngineType::XP),
}

#[test]
fn vxace_generate_does_not_clobber() {
    scenarios::generate_does_not_clobber(
        Fixture {
            dir: "RMVXACE",
            engine: EngineType::VXAce,
        },
        "RMVXACE-force",
    );
}

#[test]
fn stray_files_in_the_data_folder_are_skipped() {
    let workspace = workspace("stray-files");
    let source = workspace.join("source");
    let output = workspace.join("output");
    create_dir_all(&source).unwrap();

    // Neither is Marshal, and neither has a data file's extension, so neither may stop the conversion.
    create_dir_all(source.join("Actors.rxdata")).unwrap();
    write_file_to(source.join("desktop.ini"), "[.ShellClassInfo]").unwrap();
    write_file_to(source.join("Actors.rxdata.bak"), "not marshal").unwrap();

    generate(&source, &output, false, None).expect("a stray file stopped the conversion");
    assert_eq!(read_dir(&output).unwrap().count(), 0);
}

#[test]
fn write_refuses_what_it_cannot_write() {
    let nowhere = Path::new("nowhere");

    assert!(matches!(
        write(nowhere, nowhere, EngineType::RM2K, None),
        Err(Error::UnsupportedEngine(_))
    ));
    let output = workspace("write-refuses-mvmz").join("out");
    assert!(matches!(
        write(nowhere, &output, EngineType::MVMZ, None),
        Err(Error::UnsupportedEngine(_))
    ));
    assert!(!output.exists());
    let wolf_output = workspace("write-refuses-wolf").join("out");
    assert!(matches!(
        write(nowhere, &wolf_output, EngineType::Wolf, None),
        Err(Error::UnsupportedEngine("Wolf RPG"))
    ));
    assert!(!wolf_output.exists());
    let missing_gen_output = workspace("generate-missing-source").join("out");
    assert!(matches!(
        generate(nowhere, &missing_gen_output, false, None),
        Err(Error::Io(_, _))
    ));
    assert!(!missing_gen_output.exists());
    let missing_write_output = workspace("write-missing-source").join("out");
    assert!(matches!(
        write(nowhere, &missing_write_output, EngineType::XP, None),
        Err(Error::Io(_, _))
    ));
    assert!(!missing_write_output.exists());
    assert!(matches!(
        write(nowhere, nowhere, EngineType::XP, Some(encoding_rs::UTF_16LE)),
        Err(Error::UnsupportedWriteEncoding { .. })
    ));
}

/// Scripts in a legacy codepage convert to Ruby and back when told the codepage, and fail without it.
#[test]
fn scripts_follow_the_given_encodings() {
    let workspace = workspace("script-encodings");
    let ruby = workspace.join("ruby");
    let output = workspace.join("output");
    create_dir_all(&ruby).unwrap();

    write_file_to(ruby.join("Scripts.rb"), "<!>SCRIPT<#>1<#>Main\nputs '勇者'\n").unwrap();
    write(&ruby, &output, EngineType::XP, Some(encoding_rs::SHIFT_JIS)).expect("write failed");

    let scripts = read(output.join("Scripts.rxdata")).unwrap();

    assert!(matches!(
        generate_file(&scripts, "Scripts.rxdata", None),
        Err(Error::InvalidText { .. })
    ));
    assert!(
        generate_file(&scripts, "Scripts.rxdata", Some(encoding_rs::SHIFT_JIS))
            .unwrap()
            .contains("勇者")
    );

    // Not representable in the codepage (Shift_JIS has Cyrillic, but no emoji): a hard error, not a replacement character.
    write_file_to(ruby.join("Scripts.rb"), "<!>SCRIPT<#>1<#>Main\nputs '😀'\n").unwrap();
    assert!(matches!(
        write(&ruby, &output, EngineType::XP, Some(encoding_rs::SHIFT_JIS)),
        Err(Error::UnmappableText { .. })
    ));
}

#[test]
fn rm2k_database_file_round_trips_and_rejects_invalid_json() {
    use rvpacker_txt_rs_lib::json::{generate_rm2k_database_file, write_rm2k_database_file};

    let original = read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K/RPG_RT.ldb")).unwrap();
    let json = generate_rm2k_database_file(&original).unwrap();

    let rebuilt = write_rm2k_database_file(&json).unwrap();
    assert_eq!(generate_rm2k_database_file(&rebuilt).unwrap(), json);

    let rebuilt_bom = write_rm2k_database_file(&format!("\u{feff}{json}")).unwrap();
    assert_eq!(generate_rm2k_database_file(&rebuilt_bom).unwrap(), json);

    assert!(matches!(
        write_rm2k_database_file("{not json"),
        Err(Error::JsonParse(_))
    ));
}

#[test]
fn empty_scripts_file_round_trips_and_headerless_nonempty_is_rejected() {
    let workspace = workspace("empty-scripts");
    let (ruby, output) = (workspace.join("ruby"), workspace.join("output"));
    create_dir_all(&ruby).unwrap();

    write_file_to(ruby.join("Scripts.rb"), "").unwrap();
    write(&ruby, &output, EngineType::XP, None).unwrap();
    let back = generate_file(&read(output.join("Scripts.rxdata")).unwrap(), "Scripts.rxdata", None).unwrap();
    assert_eq!(back, "");

    write_file_to(ruby.join("Scripts.rb"), "puts 1\n").unwrap();
    assert!(matches!(
        write(&ruby, &output, EngineType::XP, None),
        Err(Error::InFile { file, source }) if file == "Scripts.rb" && matches!(*source, Error::InvalidScripts(_))
    ));
}

#[test]
fn scripts_rb_with_crlf_strips_delimiter_cr_on_write() {
    let workspace = workspace("scripts-crlf");
    let (ruby, output) = (workspace.join("ruby"), workspace.join("output"));
    create_dir_all(&ruby).unwrap();

    write_file_to(
        ruby.join("Scripts.rb"),
        "<!>SCRIPT<#>1<#>One\r\nputs 1\r\n<!>SCRIPT<#>2<#>Two\r\nputs 2\r\n",
    )
    .unwrap();
    write(&ruby, &output, EngineType::XP, None).unwrap();

    let back = generate_file(&read(output.join("Scripts.rxdata")).unwrap(), "Scripts.rxdata", None).unwrap();
    assert!(!back.contains('\r'), "{back:?}");
    assert_eq!(back, "<!>SCRIPT<#>1<#>One\nputs 1\n<!>SCRIPT<#>2<#>Two\nputs 2\n");
}

mod bom {
    // A JSON file with a byte order mark, as MZ writes them, is read, and written back with it.

    use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};

    const MAP_BODY: &str = r#"{"displayName":"Town","events":[null,
    {"id":1,"name":"EV001","x":5,"y":7,"pages":[
    {"list":[{"code":101,"parameters":["",0,0,2]},
    {"code":401,"parameters":["Hello there."]},
    {"code":0,"parameters":[]}]}]}]}"#;

    const MAPINFOS_BODY: &str = r#"[null,{"id":1,"name":"Town","order":1,"parentId":0}]"#;

    #[test]
    fn the_byte_order_mark_survives_a_write() {
        let map = format!("\u{feff}{MAP_BODY}");
        let mapinfos = format!("\u{feff}{MAPINFOS_BODY}");

        let mut reader = Base::new(Mode::read(), EngineType::MVMZ);
        reader.begin_maps(mapinfos.as_bytes(), None).unwrap();
        reader.process_map("Map001.json", map.as_bytes()).unwrap();
        let text = String::from_utf8(reader.finish_maps().as_ref().to_vec()).unwrap();

        assert!(text.contains("Hello there.<#>"), "{text}");

        let translated = text.replace("Hello there.<#>", "Hello there.<#>Hi there.");
        let mut writer = Base::new(Mode::Write, EngineType::MVMZ);
        writer.begin_maps(mapinfos.as_bytes(), Some(&translated)).unwrap();

        let data = writer.process_map("Map001.json", map.as_bytes()).unwrap().unwrap();
        let written = String::from_utf8(data.as_ref().to_vec()).unwrap();

        assert!(written.starts_with('\u{feff}'));
        assert_eq!(written, map.replace("Hello there.", "Hi there."));
    }
}

mod dirs {
    // The edges of `json`'s directory walkers and per-file entry points that the engine round trips don't reach:
    // saves, malformed script headers, RM2K overwrite rules and RM2K projects with no database JSON.

    use super::workspace;
    use rvpacker_txt_rs_lib::{
        EngineType, Error,
        json::{generate, generate_file, generate_rm2k, generate_rm2k_save_file, write, write_file, write_rm2k},
    };
    use std::{
        fs::{copy, create_dir_all, read, read_to_string, write as write_to},
        path::{Path, PathBuf},
    };

    fn rm2k_source() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RM2K")
    }

    /// A save is several `Marshal.dump` streams in one file: they all survive, and the JSON is an array of them.
    #[test]
    fn a_save_file_with_several_streams_round_trips() {
        // Two different streams, so a lost, repeated or reordered one changes the result.
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RMVXACE/Data");
        let save = [
            read(data.join("Actors.rvdata2")).unwrap(),
            read(data.join("Items.rvdata2")).unwrap(),
        ]
        .concat();

        let json = generate_file(&save, "Save01.rvdata2", None).expect("generate_file failed");
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.as_array().map(Vec::len), Some(2), "one JSON document per stream");

        let dat_json = generate_file(&save, "Save01.dat", None).expect("generate_file on Save01.dat failed");
        let dat_parsed: serde_json::Value = serde_json::from_str(&dat_json).unwrap();
        assert_eq!(
            dat_parsed.as_array().map(Vec::len),
            Some(2),
            "Save01.dat should also yield two JSON documents"
        );

        let written = write_file(&json).expect("write_file failed");
        assert_eq!(
            generate_file(&written, "Save01.rvdata2", None).unwrap(),
            json,
            "a stream was lost or changed across the round trip"
        );
    }

    #[test]
    fn an_rm2k_save_becomes_json_and_garbage_is_rejected() {
        let json: serde_json::Value =
            serde_json::from_str(&generate_rm2k_save_file(b"\x0bLcfSaveData").unwrap()).unwrap();
        assert!(json["title"].is_object(), "the save's title block is missing");
        assert!(matches!(
            generate_rm2k_save_file(b"not a save"),
            Err(Error::Rm2kLoad(_))
        ));
    }

    #[test]
    fn a_script_header_with_a_non_integer_magic_number_is_rejected() {
        let workspace = workspace("magic-number");
        let (ruby, output) = (workspace.join("ruby"), workspace.join("output"));
        create_dir_all(&ruby).unwrap();

        write_to(ruby.join("Scripts.rb"), "<!>SCRIPT<#>one<#>Main\nputs 1\n").unwrap();

        assert!(matches!(
            write(&ruby, &output, EngineType::XP, None),
            Err(Error::InFile { file, source }) if file == "Scripts.rb" && matches!(*source, Error::InvalidScripts(_))
        ));
    }

    /// The last script keeps its entry even when its body is empty.
    #[test]
    fn an_empty_last_script_keeps_its_entry() {
        let workspace = workspace("empty-last-script");
        let (ruby, output) = (workspace.join("ruby"), workspace.join("output"));
        create_dir_all(&ruby).unwrap();

        write_to(
            ruby.join("Scripts.rb"),
            "<!>SCRIPT<#>1<#>First\nputs 1\n<!>SCRIPT<#>2<#>Last\n",
        )
        .unwrap();
        write(&ruby, &output, EngineType::XP, None).expect("write failed");

        let back = generate_file(&read(output.join("Scripts.rxdata")).unwrap(), "Scripts.rxdata", None).unwrap();

        assert_eq!(back.matches("<!>SCRIPT<#>").count(), 2);
        assert!(back.contains("<#>Last\n"));
    }

    #[test]
    fn generate_and_write_match_uppercase_extensions() {
        let workspace = workspace("uppercase-ext");
        let (data, json, out) = (workspace.join("data"), workspace.join("json"), workspace.join("out"));
        create_dir_all(&data).unwrap();

        let source_actors = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/RMVXACE/Data/Actors.rvdata2");
        copy(&source_actors, data.join("Actors.RVDATA2")).unwrap();

        generate(&data, &json, false, None).expect("generate failed");
        let json_path = json.join("Actors.json");
        assert!(json_path.exists(), "uppercase extension was skipped");
        std::fs::rename(&json_path, json.join("Actors.JSON")).unwrap();

        write(&json, &out, EngineType::VXAce, None).expect("write failed");
        assert!(out.join("Actors.rvdata2").exists(), "uppercase .JSON was skipped");
    }

    /// An RM2K project reduced to the files the test needs.
    fn rm2k_project(dir: &Path, with_database: bool) -> PathBuf {
        let source = dir.join("source");
        create_dir_all(&source).unwrap();

        for name in ["RPG_RT.lmt", "Map0001.lmu"]
            .into_iter()
            .chain(with_database.then_some("RPG_RT.ldb"))
        {
            copy(rm2k_source().join(name), source.join(name)).unwrap();
        }

        source
    }

    /// Without `force` an existing RM2K JSON file is left alone; with it, it is regenerated.
    #[test]
    fn generate_rm2k_overwrites_only_when_forced() {
        let workspace = workspace("rm2k-force");
        let source = rm2k_project(&workspace, true);
        let json = workspace.join("json");

        generate_rm2k(&source, &json, false).expect("generate failed");

        for name in ["RPG_RT.ldb.json", "RPG_RT.lmt.json", "Map0001.lmu.json"] {
            let path = json.join(name);
            write_to(&path, "edited by hand").unwrap();
        }

        generate_rm2k(&source, &json, false).expect("generate failed");
        for name in ["RPG_RT.ldb.json", "RPG_RT.lmt.json", "Map0001.lmu.json"] {
            assert_eq!(
                read_to_string(json.join(name)).unwrap(),
                "edited by hand",
                "{name} was overwritten"
            );
        }

        generate_rm2k(&source, &json, true).expect("generate failed");
        for name in ["RPG_RT.ldb.json", "RPG_RT.lmt.json", "Map0001.lmu.json"] {
            assert_ne!(
                read_to_string(json.join(name)).unwrap(),
                "edited by hand",
                "{name} was not regenerated"
            );
        }
    }

    /// With no `RPG_RT.ldb.json` the tree map and maps are still written, and no database is invented.
    #[test]
    fn write_rm2k_without_a_database_json_still_writes_maps() {
        let workspace = workspace("rm2k-no-ldb");
        let source = rm2k_project(&workspace, false);
        let (json, output) = (workspace.join("json"), workspace.join("output"));

        generate_rm2k(&source, &json, false).expect("generate failed");
        assert!(!json.join("RPG_RT.ldb.json").exists());

        write_rm2k(&json, &output).expect("write failed");

        assert!(output.join("RPG_RT.lmt").exists());
        assert!(output.join("Map0001.lmu").exists());
        assert!(!output.join("RPG_RT.ldb").exists());
    }

    #[test]
    fn rm2k_batch_accepts_uppercase_map_names() {
        let root = workspace("engine-and-map-names");
        let data = root.join("data");
        create_dir_all(&data).unwrap();
        let output = root.join("converted");

        copy(rm2k_source().join("Map0001.lmu"), data.join("MAP0001.LMU")).unwrap();
        generate_rm2k(&data, &output, false).unwrap();
        assert!(output.join("Map0001.lmu.json").is_file());
        let built = root.join("rebuilt");
        write_rm2k(&output, &built).unwrap();
        assert!(built.join("Map0001.lmu").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn differently_cased_rm2k_map_aliases_fail_before_conversion() {
        let root = workspace("duplicate-rm2k-map-aliases");
        write_to(root.join("MAP0001.LMU"), b"should not be read").unwrap();
        write_to(root.join("Map0001.lmu"), b"should not be read").unwrap();

        let output = root.join("converted");
        assert!(matches!(
            generate_rm2k(&root, &output, true),
            Err(Error::DuplicateMap(1))
        ));
        assert!(!output.exists());
    }

    #[test]
    fn rm2k_json_names_a_broken_database_and_skips_other_files() {
        let workspace = workspace("broken-ldb-json");
        let (source, output) = (workspace.join("json"), workspace.join("out"));
        create_dir_all(&source).unwrap();
        write_to(source.join("RPG_RT.ldb.json"), "{").unwrap();

        assert!(matches!(
            write_rm2k(&source, &output),
            Err(Error::InFile { file, .. }) if file == "RPG_RT.ldb.json"
        ));

        // Without the database, a note and a map left in binary form are neither read nor written.
        std::fs::remove_file(source.join("RPG_RT.ldb.json")).unwrap();
        write_to(source.join("notes.txt"), "not JSON").unwrap();
        copy(rm2k_source().join("Map0001.lmu"), source.join("Map0001.lmu")).unwrap();
        write_rm2k(&source, &output).unwrap();

        assert!(!output.join("Map0001.lmu").exists());
    }

    #[test]
    fn json_batch_walkers_skip_matching_subdirectories() {
        let root = workspace("skip-matching-subdirs");
        let (json_dir, bin_out) = (root.join("json"), root.join("bin_out"));
        create_dir_all(json_dir.join("Items.rvdata2.json")).unwrap();
        create_dir_all(json_dir.join("Scripts.rb")).unwrap();
        write(&json_dir, &bin_out, EngineType::VXAce, None).unwrap();
        assert!(!bin_out.join("Items.rvdata2").exists());
        assert!(!bin_out.join("Scripts.rvdata2").exists());

        let (rm2k_bin, rm2k_json_out) = (root.join("rm2k_bin"), root.join("rm2k_json_out"));
        create_dir_all(rm2k_bin.join("Map0001.lmu")).unwrap();
        generate_rm2k(&rm2k_bin, &rm2k_json_out, false).unwrap();
        assert!(!rm2k_json_out.join("Map0001.lmu.json").exists());

        let (rm2k_json_dirs, rm2k_bin_out) = (root.join("rm2k_json_dirs"), root.join("rm2k_bin_out"));
        create_dir_all(rm2k_json_dirs.join("Map0001.lmu.json")).unwrap();
        write_rm2k(&rm2k_json_dirs, &rm2k_bin_out).unwrap();
        assert!(!rm2k_bin_out.join("Map0001.lmu").exists());
    }

    #[test]
    fn write_skips_other_files() {
        let root = workspace("write-skip");
        let out_dir = root.join("out");

        let mixed = root.join("mixed");
        create_dir_all(&mixed).unwrap();
        write_to(mixed.join("notes.txt"), "not json").unwrap();
        write(&mixed, &out_dir, EngineType::VXAce, None).expect("write failed");
        assert!(!out_dir.join("notes.rvdata2").exists());
    }

    #[test]
    fn write_rm2k_skips_database_directory() {
        let dir = workspace("rm2k-dir");
        let out_dir = dir.join("out-dir");

        // Subdirectory named `RPG_RT.ldb.json` is skipped instead of failing with I/O error.
        let fake = dir.join("fake");
        create_dir_all(fake.join("RPG_RT.ldb.json")).unwrap();
        write_rm2k(&fake, &out_dir).expect("subdirectory must be skipped");
        assert!(!out_dir.join("RPG_RT.ldb").exists());
    }

    #[test]
    fn write_rm2k_matches_lowercase_names() {
        let dir = workspace("rm2k-lower");
        let source = rm2k_project(&dir, true);
        let json = dir.join("json");
        let out_lower = dir.join("out-lower");

        // Lowercase JSON names are discovered by `write_rm2k`.
        generate_rm2k(&source, &json, false).unwrap();
        let lower = dir.join("lower");
        create_dir_all(&lower).unwrap();
        copy(json.join("RPG_RT.ldb.json"), lower.join("rpg_rt.ldb.json")).unwrap();
        copy(json.join("RPG_RT.lmt.json"), lower.join("rpg_rt.lmt.json")).unwrap();
        write_rm2k(&lower, &out_lower).unwrap();
        assert!(out_lower.join("RPG_RT.ldb").is_file());
        assert!(out_lower.join("RPG_RT.lmt").is_file());
    }
}

#[test]
fn deeply_nested_data_survives_a_json_round_trip() {
    // 255 nested arrays, the most `marshal-rs` loads.
    let mut stream = vec![4, 8];
    stream.extend(b"[\x06".repeat(255));
    stream.push(b'0');

    // A save holds several streams, and is parsed by its own branch.
    for (name, data) in [("Actors.rxdata", stream.clone()), ("Save01.rvdata2", stream.repeat(2))] {
        let json = generate_file(&data, name, None).unwrap();
        assert_eq!(rvpacker_txt_rs_lib::json::write_file(&json).unwrap(), data, "{name}");
    }
}

#[test]
fn write_scripts_rejects_text_before_header_and_malformed_headers() {
    for (tag, contents) in [
        ("stray-text", "stray text\n"),
        ("no-sep", "<!>SCRIPT 1 Main\nputs 1\n"),
        ("missing-name", "<!>SCRIPT<#>not_a_number\nputs 1\n"),
    ] {
        let root = workspace(&format!("bad-scripts-{tag}"));
        let input = root.join("json");
        let output = root.join("data");
        create_dir_all(&input).unwrap();
        write_file_to(input.join("Scripts.rb"), contents).unwrap();
        let err = write(&input, &output, EngineType::XP, None).unwrap_err();
        assert!(matches!(err.innermost(), Error::InvalidScripts(_)), "{tag}: {err:?}");
    }
}

#[test]
fn write_rm2k_error_reports_actual_input_filename() {
    let root = workspace("rm2k-error-filename");
    let input = root.join("json");
    let output = root.join("data");
    create_dir_all(&input).unwrap();
    write_file_to(input.join("MAP0001.LMU.json"), "{invalid json").unwrap();
    let err = rvpacker_txt_rs_lib::json::write_rm2k(&input, &output).unwrap_err();
    assert!(
        matches!(err, Error::InFile { ref file, .. } if file == "MAP0001.LMU.json"),
        "{err:?}"
    );
}

#[test]
fn generate_file_matches_scripts_and_save_by_basename() {
    use rvpacker_txt_rs_lib::{core::Base, types::Scripts};

    let scripts = Scripts::new(vec![1], vec!["puts 'hi'\n".to_owned()], vec!["Main".to_owned()]);
    let bytes = marshal_rs::dump(&Base::encode_scripts(&scripts));
    let ruby = generate_file(&bytes, "Data/Scripts.rvdata2", None).unwrap();
    assert!(ruby.starts_with("<!>SCRIPT<#>1<#>Main\n"), "{ruby:?}");

    let mut save_stream = vec![4, 8];
    save_stream.extend(b"[\x060");
    let double_save = save_stream.repeat(2);
    let save_json = generate_file(&double_save, "Saves/Save01.rvdata2", None).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&save_json).unwrap();
    assert_eq!(parsed.as_array().map(Vec::len), Some(2));
}

#[test]
fn scripts_round_trip_preserves_trailing_lone_cr() {
    use rvpacker_txt_rs_lib::{core::Base, types::Scripts};

    let scripts = Scripts::new(vec![1], vec!["puts 1\r".to_owned()], vec!["Main".to_owned()]);
    let raw = marshal_rs::dump(&Base::encode_scripts(&scripts));
    let generated = generate_file(&raw, "Scripts.rvdata2", None).unwrap();

    let dir = workspace("script-trailing-cr");
    let (in_dir, out_dir) = (dir.join("in"), dir.join("out"));
    create_dir_all(&in_dir).unwrap();
    write_file_to(in_dir.join("Scripts.rb"), &generated).unwrap();

    write(&in_dir, &out_dir, EngineType::VXAce, None).unwrap();
    let rewritten = read(out_dir.join("Scripts.rvdata2")).unwrap();
    let arena = marshal_rs::load(&rewritten).unwrap().into_owned();
    let decoded = Base::decode_scripts(&arena, arena.root(), None).unwrap();
    assert_eq!(decoded.contents[0], "puts 1\r");
}

#[test]
fn write_file_for_round_trips_save_arena_array_across_engines() {
    use rvpacker_txt_rs_lib::json::write_file_for;

    let mut save_stream = vec![4, 8];
    save_stream.extend(b"[\x06i\x07");
    let double_save = save_stream.repeat(2);
    let save_json = generate_file(&double_save, "Saves/Save01.rvdata2", None).unwrap();

    for engine in [EngineType::XP, EngineType::VX, EngineType::VXAce] {
        let round_tripped = write_file_for(&save_json, engine).unwrap();
        let first_len = marshal_rs::dump(&marshal_rs::load(&save_stream).unwrap().into_owned()).len();
        let (first, rest) = round_tripped.split_at(first_len);
        let first_arena = marshal_rs::load(first).unwrap();
        let rest_arena = marshal_rs::load(rest).unwrap();
        assert_eq!(marshal_rs::ValueRef::root(&first_arena).len(), 1, "{engine:?}");
        assert_eq!(marshal_rs::ValueRef::root(&rest_arena).len(), 1, "{engine:?}");
    }
}

#[cfg(unix)]
#[test]
fn rm2k_duplicate_map_id_is_rejected() {
    let root = workspace("rm2k-dup-map");
    let dir = root.join("game");
    create_dir_all(&dir).unwrap();
    write_file_to(dir.join("Map0001.lmu"), b"").unwrap();
    write_file_to(dir.join("map0001.lmu"), b"").unwrap();

    let err = rvpacker_txt_rs_lib::json::generate_rm2k(&dir, root.join("json"), true).unwrap_err();
    assert!(matches!(err, Error::DuplicateMap(1)), "{err:?}");
}
