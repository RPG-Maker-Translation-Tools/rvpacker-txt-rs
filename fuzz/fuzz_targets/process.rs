use encoding_rs::SHIFT_JIS;
use rvpacker_txt_rs_lib::{BaseFlags, DuplicateMode, EngineType, Mode, core::Base, parse_ignore};

const ENGINES: [EngineType; 4] = [EngineType::MVMZ, EngineType::VXAce, EngineType::VX, EngineType::XP];
const OTHER_NAMES: [&str; 4] = ["Actors", "CommonEvents", "Troops", "Items"];
const APPEND: Mode = Mode::Read {
    append: true,
    force: false,
};
/// Selector bits 5-7: every mode, and the flags each one reads.
const MODES: [(Mode, BaseFlags); 8] = [
    (Mode::read(), BaseFlags::empty()),
    (Mode::Write, BaseFlags::empty()),
    (Mode::Purge, BaseFlags::empty()),
    (APPEND, BaseFlags::empty()),
    (APPEND, BaseFlags::SkipObsolete),
    (Mode::Purge, BaseFlags::CreateIgnore),
    (Mode::read(), BaseFlags::Ignore),
    (APPEND, BaseFlags::Ignore),
];

/// Layout: `[data, translation text, data length (u16 LE), selector]`, so that a plain data file is a seed too.
/// Selector bits: 0-1 engine, 2-4 file kind, 5-7 mode. The length's top bits: 15 `DuplicateMode::Remove`, 14 `Shift_JIS`
/// as the read and write codepage.
/// A plain read's output is also fed back in as the translation of a write, which is the shape real runs have.
fn main() {
    rvpacker_txt_rs_lib::core::fuzz_warm_up();
    afl::fuzz!(|input: &[u8]| run(input));
}

fn run(input: &[u8]) {
    let [rest @ .., len_lo, len_hi, selector] = input else {
        return;
    };
    let engine = ENGINES[(selector & 3) as usize];
    let kind = (selector >> 2) & 7;
    let (mode, flags) = MODES[usize::from(selector >> 5)];
    let duplicate_mode = if len_hi & 0x80 == 0 {
        DuplicateMode::Allow
    } else {
        DuplicateMode::Remove
    };
    let shift_jis = len_hi & 0x40 != 0;

    let (data, translation) = rest.split_at(usize::from(u16::from_le_bytes([*len_lo, len_hi & 0x3f])).min(rest.len()));
    let Ok(translation) = std::str::from_utf8(translation) else {
        return;
    };

    let ext = match engine {
        EngineType::MVMZ => "json",
        EngineType::VXAce => "rvdata2",
        EngineType::VX => "rvdata",
        _ => "rxdata",
    };
    let other_name = format!("{}.{ext}", OTHER_NAMES[usize::from(kind) % OTHER_NAMES.len()]);
    let map_name = format!("Map001.{ext}");

    let new_base = |mode: Mode| {
        let mut base = Base::new(mode, engine);
        base.duplicate_mode = duplicate_mode;
        if shift_jis {
            base.set_read_encoding(Some(SHIFT_JIS));
            base.set_write_encoding(Some(SHIFT_JIS))
                .expect("Shift_JIS can be written");
        }
        base
    };
    let run = |base: &mut Base, translation: Option<&str>| {
        let _ = match kind {
            0..=3 => base.process_other(&other_name, data, translation),
            4 => base.process_system(data, translation),
            5 => base.process_scripts(data, translation),
            6 => base.process_plugins(data, translation),
            _ => base
                .begin_maps(data, translation)
                .and_then(|()| base.process_map(&map_name, data)),
        };
    };

    let mut base = new_base(mode);
    base.flags = flags;
    if flags.contains(BaseFlags::Ignore) {
        base.ignore.map = parse_ignore(translation, duplicate_mode, true);
    }
    run(&mut base, (!mode.is_default()).then_some(translation));

    // Whatever reads must also write back from its own translation.
    if mode.is_default() && kind <= 5 {
        let mut reader = new_base(Mode::read());
        let produced = match kind {
            0..=3 => reader.process_other(&other_name, data, None),
            4 => reader.process_system(data, None),
            _ => reader.process_scripts(data, None),
        };
        if let Ok(Some(produced)) = produced
            && let Ok(text) = std::str::from_utf8(produced.as_ref())
        {
            run(&mut new_base(Mode::Write), Some(text));
        }
    }
}
