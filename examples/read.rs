use rvpacker_txt_rs_lib::{
    BaseFlags, DuplicateMode, EngineType, Error, FileFlags, HashMap, Mode, Processor, RPGMFileType,
};

#[allow(clippy::no_effect_underscore_binding)]
fn main() -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1);
    let (Some(engine), Some(source), Some(translations), encoding, None) =
        (args.next(), args.next(), args.next(), args.next(), args.next())
    else {
        eprintln!("usage: read <mvmz|rm2k> <source> <translations> [encoding]");
        std::process::exit(2);
    };
    let (engine, mut processor) = match engine.to_str() {
        Some("mvmz") => (
            EngineType::MVMZ,
            Processor {
                // `Mode::read()` is `Mode::Read { append: false, force: false }` - the
                // "default" read: skip any `.txt` that already exists rather than
                // touching it. `append: true` merges newly-found source lines into an
                // existing file instead of skipping it; `force: true` overwrites it.
                mode: Mode::read(),

                // Every file kind. `FileFlags::other()` alone is every "other" entity
                // kind (`Actors`, `Armors`, ...) without `Map`/`System`/`Scripts`.
                file_flags: FileFlags::all(),

                // `Ignore` applies `.rvpacker-ignore` entries (see `examples/.rvpacker-ignore`)
                // to skip previously-purged entries on read. `SkipObsolete` additionally
                // skips entries no longer present in the game files. `CreateIgnore` only
                // has an effect on purge - see `examples/purge.rs`.
                flags: BaseFlags::Ignore | BaseFlags::SkipObsolete,

                // `Remove` drops a source line that repeats across multiple sections
                // (e.g. the same dialogue in `map002` and `map003`), keeping only its
                // first appearance in the `.txt` file. Doesn't apply to system,
                // scripts, plugins or RM2K terms.
                duplicate_mode: DuplicateMode::Remove,

                // XP/VX/VX Ace may keep their title only in `Game.ini`, not necessarily
                // as UTF-8 - decode it yourself (see `get_ini_title`) and set it here so
                // it ends up in `system.txt`. Left empty, the system file's title is
                // read, as is usual for MV/MZ.
                game_title: String::new(),

                // Feed back hashes persisted from a previous read to let this read
                // skip any file whose content hasn't changed since. Empty here since
                // this is the first read of the run.
                hashes: HashMap::default(),

                // Map ids to leave untouched - useful for maps a translator already
                // hand-finished and doesn't want re-scanned.
                skip_maps: Vec::new(),

                // Per-file entry ids to skip, keyed by `RPGMFileType`. For
                // `RPGMFileType::Map` the ids are map ids, as in `skip_maps`.
                skip_events: Vec::from([(RPGMFileType::Enemies, Vec::from([1u32, 2, 3]))]),

                // Record each event's id, name and coordinates immediately before its
                // dialogue, so a translator working straight in the `.txt` can tell
                // events apart without cross-referencing the game.
                map_events: true,

                // XP/VX (pre-1.9 Ruby) and RM2K text carries no in-file encoding
                // indicator; `None` means UTF-8, and nothing is guessed. Set this once
                // the actual codepage is known (see `get_ini_title`). This is the
                // *read* side only - see `examples/write.rs` for why the write side
                // is a separate, independent setting.
                read_encoding: Some(encoding_rs::SHIFT_JIS),

                // Left at `None`: has no effect on a read.
                write_encoding: None,
            },
        ),
        // RPG Maker 2000/2003 project root (holds `RPG_RT.ldb`/`.lmt`/`MapNNNN.lmu`
        // directly, not a `Data` subdirectory). RM2K bundles every entity kind
        // plus terms into one `RPG_RT.ldb`: `other()` selects its entity lists and
        // `FileFlags::Database` its terms and battle commands.
        Some("rm2k") => (
            EngineType::RM2K,
            Processor {
                mode: Mode::read(),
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
    processor.process(engine, source, translations, None)?;

    // Persist hashes to skip unchanged files on the next run.
    let _hashes_to_persist = processor.hashes;

    Ok(())
}
