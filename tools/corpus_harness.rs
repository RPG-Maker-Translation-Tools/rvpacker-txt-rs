#![allow(clippy::too_many_lines)]

use encoding_rs::{EUC_KR, Encoding, GBK, SHIFT_JIS, UTF_8, WINDOWS_1251, WINDOWS_1252};
use fenriir::game::{DataFiles, Game};
use rvpacker_txt_rs_lib::{BaseFlags, DuplicateMode, EngineType, Mode, Processor};
use std::{
    env,
    fs::{self, File},
    io::Write as _,
    path::{Component, Path, PathBuf},
    process::Command,
    time::Instant,
};

const ENCODING_FALLBACKS: &[Option<&'static Encoding>] = &[
    None,
    Some(SHIFT_JIS),
    Some(WINDOWS_1251),
    Some(GBK),
    Some(EUC_KR),
    Some(WINDOWS_1252),
];

const ENCRYPTED_IMAGE_EXTS: &[&str] = &["rpgmvp", "png_"];
const ENCRYPTED_AUDIO_EXTS: &[&str] = &["rpgmvo", "ogg_", "rpgmvm", "m4a_"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CorpusKind {
    Wolf,
    Mv,
    Mz,
    Xp,
    Vx,
    VxAce,
}

impl CorpusKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Wolf => "WOLF",
            Self::Mv => "MV",
            Self::Mz => "MZ",
            Self::Xp => "XP",
            Self::Vx => "VX",
            Self::VxAce => "VXAce",
        }
    }

    const fn archive_ext(self) -> Option<&'static str> {
        match self {
            Self::Xp => Some("rgssad"),
            Self::Vx => Some("rgss2a"),
            Self::VxAce => Some("rgss3a"),
            _ => None,
        }
    }

    const fn system_file(self) -> Option<&'static str> {
        match self {
            Self::Mv | Self::Mz => Some("System.json"),
            Self::Xp => Some("System.rxdata"),
            Self::Vx => Some("System.rvdata"),
            Self::VxAce => Some("System.rvdata2"),
            Self::Wolf => None,
        }
    }

    const fn scripts_file(self) -> Option<&'static str> {
        match self {
            Self::Xp => Some("Scripts.rxdata"),
            Self::Vx => Some("Scripts.rvdata"),
            Self::VxAce => Some("Scripts.rvdata2"),
            _ => None,
        }
    }

    const fn archive_engine_arg(self) -> Option<&'static str> {
        match self {
            Self::Xp => Some("xp"),
            Self::Vx => Some("vx"),
            Self::VxAce => Some("vxace"),
            _ => None,
        }
    }

    const fn asset_engine_arg(self) -> Option<&'static str> {
        match self {
            Self::Mv => Some("mv"),
            Self::Mz => Some("mz"),
            _ => None,
        }
    }
}

struct Config {
    cli_bin: PathBuf,
    only: Option<String>,
    limit: Option<usize>,
    fail_fast: bool,
    bench: bool,
    log_path: Option<PathBuf>,
}

fn clean_dir(dir: &Path) {
    if dir.exists() {
        let _ = fs::remove_dir_all(dir);
    }
}

fn reset_dir(dir: &Path) -> Result<(), String> {
    clean_dir(dir);
    fs::create_dir_all(dir).map_err(|e| format!("create_dir_all failed: {e}"))
}

fn find_child_icase(dir: &Path, target: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(target))
        {
            return Some(entry.path());
        }
    }
    None
}

fn find_archives_in(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut matches: Vec<PathBuf> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        })
        .collect();
    // Prefer `Game.rgss*` over launcher or auxiliary archives.
    matches.sort_by_key(|p| {
        let is_game = p
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("Game"));
        (!is_game, p.file_name().map(std::ffi::OsStr::to_os_string))
    });
    matches
}

fn has_wolf_markers(dir: &Path) -> bool {
    if find_child_icase(dir, "Data.wolf").is_some_and(|p| p.is_file()) {
        return true;
    }
    if let Some(data) = find_child_icase(dir, "Data").filter(|p| p.is_dir()) {
        if find_child_icase(&data, "BasicData.wolf").is_some_and(|p| p.is_file())
            || find_child_icase(&data, "MapData.wolf").is_some_and(|p| p.is_file())
        {
            return true;
        }
        if let Some(basic) = find_child_icase(&data, "BasicData").filter(|p| p.is_dir())
            && (find_child_icase(&basic, "Game.dat").is_some_and(|p| p.is_file())
                || find_child_icase(&basic, "DataBase.dat").is_some_and(|p| p.is_file()))
        {
            return true;
        }
    }
    false
}

fn is_game_root(dir: &Path, kind: CorpusKind) -> bool {
    match kind {
        CorpusKind::Wolf => has_wolf_markers(dir),
        CorpusKind::Mv | CorpusKind::Mz => find_child_icase(dir, "data")
            .filter(|p| p.is_dir())
            .and_then(|d| find_child_icase(&d, "System.json"))
            .is_some_and(|p| p.is_file()),
        CorpusKind::Xp | CorpusKind::Vx | CorpusKind::VxAce => {
            let has_loose_full = kind.system_file().zip(kind.scripts_file()).is_some_and(|(sys, scr)| {
                find_child_icase(dir, "Data").filter(|p| p.is_dir()).is_some_and(|d| {
                    find_child_icase(&d, sys).is_some_and(|p| p.is_file())
                        && find_child_icase(&d, scr).is_some_and(|p| p.is_file())
                })
            });
            let has_arch = kind
                .archive_ext()
                .is_some_and(|ext| !find_archives_in(dir, ext).is_empty());
            has_loose_full || has_arch
        }
    }
}

fn discover_games(root: &Path, kind: CorpusKind) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if !root.is_dir() {
        return found;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if dir != root && is_game_root(&dir, kind) {
            found.push(dir);
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        subdirs.sort();
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }
    found.sort();
    found
}

fn run_cli(bin: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| format!("spawn cli failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        let cmd = args.first().copied().unwrap_or("cli");
        // Keep stderr concise and avoid echoing full corpus paths.
        let reason = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("non-zero exit")
            .split(": ")
            .last()
            .unwrap_or("error")
            .to_owned();
        Err(format!("{cmd} failed ({}): {reason}", output.status))
    }
}

fn list_txt_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
        })
        .collect();
    files.sort();
    files
}

#[derive(Clone, Copy)]
enum FillMode<'a> {
    All(&'a str),
    MultiColumn,
    Half(&'a str),
}

fn fill_translations(translation_dir: &Path, mode: FillMode<'_>) -> Result<usize, String> {
    fill_translations_with(translation_dir, mode, "<#>", "<!>")
}

fn fill_translations_with(
    translation_dir: &Path,
    mode: FillMode<'_>,
    sep: &str,
    comment_prefix: &str,
) -> Result<usize, String> {
    let mut rows_filled = 0;
    let mut row_idx = 0usize;

    for path in list_txt_files(translation_dir) {
        let content = fs::read_to_string(&path).map_err(|e| format!("read txt failed: {e}"))?;
        let mut out = String::with_capacity(content.len() + 256);

        for line in content.lines() {
            if !line.starts_with(comment_prefix)
                && let Some((source, _)) = line.split_once(sep)
            {
                let cur = row_idx;
                row_idx += 1;
                match mode {
                    FillMode::All(suffix) => {
                        out.push_str(source);
                        out.push_str(sep);
                        out.push_str(source);
                        out.push_str(suffix);
                        rows_filled += 1;
                    }
                    FillMode::MultiColumn => {
                        out.push_str(source);
                        out.push_str(sep);
                        out.push_str(source);
                        out.push_str(" [C1]");
                        out.push_str(sep);
                        out.push_str(source);
                        out.push_str(" [C2]");
                        rows_filled += 1;
                    }
                    FillMode::Half(suffix) => {
                        out.push_str(source);
                        out.push_str(sep);
                        if cur.is_multiple_of(2) {
                            out.push_str(source);
                            out.push_str(suffix);
                            rows_filled += 1;
                        }
                    }
                }
            } else {
                out.push_str(line);
            }
            out.push('\n');
        }

        fs::write(&path, out).map_err(|e| format!("write txt failed: {e}"))?;
    }

    Ok(rows_filled)
}

fn validate_fresh_txt(translation_dir: &Path, sep: &str, comment_prefix: &str) -> Result<(), String> {
    for path in list_txt_files(translation_dir) {
        let content = fs::read_to_string(&path).map_err(|e| format!("read txt failed: {e}"))?;
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file.txt");
        for (idx, line) in content.lines().enumerate() {
            if line.is_empty() {
                continue;
            }
            if line.contains('\r') {
                return Err(format!("{fname}:{}: stray CR in freshly read txt", idx + 1));
            }
            if line.starts_with(comment_prefix) {
                if line.matches(comment_prefix).count() != 1 {
                    return Err(format!(
                        "{fname}:{}: comment line has multiple comment prefixes",
                        idx + 1
                    ));
                }
            } else {
                if line.contains(comment_prefix) {
                    return Err(format!("{fname}:{}: translation line contains comment prefix", idx + 1));
                }
                let sep_count = line.matches(sep).count();
                if sep_count != 1 {
                    return Err(format!(
                        "{fname}:{}: freshly read line has {sep_count} separators (expected 1)",
                        idx + 1
                    ));
                }
                let Some(source) = line.strip_suffix(sep) else {
                    return Err(format!(
                        "{fname}:{}: freshly read line has non-empty translation column",
                        idx + 1
                    ));
                };
                if source.is_empty() {
                    return Err(format!("{fname}:{}: freshly read line has empty source", idx + 1));
                }
            }
        }
    }
    Ok(())
}

fn validate_multi_column_txt(translation_dir: &Path, sep: &str, comment_prefix: &str) -> Result<(), String> {
    for path in list_txt_files(translation_dir) {
        let content = fs::read_to_string(&path).map_err(|e| format!("read txt failed: {e}"))?;
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file.txt");
        for (idx, line) in content.lines().enumerate() {
            if line.is_empty() || line.starts_with(comment_prefix) {
                continue;
            }
            let sep_count = line.matches(sep).count();
            if sep_count != 2 {
                return Err(format!(
                    "{fname}:{}: multi-column line has {sep_count} separators after append (expected 2)",
                    idx + 1
                ));
            }
        }
    }
    Ok(())
}

fn validate_purged_txt(
    translation_dir: &Path,
    sep: &str,
    comment_prefix: &str,
    skipped_sections: &[(&str, &str)],
) -> Result<(), String> {
    let id_prefix = format!("{comment_prefix}ID{sep}");
    for path in list_txt_files(translation_dir) {
        let content = fs::read_to_string(&path).map_err(|e| format!("read txt failed: {e}"))?;
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file.txt");
        let mut current_id = "";
        for (idx, line) in content.lines().enumerate() {
            if line.is_empty() {
                continue;
            }
            if let Some(id) = line.strip_prefix(&id_prefix) {
                current_id = id.trim();
                continue;
            }
            if line.starts_with(comment_prefix) {
                continue;
            }
            // `system.txt` intentionally keeps the Game Title section (id 8) unpurged, and skipped sections stay untouched.
            if (fname.eq_ignore_ascii_case("system.txt") && current_id == "8")
                || skipped_sections
                    .iter()
                    .any(|(f, id)| fname.eq_ignore_ascii_case(f) && current_id == *id)
            {
                continue;
            }
            if line.ends_with(sep) {
                return Err(format!("{fname}:{}: untranslated row remained after purge", idx + 1));
            }
        }
    }
    Ok(())
}

fn snapshot_txt_nonempty_lines(translation_dir: &Path) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut snap = Vec::new();
    for path in list_txt_files(translation_dir) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
        let content = fs::read_to_string(&path).map_err(|e| format!("read txt failed: {e}"))?;
        let lines = content.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
        snap.push((name, lines));
    }
    Ok(snap)
}

fn validate_serde_exports(serde_dir: &Path, fmt: &str) -> Result<(), String> {
    let mut count = 0usize;
    let entries = fs::read_dir(serde_dir).map_err(|e| format!("read_dir serde failed: {e}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file()
            || !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(fmt))
        {
            continue;
        }
        count += 1;
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("export");
        match fmt {
            "json" => {
                let text = fs::read_to_string(&path).map_err(|e| format!("read {fname}: {e}"))?;
                let val: serde_json::Value =
                    serde_json::from_str(&text).map_err(|e| format!("{fname}: invalid JSON: {e}"))?;
                let arr = val
                    .as_array()
                    .ok_or_else(|| format!("{fname}: JSON root is not an array"))?;
                for (i, item) in arr.iter().enumerate() {
                    let obj = item
                        .as_object()
                        .ok_or_else(|| format!("{fname}[{i}]: entry is not an object"))?;
                    match obj.get("type").and_then(serde_json::Value::as_str) {
                        Some("comment") => {
                            if !obj.get("text").is_some_and(serde_json::Value::is_string) {
                                return Err(format!("{fname}[{i}]: comment missing string `text`"));
                            }
                        }
                        Some("translation") => {
                            if !obj.get("source").is_some_and(serde_json::Value::is_string) {
                                return Err(format!("{fname}[{i}]: translation missing string `source`"));
                            }
                            let trs = obj
                                .get("translations")
                                .and_then(serde_json::Value::as_array)
                                .ok_or_else(|| format!("{fname}[{i}]: missing `translations` array"))?;
                            if !trs.iter().all(serde_json::Value::is_string) {
                                return Err(format!("{fname}[{i}]: non-string in `translations`"));
                            }
                        }
                        other => return Err(format!("{fname}[{i}]: invalid entry type {other:?}")),
                    }
                }
            }
            "csv" => {
                let text = fs::read_to_string(&path).map_err(|e| format!("read {fname}: {e}"))?;
                let header = text.lines().next().ok_or_else(|| format!("{fname}: empty CSV"))?;
                if !header.starts_with("type,source,translation_count") {
                    return Err(format!("{fname}: unexpected CSV header `{header}`"));
                }
            }
            "xml" => {
                let text = fs::read_to_string(&path).map_err(|e| format!("read {fname}: {e}"))?;
                let trimmed = text.trim();
                let body = if let Some(rest) = trimmed.strip_prefix("<?xml") {
                    rest.split_once("?>")
                        .map(|(_, after)| after.trim())
                        .ok_or_else(|| format!("{fname}: malformed XML declaration"))?
                } else {
                    trimmed
                };
                if !(body == "<entries/>" || (body.starts_with("<entries>") && body.ends_with("</entries>"))) {
                    return Err(format!("{fname}: XML root is not `<entries>`"));
                }
            }
            "xlsx" => {
                let bytes = fs::read(&path).map_err(|e| format!("read {fname}: {e}"))?;
                if !bytes.starts_with(b"PK\x03\x04") {
                    return Err(format!("{fname}: XLSX missing ZIP/OOXML header"));
                }
            }
            "yaml" => {
                let text = fs::read_to_string(&path).map_err(|e| format!("read {fname}: {e}"))?;
                let trimmed = text.trim();
                if !(trimmed == "[]" || trimmed.starts_with("- type:")) {
                    return Err(format!("{fname}: YAML does not start with sequence of typed entries"));
                }
            }
            _ => {}
        }
    }
    if count == 0 {
        return Err(format!("serde export {fmt} produced 0 files"));
    }
    Ok(())
}

fn find_sample_encrypted_assets(game_root: &Path, max_each: usize) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut imgs = Vec::new();
    let mut audios = Vec::new();
    let mut stack = vec![game_root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if imgs.len() >= max_each && audios.len() >= max_each {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut items: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        items.sort();
        for path in items {
            if path.is_dir() {
                stack.push(path);
            } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if imgs.len() < max_each
                    && ENCRYPTED_IMAGE_EXTS
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(ext))
                {
                    imgs.push(path);
                } else if audios.len() < max_each
                    && ENCRYPTED_AUDIO_EXTS
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(ext))
                {
                    audios.push(path);
                }
            }
        }
    }

    (imgs, audios)
}

fn test_mv_mz_assets(bin: &Path, kind: CorpusKind, game_root: &Path, work: &Path) -> Result<String, String> {
    let Some(engine_arg) = kind.asset_engine_arg() else {
        return Ok(String::new());
    };
    let asset_work = work.join("asset_test");
    reset_dir(&asset_work)?;

    let mut notes = Vec::new();
    let mut key: Option<String> = None;

    if let Some(data_dir) = find_child_icase(game_root, "data")
        && let Some(sys_json) = find_child_icase(&data_dir, "System.json")
        && let Ok(text) = fs::read_to_string(&sys_json)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
        && val["encryptionKey"].as_str().is_some_and(|k| !k.is_empty())
    {
        let sys_str = sys_json.to_string_lossy().into_owned();
        let out = run_cli(bin, &["asset", "extract-key", "--file", &sys_str])?;
        if let Some(extracted) = out.lines().find_map(|line| line.strip_prefix("Encryption key: ")) {
            key = Some(extracted.trim().to_owned());
            notes.push("sys-key");
        }
    }

    let (imgs, audios) = find_sample_encrypted_assets(game_root, 3);
    let mut tested = 0usize;
    let batch_in = asset_work.join("batch_in");
    let batch_dec = asset_work.join("batch_dec");
    let batch_enc = asset_work.join("batch_enc");
    fs::create_dir_all(&batch_in).map_err(|e| format!("mkdir batch_in: {e}"))?;

    for group in [&imgs, &audios] {
        for sample in group {
            let sample_str = sample.to_string_lossy().into_owned();
            let Ok(file_key_out) = run_cli(bin, &["asset", "extract-key", "--file", &sample_str]) else {
                continue;
            };
            let Some(file_key) = file_key_out
                .lines()
                .find_map(|line| line.strip_prefix("Encryption key: "))
                .map(|s| s.trim().to_owned())
            else {
                continue;
            };
            if key.is_none() {
                key = Some(file_key.clone());
            }

            let dec_dir = asset_work.join(format!("single_dec_{tested}"));
            let enc_dir = asset_work.join(format!("single_enc_{tested}"));
            let dec_str = dec_dir.to_string_lossy().into_owned();
            let enc_str = enc_dir.to_string_lossy().into_owned();
            run_cli(bin, &["asset", "decrypt", "--file", &sample_str, "-o", &dec_str])?;

            let dec_file = fs::read_dir(&dec_dir)
                .map_err(|e| format!("read_dir failed: {e}"))?
                .flatten()
                .map(|e| e.path())
                .find(|p| p.is_file())
                .ok_or_else(|| "no decrypted asset produced".to_owned())?;
            let dec_file_str = dec_file.to_string_lossy().into_owned();

            run_cli(
                bin,
                &[
                    "asset",
                    "encrypt",
                    "--engine",
                    engine_arg,
                    "--key",
                    &file_key,
                    "--file",
                    &dec_file_str,
                    "-o",
                    &enc_str,
                ],
            )?;

            if let Some(name) = sample.file_name() {
                let _ = fs::copy(sample, batch_in.join(name));
            }
            tested += 1;
            break;
        }
    }

    if tested > 0 {
        let bi = batch_in.to_string_lossy().into_owned();
        let bd = batch_dec.to_string_lossy().into_owned();
        let be = batch_enc.to_string_lossy().into_owned();
        run_cli(bin, &["asset", "decrypt", "-i", &bi, "-o", &bd])?;
        if let Some(ref k) = key {
            run_cli(bin, &["asset", "decrypt", "-i", &bi, "-o", &bd, "--key", k, "--force"])?;
            run_cli(
                bin,
                &[
                    "asset", "encrypt", "-i", &bd, "-o", &be, "--engine", engine_arg, "--key", k,
                ],
            )?;
        }
        notes.push("dec+enc");
    }

    Ok(if notes.is_empty() {
        "assets:none".to_owned()
    } else {
        format!("assets:{}({tested})", notes.join("+"))
    })
}

fn decrypt_archive_if_needed(
    bin: &Path,
    kind: CorpusKind,
    game_root: &Path,
    work: &Path,
    repack_check: bool,
) -> Result<(Option<PathBuf>, Option<&'static Encoding>, String), String> {
    let Some(ext) = kind.archive_ext() else {
        return Ok((None, None, String::new()));
    };
    let archives = find_archives_in(game_root, ext);
    if archives.is_empty() {
        return Ok((None, None, "archive:none".to_owned()));
    }
    let engine_arg = kind.archive_engine_arg().unwrap();
    let sys = kind.system_file().unwrap();

    let arch_work = work.join("archive_test");
    reset_dir(&arch_work)?;
    let dec_dir = arch_work.join("dec");
    let dec_str = dec_dir.to_string_lossy().into_owned();

    let mut chosen_enc = UTF_8;
    let mut extracted_ok = false;

    'arch: for archive_path in &archives {
        let arch_str = archive_path.to_string_lossy().into_owned();
        for enc_opt in ENCODING_FALLBACKS {
            let enc = enc_opt.unwrap_or(UTF_8);
            reset_dir(&dec_dir)?;
            let res = run_cli(
                bin,
                &[
                    "archive",
                    "decrypt",
                    "-i",
                    &arch_str,
                    "-o",
                    &dec_str,
                    "--encoding",
                    enc.name(),
                ],
            );
            if res.is_ok()
                && find_child_icase(&dec_dir, "Data")
                    .and_then(|d| find_child_icase(&d, sys))
                    .is_some_and(|p| p.is_file())
            {
                chosen_enc = enc;
                extracted_ok = true;
                break 'arch;
            }
        }
    }

    if !extracted_ok {
        return Err("archive decrypt failed to extract Data/System".to_owned());
    }

    if let Some(ini) = find_child_icase(game_root, "Game.ini") {
        let _ = fs::copy(&ini, dec_dir.join(ini.file_name().unwrap()));
    }

    if repack_check {
        let repack_dir = arch_work.join("repack");
        let redec_dir = arch_work.join("redec");
        let targeted_dir = arch_work.join("targeted");
        let repack_str = repack_dir.to_string_lossy().into_owned();
        let redec_str = redec_dir.to_string_lossy().into_owned();
        let targeted_str = targeted_dir.to_string_lossy().into_owned();
        let extra_dir = dec_dir.join("extra_harness");
        let _ = fs::create_dir_all(&extra_dir);
        let _ = fs::write(extra_dir.join("marker.txt"), b"ok");

        run_cli(
            bin,
            &[
                "archive",
                "encrypt",
                "-i",
                &dec_str,
                "-o",
                &repack_str,
                "--engine",
                engine_arg,
                "-E",
                "data",
                "--additional-encrypt-dirs",
                "extra_harness",
                "--encoding",
                chosen_enc.name(),
            ],
        )?;
        let target_sys = format!("Data/{sys}");
        run_cli(
            bin,
            &[
                "archive",
                "decrypt",
                "-i",
                &repack_str,
                "-o",
                &targeted_str,
                "-d",
                &target_sys,
                "--encoding",
                chosen_enc.name(),
            ],
        )?;
        run_cli(
            bin,
            &[
                "archive",
                "decrypt",
                "-i",
                &repack_str,
                "-o",
                &redec_str,
                "--encoding",
                chosen_enc.name(),
            ],
        )?;
        let orig_sys = find_child_icase(&dec_dir, "Data")
            .and_then(|d| find_child_icase(&d, sys))
            .ok_or_else(|| "missing orig Data/System".to_owned())?;
        let redec_sys = find_child_icase(&redec_dir, "Data")
            .and_then(|d| find_child_icase(&d, sys))
            .ok_or_else(|| "missing redec Data/System".to_owned())?;
        if fs::read(&orig_sys).map_err(|e| e.to_string())? != fs::read(&redec_sys).map_err(|e| e.to_string())? {
            return Err("repacked archive System file differed".to_owned());
        }
    }

    let has_loose_data = find_child_icase(game_root, "Data")
        .and_then(|d| find_child_icase(&d, sys))
        .is_some_and(|p| p.is_file());
    let staged_root = if has_loose_data { None } else { Some(dec_dir) };

    Ok((
        staged_root,
        if chosen_enc == UTF_8 { None } else { Some(chosen_enc) },
        format!("archive:ok({})", chosen_enc.name()),
    ))
}

fn read_with_encoding_fallback(
    bin: &Path,
    input: &Path,
    out_dir: &Path,
    extra_args: &[&str],
    hint_enc: Option<&'static Encoding>,
) -> Result<(Option<&'static Encoding>, f64), String> {
    let input_str = input.to_string_lossy().into_owned();
    let out_str = out_dir.to_string_lossy().into_owned();

    let mut candidates: Vec<Option<&'static Encoding>> = Vec::new();
    if let Some(h) = hint_enc {
        candidates.push(Some(h));
    }
    for &enc in ENCODING_FALLBACKS {
        if !candidates.contains(&enc) {
            candidates.push(enc);
        }
    }

    let mut last_err = String::new();
    for enc in candidates {
        reset_dir(out_dir)?;
        let mut args: Vec<&str> = vec!["read", "-i", &input_str, "-o", &out_str];
        args.extend_from_slice(extra_args);
        if let Some(e) = enc {
            args.push("--read-encoding");
            args.push(e.name());
        }
        let start = Instant::now();
        match run_cli(bin, &args) {
            Ok(_) => return Ok((enc, start.elapsed().as_secs_f64() * 1000.0)),
            Err(err) => last_err = err,
        }
    }

    Err(format!("read failed with all encodings: {last_err}"))
}

fn bench_rpgm_game(bin: &Path, kind: CorpusKind, game_root: &Path, work: &Path) -> Result<(f64, f64, usize), String> {
    reset_dir(work)?;
    let (staged_root, enc_hint) = match kind {
        CorpusKind::Xp | CorpusKind::Vx | CorpusKind::VxAce => {
            let (staged, hint, _) = decrypt_archive_if_needed(bin, kind, game_root, work, false)?;
            (staged, hint)
        }
        _ => (None, None),
    };
    let effective_input = staged_root.as_deref().unwrap_or(game_root);
    let input_str = effective_input.to_string_lossy().into_owned();

    let run_dir = work.join("bench_run");
    let run_str = run_dir.to_string_lossy().into_owned();
    let (enc, read_ms) = read_with_encoding_fallback(bin, effective_input, &run_dir, &[], enc_hint)?;
    let rows = fill_translations(&run_dir.join("translation"), FillMode::All(" [T1]"))?;

    let mut write_args = vec!["write", "-i", &input_str, "-o", &run_str];
    if let Some(e) = enc {
        write_args.push("--write-encoding");
        write_args.push(e.name());
    }
    let write_start = Instant::now();
    run_cli(bin, &write_args)?;
    let write_ms = write_start.elapsed().as_secs_f64() * 1000.0;

    Ok((read_ms, write_ms, rows))
}

fn test_rpgm_game(bin: &Path, kind: CorpusKind, game_root: &Path, work: &Path) -> Result<String, String> {
    reset_dir(work)?;
    let mut notes = Vec::new();

    let (staged_root, enc_hint) = match kind {
        CorpusKind::Mv | CorpusKind::Mz => {
            notes.push(test_mv_mz_assets(bin, kind, game_root, work)?);
            (None, None)
        }
        CorpusKind::Xp | CorpusKind::Vx | CorpusKind::VxAce => {
            let (staged, hint, note) = decrypt_archive_if_needed(bin, kind, game_root, work, true)?;
            notes.push(note);
            (staged, hint)
        }
        CorpusKind::Wolf => unreachable!(),
    };

    let effective_input = staged_root.as_deref().unwrap_or(game_root);
    let input_str = effective_input.to_string_lossy().into_owned();

    let run_allow = work.join("run_allow");
    let run_allow_str = run_allow.to_string_lossy().into_owned();
    let (enc, _) = read_with_encoding_fallback(
        bin,
        effective_input,
        &run_allow,
        &["--duplicate-mode", "allow", "--map-events"],
        enc_hint,
    )?;
    if let Some(e) = enc {
        notes.push(format!("enc:{}", e.name()));
    }

    let tr_allow = run_allow.join("translation");
    validate_fresh_txt(&tr_allow, "<#>", "<!>")?;
    let filled = fill_translations(&tr_allow, FillMode::All(" [T1]"))?;
    notes.push(format!("rows:{filled}"));

    let mut write_args = vec!["write", "-i", &input_str, "-o", &run_allow_str];
    if let Some(e) = enc {
        write_args.push("--write-encoding");
        write_args.push(e.name());
    }
    run_cli(bin, &write_args)?;

    // Re-read the written game files; copy unchanged MapInfos/System/Scripts/plugins.js into output first.
    let written_out = run_allow.join("output");
    if let Some(out_data) = find_child_icase(&written_out, "data").filter(|p| p.is_dir()) {
        if let Some(src_data) = find_child_icase(effective_input, "data").filter(|p| p.is_dir()) {
            for name in [
                "MapInfos.json",
                "MapInfos.rxdata",
                "MapInfos.rvdata",
                "MapInfos.rvdata2",
                "Scripts.rxdata",
                "Scripts.rvdata",
                "Scripts.rvdata2",
            ] {
                if let Some(src) = find_child_icase(&src_data, name) {
                    let dst = out_data.join(src.file_name().unwrap());
                    if !dst.exists() {
                        let _ = fs::copy(&src, &dst);
                    }
                }
            }
            if let Some(sys) = kind.system_file()
                && let Some(src) = find_child_icase(&src_data, sys)
            {
                let dst = out_data.join(src.file_name().unwrap());
                if !dst.exists() {
                    let _ = fs::copy(&src, &dst);
                }
            }
        }
        if matches!(kind, CorpusKind::Mv | CorpusKind::Mz)
            && let Some(src_js) = find_child_icase(effective_input, "js").filter(|p| p.is_dir())
            && let Some(src_plugins) = find_child_icase(&src_js, "plugins.js")
        {
            let out_js = written_out.join("js");
            let dst = out_js.join("plugins.js");
            if !dst.exists() {
                let _ = fs::create_dir_all(&out_js);
                let _ = fs::copy(&src_plugins, &dst);
            }
        }
        let reread_dir = work.join("run_allow_reread");
        reset_dir(&reread_dir)?;
        let reread_str = reread_dir.to_string_lossy().into_owned();
        let written_str = written_out.to_string_lossy().into_owned();
        let mut reread_args = vec!["read", "-i", &written_str, "-o", &reread_str];
        if let Some(e) = enc {
            reread_args.push("--read-encoding");
            reread_args.push(e.name());
        }
        run_cli(bin, &reread_args)?;
    }

    // Multiple translation columns + write + append + force-append + silent force
    fill_translations(&tr_allow, FillMode::MultiColumn)?;
    run_cli(bin, &["write", "-i", &input_str, "-o", &run_allow_str])?;
    run_cli(bin, &["read", "-r", "append", "-i", &input_str, "-o", &run_allow_str])?;
    validate_multi_column_txt(&tr_allow, "<#>", "<!>")?;
    run_cli(
        bin,
        &["read", "-r", "force-append", "-i", &input_str, "-o", &run_allow_str],
    )?;
    validate_multi_column_txt(&tr_allow, "<#>", "<!>")?;
    run_cli(
        bin,
        &["read", "-r", "force", "-S", "-i", &input_str, "-o", &run_allow_str],
    )?;
    validate_fresh_txt(&tr_allow, "<#>", "<!>")?;

    // DuplicateMode::Remove + partial fill + purge + ignore + skip-obsolete + write
    let run_remove = work.join("run_remove");
    reset_dir(&run_remove)?;
    let run_remove_str = run_remove.to_string_lossy().into_owned();
    let mut read_remove_args: Vec<&str> = vec![
        "read",
        "-i",
        &input_str,
        "-o",
        &run_remove_str,
        "--duplicate-mode",
        "remove",
    ];
    if let Some(e) = enc {
        read_remove_args.push("--read-encoding");
        read_remove_args.push(e.name());
    }
    run_cli(bin, &read_remove_args)?;

    let tr_remove = run_remove.join("translation");
    validate_fresh_txt(&tr_remove, "<#>", "<!>")?;
    fill_translations(&tr_remove, FillMode::Half(" [H]"))?;
    run_cli(
        bin,
        &["purge", "--create-ignore", "-i", &input_str, "-o", &run_remove_str],
    )?;
    validate_purged_txt(&tr_remove, "<#>", "<!>", &[])?;
    run_cli(
        bin,
        &[
            "read",
            "-r",
            "append",
            "--ignore",
            "-i",
            &input_str,
            "-o",
            &run_remove_str,
        ],
    )?;
    run_cli(
        bin,
        &[
            "read",
            "-r",
            "force-append",
            "--skip-obsolete",
            "-i",
            &input_str,
            "-o",
            &run_remove_str,
        ],
    )?;
    run_cli(bin, &["write", "-i", &input_str, "-o", &run_remove_str])?;

    if !list_txt_files(&tr_remove).is_empty() {
        let before_serde = snapshot_txt_nonempty_lines(&tr_remove)?;
        let serde_dir = run_remove.join("serde");
        for fmt in ["json", "csv", "xml", "xlsx", "yaml"] {
            clean_dir(&serde_dir);
            if let Err(err) = run_cli(bin, &["serde", "export", fmt, "-i", &input_str, "-o", &run_remove_str]) {
                if fmt == "xlsx" && err.contains("32,767") {
                    continue;
                }
                return Err(err);
            }
            validate_serde_exports(&serde_dir, fmt)?;
            run_cli(bin, &["serde", "import", fmt, "-i", &input_str, "-o", &run_remove_str])?;
            let after_serde = snapshot_txt_nonempty_lines(&tr_remove)?;
            if after_serde != before_serde {
                return Err(format!("serde {fmt} round-trip altered translation lines"));
            }
        }
    }

    // Custom markers + skip-files / skip-maps / skip-events + purge --map-events
    let run_custom = work.join("run_custom");
    reset_dir(&run_custom)?;
    let run_custom_str = run_custom.to_string_lossy().into_owned();
    let skip_files = if matches!(kind, CorpusKind::Mv | CorpusKind::Mz) {
        "plugins"
    } else {
        "scripts"
    };
    let mut custom_read = vec![
        "read",
        "-i",
        &input_str,
        "-o",
        &run_custom_str,
        "--line-separator",
        "<||>",
        "--line-break",
        "<BR>",
        "--comment-prefix",
        "//!",
        "--map-events",
        "--skip-files",
        skip_files,
        "--skip-maps",
        "1",
        "--skip-events",
        "commonevents:1",
    ];
    if let Some(e) = enc {
        custom_read.push("--read-encoding");
        custom_read.push(e.name());
    }
    if matches!(kind, CorpusKind::Xp | CorpusKind::Vx | CorpusKind::VxAce)
        && find_child_icase(effective_input, "Game.ini").is_some_and(|p| p.is_file())
    {
        let probe_enc = enc.unwrap_or(UTF_8).name();
        run_cli(bin, &["read", "-i", &input_str, "--probe-ini-title", probe_enc])?;
        if enc.is_some() {
            custom_read.push("--use-ini-title");
        }
    }
    run_cli(bin, &custom_read)?;
    validate_fresh_txt(&run_custom.join("translation"), "<||>", "//!")?;
    fill_translations_with(&run_custom.join("translation"), FillMode::Half(" [CM]"), "<||>", "//!")?;
    run_cli(
        bin,
        &[
            "purge",
            "--map-events",
            "--skip-files",
            skip_files,
            "--skip-maps",
            "1",
            "--skip-events",
            "commonevents:1",
            "-i",
            &input_str,
            "-o",
            &run_custom_str,
        ],
    )?;
    validate_purged_txt(
        &run_custom.join("translation"),
        "<||>",
        "//!",
        &[("maps.txt", "1"), ("commonevents.txt", "1")],
    )?;
    run_cli(
        bin,
        &[
            "write",
            "--skip-files",
            skip_files,
            "--skip-maps",
            "1",
            "--skip-events",
            "commonevents:1",
            "-i",
            &input_str,
            "-o",
            &run_custom_str,
        ],
    )?;

    if matches!(kind, CorpusKind::Xp | CorpusKind::Vx | CorpusKind::VxAce) {
        let run_json = work.join("run_json");
        reset_dir(&run_json)?;
        let run_json_str = run_json.to_string_lossy().into_owned();
        let mut gen_args = vec!["json", "generate", "-i", &input_str, "-o", &run_json_str];
        if let Some(e) = enc {
            gen_args.push("--read-encoding");
            gen_args.push(e.name());
        }
        run_cli(bin, &gen_args)?;
        gen_args.extend_from_slice(&["-r", "force"]);
        run_cli(bin, &gen_args)?;
        run_cli(bin, &["json", "write", "-i", &input_str, "-o", &run_json_str])?;
        notes.push("json:ok".to_owned());
    }

    Ok(notes.join(", "))
}

fn bench_wolf_game(game_root: &Path, work: &Path) -> Result<(f64, f64, usize), String> {
    reset_dir(work)?;
    let data = work.join("Data");

    let game = Game::open(game_root).map_err(|e| format!("fenriir open: {e}"))?;
    let files = DataFiles::load(&game, &[]).map_err(|e| format!("fenriir load: {e}"))?;
    let mut extracted = 0usize;

    for (name, _, content) in files.raw() {
        let relative = Path::new(name);
        if !relative.components().all(|c| matches!(c, Component::Normal(_))) {
            continue;
        }
        let path = data.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        fs::write(&path, content).map_err(|e| format!("write failed: {e}"))?;
        extracted += 1;
    }

    if extracted == 0 {
        return Err("0 data files extracted".to_owned());
    }

    let tr = work.join("tr");
    let mut chosen_enc = None;
    let mut read_ms = 0.0;
    let mut ok = false;
    let mut last_err = String::new();

    for &enc in &[None, Some(SHIFT_JIS), Some(WINDOWS_1251), Some(WINDOWS_1252)] {
        reset_dir(&tr)?;
        let mut proc = Processor {
            mode: Mode::read(),
            read_encoding: enc,
            ..Default::default()
        };
        let start = Instant::now();
        match proc.process(EngineType::Wolf, &data, &tr, None) {
            Ok(()) => {
                read_ms = start.elapsed().as_secs_f64() * 1000.0;
                chosen_enc = enc;
                ok = true;
                break;
            }
            Err(e) => last_err = format!("read: {e}"),
        }
    }
    if !ok {
        return Err(last_err);
    }

    let rows = fill_translations(&tr, FillMode::All("!"))?;
    let out = work.join("out");
    let start = Instant::now();
    Processor {
        mode: Mode::Write,
        read_encoding: chosen_enc,
        write_encoding: chosen_enc,
        ..Default::default()
    }
    .process(EngineType::Wolf, &data, &tr, Some(&out))
    .map_err(|e| format!("write: {e}"))?;
    let write_ms = start.elapsed().as_secs_f64() * 1000.0;

    Ok((read_ms, write_ms, rows))
}

fn test_wolf_game(game_root: &Path, work: &Path) -> Result<String, String> {
    reset_dir(work)?;
    let data = work.join("Data");

    let game = Game::open(game_root).map_err(|e| format!("fenriir open: {e}"))?;
    let files = DataFiles::load(&game, &[]).map_err(|e| format!("fenriir load: {e}"))?;
    let mut extracted = 0usize;

    for (name, _, content) in files.raw() {
        let relative = Path::new(name);
        if !relative.components().all(|c| matches!(c, Component::Normal(_))) {
            continue;
        }
        let path = data.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        fs::write(&path, content).map_err(|e| format!("write failed: {e}"))?;
        extracted += 1;
    }

    if extracted == 0 {
        return Err("0 data files extracted".to_owned());
    }

    let tr_allow = work.join("tr_allow");
    let mut chosen_enc = None;
    let mut read_ok = false;
    let mut last_err = String::new();

    for &enc in &[None, Some(SHIFT_JIS), Some(WINDOWS_1251), Some(WINDOWS_1252)] {
        reset_dir(&tr_allow)?;
        let mut proc = Processor {
            mode: Mode::read(),
            duplicate_mode: DuplicateMode::Allow,
            read_encoding: enc,
            ..Default::default()
        };
        match proc.process(EngineType::Wolf, &data, &tr_allow, None) {
            Ok(()) => {
                chosen_enc = enc;
                read_ok = true;
                break;
            }
            Err(e) => last_err = format!("read: {e}"),
        }
    }

    if !read_ok {
        return Err(last_err);
    }

    validate_fresh_txt(&tr_allow, "<#>", "<!>")?;
    let rows = fill_translations(&tr_allow, FillMode::All("!"))?;
    let out_allow = work.join("out_allow");
    Processor {
        mode: Mode::Write,
        duplicate_mode: DuplicateMode::Allow,
        read_encoding: chosen_enc,
        write_encoding: chosen_enc,
        ..Default::default()
    }
    .process(EngineType::Wolf, &data, &tr_allow, Some(&out_allow))
    .map_err(|e| format!("write (allow): {e}"))?;

    fill_translations(&tr_allow, FillMode::MultiColumn)?;
    let out_multi = work.join("out_multi");
    Processor {
        mode: Mode::Write,
        duplicate_mode: DuplicateMode::Allow,
        read_encoding: chosen_enc,
        write_encoding: chosen_enc,
        ..Default::default()
    }
    .process(EngineType::Wolf, &data, &tr_allow, Some(&out_multi))
    .map_err(|e| format!("write (multi-col): {e}"))?;

    for force in [false, true] {
        Processor {
            mode: Mode::Read { append: true, force },
            duplicate_mode: DuplicateMode::Allow,
            read_encoding: chosen_enc,
            ..Default::default()
        }
        .process(EngineType::Wolf, &data, &tr_allow, None)
        .map_err(|e| format!("append(force={force}): {e}"))?;
    }

    let tr_remove = work.join("tr_remove");
    Processor {
        mode: Mode::read(),
        duplicate_mode: DuplicateMode::Remove,
        read_encoding: chosen_enc,
        ..Default::default()
    }
    .process(EngineType::Wolf, &data, &tr_remove, None)
    .map_err(|e| format!("read (remove): {e}"))?;

    fill_translations(&tr_remove, FillMode::Half("!"))?;

    Processor {
        mode: Mode::Purge,
        duplicate_mode: DuplicateMode::Remove,
        flags: BaseFlags::CreateIgnore,
        read_encoding: chosen_enc,
        ..Default::default()
    }
    .process(EngineType::Wolf, &data, &tr_remove, None)
    .map_err(|e| format!("purge: {e}"))?;

    Processor {
        mode: Mode::Read {
            append: true,
            force: false,
        },
        duplicate_mode: DuplicateMode::Remove,
        flags: BaseFlags::Ignore,
        read_encoding: chosen_enc,
        ..Default::default()
    }
    .process(EngineType::Wolf, &data, &tr_remove, None)
    .map_err(|e| format!("append --ignore: {e}"))?;

    Processor {
        mode: Mode::Read {
            append: true,
            force: true,
        },
        duplicate_mode: DuplicateMode::Remove,
        flags: BaseFlags::SkipObsolete,
        read_encoding: chosen_enc,
        ..Default::default()
    }
    .process(EngineType::Wolf, &data, &tr_remove, None)
    .map_err(|e| format!("force-append --skip-obsolete: {e}"))?;

    let out_remove = work.join("out_remove");
    Processor {
        mode: Mode::Write,
        duplicate_mode: DuplicateMode::Remove,
        read_encoding: chosen_enc,
        write_encoding: chosen_enc,
        ..Default::default()
    }
    .process(EngineType::Wolf, &data, &tr_remove, Some(&out_remove))
    .map_err(|e| format!("write (remove): {e}"))?;

    let enc_label = chosen_enc.map_or("default", Encoding::name);
    Ok(format!("files:{extracted}, rows:{rows}, enc:{enc_label}"))
}

fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn parse_args() -> Config {
    let mut args = env::args().skip(1);
    let mut cli_bin = PathBuf::from(format!("target/opt/rvpacker-txt-rs{}", env::consts::EXE_SUFFIX));
    let mut only = None;
    let mut limit = None;
    let mut fail_fast = false;
    let mut bench = false;
    let mut log_path = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cli" => cli_bin = PathBuf::from(args.next().expect("--cli needs a path")),
            "--only" => only = Some(args.next().expect("--only needs a corpus name")),
            "--limit" => limit = Some(args.next().expect("--limit needs a number").parse().unwrap()),
            "--fail-fast" => fail_fast = true,
            "--bench" => bench = true,
            "--log" => log_path = Some(PathBuf::from(args.next().expect("--log needs a path"))),
            other => panic!("unknown argument: {other}"),
        }
    }

    Config {
        cli_bin,
        only,
        limit,
        fail_fast,
        bench,
        log_path,
    }
}

fn main() {
    let cfg = parse_args();
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .expect("USERPROFILE or HOME must be set");
    let docs = home.join("Documents");

    let corpora: Vec<(CorpusKind, PathBuf)> = vec![
        (CorpusKind::Wolf, PathBuf::from(r"F:\WOLF")),
        (CorpusKind::Mv, docs.join("MV-corpus")),
        (CorpusKind::Mz, docs.join("MZ-corpus")),
        (CorpusKind::Xp, docs.join("XP-corpus")),
        (CorpusKind::Vx, docs.join("VX-corpus")),
        (CorpusKind::VxAce, docs.join("VXAce-corpus")),
    ];

    let work = env::temp_dir().join("rvpacker-corpus-harness");
    clean_dir(&work);

    let mut log_file = cfg
        .log_path
        .as_ref()
        .map(|p| File::create(p).expect("failed to create log file"));

    let mut log_line = |line: &str| {
        println!("{line}");
        if let Some(ref mut f) = log_file {
            let _ = writeln!(f, "{line}");
        }
    };

    let mut total_passed = 0usize;
    let mut total_failed = 0usize;

    'outer: for (kind, root) in corpora {
        if let Some(ref filter) = cfg.only
            && !filter.eq_ignore_ascii_case(kind.label())
        {
            continue;
        }
        if !root.is_dir() {
            continue;
        }

        let mut games = discover_games(&root, kind);
        if let Some(limit) = cfg.limit {
            games.truncate(limit);
        }

        if cfg.bench {
            let mut read_times = Vec::new();
            let mut write_times = Vec::new();
            let mut total_rows = 0usize;
            let mut failed = 0usize;

            for game in &games {
                let res = match kind {
                    CorpusKind::Wolf => bench_wolf_game(game, &work),
                    _ => bench_rpgm_game(&cfg.cli_bin, kind, game, &work),
                };
                clean_dir(&work);
                match res {
                    Ok((r_ms, w_ms, rows)) => {
                        read_times.push(r_ms);
                        write_times.push(w_ms);
                        total_rows += rows;
                    }
                    Err(_) => failed += 1,
                }
            }

            let read_sum: f64 = read_times.iter().sum();
            let write_sum: f64 = write_times.iter().sum();
            let read_med = median(&mut read_times);
            let write_med = median(&mut write_times);
            log_line(&format!(
                "[{}] games: {}/{} ok ({} rows) | read: total {:.1} ms (median {:.1} ms) | write: total {:.1} ms (median {:.1} ms)",
                kind.label(),
                read_times.len(),
                games.len(),
                total_rows,
                read_sum,
                read_med,
                write_sum,
                write_med,
            ));
            total_passed += read_times.len();
            total_failed += failed;
            continue;
        }

        let mut passed = 0usize;
        let mut failed = 0usize;
        let mut failure_reasons: Vec<(usize, String)> = Vec::new();

        for (idx, game) in games.iter().enumerate() {
            let res = match kind {
                CorpusKind::Wolf => test_wolf_game(game, &work),
                _ => test_rpgm_game(&cfg.cli_bin, kind, game, &work),
            };
            clean_dir(&work);
            match res {
                Ok(_) => passed += 1,
                Err(err) => {
                    failed += 1;
                    failure_reasons.push((idx + 1, err));
                    if cfg.fail_fast {
                        break 'outer;
                    }
                }
            }
        }

        log_line(&format!(
            "[{}] {}/{} passed, {} failed",
            kind.label(),
            passed,
            games.len(),
            failed
        ));
        for (idx, reason) in failure_reasons {
            log_line(&format!("  #{idx} FAIL: {reason}"));
        }
        total_passed += passed;
        total_failed += failed;
    }

    clean_dir(&work);
    log_line(&format!("TOTAL: {total_passed} passed, {total_failed} failed"));
}
