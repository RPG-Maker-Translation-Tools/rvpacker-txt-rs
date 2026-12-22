//! The small parsers: INI titles, system titles, ignore files, `LZString` saves and save summaries. The input is the raw
//! file.

use encoding_rs::SHIFT_JIS;
use rvpacker_txt_rs_lib::{
    DuplicateMode, EngineType,
    core::{
        Glob,
        text::{CustomReplace, latinize_string, split_translation_line, string_is_only_symbols},
    },
    get_ini_title, get_ini_title_rm2k, get_system_title, parse_ignore, save,
};

fn main() {
    rvpacker_txt_rs_lib::core::fuzz_warm_up();
    afl::fuzz!(|input: &[u8]| {
        titles_and_ignore(input);
        saves(input);
    });
}

fn titles_and_ignore(input: &[u8]) {
    let _ = get_ini_title(input);
    let _ = get_ini_title_rm2k(input);

    if let Ok(text) = std::str::from_utf8(input) {
        translation_text(text);
        let _ = get_system_title(text);
        for mode in [DuplicateMode::Allow, DuplicateMode::Remove] {
            for read in [false, true] {
                let _ = parse_ignore(text, mode, read);
            }
        }
    }
}

/// The translation-row helpers. The first line of `text` is the glob pattern, the rest is what it is matched against.
fn translation_text(text: &str) {
    let _ = split_translation_line(text, true);
    let _ = split_translation_line(text, false);
    let _ = latinize_string(text);
    let _ = string_is_only_symbols(text);
    // Normalizing leaves no real line break, and what it wrote reads back as the same breaks.
    let normalized = text.normalize();
    assert!(!normalized.contains(['\r', '\n']), "normalize left a line break");
    let _ = normalized.denormalize();

    let (pattern, rest) = text.split_once('\n').unwrap_or((text, ""));
    let _ = Glob::new(pattern.to_owned()).matches(rest);
}

fn saves(input: &[u8]) {
    // LZString: anything that decompresses must survive compress -> decompress.
    if let Ok(text) = std::str::from_utf8(input)
        && let Some(json) = save::load(text)
    {
        assert!(
            save::load(&save::dump(&json)).as_deref() == Some(json.as_str()),
            "dump(load) lost data"
        );
    }

    for engine in [
        EngineType::MVMZ,
        EngineType::VXAce,
        EngineType::VX,
        EngineType::XP,
        EngineType::RM2K,
    ] {
        let _ = save::get_save_summary(input, engine, None);
    }
    // RM2K saves are in the game's codepage.
    let _ = save::get_save_summary(input, EngineType::RM2K, Some(SHIFT_JIS));
}
