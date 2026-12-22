use rvpacker_txt_rs_lib::{BaseFlags, DuplicateMode, EngineType, Error, FileFlags, Mode, Processor};

fn main() -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1);
    let (Some(engine), Some(source), Some(translations), encoding, None) =
        (args.next(), args.next(), args.next(), args.next(), args.next())
    else {
        eprintln!("usage: purge <mvmz|rm2k> <source> <translations> [encoding]");
        std::process::exit(2);
    };
    let (engine, mut processor) = match engine.to_str() {
        Some("mvmz") => (
            EngineType::MVMZ,
            Processor {
                mode: Mode::Purge,
                file_flags: FileFlags::all(),

                // `duplicate_mode` and `map_events` must match the read that produced these `.txt`
                // files, same as write. `BaseFlags::CreateIgnore` is purge-only.
                flags: BaseFlags::CreateIgnore,
                duplicate_mode: DuplicateMode::Remove,
                map_events: true,

                ..Default::default()
            },
        ),
        Some("rm2k") => (
            EngineType::RM2K,
            Processor {
                mode: Mode::Purge,
                file_flags: FileFlags::Map | FileFlags::other() | FileFlags::Database,
                flags: BaseFlags::CreateIgnore,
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

    Ok(())
}
