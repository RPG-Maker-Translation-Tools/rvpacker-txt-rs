use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_rvpacker-txt-rs");

/// The smallest MV `System.json` the read path accepts.
const SYSTEM_JSON: &str = r#"{"armorTypes":["",""],"elements":["",""],"skillTypes":["",""],"weaponTypes":["",""],"equipTypes":["",""],"terms":{"basic":["","","","","","","",""],"commands":[],"params":[],"messages":{}},"currencyUnit":"G","gameTitle":"Test Game"}"#;

/// An MV `www` folder with the files the read path needs.
fn mv_fixture(root: &Path) -> PathBuf {
    let www = root.join("www");
    fs::create_dir_all(www.join("data")).unwrap();
    fs::create_dir_all(www.join("js")).unwrap();
    fs::write(www.join("data/System.json"), SYSTEM_JSON).unwrap();
    fs::write(www.join("data/MapInfos.json"), "[null]").unwrap();
    fs::write(www.join("js/plugins.js"), "var $plugins = [];").unwrap();
    www
}

/// A minimal RM2K `Database` JSON with empty lists and strings, converted to `RPG_RT.ldb` by `rm2k_fixture`.
const RM2K_JSON: &str = include_str!("fixtures/rm2k/RPG_RT.ldb.json");

/// A minimal RM2K map tree JSON with no maps, converted to `RPG_RT.lmt` by `rm2k_fixture`.
const RM2K_LMT_JSON: &str = include_str!("fixtures/rm2k/RPG_RT.lmt.json");

/// An RM2K game folder holding `RPG_RT.ldb` and `RPG_RT.lmt`, so the database and map kinds can both be read.
fn rm2k_fixture(root: &Path, name: &str) -> PathBuf {
    let game = root.join(name);
    fs::create_dir_all(&game).unwrap();
    let ldb = rvpacker_lib::json::write_rm2k_database_file(RM2K_JSON).unwrap();
    fs::write(game.join("RPG_RT.ldb"), ldb).unwrap();
    let lmt =
        rvpacker_lib::json::write_rm2k_tree_map_file(RM2K_LMT_JSON, rm2k::engine::Engine::from_ldb_id(2000)).unwrap();
    fs::write(game.join("RPG_RT.lmt"), lmt).unwrap();
    game
}

/// `-i www -o out` followed by the subcommand arguments.
fn cli(www: &Path, out: &Path, rest: &[&str]) -> Vec<String> {
    let mut args = vec![
        "-i".to_string(),
        www.display().to_string(),
        "-o".to_string(),
        out.display().to_string(),
    ];
    args.extend(rest.iter().map(std::string::ToString::to_string));
    args
}

fn run(args: &[String]) -> Output {
    Command::new(BIN).args(args).stdin(Stdio::null()).output().unwrap()
}

fn run_with_stdin(args: &[String], input: &str) -> Output {
    let mut child = Command::new(BIN)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A handled error exits 1 and a panic exits 101, so the exit code tells them apart.
fn assert_handled_failure(output: &Output) {
    assert_eq!(output.status.code(), Some(1), "{}", stderr(output));
}

#[test]
fn read_write_and_purge_run_on_an_mv_game() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let read = run(&cli(&www, &out, &["read"]));
    assert!(read.status.success(), "{}", stderr(&read));
    assert!(out.join("translation/system.txt").is_file());
    let metadata = fs::read_to_string(out.join("translation/.rvpacker-metadata")).unwrap();
    assert!(metadata.contains("\"system\":"), "hashes missing: {metadata}");

    // Write emits only translated lines, so the title gets a translation first.
    let system_txt = out.join("translation/system.txt");
    let text = fs::read_to_string(&system_txt).unwrap();
    fs::write(&system_txt, text.replace("Test Game<#>", "Test Game<#>Translated Game")).unwrap();

    let write = run(&cli(&www, &out, &["write"]));
    assert!(write.status.success(), "{}", stderr(&write));
    let system = fs::read_to_string(out.join("output/data/System.json")).unwrap();
    assert!(system.contains("\"gameTitle\":\"Translated Game\""), "{system}");

    let purge = run(&cli(&www, &out, &["purge"]));
    assert!(purge.status.success(), "{}", stderr(&purge));
}

#[test]
fn force_read_continues_only_after_a_confirmation() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();
    assert!(run(&cli(&www, &out, &["read"])).status.success());
    let force = cli(&www, &out, &["read", "--mode", "force"]);

    let system_txt = out.join("translation/system.txt");
    fs::write(&system_txt, "kept").unwrap();

    let aborted = run_with_stdin(&force, "n\n");
    assert_handled_failure(&aborted);
    assert_eq!(fs::read_to_string(&system_txt).unwrap(), "kept");

    let confirmed = run_with_stdin(&force, "Y\n");
    assert!(confirmed.status.success(), "{}", stderr(&confirmed));
    assert_ne!(fs::read_to_string(&system_txt).unwrap(), "kept");
}

#[test]
fn default_read_replaces_unreadable_metadata_with_a_warning() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(out.join("translation")).unwrap();
    fs::write(out.join("translation/.rvpacker-metadata"), "{not json").unwrap();

    let read = run(&cli(&www, &out, &["read"]));

    assert!(read.status.success(), "{}", stderr(&read));
    assert!(stderr(&read).contains(".rvpacker-metadata"), "{}", stderr(&read));
    let metadata = fs::read_to_string(out.join("translation/.rvpacker-metadata")).unwrap();
    assert!(metadata.contains("duplicateMode"), "{metadata}");
}

#[test]
fn json_generate_skips_mv_files_as_not_data() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let generate = run(&cli(&www, &out, &["json", "generate"]));

    assert!(generate.status.success(), "{}", stderr(&generate));
    assert!(!out.join("json/System.json").exists());
    let log = format!("{}{}", String::from_utf8_lossy(&generate.stdout), stderr(&generate));
    assert!(log.contains("System.json"), "{log}");
}

#[test]
fn json_write_needs_generated_json_and_creates_its_output_folder() {
    let root = TempDir::new().unwrap();
    let game = root.path().join("game");
    fs::create_dir_all(game.join("Data")).unwrap();
    fs::write(game.join("Data/System.rvdata2"), b"\x04\x08{\x00").unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let no_json = run(&cli(&game, &out, &["json", "write"]));
    assert_handled_failure(&no_json);

    assert!(run(&cli(&game, &out, &["json", "generate"])).status.success());
    let write = run(&cli(&game, &out, &["json", "write"]));

    assert!(write.status.success(), "{}", stderr(&write));
    assert!(out.join("json-output").is_dir());
}

#[test]
fn rm2k_json_generate_keeps_existing_json_unless_forced() {
    let root = TempDir::new().unwrap();
    let game = rm2k_fixture(root.path(), "game");
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let json = out.join("json/RPG_RT.ldb.json");

    let generate = run(&cli(&game, &out, &["json", "generate"]));
    assert!(generate.status.success(), "{}", stderr(&generate));
    let generated = fs::read_to_string(&json).unwrap();
    assert!(generated.contains("\"ldb_id\": 2000"), "{generated}");

    fs::write(&json, "kept").unwrap();
    assert!(run(&cli(&game, &out, &["json", "generate"])).status.success());
    assert_eq!(fs::read_to_string(&json).unwrap(), "kept");

    let forced = run(&cli(&game, &out, &["json", "generate", "--mode", "force"]));
    assert!(forced.status.success(), "{}", stderr(&forced));
    assert_eq!(fs::read_to_string(&json).unwrap(), generated);
}

#[test]
fn rm2k_json_write_rebuilds_a_database_that_generate_reads_back() {
    let root = TempDir::new().unwrap();
    let game = rm2k_fixture(root.path(), "game");
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();
    assert!(run(&cli(&game, &out, &["json", "generate"])).status.success());
    let generated = fs::read_to_string(out.join("json/RPG_RT.ldb.json")).unwrap();

    let write = run(&cli(&game, &out, &["json", "write"]));
    assert!(write.status.success(), "{}", stderr(&write));
    let rebuilt = out.join("json-output/RPG_RT.ldb");
    assert!(rebuilt.is_file());

    // Generate from a folder holding only the rebuilt file, so the original JSON cannot be reused.
    let back = root.path().join("back");
    let back_out = root.path().join("back-out");
    fs::create_dir_all(&back).unwrap();
    fs::create_dir_all(&back_out).unwrap();
    fs::copy(&rebuilt, back.join("RPG_RT.ldb")).unwrap();
    assert!(run(&cli(&back, &back_out, &["json", "generate"])).status.success());
    assert_eq!(
        fs::read_to_string(back_out.join("json/RPG_RT.ldb.json")).unwrap(),
        generated
    );
}

#[test]
fn rm2k_json_fails_on_an_invalid_database_or_json() {
    let root = TempDir::new().unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let garbage = root.path().join("garbage");
    fs::create_dir_all(&garbage).unwrap();
    fs::write(garbage.join("RPG_RT.ldb"), b"not an LCF database").unwrap();
    assert_handled_failure(&run(&cli(&garbage, &out, &["json", "generate"])));

    let game = rm2k_fixture(root.path(), "game");
    fs::create_dir_all(out.join("json")).unwrap();
    fs::write(out.join("json/RPG_RT.ldb.json"), "{not json").unwrap();
    assert_handled_failure(&run(&cli(&game, &out, &["json", "write"])));
}

#[test]
fn database_skip_is_rejected_outside_rm2k() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();
    assert!(run(&cli(&www, &out, &["read"])).status.success());

    for command in ["read", "write", "purge"] {
        let skipped = run(&cli(&www, &out, &[command, "--skip-files", "database"]));
        assert_handled_failure(&skipped);
        assert!(stderr(&skipped).contains("RM2K"), "{command}: {}", stderr(&skipped));
    }
}

#[test]
fn database_skip_is_accepted_on_rm2k() {
    let root = TempDir::new().unwrap();
    let game = rm2k_fixture(root.path(), "game");
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let read = run(&cli(&game, &out, &["read", "--skip-files", "database"]));
    assert!(read.status.success(), "{}", stderr(&read));
    assert!(!out.join("translation/terms.txt").exists());
    assert!(!out.join("translation/battlecommands.txt").exists());
}

#[test]
fn append_skips_loading_translation_for_unchanged_items() {
    let root = TempDir::new().unwrap();
    let game = mv_fixture(root.path());
    fs::write(game.join("data/Items.json"), r#"[null,{"id":1,"name":"Potion"}]"#).unwrap();
    let read = run(&cli(&game, &game, &["read"]));
    assert!(read.status.success(), "{}", stderr(&read));

    // Invalid UTF-8 would fail the run if append loaded the translation.
    let items = game.join("translation/items.txt");
    fs::write(&items, [0xff]).unwrap();
    let append = run(&cli(&game, &game, &["read", "-r", "append"]));
    assert!(append.status.success(), "{}", stderr(&append));
    assert_eq!(fs::read(items).unwrap(), [0xff]);
}

#[test]
fn append_with_ignore_accepts_a_missing_ignore_file() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let append = run(&cli(&www, &out, &["read", "--mode", "append", "--ignore"]));

    assert!(append.status.success(), "{}", stderr(&append));
}

#[test]
fn archive_decrypt_writes_beside_a_bare_file_name() {
    let root = TempDir::new().unwrap();
    let game = root.path().join("game");
    fs::create_dir_all(game.join("Data")).unwrap();
    fs::write(game.join("Data/Actors.rvdata2"), b"actors").unwrap();

    let encrypt = run(&[
        "-i".into(),
        game.display().to_string(),
        "archive".into(),
        "encrypt".into(),
        "--engine".into(),
        "vx".into(),
    ]);
    assert!(encrypt.status.success(), "{}", stderr(&encrypt));
    assert!(String::from_utf8_lossy(&encrypt.stdout).contains("Elapsed:"));

    let work = root.path().join("work");
    fs::create_dir_all(&work).unwrap();
    fs::copy(game.join("Game.rgss2a"), work.join("Game.rgss2a")).unwrap();
    let decrypt = Command::new(BIN)
        .current_dir(&work)
        .args(["-i", "Game.rgss2a", "archive", "decrypt"])
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert!(decrypt.status.success(), "{}", stderr(&decrypt));
    assert_eq!(fs::read(work.join("Data/Actors.rvdata2")).unwrap(), b"actors");
}

#[test]
fn archive_encrypt_over_a_directory_fails() {
    let root = TempDir::new().unwrap();
    let game = root.path().join("game");
    fs::create_dir_all(game.join("Data")).unwrap();
    fs::write(game.join("Data/Actors.rvdata2"), b"actors").unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(out.join("Game.rgss2a")).unwrap();

    // "Y" answers the overwrite prompt, which the existing directory triggers.
    let encrypt = run_with_stdin(&cli(&game, &out, &["archive", "encrypt", "--engine", "vx"]), "Y\n");

    assert_handled_failure(&encrypt);
    assert!(out.join("Game.rgss2a").is_dir());
}

#[test]
fn asset_runs_without_a_game_directory() {
    let root = TempDir::new().unwrap();
    let empty = root.path().join("empty");
    fs::create_dir_all(&empty).unwrap();

    let asset = run(&[
        "-i".into(),
        empty.display().to_string(),
        "asset".into(),
        "decrypt".into(),
    ]);

    assert!(asset.status.success(), "{}", stderr(&asset));
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
}

#[test]
fn archive_decrypt_of_a_missing_input_fails() {
    let root = TempDir::new().unwrap();
    let missing = root.path().join("missing");

    let decrypt = run(&[
        "-i".into(),
        missing.display().to_string(),
        "archive".into(),
        "decrypt".into(),
    ]);

    assert_handled_failure(&decrypt);
}

#[test]
fn unknown_subcommand_exits_non_zero() {
    let output = run(&["bogus".into()]);

    // clap's usage error exits 2 and prints the usage.
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("Usage:"), "{}", stderr(&output));
}

#[test]
fn force_read_with_silent_overwrites_without_prompting() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let initial = run(&cli(&www, &out, &["read"]));
    assert!(initial.status.success(), "{}", stderr(&initial));
    let system_txt = out.join("translation/system.txt");
    let first = fs::read_to_string(&system_txt).unwrap();
    fs::write(&system_txt, "kept").unwrap();

    // Stdin is null, so a prompt would read nothing and abort the run.
    let forced = run(&cli(&www, &out, &["read", "--mode", "force", "--silent"]));

    assert!(forced.status.success(), "{}", stderr(&forced));
    assert_eq!(
        String::from_utf8_lossy(&forced.stdout).lines().count(),
        String::from_utf8_lossy(&initial.stdout).lines().count()
    );
    assert_eq!(fs::read_to_string(&system_txt).unwrap(), first);
}

#[test]
fn format_flags_set_the_markers_in_translation_files() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    // Plugin parameters are the strings that get their line breaks normalized to the marker.
    fs::write(
        www.join("js/plugins.js"),
        r#"var $plugins = [{"name":"Test","status":true,"description":"","parameters":{"Text":"Line1\nLine2"}}];"#,
    )
    .unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let read = run(&cli(
        &www,
        &out,
        &[
            "read",
            "--line-separator",
            "<|>",
            "--line-break",
            "<br>",
            "--comment-prefix",
            "<?>",
        ],
    ));

    assert!(read.status.success(), "{}", stderr(&read));
    let system = fs::read_to_string(out.join("translation/system.txt")).unwrap();
    assert!(system.contains("<?>ID<|>8"), "{system}");
    assert!(system.contains("Test Game<|>"), "{system}");
    let plugins = fs::read_to_string(out.join("translation/plugins.txt")).unwrap();
    assert!(plugins.contains("Line1<br>Line2"), "{plugins}");
}

#[test]
fn append_with_ignore_runs_when_the_ignore_file_exists() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();
    assert!(run(&cli(&www, &out, &["read"])).status.success());
    let translation = out.join("translation");
    // ID 8 is the game title in System's entries. Append keeps lines already in the translation files, so the
    // ignore entry only has to pass the file check here, not change the output.
    fs::write(
        translation.join(".rvpacker-ignore"),
        "<!>Ignore Entry<#>System: 8\nTest Game\n",
    )
    .unwrap();

    let append = run(&cli(&www, &out, &["read", "--mode", "append", "--ignore"]));

    assert!(append.status.success(), "{}", stderr(&append));
    assert!(!stderr(&append).contains(".rvpacker-ignore"), "{}", stderr(&append));
}

#[test]
fn read_with_ignore_drops_the_listed_lines() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    let translation = out.join("translation");
    fs::create_dir_all(&translation).unwrap();
    fs::write(
        translation.join(".rvpacker-ignore"),
        "<!>Ignore Entry<#>System: 8\nTest Game\n",
    )
    .unwrap();

    let read = run(&cli(&www, &out, &["read", "--ignore"]));

    assert!(read.status.success(), "{}", stderr(&read));
    let system = fs::read_to_string(translation.join("system.txt")).unwrap();
    // The other entries are still written, and the ignored title line is gone with its section.
    assert!(system.contains("Currency Unit"), "{system}");
    assert!(!system.contains("Test Game"), "{system}");
}

#[test]
fn probe_ini_title_prints_the_decoded_title_only() {
    let root = TempDir::new().unwrap();
    let game = root.path().join("game");
    fs::create_dir_all(game.join("Data")).unwrap();
    fs::write(game.join("Data/System.rxdata"), b"").unwrap();
    fs::write(game.join("Game.ini"), "[Game]\nTitle=Hero\n").unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let probe = run(&cli(&game, &out, &["read", "--probe-ini-title", "shift_jis"]));

    assert!(probe.status.success(), "{}", stderr(&probe));
    assert_eq!(String::from_utf8_lossy(&probe.stdout).lines().next(), Some("Hero"));
    assert!(stderr(&probe).trim().is_empty(), "{}", stderr(&probe));
    assert!(!out.join("translation").exists());

    // A lone Shift_JIS lead byte doesn't decode, so the probe warns.
    fs::write(game.join("Game.ini"), b"[Game]\nTitle=\x81\n").unwrap();
    let garbled = run(&cli(&game, &out, &["read", "--probe-ini-title", "shift_jis"]));

    assert!(garbled.status.success(), "{}", stderr(&garbled));
    assert!(!stderr(&garbled).trim().is_empty());
}

#[test]
fn serde_export_runs_from_the_cli() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();
    assert!(run(&cli(&www, &out, &["read"])).status.success());

    let export = run(&cli(&www, &out, &["serde", "export", "json"]));

    assert!(export.status.success(), "{}", stderr(&export));
    let exported = fs::read_dir(out.join("serde"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .any(|path| path.extension().is_some_and(|ext| ext == "json"));
    assert!(exported, "no .json file in serde/");
}

#[test]
fn asset_decrypt_writes_beside_a_bare_file_name() {
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const PLAIN: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDRbody";
    let root = TempDir::new().unwrap();
    let src = root.path().join("src");
    let work = root.path().join("work");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&work).unwrap();
    fs::write(src.join("a.png"), PLAIN).unwrap();
    let source = src.join("a.png").display().to_string();
    let work_arg = work.display().to_string();

    // Encrypt into `work` so the decrypt below has a bare `a.rpgmvp` to read from the working directory.
    let encrypt = Command::new(BIN)
        .args([
            "-o",
            work_arg.as_str(),
            "asset",
            "encrypt",
            "--file",
            source.as_str(),
            "--key",
            KEY,
            "--engine",
            "mv",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(encrypt.status.success(), "{}", stderr(&encrypt));

    let decrypt = Command::new(BIN)
        .current_dir(&work)
        .args(["asset", "decrypt", "--file", "a.rpgmvp", "--key", KEY])
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert!(decrypt.status.success(), "{}", stderr(&decrypt));
    assert_eq!(fs::read(work.join("a.png")).unwrap(), PLAIN);
}

#[test]
fn serde_respects_custom_markers_from_metadata() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let read = run(&cli(
        &www,
        &out,
        &["--line-separator", "||", "--comment-prefix", "//", "read"],
    ));
    assert!(read.status.success(), "{}", stderr(&read));

    let system_txt = out.join("translation/system.txt");
    let before = fs::read_to_string(&system_txt).unwrap();
    assert!(before.contains("//ID||7"), "{before}");
    assert!(before.contains("G||"), "{before}");
    fs::write(&system_txt, before.replace("G||", "G||Gold")).unwrap();

    let export = run(&cli(&www, &out, &["serde", "export", "json"]));
    assert!(export.status.success(), "{}", stderr(&export));
    let exported = fs::read_to_string(out.join("serde/system.json")).unwrap();
    assert!(exported.contains("\"Gold\""), "{exported}");

    fs::remove_file(&system_txt).unwrap();
    let import = run(&cli(&www, &out, &["serde", "import", "json"]));
    assert!(import.status.success(), "{}", stderr(&import));
    let restored = fs::read_to_string(&system_txt).unwrap();
    assert!(restored.contains("//ID||7"), "{restored}");
    assert!(restored.contains("G||Gold"), "{restored}");
}

#[test]
fn read_refuses_to_change_saved_format_without_rebuilding() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let metadata = www.join("translation/.rvpacker-metadata");
    let read = run(&cli(&www, &www, &["read"]));
    assert!(read.status.success(), "{}", stderr(&read));
    let original = fs::read(&metadata).unwrap();

    for args in [
        &["read", "--line-separator", "|"][..],
        &["read", "-r", "append", "--line-break", "BR"],
        &["read", "-r", "force-append", "-S", "--comment-prefix", "//"],
        &["read", "--duplicate-mode", "remove"],
    ] {
        let failed = run(&cli(&www, &www, args));
        assert_handled_failure(&failed);
        assert!(stderr(&failed).contains("-r force"), "{}", stderr(&failed));
        assert_eq!(fs::read(&metadata).unwrap(), original);
    }

    let force = run(&cli(
        &www,
        &www,
        &["read", "-r", "force", "-S", "--line-separator", "|"],
    ));
    assert!(force.status.success(), "{}", stderr(&force));
    assert!(
        fs::read_to_string(www.join("translation/system.txt"))
            .unwrap()
            .contains("G|")
    );
}

#[test]
fn read_force_append_does_not_prompt_for_overwrite_confirmation() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    assert!(run(&cli(&www, &www, &["read"])).status.success());

    let output = run(&cli(&www, &www, &["read", "-r", "force-append"]));
    assert!(output.status.success(), "{}", stderr(&output));
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(!out.contains("WARNING! Force mode"), "{out}");
}

#[test]
fn rm2k_write_replaces_only_the_encoded_ini_title() {
    let root = TempDir::new().unwrap();
    let game = rm2k_fixture(root.path(), "game");
    let ini = game.join("RPG_RT.ini");
    let source = b"[RPG_RT]\r\nGameTitle=Original\r\nOther=\xff\r\n";
    fs::write(&ini, source).unwrap();
    let read = run(&cli(
        &game,
        &game,
        &["read", "--read-encoding", "utf-8", "--use-ini-title"],
    ));
    assert!(read.status.success(), "{}", stderr(&read));
    let terms = game.join("translation/terms.txt");
    let text = fs::read_to_string(&terms).unwrap();
    fs::write(terms, text.replace("Original<#>", "Original<#>Caf\u{e9}")).unwrap();
    let write = run(&cli(&game, &game, &["write", "--write-encoding", "windows-1252"]));
    assert!(write.status.success(), "{}", stderr(&write));
    assert_eq!(fs::read(ini).unwrap(), source);
    assert_eq!(
        fs::read(game.join("output/RPG_RT.ini")).unwrap(),
        b"[RPG_RT]\r\nGameTitle=Caf\xe9\r\nOther=\xff\r\n"
    );
}

#[test]
fn marker_swap_succeeds_and_invalid_markers_fail_without_panicking() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let swapped = run(&cli(
        &www,
        &out,
        &["--line-separator", r"\#", "--line-break", "<#>", "read"],
    ));
    assert!(swapped.status.success(), "{}", stderr(&swapped));
    let system_txt = fs::read_to_string(out.join("translation/system.txt")).unwrap();
    assert!(system_txt.contains(r"<!>ID\#7"), "{system_txt}");
    assert!(system_txt.contains(r"G\#"), "{system_txt}");

    for bad_args in [
        &["--line-separator", "", "read"][..],
        &["--line-separator", "||", "--line-break", "||", "read"][..],
    ] {
        let out_bad = root.path().join("out_bad");
        fs::create_dir_all(&out_bad).unwrap();
        let failed = run(&cli(&www, &out_bad, bad_args));
        assert!(!failed.status.success());
        let err = stderr(&failed);
        assert!(!err.contains("panicked at"), "{err}");
    }
}

#[test]
fn json_generate_respects_metadata_markers_and_read_encoding() {
    let root = TempDir::new().unwrap();
    let game = root.path().join("xp");
    let data = game.join("Data");
    let seed_json = root.path().join("seed");
    let out = root.path().join("out");
    fs::create_dir_all(&seed_json).unwrap();
    fs::create_dir_all(&out).unwrap();

    let sjis_script = "<!>SCRIPT<#>1<#>テスト\nputs '日本語'\n";
    // Write a Shift-JIS encoded Scripts.rxdata via `json::write`, plus a minimal Marshal `nil` System.rxdata.
    fs::write(seed_json.join("Scripts.rb"), sjis_script).unwrap();
    rvpacker_lib::json::write(
        &seed_json,
        &data,
        rvpacker_lib::EngineType::XP,
        Some(encoding_rs::SHIFT_JIS),
    )
    .unwrap();
    fs::write(data.join("System.rxdata"), b"\x04\x080").unwrap();

    let read = run(&cli(
        &game,
        &out,
        &[
            "--read-encoding",
            "shift_jis",
            "--line-separator",
            "||",
            "--comment-prefix",
            "//",
            "read",
            "--skip-files",
            "map,actors,armors,classes,commonevents,enemies,items,skills,states,system,troops,weapons",
        ],
    ));
    assert!(read.status.success(), "{}", stderr(&read));

    let json_gen = run(&cli(&game, &out, &["json", "generate"]));
    assert!(json_gen.status.success(), "{}", stderr(&json_gen));

    let rb = fs::read_to_string(out.join("json/Scripts.rb")).unwrap();
    assert!(rb.contains("//SCRIPT||1||テスト"), "{rb}");
    assert!(rb.contains("puts '日本語'"), "{rb}");
}

#[test]
fn serde_matches_uppercase_extensions() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let read = run(&cli(&www, &out, &["read"]));
    assert!(read.status.success(), "{}", stderr(&read));

    let txt_upper = out.join("translation/SYSTEM.TXT");
    fs::rename(out.join("translation/system.txt"), &txt_upper).unwrap();

    let export = run(&cli(&www, &out, &["serde", "export", "json"]));
    assert!(export.status.success(), "{}", stderr(&export));

    let json_upper = out.join("serde/SYSTEM.JSON");
    fs::rename(out.join("serde/SYSTEM.json"), &json_upper).unwrap();

    let import = run(&cli(&www, &out, &["serde", "import", "json"]));
    assert!(import.status.success(), "{}", stderr(&import));
    assert!(out.join("translation/SYSTEM.txt").is_file());
}

#[test]
fn rm2k_json_generate_ignores_corrupt_metadata() {
    let root = TempDir::new().unwrap();
    let game = root.path().join("game");
    let out = root.path().join("out");
    fs::create_dir_all(&game).unwrap();
    fs::create_dir_all(out.join("translation")).unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/RM2K");
    fs::copy(fixtures.join("RPG_RT.ldb"), game.join("RPG_RT.ldb")).unwrap();
    fs::copy(fixtures.join("RPG_RT.lmt"), game.join("RPG_RT.lmt")).unwrap();
    fs::write(out.join("translation/.rvpacker-metadata"), "{NOT VALID JSON").unwrap();

    let res = run(&cli(&game, &out, &["json", "generate"]));
    assert!(res.status.success(), "{}", stderr(&res));
    assert!(out.join("json/RPG_RT.ldb.json").is_file());
}

#[test]
fn serde_export_writes_nothing_when_a_file_fails() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    let translation = out.join("translation");
    fs::create_dir_all(&translation).unwrap();
    fs::write(translation.join("actors.txt"), "Hero<#>Heros").unwrap();
    fs::write(translation.join("zz_bad.txt"), [0xff, 0xfe]).unwrap();

    let res = run(&cli(&www, &out, &["serde", "export", "json"]));
    assert!(!res.status.success());
    assert!(!out.join("serde/actors.json").exists());
}

#[test]
fn read_rejects_read_encoding_and_map_events_drift_without_force() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let first = run(&cli(&www, &out, &["--read-encoding", "shift_jis", "read"]));
    assert!(first.status.success(), "{}", stderr(&first));

    let enc_drift = run(&cli(&www, &out, &["--read-encoding", "windows-1251", "read"]));
    assert!(!enc_drift.status.success());
    assert!(stderr(&enc_drift).contains("read encoding"), "{}", stderr(&enc_drift));

    let map_drift = run(&cli(&www, &out, &["read", "--map-events"]));
    assert!(!map_drift.status.success());
    assert!(stderr(&map_drift).contains("--map-events"), "{}", stderr(&map_drift));
}

#[test]
fn skip_maps_and_skip_events_work_end_to_end() {
    let root = TempDir::new().unwrap();
    let www = mv_fixture(root.path());
    fs::write(
        www.join("data/MapInfos.json"),
        r#"[null,{"id":1,"name":"Map One","order":1},{"id":2,"name":"Map Two","order":2}]"#,
    )
    .unwrap();
    fs::write(
        www.join("data/Map001.json"),
        r#"{"displayName":"First Map","events":[null]}"#,
    )
    .unwrap();
    fs::write(
        www.join("data/Map002.json"),
        r#"{"displayName":"Second Map","events":[null]}"#,
    )
    .unwrap();
    fs::write(
        www.join("data/Actors.json"),
        r#"[null,{"id":1,"name":"Hero One","nickname":"","profile":""},{"id":2,"name":"Hero Two","nickname":"","profile":""}]"#,
    )
    .unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let res = run(&cli(
        &www,
        &out,
        &["read", "--skip-maps", "1", "--skip-events", "actors:1"],
    ));
    assert!(res.status.success(), "{}", stderr(&res));

    let maps = fs::read_to_string(out.join("translation/maps.txt")).unwrap();
    assert!(!maps.contains("First Map<#>"), "{maps}");
    assert!(maps.contains("Second Map<#>"), "{maps}");
    let actors = fs::read_to_string(out.join("translation/actors.txt")).unwrap();
    assert!(!actors.contains("Hero One<#>"), "{actors}");
    assert!(actors.contains("Hero Two<#>"), "{actors}");
}

#[test]
fn use_ini_title_without_read_encoding_warns_and_succeeds() {
    let root = TempDir::new().unwrap();
    let game = root.path().join("vx_game");
    fs::create_dir_all(game.join("Data")).unwrap();
    fs::write(game.join("Game.ini"), "[Game]\r\nTitle=Demo\r\n").unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/RMVXACE/Data/System.rvdata2"),
        game.join("Data/System.rvdata2"),
    )
    .unwrap();
    let out = root.path().join("out");
    fs::create_dir_all(&out).unwrap();

    let res = run(&cli(
        &game,
        &out,
        &["read", "--use-ini-title", "--skip-files", "map,scripts"],
    ));
    assert!(res.status.success(), "{}", stderr(&res));
    let combined = format!("{}{}", String::from_utf8_lossy(&res.stdout), stderr(&res));
    assert!(
        combined.to_ascii_lowercase().contains("read-encoding") || combined.to_ascii_lowercase().contains("encoding"),
        "{combined}"
    );
}
