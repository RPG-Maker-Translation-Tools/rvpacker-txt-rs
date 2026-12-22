use rvpacker_txt_rs_lib::{EngineType, Error, FileFlags, Mode, Processor};
use std::{env, path::PathBuf};

fn main() -> Result<(), Error> {
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let (Some(source), Some(translations), Some(output)) = (args.next(), args.next(), args.next()) else {
        eprintln!("usage: basic <game data dir> <translations> <output>");
        std::process::exit(2);
    };

    let mut project = Processor {
        file_flags: FileFlags::Map | FileFlags::other(),
        ..Processor::new(Mode::read())
    };
    project.process(EngineType::VXAce, &source, &translations, None)?;

    // Run this part after editing the translation files.
    project.mode = Mode::Write;
    project.process(EngineType::VXAce, &source, &translations, Some(&output))?;
    Ok(())
}
