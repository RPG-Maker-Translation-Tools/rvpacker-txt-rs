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

fn options(key: Option<&str>, engine: Option<AssetEngine>, file: Option<PathBuf>) -> AssetOptions {
    AssetOptions {
        key: key.map(str::to_string),
        engine,
        file,
        force: false,
    }
}

/// Writes `plain_png()` as `a.png` in `dir` and encrypts it with `KEY` as `engine` into `out`.
fn encrypt_sample(dir: &Path, out: &Path, engine: AssetEngine) -> PathBuf {
    let source = dir.join("a.png");
    fs::write(&source, plain_png()).unwrap();
    execute(
        &options(Some(KEY), Some(engine), Some(source)),
        AssetCommand::Encrypt,
        dir,
        Some(out),
    )
    .unwrap();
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

    execute(
        &options(None, None, Some(encrypted)),
        AssetCommand::Decrypt,
        dir.path(),
        Some(&restored),
    )
    .unwrap();

    assert_eq!(fs::read(restored.join("a.png")).unwrap(), plain_png());
}

#[test]
fn decrypt_with_the_right_key_restores_and_a_wrong_key_writes_nothing() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("encrypted");
    let encrypted = encrypt_sample(dir.path(), &out, AssetEngine::MV);
    let restored = dir.path().join("restored");

    execute(
        &options(Some(KEY), None, Some(encrypted.clone())),
        AssetCommand::Decrypt,
        dir.path(),
        Some(&restored),
    )
    .unwrap();
    assert_eq!(fs::read(restored.join("a.png")).unwrap(), plain_png());

    let wrong = dir.path().join("wrong");
    let result = execute(
        &options(Some(WRONG_KEY), None, Some(encrypted)),
        AssetCommand::Decrypt,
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

    let keep = options(None, None, Some(encrypted.clone()));
    let mut processor = Processor::new(&keep, AssetCommand::Decrypt, dir.path(), Some(&restored)).unwrap();
    assert!(!processor.process_file(&encrypted, "rpgmvp").unwrap());
    assert_eq!(fs::read(restored.join("a.png")).unwrap(), b"user file");

    let forced = AssetOptions {
        force: true,
        ..options(None, None, Some(encrypted.clone()))
    };
    let mut processor = Processor::new(&forced, AssetCommand::Decrypt, dir.path(), Some(&restored)).unwrap();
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

    let err = execute(
        &options(None, None, None),
        AssetCommand::Decrypt,
        &input,
        Some(&restored),
    )
    .unwrap_err();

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
    let opts = options(None, None, Some(file.to_path_buf()));
    Processor::new(&opts, AssetCommand::ExtractKey, file.parent().unwrap(), None)?.extract_key()
}

#[test]
fn extract_key_reads_system_json_with_a_bom() {
    let dir = tempdir().unwrap();
    let system = dir.path().join("System.json");
    fs::write(&system, format!("\u{feff}{{\"encryptionKey\":\"{KEY}\"}}")).unwrap();

    assert_eq!(extract_key_of(&system).unwrap(), KEY);
    // `execute` is the only path that prints the key, so run it once as well.
    execute(
        &options(None, None, Some(system)),
        AssetCommand::ExtractKey,
        dir.path(),
        None,
    )
    .unwrap();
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
    let png = dir.path().join("a.png");
    fs::write(&png, plain_png()).unwrap();
    let text = dir.path().join("x.txt");
    fs::write(&text, b"text").unwrap();

    let cases = [
        (
            AssetCommand::Decrypt,
            options(None, None, Some(dir.path().to_path_buf())),
            "--file",
        ),
        (AssetCommand::ExtractKey, options(None, None, None), "--file"),
        (
            AssetCommand::Encrypt,
            options(None, Some(AssetEngine::MV), Some(png.clone())),
            "--key",
        ),
        (AssetCommand::Encrypt, options(Some(KEY), None, Some(png)), "--engine"),
        (AssetCommand::Decrypt, options(None, None, Some(text)), "x.txt"),
    ];

    for (command, opts, reason) in cases {
        let err = execute(&opts, command, dir.path(), None).unwrap_err();

        assert!(err.to_string().contains(reason), "{reason}: {err}");
    }
}

#[test]
fn single_file_output_defaults_beside_the_input_and_keeps_an_existing_file() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("sub");
    let encrypted = encrypt_sample(dir.path(), &sub, AssetEngine::MV);
    let decrypt = options(None, None, Some(encrypted));

    execute(&decrypt, AssetCommand::Decrypt, dir.path(), None).unwrap();
    assert_eq!(fs::read(sub.join("a.png")).unwrap(), plain_png());

    fs::write(sub.join("a.png"), b"user file").unwrap();
    execute(&decrypt, AssetCommand::Decrypt, dir.path(), None).unwrap();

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

        execute(
            &options(Some(KEY), Some(engine), Some(source)),
            AssetCommand::Encrypt,
            dir.path(),
            Some(&out),
        )
        .unwrap();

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
#[allow(
    clippy::assert_is_empty,
    reason = "The assertion directly expresses the expected emptiness."
)]
#[allow(
    clippy::cast_possible_truncation,
    reason = "Fixture values are bounded, or intentionally reduced to wire-format bytes."
)]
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
            &options(Some(KEY), Some(engine), Some(source)),
            AssetCommand::Encrypt,
            dir.path(),
            Some(&encrypted_dir),
        )
        .unwrap();

        let encrypted = encrypted_dir.join("track").with_extension(ext);
        let restored_dir = dir.path().join(format!("dec_{ext}"));
        execute(
            &options(None, None, Some(encrypted)),
            AssetCommand::Decrypt,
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
        &options(None, None, Some(short_corrupt)),
        AssetCommand::Decrypt,
        dir.path(),
        Some(&dir.path().join("bad_out")),
    )
    .unwrap_err();
    assert!(!err.to_string().is_empty());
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

    execute(
        &options(None, None, None),
        AssetCommand::Decrypt,
        &input,
        Some(&restored),
    )
    .unwrap();

    assert_eq!(fs::read(restored.join("a.png")).unwrap(), plain_png());
}
