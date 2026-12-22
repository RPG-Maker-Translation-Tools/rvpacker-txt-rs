use rvpacker_txt_rs_lib::{BaseFlags, DuplicateMode, EngineType, Error, FileFlags, Mode, Processor};

fn main() -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1);
    let (Some(engine), Some(source), Some(translations), Some(output), encoding, None) = (
        args.next(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
    ) else {
        eprintln!("usage: write <mvmz|rm2k> <source> <translations> <output> [encoding]");
        std::process::exit(2);
    };
    let (engine, mut processor) = match engine.to_str() {
        Some("mvmz") => (
            EngineType::MVMZ,
            Processor {
                mode: Mode::Write,

                // `duplicate_mode` must match what the read that produced the `.txt`
                // files used. `BaseFlags::Ignore` and `BaseFlags::SkipObsolete` have no
                // effect on write.
                file_flags: FileFlags::all(),
                flags: BaseFlags::empty(),
                duplicate_mode: DuplicateMode::Remove,

                // MV/MZ is always UTF-8 (`None`). Set `Some(encoding_rs::SHIFT_JIS)` (or the
                // matching legacy codepage) only for XP/VX/RM2K games when untranslated
                // source text still needs decoding on this pass - see `examples/read.rs`.
                read_encoding: None,

                // `write_encoding` is independent and defaults to `None` (write plain
                // UTF-8) for good reason: it is the only choice that can't silently
                // corrupt a translation into a script the source codepage can't
                // represent - translating this Shift_JIS game into Russian, for
                // instance, cannot be re-encoded as Shift_JIS at all. Leave this
                // `None` unless the target game reads a legacy codepage (always true
                // of RM2K/2003, which render through the OS's legacy ANSI codepage;
                // XP and VX normally read UTF-8, but there can be exceptions) *and*
                // the translation's script fits in
                // that codepage - e.g. translating this same game into French, where
                // Shift_JIS's ASCII range covers it. Forcing a write encoding also
                // means whoever runs the translated game needs their system (or a
                // locale emulator) set to that same codepage - see the "Text
                // encoding" section of the README for the full explanation.
                write_encoding: None,

                // `hashes` and `map_events` have no effect on write. `skip_maps` and a
                // non-empty `game_title` do (on RM2K, `game_title` is the *source* INI
                // title used to look up the translated title in `terms.txt`); neither is
                // needed here.
                ..Default::default()
            },
        ),
        Some("rm2k") => (
            EngineType::RM2K,
            Processor {
                mode: Mode::Write,
                file_flags: FileFlags::Map | FileFlags::other() | FileFlags::Database,
                ..Default::default()
            },
        ),
        _ => {
            eprintln!("expected mvmz or rm2k");
            std::process::exit(2);
        }
    };
    if let Some(label) = encoding {
        let Some(encoding) = encoding_rs::Encoding::for_label(label.as_encoded_bytes()) else {
            eprintln!("unknown encoding {}", label.display());
            std::process::exit(2);
        };
        processor.read_encoding = Some(encoding);
    }
    processor.process(engine, source, translations, Some(output.as_ref()))?;

    Ok(())
}
