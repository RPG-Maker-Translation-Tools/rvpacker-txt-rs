//! Wolf RPG Editor files through the translation layer: read, then write and purge from the read's own output.

use encoding_rs::SHIFT_JIS;
use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, Mode, ProcessedData, RPGMFileType, core::Base};

/// The file kinds by selector bits 0-1, each with the name its source gets.
const KINDS: [(RPGMFileType, &str); 4] = [
    (RPGMFileType::WolfMap, "MapData/Map001.mps"),
    (RPGMFileType::WolfCommonEvents, "BasicData/CommonEvent.dat"),
    (RPGMFileType::WolfDatabase, "BasicData/DataBase.dat"),
    (RPGMFileType::WolfSystem, "BasicData/Game.dat"),
];

/// Layout: `[file, selector]`. A database is `[dat, project, dat length (u16 LE)]`, as in fenriir's own target. Selector
/// bits: 0-1 file kind, 2 `Shift_JIS` for Wolf 2.x files instead of the default, 3 `DuplicateMode::Remove`.
fn main() {
    rvpacker_txt_rs_lib::core::fuzz_warm_up();
    afl::fuzz!(|input: &[u8]| run(input));
}

fn run(input: &[u8]) {
    let Some((&selector, file)) = input.split_last() else {
        return;
    };
    let (file_type, name) = KINDS[usize::from(selector & 3)];
    let encoding = (selector & 4 != 0).then_some(SHIFT_JIS);
    let duplicate_mode = if selector & 8 == 0 {
        DuplicateMode::Allow
    } else {
        DuplicateMode::Remove
    };

    let sources = if file_type == RPGMFileType::WolfDatabase {
        let Some((files, &[low, high])) = file.split_last_chunk::<2>() else {
            return;
        };
        let (dat, project) = files.split_at(usize::from(u16::from_le_bytes([low, high])).min(files.len()));
        vec![
            (name.to_owned(), dat.to_vec()),
            ("BasicData/DataBase.project".to_owned(), project.to_vec()),
        ]
    } else {
        vec![(name.to_owned(), file.to_vec())]
    };

    let process = |mode: Mode, sources: &[(String, Vec<u8>)], translation: Option<&str>| {
        let mut base = Base::new(mode, EngineType::Wolf);
        base.duplicate_mode = duplicate_mode;
        base.fuzz_wolf_files(file_type, sources, translation, encoding)
    };

    let Ok((Some(data), _)) = process(Mode::read(), &sources, None) else {
        return;
    };
    let text = filled(&data);

    let _ = process(Mode::Purge, &sources, Some(&text));
    let Ok((_, written)) = process(Mode::Write, &sources, Some(&text)) else {
        return;
    };

    // What a write produced must read back.
    let mut sources = sources;
    for (index, content) in written {
        sources[index].1 = content;
    }
    if let Err(error) = process(Mode::read(), &sources, None) {
        panic!("own write output must read back: {error}");
    }
}

/// A read's output with every empty translation filled, so writing it back changes the game.
fn filled(data: &ProcessedData) -> String {
    String::from_utf8_lossy(data.as_ref()).replace("<#>\n", "<#>x\n")
}
