mod common;

use common::{APPEND, filled};
use encoding_rs::SHIFT_JIS;
use rm2k::{
    engine::Engine,
    file::{load_database, load_tree_map},
};
use rvpacker_txt_rs_lib::{
    DuplicateMode, EngineType, Mode,
    core::Base,
    json::{
        generate_rm2k_database_file, generate_rm2k_map_file, generate_rm2k_save_file, generate_rm2k_tree_map_file,
        write_rm2k_database_file, write_rm2k_map_file, write_rm2k_tree_map_file,
    },
};

/// The tree the fuzzed map is looked up in, as `Map0001.lmu`.
const TREE: &[u8] = include_bytes!("../../tests/RM2K/RPG_RT.lmt");

/// What the selector sets on every [`Base`].
#[derive(Clone, Copy)]
struct Config {
    engine: Engine,
    shift_jis: bool,
    duplicate_mode: DuplicateMode,
    append: bool,
}

fn base(mode: Mode, config: Config) -> Base {
    let mut base = Base::new(mode, EngineType::RM2K);
    base.set_rm2k_engine(config.engine);
    base.duplicate_mode = config.duplicate_mode;
    if config.shift_jis {
        base.set_read_encoding(Some(SHIFT_JIS));
        base.set_write_encoding(Some(SHIFT_JIS))
            .expect("Shift_JIS can be written");
    }
    base
}

/// The modes that take a read's output: write and purge, and an append read when the selector asks for one.
const fn modes(config: Config) -> &'static [Mode] {
    if config.append {
        &[Mode::Write, Mode::Purge, APPEND]
    } else {
        &[Mode::Write, Mode::Purge]
    }
}

fn translate_map(file: &[u8], config: Config) {
    let tree = load_tree_map(TREE).expect("the fixture loads");
    let mut reader = base(Mode::read(), config);
    if reader.begin_rm2k_maps(None).is_err() {
        return;
    }

    if reader.process_rm2k_map("Map0001.lmu", file, &tree.value).is_err() {
        return;
    }

    let text = filled(&reader.finish_rm2k_maps());

    for &mode in modes(config) {
        let mut base = base(mode, config);
        if base.begin_rm2k_maps(Some(&text)).is_ok() {
            let _ = base.process_rm2k_map("Map0001.lmu", file, &tree.value);
        }
    }
}

fn translate_database(file: &[u8], config: Config) {
    let Ok(mut database) = load_database(file) else { return };

    macro_rules! sections {
        ($($field:ident => $method:ident),*) => {$(
            if let Ok(Some(data)) = base(Mode::read(), config).$method(&mut database.value.$field, None) {
                let text = filled(&data);

                for &mode in modes(config) {
                    let _ = base(mode, config).$method(&mut database.value.$field, Some(&text));
                }
            }
        )*};
    }

    sections!(
        actors => process_rm2k_actors,
        skills => process_rm2k_skills,
        items => process_rm2k_items,
        enemies => process_rm2k_enemies,
        troops => process_rm2k_troops,
        classes => process_rm2k_classes,
        commonevents => process_rm2k_commonevents,
        states => process_rm2k_states,
        terms => process_rm2k_terms
    );

    if config.engine.is_2k3() {
        let commands = &mut database.value.battlecommands.commands;
        if let Ok(Some(data)) = base(Mode::read(), config).process_rm2k_battle_commands(commands, None) {
            let text = filled(&data);

            for &mode in modes(config) {
                let _ = base(mode, config).process_rm2k_battle_commands(commands, Some(&text));
            }
        }
    }
}

/// Layout: `[file, selector]`, so that a plain file is a seed too. Selector bits: 0-1 file kind, 3 engine, 4 translation
/// instead of JSON conversion; for translation, 5 `Shift_JIS` as the read and write codepage, 6 `DuplicateMode::Remove`,
/// 7 an append read as well.
fn main() {
    rvpacker_txt_rs_lib::core::fuzz_warm_up();
    afl::fuzz!(|input: &[u8]| run(input));
}

fn run(input: &[u8]) {
    let Some((&selector, file)) = input.split_last() else {
        return;
    };
    let engine = if selector & 8 == 0 { Engine::R2K } else { Engine::R2K3 };

    if selector & 16 != 0 {
        let config = Config {
            engine,
            shift_jis: selector & 32 != 0,
            duplicate_mode: if selector & 64 == 0 {
                DuplicateMode::Allow
            } else {
                DuplicateMode::Remove
            },
            append: selector & 128 != 0,
        };
        match selector & 1 {
            0 => translate_database(file, config),
            _ => translate_map(file, config),
        }
        return;
    }

    match selector & 3 {
        0 => {
            if let Ok(json) = generate_rm2k_database_file(file) {
                write_rm2k_database_file(&json).expect("own JSON must convert back");
            }
        }
        1 => {
            if let Ok(json) = generate_rm2k_map_file(file) {
                write_rm2k_map_file(&json, engine).expect("own JSON must convert back");
            }
        }
        2 => {
            if let Ok(json) = generate_rm2k_tree_map_file(file) {
                write_rm2k_tree_map_file(&json, engine).expect("own JSON must convert back");
            }
        }
        _ => {
            let _ = generate_rm2k_save_file(file);
        }
    }
}
