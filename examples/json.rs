use rvpacker_txt_rs_lib::{
    EngineType, Error,
    json::{generate, generate_file, write, write_file},
};
use std::{
    fs::read,
    path::{Path, PathBuf},
};

fn main() -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(data), Some(json), Some(output), None) = (args.next(), args.next(), args.next(), args.next()) else {
        eprintln!("usage: json <VX Ace Data directory> <json directory> <output>");
        std::process::exit(2);
    };
    whole_directory_round_trip(&data, &json, &output)?;
    single_file_round_trip(&data)
}

/// The usual case: convert every file in a `Data` directory to JSON (`.rb` for
/// `Scripts.*`), then convert that JSON back to the original binary format.
fn whole_directory_round_trip(data: &Path, json: &Path, output: &Path) -> Result<(), Error> {
    // `force: false` - skip a `.json`/`.rb` file that already exists rather
    // than overwriting it.
    generate(data, json, false, None)?;

    // `engine_type` picks the output extension (`.rvdata2`/`.rvdata`/`.rxdata`)
    // - it does not need to match whatever engine `generate` read from, only
    // the one the caller wants to write back as.
    write(json, output, EngineType::VXAce, None)?;

    Ok(())
}

/// The lower-level, no-filesystem functions `generate`/`write` use internally
/// - for a caller that already has one file's bytes in hand.
fn single_file_round_trip(data: &Path) -> Result<(), Error> {
    let actors_content = read(data.join("Actors.rvdata2")).map_err(|e| Error::Io(data.join("Actors.rvdata2"), e))?;

    // Regular data file: JSON in both directions.
    let actors_json = generate_file(&actors_content, "Actors.rvdata2", None)?;
    println!("Actors.rvdata2 -> JSON ({len} bytes)", len = actors_json.len());

    let actors_rewritten = write_file(&actors_json)?;
    println!("JSON -> Actors.rvdata2 ({len} bytes)", len = actors_rewritten.len());

    // `Scripts.*`: `generate_file` returns Ruby source (one script's worth of
    // comment header plus code, concatenated), not JSON, so it goes back
    // through `json::write`'s directory-level `Scripts.rb` handling rather
    // than `write_file`, which only understands JSON.
    let scripts_content = read(data.join("Scripts.rvdata2")).map_err(|e| Error::Io(data.join("Scripts.rvdata2"), e))?;
    let scripts_rb = generate_file(&scripts_content, "Scripts.rvdata2", None)?;
    println!("Scripts.rvdata2 -> Ruby source ({len} bytes)", len = scripts_rb.len());

    Ok(())
}
