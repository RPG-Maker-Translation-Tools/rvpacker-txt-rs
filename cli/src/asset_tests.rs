use super::*;
use std::fs;
use tempfile::tempdir;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const WRONG_KEY: &str = "fedcba9876543210fedcba9876543210";

/// A PNG whose IHDR fields are valid, which per-file key derivation checks.
fn plain_png() -> Vec<u8> {
    let mut png = vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R',
    ];
    png.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1]); // width, height
    png.extend_from_slice(&[8, 6, 0, 0, 0]); // bit depth, colour type, compression, filter, interlace
    png.extend_from_slice(b"pixel data");
    png
}

fn encrypt_cmd(key: &str, engine: AssetEngine, file: Option<PathBuf>) -> AssetCommand {
    AssetCommand::Encrypt {
        key: key.to_string(),
        engine,
        file,
    }
}

fn decrypt_cmd(key: Option<&str>, file: Option<PathBuf>, force: bool) -> AssetCommand {
    AssetCommand::Decrypt {
        key: key.map(str::to_string),
        file,
        force,
    }
}

fn extract_key_cmd(file: PathBuf) -> AssetCommand {
    AssetCommand::ExtractKey { file }
}

/// Writes `plain_png()` as `a.png` in `dir` and encrypts it with `KEY` as `engine` into `out`.
fn encrypt_sample(dir: &Path, out: &Path, engine: AssetEngine) -> PathBuf {
    let source = dir.join("a.png");
    fs::write(&source, plain_png()).unwrap();
    execute(&encrypt_cmd(KEY, engine, Some(source)), dir, Some(out)).unwrap();
    out.join(match engine {
        AssetEngine::MV => "a.rpgmvp",
        AssetEngine::MZ => "a.png_",
    })
}

#[test]
fn per_file_key_decrypts_without_a_global_key() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("encrypted");
    let encrypted = encrypt_sample(dir.path(), &out, AssetEngine::MV);
    let restored = dir.path().join("restored");

    execute(&decrypt_cmd(None, Some(encrypted), false), dir.path(), Some(&restored)).unwrap();

    assert_eq!(fs::read(restored.join("a.png")).unwrap(), plain_png());
}

#[test]
fn decrypt_with_the_right_key_restores_and_a_wrong_key_writes_nothing() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("encrypted");
    let encrypted = encrypt_sample(dir.path(), &out, AssetEngine::MV);
    let restored = dir.path().join("restored");

    execute(
        &decrypt_cmd(Some(KEY), Some(encrypted.clone()), false),
        dir.path(),
        Some(&restored),
    )
    .unwrap();
    assert_eq!(fs::read(restored.join("a.png")).unwrap(), plain_png());

    let wrong = dir.path().join("wrong");
    let result = execute(
        &decrypt_cmd(Some(WRONG_KEY), Some(encrypted), false),
        dir.path(),
        Some(&wrong),
    );

    assert!(result.is_err());
    assert!(!wrong.join("a.png").exists());
}

#[test]
fn existing_output_is_kept_unless_forced() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("encrypted");
    let encrypted = encrypt_sample(dir.path(), &out, AssetEngine::MV);
    let restored = dir.path().join("restored");
    fs::create_dir_all(&restored).unwrap();
    fs::write(restored.join("a.png"), b"user file").unwrap();

    let keep = decrypt_cmd(None, Some(encrypted.clone()), false);
    let mut processor = Processor::new(&keep, dir.path(), Some(&restored)).unwrap();
    assert!(!processor.process_file(&encrypted, "rpgmvp").unwrap());
    assert_eq!(fs::read(restored.join("a.png")).unwrap(), b"user file");

    let forced = decrypt_cmd(None, Some(encrypted.clone()), true);
    let mut processor = Processor::new(&forced, dir.path(), Some(&restored)).unwrap();
    assert!(processor.process_file(&encrypted, "rpgmvp").unwrap());
    assert_eq!(fs::read(restored.join("a.png")).unwrap(), plain_png());
}

#[test]
fn batch_decrypt_isolates_a_broken_file_and_reports_it() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("batch");
    let out = dir.path().join("encrypted");
    let encrypted = encrypt_sample(dir.path(), &out, AssetEngine::MV);
    fs::create_dir_all(&input).unwrap();
    fs::copy(&encrypted, input.join("a.rpgmvp")).unwrap();
    let mut corrupt = RPGM_HEADER.to_vec();
    corrupt.extend_from_slice(&[0xaa; 40]);
    fs::write(input.join("b.rpgmvp"), corrupt).unwrap();
    fs::write(input.join("c.txt"), b"not an asset").unwrap();
    fs::copy(&encrypted, input.join("d.rpgmvp")).unwrap();
    let restored = dir.path().join("restored");
    fs::create_dir_all(&restored).unwrap();
    fs::write(restored.join("d.png"), b"user file").unwrap();

    let err = execute(&decrypt_cmd(None, None, false), &input, Some(&restored)).unwrap_err();

    assert!(err.to_string().split_whitespace().any(|token| token == "1"), "{err}");
    assert_eq!(fs::read(restored.join("a.png")).unwrap(), plain_png());
    assert_eq!(fs::read(restored.join("d.png")).unwrap(), b"user file");
    assert!(!restored.join("c.txt").exists());
}

#[test]
fn output_extension_follows_the_engine() {
    for (engine, extension) in [(AssetEngine::MV, "rpgmvp"), (AssetEngine::MZ, "png_")] {
        let dir = tempdir().unwrap();
        let out = dir.path().join("encrypted");

        encrypt_sample(dir.path(), &out, engine);

        assert!(out.join(format!("a.{extension}")).is_file(), "{extension}");
    }
}

fn extract_key_of(file: &Path) -> Result<String> {
    let cmd = extract_key_cmd(file.to_path_buf());
    Processor::new(&cmd, file.parent().unwrap(), None)?.extract_key()
}

#[test]
fn extract_key_reads_system_json_with_a_bom() {
    let dir = tempdir().unwrap();
    let system = dir.path().join("System.json");
    fs::write(&system, format!("\u{feff}{{\"encryptionKey\":\"{KEY}\"}}")).unwrap();

    assert_eq!(extract_key_of(&system).unwrap(), KEY);
    // `execute` is the only path that prints the key, so run it once as well.
    execute(&extract_key_cmd(system), dir.path(), None).unwrap();
}

#[test]
fn extract_key_fails_on_an_unencrypted_system_json() {
    let dir = tempdir().unwrap();
    let system = dir.path().join("System.json");
    fs::write(&system, "{}").unwrap();

    let err = extract_key_of(&system).unwrap_err();
    let msg = err.to_string();

    assert!(msg.contains("encryptionKey"), "{msg}");
    assert!(msg.contains("System.json"), "{msg}");
}

#[test]
fn extract_key_derives_the_key_of_an_encrypted_file() {
    let dir = tempdir().unwrap();
    let encrypted = encrypt_sample(dir.path(), &dir.path().join("encrypted"), AssetEngine::MV);

    assert_eq!(extract_key_of(&encrypted).unwrap(), KEY);
}

#[test]
fn extract_key_rejects_other_files() {
    let dir = tempdir().unwrap();
    let text = dir.path().join("x.txt");
    fs::write(&text, b"text").unwrap();

    let err = extract_key_of(&text).unwrap_err();

    assert!(err.to_string().contains("Key can be extracted only"), "{err}");
}

#[test]
fn invalid_option_combinations_fail_with_the_reason() {
    let dir = tempdir().unwrap();
    let text = dir.path().join("x.txt");
    fs::write(&text, b"text").unwrap();

    let cases = [
        (decrypt_cmd(None, Some(dir.path().to_path_buf()), false), "--file"),
        (decrypt_cmd(None, Some(text), false), "x.txt"),
    ];

    for (command, reason) in cases {
        let err = execute(&command, dir.path(), None).unwrap_err();

        assert!(err.to_string().contains(reason), "{reason}: {err}");
    }
}

#[test]
fn single_file_output_defaults_beside_the_input_and_keeps_an_existing_file() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("sub");
    let encrypted = encrypt_sample(dir.path(), &sub, AssetEngine::MV);
    let decrypt = decrypt_cmd(None, Some(encrypted), false);

    execute(&decrypt, dir.path(), None).unwrap();
    assert_eq!(fs::read(sub.join("a.png")).unwrap(), plain_png());

    fs::write(sub.join("a.png"), b"user file").unwrap();
    execute(&decrypt, dir.path(), None).unwrap();

    assert_eq!(fs::read(sub.join("a.png")).unwrap(), b"user file");
}

#[test]
fn encrypt_writes_ogg_and_m4a_with_the_engine_extensions() {
    let cases = [
        (
            "a.ogg",
            b"OggS\0\0\0\0\0\0\0\0\0\0\0\0".as_slice(),
            AssetEngine::MV,
            "rpgmvo",
        ),
        (
            "a.ogg",
            b"OggS\0\0\0\0\0\0\0\0\0\0\0\0".as_slice(),
            AssetEngine::MZ,
            "ogg_",
        ),
        ("a.m4a", b"\0\0\0\x08ftyp\0\0\0\0".as_slice(), AssetEngine::MV, "rpgmvm"),
        ("a.m4a", b"\0\0\0\x08ftyp\0\0\0\0".as_slice(), AssetEngine::MZ, "m4a_"),
    ];

    for (name, body, engine, extension) in cases {
        let dir = tempdir().unwrap();
        let source = dir.path().join(name);
        fs::write(&source, body).unwrap();
        let out = dir.path().join("encrypted");

        execute(&encrypt_cmd(KEY, engine, Some(source)), dir.path(), Some(&out)).unwrap();

        let encrypted = fs::read(out.join(name).with_extension(extension)).unwrap();
        assert!(encrypted.starts_with(RPGM_HEADER), "{name} {extension}");
    }
}

#[test]
fn create_with_removes_partial_file_on_write_error() {
    use std::io::Write;

    let dir = tempdir().unwrap();
    let out = dir.path().join("partial.png");

    let err = create_with(&out, |file| {
        file.write_all(b"partial")?;
        Err(io::Error::other("disk full"))
    })
    .unwrap_err();

    assert!(err.to_string().contains("disk full"), "{err}");
    assert!(!out.exists());
}

#[test]
fn m4a_decrypt_without_key_accepts_long_valid_and_rejects_short_corrupt() {
    let dir = tempdir().unwrap();

    // Longer than PREFIX_LENGTH (256 KiB): skips `validate_content` and derives key from header.
    let mut valid_m4a = b"\0\0\0\x1cftypM4A \0\0\x02\0M4A mp42\0\0\0\0".to_vec();
    let mdat_len = (PREFIX_LENGTH + 1 - valid_m4a.len()) as u32;
    valid_m4a.extend_from_slice(&mdat_len.to_be_bytes());
    valid_m4a.extend_from_slice(b"mdat");
    valid_m4a.resize(PREFIX_LENGTH + 1, 0xAA);

    for (engine, ext) in [(AssetEngine::MZ, "m4a_"), (AssetEngine::MV, "rpgmvm")] {
        let source = dir.path().join("track.m4a");
        fs::write(&source, &valid_m4a).unwrap();
        let encrypted_dir = dir.path().join(format!("enc_{ext}"));
        execute(
            &encrypt_cmd(KEY, engine, Some(source)),
            dir.path(),
            Some(&encrypted_dir),
        )
        .unwrap();

        let encrypted = encrypted_dir.join("track").with_extension(ext);
        let restored_dir = dir.path().join(format!("dec_{ext}"));
        execute(
            &decrypt_cmd(None, Some(encrypted), false),
            dir.path(),
            Some(&restored_dir),
        )
        .unwrap();

        assert_eq!(fs::read(restored_dir.join("track.m4a")).unwrap(), valid_m4a);
    }

    // At most PREFIX_LENGTH (<= 32 bytes) with invalid header: `validate_content` rejects it.
    let short_corrupt = dir.path().join("short.m4a_");
    let mut bad = RPGM_HEADER.to_vec();
    bad.extend_from_slice(b"not_m4a!");
    fs::write(&short_corrupt, bad).unwrap();

    let err = execute(
        &decrypt_cmd(None, Some(short_corrupt), false),
        dir.path(),
        Some(&dir.path().join("bad_out")),
    )
    .unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("not RPG Maker data") && msg.contains("corrupted"), "{msg}");
}

#[test]
fn batch_decrypt_skips_directories_with_asset_extension() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("batch");
    let out = dir.path().join("encrypted");
    let encrypted = encrypt_sample(dir.path(), &out, AssetEngine::MV);
    fs::create_dir_all(input.join("dir.rpgmvp")).unwrap();
    fs::copy(&encrypted, input.join("a.rpgmvp")).unwrap();
    let restored = dir.path().join("restored");

    execute(&decrypt_cmd(None, None, false), &input, Some(&restored)).unwrap();

    assert_eq!(fs::read(restored.join("a.png")).unwrap(), plain_png());
}

#[test]
fn extract_key_rejects_empty_system_key_and_corrupt_short_m4a() {
    let dir = tempdir().unwrap();
    let system_json = dir.path().join("System.json");
    fs::write(&system_json, r#"{"encryptionKey":""}"#).unwrap();

    let err = execute(&extract_key_cmd(system_json), dir.path(), None).unwrap_err();
    assert!(err.to_string().contains("encryptionKey"), "{err:#}");

    let short_corrupt = dir.path().join("short.m4a_");
    let mut bad = RPGM_HEADER.to_vec();
    bad.extend_from_slice(b"not_m4a!");
    fs::write(&short_corrupt, bad).unwrap();

    let err = execute(&extract_key_cmd(short_corrupt), dir.path(), None).unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("not RPG Maker data") && msg.contains("corrupted"), "{msg}");
}

#[test]
fn batch_encrypt_encrypts_supported_files_and_skips_directories() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("assets");
    let out = dir.path().join("encrypted");
    fs::create_dir_all(input.join("subdir.png")).unwrap();
    fs::write(input.join("a.png"), plain_png()).unwrap();
    fs::write(input.join("b.ogg"), b"OggS\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
    fs::write(input.join("note.txt"), b"ignored").unwrap();

    execute(&encrypt_cmd(KEY, AssetEngine::MV, None), &input, Some(&out)).unwrap();

    assert!(fs::read(out.join("a.rpgmvp")).unwrap().starts_with(RPGM_HEADER));
    assert!(fs::read(out.join("b.rpgmvo")).unwrap().starts_with(RPGM_HEADER));
    assert!(!out.join("subdir.rpgmvp").exists());
    assert!(!out.join("note.txt").exists());
}

#[test]
fn asset_subcommands_reject_unused_flags() {
    use clap::Parser;

    assert!(
        crate::Cli::try_parse_from([
            "rvpacker-txt-rs",
            "asset",
            "extract-key",
            "-f",
            "System.json",
            "--key",
            "invalid"
        ])
        .is_err()
    );
    assert!(crate::Cli::try_parse_from(["rvpacker-txt-rs", "asset", "encrypt", "--force"]).is_err());
    assert!(crate::Cli::try_parse_from(["rvpacker-txt-rs", "asset", "decrypt", "--engine", "mv"]).is_err());
}

#[test]
fn extract_key_requires_file_argument() {
    let dir = tempdir().unwrap();
    let mut processor = Processor {
        action: AssetAction::ExtractKey,
        engine: AssetEngine::MV,
        file: None,
        global_key_set: false,
        force: false,
        input_dir: dir.path(),
        output_dir: dir.path(),
        decrypter: Decrypter::new(),
    };
    let err = processor.extract_key().unwrap_err();
    assert!(err.to_string().contains("--file argument is not specified"), "{err}");
}
