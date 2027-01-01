use super::*;

/// Test-only entry with its content in memory, for archives the real packer would not write.
#[derive(Clone)]
pub struct MemEntry {
    pub(crate) path: Vec<u8>,
    pub(crate) data: Vec<u8>,
}

impl EntrySource for MemEntry {
    fn path(&self) -> &[u8] {
        &self.path
    }

    fn size(&self) -> usize {
        self.data.len()
    }

    fn open(&self) -> std::io::Result<impl rpgmad_lib::io::Read> {
        Ok(self.data.as_slice())
    }
}

/// Writes an archive at `path` holding `entries` (raw name bytes, content), without any name checks.
pub fn write_test_archive(path: &Path, entries: &[(&[u8], &[u8])], engine: Engine) {
    let files: Vec<MemEntry> = entries
        .iter()
        .map(|&(name, data)| MemEntry {
            path: name.to_vec(),
            data: data.to_vec(),
        })
        .collect();
    let mut writer = BufWriter::new(File::create(path).unwrap());
    encrypt(files.iter().cloned(), engine, &mut writer).unwrap();
    std::io::Write::flush(&mut writer).unwrap();
}

/// Relative paths of every file under `root`, with `/` separators, sorted.
pub fn files_under(root: &Path) -> Vec<String> {
    let mut found: Vec<String> = WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| {
            entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    found.sort();
    found
}

use encoding_rs::{SHIFT_JIS, UTF_8};
use std::fs;
use tempfile::tempdir;

#[test]
fn encrypt_then_decrypt_restores_files() {
    let contents = [
        ("Data/Actors.rvdata2", &b"actors"[..]),
        ("Graphics/Pictures/title.png", &b"png bytes"[..]),
    ];

    for engine in [ArchiveEngine::Xp, ArchiveEngine::Vx, ArchiveEngine::Vxace] {
        let root = tempdir().unwrap();
        let input = root.path().join("game");
        let output = root.path().join("out");
        for (name, data) in contents {
            let path = input.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }

        let dirs = ["data".to_string(), "graphics".to_string()];
        execute_encrypt(&input, None, engine, dirs.iter(), UTF_8, std::io::empty()).unwrap();
        execute_decrypt(
            input.join(engine.archive_name()),
            Some(output.clone()),
            HashSet::new(),
            UTF_8,
        )
        .unwrap();

        for (name, data) in contents {
            assert_eq!(fs::read(output.join(name)).unwrap(), data);
        }
    }
}

#[test]
fn shift_jis_names_roundtrip() {
    let root = tempdir().unwrap();
    let input = root.path().join("game");
    let output = root.path().join("out");
    let name = "Graphics/Pictures/タイトル.png";
    let path = input.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"png bytes").unwrap();

    let dirs = ["graphics".to_string()];
    execute_encrypt(
        &input,
        None,
        ArchiveEngine::Vx,
        dirs.iter(),
        SHIFT_JIS,
        std::io::empty(),
    )
    .unwrap();
    execute_decrypt(
        input.join(ArchiveEngine::Vx.archive_name()),
        Some(output.clone()),
        HashSet::new(),
        SHIFT_JIS,
    )
    .unwrap();

    assert_eq!(fs::read(output.join(name)).unwrap(), b"png bytes");
}

#[test]
fn archive_is_found_whatever_the_extension_case() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("Game.RGSS3A"), b"").unwrap();

    assert_eq!(find_archive(dir.path()).unwrap(), dir.path().join("Game.RGSS3A"));
}

#[test]
fn overwrite_needs_capital_y_and_keeps_the_old_archive_otherwise() {
    for (answer, overwritten) in [("Y\n", true), ("y\n", false), ("n\n", false), ("", false)] {
        let dir = tempdir().unwrap();
        let input = sample_game(dir.path());
        let output = dir.path().join("out/Game.rgss2a");
        fs::create_dir_all(output.parent().unwrap()).unwrap();
        fs::write(&output, b"old").unwrap();
        let dirs = ["data".to_string()];

        let result = execute_encrypt(
            &input,
            Some(&output),
            ArchiveEngine::Vx,
            dirs.iter(),
            UTF_8,
            answer.as_bytes(),
        );

        if overwritten {
            result.unwrap();
            let restored = dir.path().join("restored");
            execute_decrypt(output, Some(restored.clone()), HashSet::new(), UTF_8).unwrap();
            assert_eq!(files_under(&restored), ["Data/Actors.rvdata2"], "{answer:?}");
        } else {
            assert!(result.is_err(), "{answer:?}");
            assert_eq!(fs::read(&output).unwrap(), b"old", "{answer:?}");
        }
    }
}

#[test]
fn traversal_entry_fails_without_writing_outside_output() {
    for name in ["..\\evil.txt", "Data\\..\\..\\evil.txt", "\\etc\\evil"] {
        let dir = tempdir().unwrap();
        let archive = dir.path().join("Game.rgssad");
        write_test_archive(&archive, &[(name.as_bytes(), &b"evil"[..])], Engine::Older);

        let err = execute_decrypt(archive, Some(dir.path().join("out")), HashSet::new(), UTF_8).unwrap_err();

        assert!(err.downcast_ref::<io::Error>().is_none(), "{name}: {err}");
        assert!(
            err.downcast_ref::<rpgmad_lib::ExtractError>().is_none(),
            "{name}: {err}"
        );
        assert!(!dir.path().join("evil.txt").exists(), "{name}");
    }
}

#[test]
fn traversal_entry_after_a_valid_one_writes_nothing() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[
            (&b"Data\\Actors.rvdata2"[..], &b"actors"[..]),
            (&b"..\\evil.txt"[..], &b"evil"[..]),
        ],
        Engine::Older,
    );
    let output = dir.path().join("out");

    let err = execute_decrypt(archive, Some(output.clone()), HashSet::new(), UTF_8).unwrap_err();

    assert!(err.downcast_ref::<io::Error>().is_none(), "{err}");
    assert!(err.downcast_ref::<rpgmad_lib::ExtractError>().is_none(), "{err}");
    assert!(files_under(&output).is_empty());
}

#[test]
fn undecodable_entry_name_is_skipped_and_others_extracted() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[
            (&b"\xff\\bad.png"[..], &b"bad"[..]),
            (&b"Data\\Actors.rvdata2"[..], &b"actors"[..]),
        ],
        Engine::Older,
    );
    let output = dir.path().join("out");

    execute_decrypt(archive, Some(output.clone()), HashSet::new(), UTF_8).unwrap();

    assert_eq!(files_under(&output), ["Data/Actors.rvdata2"]);
}

#[test]
fn forward_slash_entry_name_is_extracted() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[(&b"Data/Actors.rvdata2"[..], &b"actors"[..])],
        Engine::Older,
    );
    let output = dir.path().join("out");

    execute_decrypt(archive, Some(output.clone()), HashSet::new(), UTF_8).unwrap();

    assert_eq!(fs::read(output.join("Data/Actors.rvdata2")).unwrap(), b"actors");
}

#[test]
fn wanted_filter_extracts_only_selected_entries() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[
            (&b"Data\\Actors.rvdata2"[..], &b"actors"[..]),
            (&b"Graphics\\title.png"[..], &b"png"[..]),
        ],
        Engine::Older,
    );
    let output = dir.path().join("out");
    let wanted = HashSet::from(["data\\ACTORS.rvdata2".to_string(), "missing.png".to_string()]);

    execute_decrypt(archive, Some(output.clone()), wanted, UTF_8).unwrap();

    assert_eq!(files_under(&output), ["Data/Actors.rvdata2"]);
    assert_eq!(fs::read(output.join("Data/Actors.rvdata2")).unwrap(), b"actors");
}

#[test]
fn nested_entries_sharing_and_splitting_parents_are_all_created() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[
            (&b"Graphics\\Pictures\\a.png"[..], &b"a"[..]),
            (&b"Graphics\\Pictures\\b.png"[..], &b"b"[..]),
            (&b"Graphics\\Animations\\c.png"[..], &b"c"[..]),
            (&b"Data\\Actors.rvdata2"[..], &b"actors"[..]),
        ],
        Engine::Older,
    );
    let output = dir.path().join("out");

    execute_decrypt(archive, Some(output.clone()), HashSet::new(), UTF_8).unwrap();

    assert_eq!(
        files_under(&output),
        [
            "Data/Actors.rvdata2",
            "Graphics/Animations/c.png",
            "Graphics/Pictures/a.png",
            "Graphics/Pictures/b.png"
        ]
    );
}

#[test]
fn write_failure_is_an_error() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[(&b"Data\\Actors.rvdata2"[..], &b"actors"[..])],
        Engine::Older,
    );
    let output = dir.path().join("out");
    // A directory where the entry's file should go makes the create fail.
    fs::create_dir_all(output.join("Data/Actors.rvdata2")).unwrap();

    assert!(execute_decrypt(archive, Some(output), HashSet::new(), UTF_8).is_err());
}

#[test]
fn decrypt_output_defaults_to_archive_folder_for_file_input() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[(&b"Data\\Actors.rvdata2"[..], &b"actors"[..])],
        Engine::Older,
    );

    execute_decrypt(archive, None, HashSet::new(), UTF_8).unwrap();

    assert_eq!(fs::read(dir.path().join("Data/Actors.rvdata2")).unwrap(), b"actors");
}

#[test]
fn decrypt_folder_input_finds_its_archive() {
    let dir = tempdir().unwrap();
    write_test_archive(
        &dir.path().join("Game.rgssad"),
        &[(&b"Data\\Actors.rvdata2"[..], &b"actors"[..])],
        Engine::Older,
    );
    let output = dir.path().join("out");

    execute_decrypt(dir.path().to_path_buf(), Some(output.clone()), HashSet::new(), UTF_8).unwrap();

    assert_eq!(files_under(&output), ["Data/Actors.rvdata2"]);
}

#[test]
fn decrypt_folder_input_defaults_output_to_the_folder() {
    let dir = tempdir().unwrap();
    write_test_archive(
        &dir.path().join("Game.rgssad"),
        &[(&b"Data\\Actors.rvdata2"[..], &b"actors"[..])],
        Engine::Older,
    );

    execute_decrypt(dir.path().to_path_buf(), None, HashSet::new(), UTF_8).unwrap();

    assert_eq!(fs::read(dir.path().join("Data/Actors.rvdata2")).unwrap(), b"actors");
}

#[test]
fn decrypt_missing_input_is_an_error() {
    let dir = tempdir().unwrap();

    assert!(execute_decrypt(dir.path().join("missing.rgssad"), None, HashSet::new(), UTF_8).is_err());
}

#[test]
fn find_archive_picks_first_by_name_and_fails_without_one() {
    let dir = tempdir().unwrap();
    assert!(find_archive(&dir.path().join("missing")).is_err());
    assert!(find_archive(dir.path()).is_err());

    fs::write(dir.path().join("Game.rgssad"), b"").unwrap();
    fs::write(dir.path().join("Game.rgss2a"), b"").unwrap();

    assert_eq!(find_archive(dir.path()).unwrap(), dir.path().join("Game.rgss2a"));
}

/// A game with `Data/Actors.rvdata2` and `Graphics/Pictures/title.png`.
fn sample_game(root: &Path) -> PathBuf {
    let input = root.join("game");
    for name in ["Data/Actors.rvdata2", "Graphics/Pictures/title.png"] {
        let path = input.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }
    input
}

#[test]
fn collect_walks_a_listed_folder_once() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let dirs = ["data".to_string(), "Data".to_string()];

    let files = collect_files(&input, &input.join("Game.rgssad"), dirs.iter(), UTF_8).unwrap();

    assert_eq!(files.len(), 1);
}

#[test]
fn collect_finds_lowercase_standard_dirs() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("game");
    fs::create_dir_all(input.join("data")).unwrap();
    fs::write(input.join("data/Actors.rxdata"), b"actors").unwrap();
    let dirs = ["data".to_string()];

    let files = collect_files(&input, &input.join("Game.rgssad"), dirs.iter(), UTF_8).unwrap();

    assert_eq!(files.len(), 1);
}

#[test]
fn collect_stores_a_file_reached_through_two_folders_once() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let dirs = ["graphics".to_string(), "Graphics/Pictures".to_string()];

    let files = collect_files(&input, &input.join("Game.rgssad"), dirs.iter(), UTF_8).unwrap();

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].archive_path, b"Graphics\\Pictures\\title.png");
}

#[test]
fn collect_skips_missing_folders_and_reports_none_left() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let output = input.join("Game.rgssad");

    let mixed = ["audio".to_string(), "data".to_string()];
    assert_eq!(collect_files(&input, &output, mixed.iter(), UTF_8).unwrap().len(), 1);

    let missing_only = ["audio".to_string()];
    assert!(
        collect_files(&input, &output, missing_only.iter(), UTF_8)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn collect_never_packs_the_old_archive_into_the_new_one() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let output = input.join("Game.rgssad");
    fs::write(&output, b"old archive").unwrap();
    let dirs = [".".to_string()];

    let files = collect_files(&input, &output, dirs.iter(), UTF_8).unwrap();

    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|file| file.archive_path != b"Game.rgssad"));
}

#[test]
fn collect_rejects_an_absolute_folder_outside_the_input() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let outside = tempdir().unwrap();
    fs::write(outside.path().join("x.bin"), b"x").unwrap();
    let dirs = [outside.path().display().to_string()];

    let err = collect_files(&input, &input.join("Game.rgssad"), dirs.iter(), UTF_8)
        .err()
        .unwrap();

    assert!(
        err.to_string()
            .contains(&outside.path().join("x.bin").display().to_string()),
        "{err}"
    );
}

#[test]
fn collect_rejects_names_the_codepage_cannot_represent() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    fs::write(input.join("Graphics/😀.png"), b"x").unwrap();
    let dirs = ["graphics".to_string()];

    let err = collect_files(&input, &input.join("Game.rgssad"), dirs.iter(), SHIFT_JIS)
        .err()
        .unwrap();

    assert!(err.to_string().contains("😀.png"), "{err}");
}

#[cfg(unix)]
#[test]
fn collect_rejects_a_name_that_is_not_unicode_on_disk() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let bad = input.join("Data").join(OsStr::from_bytes(b"bad\xff.png"));
    fs::write(&bad, b"x").unwrap();
    let dirs = ["data".to_string()];

    let err = collect_files(&input, &input.join("Game.rgssad"), dirs.iter(), UTF_8)
        .err()
        .unwrap();

    assert!(err.to_string().contains(&bad.display().to_string()), "{err}");
}

#[test]
fn encrypt_rejects_a_missing_input() {
    let dir = tempdir().unwrap();
    let dirs = ["data".to_string()];

    assert!(
        execute_encrypt(
            &dir.path().join("missing"),
            None,
            ArchiveEngine::Vx,
            dirs.iter(),
            UTF_8,
            std::io::empty()
        )
        .is_err()
    );
}

#[test]
fn encrypt_rejects_an_input_without_folders() {
    let dir = tempdir().unwrap();
    let dirs = ["data".to_string()];

    assert!(
        execute_encrypt(
            dir.path(),
            None,
            ArchiveEngine::Vx,
            dirs.iter(),
            UTF_8,
            std::io::empty()
        )
        .is_err()
    );
}

#[test]
fn encrypt_into_existing_directory_appends_the_archive_name() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let output = dir.path().join("out");
    fs::create_dir_all(&output).unwrap();
    let dirs = ["data".to_string()];

    execute_encrypt(
        &input,
        Some(&output),
        ArchiveEngine::Vx,
        dirs.iter(),
        UTF_8,
        std::io::empty(),
    )
    .unwrap();

    assert!(output.join("Game.rgss2a").is_file());
}

#[test]
fn encrypt_creates_a_missing_output_parent() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let output = dir.path().join("nested/deeper/Game.rgssad");
    let dirs = ["data".to_string()];

    execute_encrypt(
        &input,
        Some(&output),
        ArchiveEngine::Xp,
        dirs.iter(),
        UTF_8,
        std::io::empty(),
    )
    .unwrap();

    assert!(output.is_file());
}

#[test]
fn encrypt_into_nonexistent_directory_appends_archive_name() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let dirs = ["data".to_string()];

    let new_dir = dir.path().join("new_out");
    execute_encrypt(
        &input,
        Some(&new_dir),
        ArchiveEngine::Vx,
        dirs.iter(),
        UTF_8,
        std::io::empty(),
    )
    .unwrap();
    assert!(new_dir.join("Game.rgss2a").is_file());

    let trailing = PathBuf::from(format!("{}/", dir.path().join("trailing_out").display()));
    execute_encrypt(
        &input,
        Some(&trailing),
        ArchiveEngine::Vx,
        dirs.iter(),
        UTF_8,
        std::io::empty(),
    )
    .unwrap();
    assert!(dir.path().join("trailing_out/Game.rgss2a").is_file());
}

#[test]
fn execute_dispatches_encrypt() {
    let dir = tempdir().unwrap();
    let input = sample_game(dir.path());
    let output = dir.path().join("out");
    fs::create_dir_all(&output).unwrap();

    execute(
        &ArchiveCommand::Encrypt {
            engine: ArchiveEngine::Vx,
            encrypt_dirs: vec!["data".into()],
            additional_encrypt_dirs: None,
            encoding: UTF_8,
        },
        &input,
        Some(&output),
    )
    .unwrap();
    assert!(output.join("Game.rgss2a").is_file());
}

#[test]
fn execute_dispatches_decrypt() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgss2a");
    write_test_archive(
        &archive,
        &[(&b"Data\\Actors.rvdata2"[..], &b"actors"[..])],
        ArchiveEngine::Vx.library_engine(),
    );
    let extracted = dir.path().join("extracted");

    execute(
        &ArchiveCommand::Decrypt {
            decrypt_files: vec!["Data/Actors.rvdata2".into()],
            encoding: UTF_8,
        },
        &archive,
        Some(&extracted),
    )
    .unwrap();
    assert_eq!(files_under(&extracted), ["Data/Actors.rvdata2"]);
}

#[test]
fn decrypt_overwrites_an_existing_output_file() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(&archive, &[(&b"Data\\Actors.rvdata2"[..], &b"new"[..])], Engine::Older);
    let output = dir.path().join("out");
    fs::create_dir_all(output.join("Data")).unwrap();
    fs::write(output.join("Data/Actors.rvdata2"), b"old").unwrap();

    execute_decrypt(archive, Some(output.clone()), HashSet::new(), UTF_8).unwrap();

    assert_eq!(fs::read(output.join("Data/Actors.rvdata2")).unwrap(), b"new");
}

#[test]
fn decrypt_refuses_to_overwrite_the_archive_itself() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(&archive, &[(&b"Game.rgssad"[..], &b"fake"[..])], Engine::Older);
    let original = fs::read(&archive).unwrap();

    let err = execute_decrypt(archive.clone(), Some(dir.path().to_path_buf()), HashSet::new(), UTF_8).unwrap_err();

    assert_eq!(
        err.downcast_ref::<io::Error>().map(io::Error::kind),
        Some(io::ErrorKind::Other),
        "{err:#}"
    );
    assert_eq!(fs::read(&archive).unwrap(), original);
}

/// A `Read + Seek` stream that succeeds during pass-1 planning and fails inside pass-2 payload reading.
struct FailOnPass2Payload {
    inner: std::io::Cursor<Vec<u8>>,
    rewound: bool,
    fail_after_bytes: usize,
    read_since_rewind: usize,
}

impl Read for FailOnPass2Payload {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.rewound {
            if self.read_since_rewind >= self.fail_after_bytes {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "simulated mid-payload failure",
                ));
            }
            let remaining = self.fail_after_bytes - self.read_since_rewind;
            let limit = buf.len().min(remaining);
            let n = self.inner.read(&mut buf[..limit])?;
            self.read_since_rewind += n;
            return Ok(n);
        }
        self.inner.read(buf)
    }
}

impl Seek for FailOnPass2Payload {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        // Only the pass-2 `reader.rewind()` (back to 0 after having read pass 1) arms the failure.
        if pos == io::SeekFrom::Start(0) && self.inner.position() > 0 {
            self.rewound = true;
            self.read_since_rewind = 0;
        }
        self.inner.seek(pos)
    }
}

#[test]
fn pass2_payload_read_failure_removes_partial_output_and_reports_io_error() {
    let dir = tempdir().unwrap();
    let archive_path = dir.path().join("Game.rgssad");
    let payload = vec![b'x'; 128 * 1024];
    write_test_archive(
        &archive_path,
        &[(&b"Data\\Actors.rvdata2"[..], payload.as_slice())],
        Engine::Older,
    );
    let bytes = fs::read(&archive_path).unwrap();
    let mut reader = FailOnPass2Payload {
        inner: std::io::Cursor::new(bytes),
        rewound: false,
        fail_after_bytes: 70 * 1024,
        read_since_rewind: 0,
    };
    let output = dir.path().join("out");

    let err = extract_entries(&mut reader, &output, UTF_8, None, "output directory", None).unwrap_err();

    assert_eq!(
        err.downcast_ref::<io::Error>().map(io::Error::kind),
        Some(io::ErrorKind::BrokenPipe),
        "{err:#}"
    );
    assert!(!output.join("Data/Actors.rvdata2").exists());
}

#[test]
fn extract_entries_maps_archive_and_io_decode_errors() {
    let dir = tempdir().unwrap();
    let mut bad = std::io::Cursor::new(b"not an rgss archive".to_vec());
    let err = extract_entries(&mut bad, dir.path(), UTF_8, None, "output directory", None).unwrap_err();
    assert!(err.downcast_ref::<rpgmad_lib::ExtractError>().is_some(), "{err:#}");

    #[allow(clippy::items_after_statements)]
    struct FailingReader;
    #[allow(clippy::items_after_statements)]
    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "stream broke"))
        }
    }
    #[allow(clippy::items_after_statements)]
    impl Seek for FailingReader {
        fn seek(&mut self, _pos: io::SeekFrom) -> io::Result<u64> {
            Ok(0)
        }
    }
    let err = extract_entries(&mut FailingReader, dir.path(), UTF_8, None, "output directory", None).unwrap_err();
    assert_eq!(
        err.downcast_ref::<io::Error>().map(io::Error::kind),
        Some(io::ErrorKind::BrokenPipe)
    );

    let ws = decode_error(DecodeError::WorkspaceTooSmall);
    assert!(ws.downcast_ref::<io::Error>().is_none(), "{ws:#}");
    assert!(ws.downcast_ref::<rpgmad_lib::ExtractError>().is_none(), "{ws:#}");
    assert!(!ws.to_string().is_empty(), "{ws:#}");
}

#[test]
fn extract_entries_with_nothing_planned_skips_rewind() {
    struct SpySeek {
        inner: std::io::Cursor<Vec<u8>>,
        rewinds: usize,
    }
    impl Read for SpySeek {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buf)
        }
    }
    impl Seek for SpySeek {
        fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
            if pos == io::SeekFrom::Start(0) {
                self.rewinds += 1;
            }
            self.inner.seek(pos)
        }
    }

    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[
            (&b"\xff\\bad.png"[..], &b"bad"[..]),
            (&b"Data\\Actors.rvdata2"[..], &b"a"[..]),
        ],
        Engine::Older,
    );
    let bytes = fs::read(&archive).unwrap();

    let output = dir.path().join("out");
    let mut spy = SpySeek {
        inner: std::io::Cursor::new(bytes),
        rewinds: 0,
    };
    let mut wanted = HashSet::from(["missing.png".to_string()]);
    let skipped = extract_entries(&mut spy, &output, UTF_8, Some(&mut wanted), "output directory", None).unwrap();

    assert_eq!(skipped, 1);
    assert_eq!(spy.rewinds, 0);
    assert!(!output.exists());
}

#[test]
fn source_reader_detects_size_changes_and_names_read_errors() {
    let path = Path::new("Data/Actors.rvdata2");
    let mut buf = [0u8; 8];

    let mut shrunk = SourceReader {
        file: &b"abc"[..],
        path,
        remaining: 5,
    };
    assert_eq!(shrunk.read(&mut buf).unwrap(), 3);
    let err = shrunk.read(&mut buf).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Other, "{err}");
    assert!(err.to_string().contains("Data/Actors.rvdata2"), "{err}");

    let mut grown = SourceReader {
        file: &b"abcdef"[..],
        path,
        remaining: 3,
    };
    let err = grown.read(&mut buf).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Other, "{err}");
    assert!(err.to_string().contains("Data/Actors.rvdata2"), "{err}");

    #[allow(clippy::items_after_statements)]
    struct FailingStream;
    #[allow(clippy::items_after_statements)]
    impl Read for FailingStream {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "disk read failed"))
        }
    }
    let mut failing = SourceReader {
        file: FailingStream,
        path,
        remaining: 4,
    };
    let err = failing.read(&mut buf).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    assert!(err.to_string().contains("Data/Actors.rvdata2"), "{err}");
}

#[test]
fn parent_dir_creation_failure_includes_target_path() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgssad");
    write_test_archive(
        &archive,
        &[(&b"Data\\Actors.rvdata2"[..], &b"actors"[..])],
        Engine::Older,
    );
    let output = dir.path().join("out");
    fs::create_dir_all(&output).unwrap();
    fs::write(output.join("Data"), b"not a dir").unwrap();

    let err = execute_decrypt(archive, Some(output), HashSet::new(), UTF_8).unwrap_err();

    assert!(err.to_string().contains("Actors.rvdata2"), "{err:#}");
}

#[test]
fn encrypt_resolves_nested_additional_dirs_ignoring_case() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("game");
    let nested = input.join("Graphics/Pictures/title.png");
    fs::create_dir_all(nested.parent().unwrap()).unwrap();
    fs::write(&nested, b"png bytes").unwrap();

    let output = dir.path().join("out");
    let dirs = ["graphics/pictures".to_string()];
    execute_encrypt(
        &input,
        Some(&output),
        ArchiveEngine::Vx,
        dirs.iter(),
        UTF_8,
        std::io::empty(),
    )
    .unwrap();

    let extracted = dir.path().join("extracted");
    execute_decrypt(
        output.join(ArchiveEngine::Vx.archive_name()),
        Some(extracted.clone()),
        HashSet::new(),
        UTF_8,
    )
    .unwrap();
    assert_eq!(
        fs::read(extracted.join("Graphics/Pictures/title.png")).unwrap(),
        b"png bytes"
    );
}

#[test]
fn decrypt_searches_directory_with_archive_extension() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("Fake.rgss3a");
    fs::create_dir_all(&folder).unwrap();
    write_test_archive(
        &folder.join("Game.rgss3a"),
        &[(&b"Data\\Actors.rvdata2"[..], &b"actors"[..])],
        Engine::Vxace,
    );
    let out = dir.path().join("out");
    execute_decrypt(folder, Some(out.clone()), HashSet::new(), UTF_8).unwrap();
    assert_eq!(fs::read(out.join("Data/Actors.rvdata2")).unwrap(), b"actors");
}

#[test]
fn decrypt_wanted_extracts_first_matching_duplicate_and_reports_missing() {
    let dir = tempdir().unwrap();
    let archive = dir.path().join("Game.rgss3a");
    write_test_archive(
        &archive,
        &[
            (&b"Data\\Actors.rvdata2"[..], &b"old"[..]),
            (&b"data\\ACTORS.rvdata2"[..], &b"new"[..]),
        ],
        Engine::Vxace,
    );
    let out = dir.path().join("out");
    let mut wanted = HashSet::from([fold_case("Data/Actors.rvdata2"), fold_case("Data/Missing.rvdata2")]);

    let mut reader = File::open(&archive).unwrap();
    extract_entries(
        &mut reader,
        &out,
        UTF_8,
        Some(&mut wanted),
        "output directory",
        Some(&archive),
    )
    .unwrap();
    assert_eq!(fs::read(out.join("Data/Actors.rvdata2")).unwrap(), b"old");
    assert_eq!(wanted, HashSet::from([fold_case("Data/Missing.rvdata2")]));
}

#[test]
fn encrypt_checks_empty_before_prompt() {
    use std::io::Cursor;

    let dir = tempdir().unwrap();
    let empty = dir.path().join("empty");
    let out = dir.path().join("out");
    fs::create_dir_all(&empty).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("Game.rgss2a"), b"existing").unwrap();

    let dirs = ["Data".to_owned()];

    // Empty input must fail before reading confirmation.
    let err = execute_encrypt(
        &empty,
        Some(&out),
        ArchiveEngine::Vx,
        dirs.iter(),
        UTF_8,
        Cursor::new(b""),
    )
    .unwrap_err();
    assert!(err.to_string().contains("Nothing to encrypt"), "{err}");
}

#[test]
fn encrypt_skips_existing_output_archive_and_declines_overwrite() {
    use std::io::Cursor;

    let dir = tempdir().unwrap();
    let input = dir.path().join("game");
    fs::create_dir_all(input.join("Data")).unwrap();
    fs::write(input.join("Data/Actors.rvdata2"), b"actors").unwrap();
    let existing = input.join("Data/Game.rgss3a");
    fs::write(&existing, b"old-archive").unwrap();

    // Output archive inside an encrypted subdir is skipped by filename + canonical match,
    // and declining overwrite leaves it untouched.
    let dirs = ["Data".to_owned()];
    let err = execute_encrypt(
        &input,
        Some(&existing),
        ArchiveEngine::Vxace,
        dirs.iter(),
        UTF_8,
        Cursor::new(b"n\n"),
    )
    .unwrap_err();
    assert!(err.to_string().contains("was not overwritten"), "{err}");
    assert_eq!(fs::read(&existing).unwrap(), b"old-archive");
}

#[test]
fn encrypt_accepts_bare_filename_output() {
    use std::io::Cursor;

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    let dir = tempdir().unwrap();
    let input = dir.path().join("game");
    fs::create_dir_all(input.join("Data")).unwrap();
    fs::write(input.join("Data/Actors.rvdata2"), b"actors").unwrap();
    let dirs = ["Data".to_owned()];

    // Bare output filename has an empty parent path (must not call `create_dir_all("")`).
    let bare_name = format!("rvpacker_bare_test_{}.rgss3a", std::process::id());
    let _cleanup = Cleanup(PathBuf::from(&bare_name));
    execute_encrypt(
        &input,
        Some(Path::new(&bare_name)),
        ArchiveEngine::Vxace,
        dirs.iter(),
        UTF_8,
        Cursor::new(b""),
    )
    .unwrap();
    assert!(Path::new(&bare_name).is_file());
}
