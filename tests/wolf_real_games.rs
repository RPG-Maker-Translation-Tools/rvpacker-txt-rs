//! Round trip over real Wolf RPG Editor games. Skipped unless `WOLF_TEST_GAMES` lists game folders, `;`-separated:
//!
//! `WOLF_TEST_GAMES="F:/games/a;F:/games/b" cargo test --release --test wolf_real_games -- --nocapture`
//!
//! For each game: read; write every source back as its own translation, which has to reproduce the files byte for byte;
//! write every source with a mark appended, and read the result, which has to give the marked sources.

use fenriir::game::{DataFiles, Game};
use rvpacker_txt_rs_lib::{EngineType, Mode, Processor};
use std::{
    fs,
    path::{Component, Path},
};

const MARK: char = '!';

fn read(data: &Path, translation: &Path) -> Result<(), String> {
    let mut processor = Processor {
        mode: Mode::Read {
            append: false,
            force: false,
        },
        ..Default::default()
    };
    processor
        .process(EngineType::Wolf, data, translation, None)
        .map_err(|e| format!("read: {e}"))
}

fn write(data: &Path, translation: &Path, output: &Path) -> Result<(), String> {
    let mut processor = Processor {
        mode: Mode::Write,
        ..Default::default()
    };
    processor
        .process(EngineType::Wolf, data, translation, Some(output))
        .map_err(|e| format!("write: {e}"))
}

/// The translation files, by name.
fn translations(dir: &Path) -> Vec<(String, String)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "txt"))
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(path).unwrap())
        })
        .collect();
    files.sort();
    files
}

fn sources(content: &str) -> impl Iterator<Item = &str> {
    content
        .lines()
        .filter(|line| !line.starts_with("<!>"))
        .filter_map(|line| line.split_once("<#>").map(|(source, _)| source))
}

/// Replaces the translation of every row with what `translate` makes of its source.
fn translate(dir: &Path, translate: impl Fn(&str) -> String) {
    for (name, content) in translations(dir) {
        let translated: String = content
            .lines()
            .map(|line| match line.split_once("<#>") {
                Some((source, _)) if !line.starts_with("<!>") => format!("{source}<#>{}\n", translate(source)),
                _ => format!("{line}\n"),
            })
            .collect();
        fs::write(dir.join(name), translated).unwrap();
    }
}

/// Every file under `dir`, relative to `root`.
fn walk(dir: &Path, root: &Path, files: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten() {
        let path = entry.unwrap().path();

        if path.is_dir() {
            walk(&path, root, files);
        } else {
            files.push(path.strip_prefix(root).unwrap().to_owned());
        }
    }
}

fn check(game: &Path, work: &Path) -> Result<String, String> {
    let (data, translation, same, marked, reread) = (
        work.join("Data"),
        work.join("translation"),
        work.join("same"),
        work.join("marked"),
        work.join("reread"),
    );

    let game = Game::open(game).map_err(|e| format!("open: {e}"))?;
    let files = DataFiles::load(&game, &[]).map_err(|e| format!("load: {e}"))?;
    let mut maps = 0;

    for (name, _, content) in files.raw() {
        let relative = Path::new(name);

        if !relative.components().all(|part| matches!(part, Component::Normal(_))) {
            return Err(format!("unsafe name: {name}"));
        }

        // A `%XX` name is one that couldn't be decoded, which the game wouldn't find once written loose
        if name.contains('%') {
            return Err(format!("undecoded name: {name}"));
        }

        maps += usize::from(name.to_ascii_lowercase().ends_with(".mps"));
        let path = data.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    read(&data, &translation)?;
    let original = translations(&translation);

    // Maps the system database doesn't list are numbered from 30000
    let mut sections = 0;
    let mut unlisted = 0;

    for line in original
        .iter()
        .filter(|(name, _)| name == "maps.txt")
        .flat_map(|(_, content)| content.lines())
    {
        if let Some(id) = line.strip_prefix("<!>ID<#>") {
            sections += 1;
            unlisted += usize::from(id.trim().parse::<u32>().unwrap() >= 30_000);
        }
    }

    translate(&translation, str::to_owned);
    write(&data, &translation, &same)?;

    let mut written = Vec::new();
    walk(&same, &same, &mut written);
    let differing: Vec<_> = written
        .iter()
        .filter(|path| {
            let relative = path.strip_prefix("Data").unwrap();
            fs::read(same.join(path)).unwrap() != fs::read(data.join(relative)).unwrap()
        })
        .collect();

    if !differing.is_empty() {
        return Err(format!("identity write changed {differing:?}"));
    }

    translate(&translation, |source| format!("{source}{MARK}"));
    write(&data, &translation, &marked)?;

    let mut written = Vec::new();
    walk(&marked, &marked, &mut written);

    for path in written {
        fs::copy(marked.join(&path), data.join(path.strip_prefix("Data").unwrap())).unwrap();
    }

    read(&data, &reread)?;
    let after = translations(&reread);
    let mut rows = 0;

    for (name, content) in &original {
        let expected: Vec<String> = sources(content).map(|source| format!("{source}{MARK}")).collect();
        let found: Vec<&str> = after
            .iter()
            .find(|(other, _)| other == name)
            .map(|(_, content)| sources(content).collect())
            .unwrap_or_default();
        rows += expected.len();

        if expected != found {
            let at = expected.iter().zip(&found).position(|(a, b)| a != b);
            return Err(format!(
                "{name}: {} rows written, {} read back, first difference at {at:?}: {:?} / {:?}",
                expected.len(),
                found.len(),
                at.map(|at| &expected[at]),
                at.map(|at| found[at]),
            ));
        }
    }

    Ok(format!(
        "{rows} rows, {maps} maps, {sections} with text, {unlisted} of them unlisted"
    ))
}

#[test]
fn real_games_round_trip() {
    let Ok(games) = std::env::var("WOLF_TEST_GAMES") else {
        return;
    };
    let mut failures = Vec::new();

    for (index, game) in games.split(';').filter(|game| !game.is_empty()).enumerate() {
        let work = std::env::temp_dir().join(format!("rvpacker_wolf_real_{}_{index}", std::process::id()));
        let _ = fs::remove_dir_all(&work);

        match check(Path::new(game), &work) {
            Ok(summary) => println!("ok   {game}: {summary}"),
            Err(error) => {
                println!("FAIL {game}: {error}");
                failures.push(game);
            }
        }

        let _ = fs::remove_dir_all(&work);
    }

    assert!(failures.is_empty(), "{} games failed: {failures:#?}", failures.len());
}
