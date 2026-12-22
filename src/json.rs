//! Edit binary RPG Maker data as JSON. For translation rows, see [`crate::serde`].
//!
//! ```no_run
//! use rvpacker_txt_rs_lib::{EngineType, json};
//!
//! json::generate("Game/Data", "Game/json", false, None)?; // Keep existing exports.
//! // After editing the JSON files and Scripts.rb, rebuild for the original engine.
//! json::write("Game/json", "Game/rebuilt", EngineType::VXAce, None)?;
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```
//!
//! [`generate`] exports an XP, VX or VX Ace directory and [`write()`] rebuilds it after editing.
//! [`generate_rm2k`] and [`write_rm2k`] do the same for 2000 and 2003.
//!
//! Keep Ruby script headers in `Scripts.rb`. For 2000/2003, keep `RPG_RT.ldb.json`
//! with the maps so the writer can identify the engine. MV and MZ already use JSON.
//!
//! For individual Marshal data files see [`generate_file`] and [`write_file`].
//! [`generate_rm2k_save_file`] exports a 2000/2003 save for inspection.

use crate::{
    core::{Base, find_ignoring_case, is_file, rm2k_map_id},
    get_line_separator, get_script_comment,
    marshal_compat::load_marshal,
    processors::write_data_file,
    strip_bom,
    types::{EngineType, Error, Scripts},
};
use marshal_rs::{ArenaSeed, RubyVersion, arena::Arena};
use rm2k::{
    engine::{Engine, SaveOpt},
    file as rm2k_file,
    rpg::{Database, Map as Rm2kMap, TreeMap},
};
use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, SeqAccess, Visitor};
use serde_json::{from_str, to_string_pretty};
use std::{
    fmt::Write,
    fs::{create_dir_all, read, read_dir, read_to_string},
    path::{Path, PathBuf},
};

/// Whether `name` starts with `prefix`, ignoring ASCII case: these games come from Windows, which doesn't tell names apart.
fn has_prefix(name: &str, prefix: &str) -> bool {
    name.as_bytes()
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// A script as [`generate_file`] wrote it, without the newline that ends it.
/// Only strips `\r\n` when the script's header used CRLF, so a literal trailing `\r` in an LF export is kept.
fn script_body(text: &str, crlf: bool) -> String {
    let stripped = if crlf {
        text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n'))
    } else {
        text.strip_suffix('\n')
    };
    stripped.unwrap_or(text).to_owned()
}

/// Generates JSON representation of RPG Maker data file (`rxdata`/`rvdata`/`rvdata2`), and returns the result, that can be converted back later with [`write_file`].
///
/// This function has special case for when `filename` starts with "Scripts" - it will generate a text representation of Ruby code.
///
/// # Parameters
///
/// - `file_content` - content of the RPG Maker data file.
/// - `filename` - name of the RPG Maker data file.
///
/// # Returns
///
/// - [`String`] JSON representation of `file_content` RPG Maker file if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::MarshalLoad`] - if parsing `file_content` Marshal data fails.
///
/// - [`Error::InvalidScripts`] - if `filename` starts with "Scripts", and `file_content` is not a valid scripts file.
///
/// - [`Error::InvalidText`] - if `filename` starts with "Scripts", and script names/text fail to decode with `read_encoding`.
///
pub fn generate_file(
    file_content: &[u8],
    filename: &str,
    read_encoding: Option<&'static encoding_rs::Encoding>,
) -> Result<String, Error> {
    let path = Path::new(filename);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(filename);
    let ruby_version = path
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(EngineType::from_extension)
        .and_then(EngineType::ruby_version);

    if has_prefix(name, "Scripts") {
        let arena = load_marshal(file_content, ruby_version)?.into_owned();
        let scripts = Base::decode_scripts(&arena, arena.root(), read_encoding)?;
        let comment = get_script_comment();
        let sep = get_line_separator();
        let mut result = String::new();

        // Marker collisions with real script names/bodies are intentionally unchecked
        for ((a, b), c) in scripts.numbers.into_iter().zip(scripts.names).zip(scripts.contents) {
            // A newline of its own ends every script, so that [`write`] gives back exactly what it was.
            let _ = write!(result, "{comment}{sep}{a}{sep}{b}\n{c}\n");
        }

        Ok(result)
    } else if has_prefix(name, "Save") {
        // A save is a series of `Marshal.dump` streams in one file, not one.
        let arenas = crate::marshal_compat::load_marshal_many(file_content, ruby_version)?;
        Ok(to_string_pretty(&arenas)?)
    } else {
        let arena = load_marshal(file_content, ruby_version)?;
        Ok(to_string_pretty(&arena)?)
    }
}

/// `from_str` without `serde_json`'s 128-level limit, which data nested 64 deep already exceeds. `marshal-rs` bounds
/// the recursion itself, at `ser::MAX_NESTING` values.
fn parse_arena_json<T: DeserializeOwned>(json: &str) -> serde_json::Result<T> {
    let mut deserializer = serde_json::Deserializer::from_str(json);
    deserializer.disable_recursion_limit();
    let value = T::deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

fn parse_arena_json_with_seed<'de, S: DeserializeSeed<'de>>(json: &'de str, seed: S) -> serde_json::Result<S::Value> {
    let mut deserializer = serde_json::Deserializer::from_str(json);
    deserializer.disable_recursion_limit();
    let value = seed.deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

struct VecArenaSeed(RubyVersion);

impl<'de> DeserializeSeed<'de> for VecArenaSeed {
    type Value = Vec<Arena<'static>>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        struct SeqVisitor(RubyVersion);

        impl<'de> Visitor<'de> for SeqVisitor {
            type Value = Vec<Arena<'static>>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a sequence of Marshal arenas")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut arenas = Vec::new();
                while let Some(arena) = seq.next_element_seed(ArenaSeed(self.0))? {
                    arenas.push(arena);
                }
                Ok(arenas)
            }
        }

        deserializer.deserialize_seq(SeqVisitor(self.0))
    }
}

fn write_file_with(file_content: &str, version: Option<RubyVersion>) -> Result<Vec<u8>, Error> {
    let file_content = strip_bom(file_content);

    // A save is a series of `Marshal.dump` streams, which `generate_file` writes as an array of arenas.
    if file_content.trim_start().starts_with('[') {
        let arenas = match version {
            Some(version) => parse_arena_json_with_seed(file_content, VecArenaSeed(version))?,
            None => parse_arena_json::<Vec<Arena<'static>>>(file_content)?,
        };
        return Ok(arenas.iter().flat_map(marshal_rs::dump).collect());
    }

    let arena = match version {
        Some(version) => parse_arena_json_with_seed(file_content, ArenaSeed(version))?,
        None => parse_arena_json::<Arena<'static>>(file_content)?,
    };
    Ok(marshal_rs::dump(&arena))
}

/// Converts JSON representation of RPG Maker data file (`rxdata`/`rvdata`/`rvdata2`) created with [`generate_file`] back to initial form.
///
/// # Parameters
///
/// - `file_content` - content of the JSON file created with [`generate_file`].
///
/// # Returns
///
/// - [`Vec<u8>`]  Marshal data of `file_content` JSON content.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::JsonParse`] - if parsing `file_content` JSON fails.
///
pub fn write_file(file_content: &str) -> Result<Vec<u8>, Error> {
    write_file_with(file_content, None)
}

/// [`write_file`] using the Ruby version of `engine_type`, so version-specific float mantissas and tags match what
/// [`generate_file`] loaded.
///
/// # Errors
///
/// - [`Error::JsonParse`] - if parsing `file_content` JSON fails.
pub fn write_file_for(file_content: &str, engine_type: EngineType) -> Result<Vec<u8>, Error> {
    write_file_with(file_content, engine_type.ruby_version())
}

/// Generates a JSON representation of an RPG Maker 2000/2003 `RPG_RT.ldb` database
/// file, and returns the result, that can be converted back later with
/// [`write_rm2k_database_file`].
///
/// # Parameters
///
/// - `file_content` - content of the `RPG_RT.ldb` file.
///
/// # Returns
///
/// - [`String`] JSON representation of `file_content` if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::Rm2kLoad`] - if unable to load the LCF data.
#[must_use = "the JSON representation is discarded if not used"]
pub fn generate_rm2k_database_file(file_content: &[u8]) -> Result<String, Error> {
    let loaded = rm2k_file::load_database(file_content)?;
    Ok(to_string_pretty(&loaded.value)?)
}

/// Generates a JSON representation of an RPG Maker 2000/2003 save file (`SaveNN.lsd`). Unlike the other RM2K files, it
/// is for looking at only: there is no way back.
///
/// # Errors
///
/// - [`Error::Rm2kLoad`] - if unable to load the LCF data.
#[must_use = "the JSON representation is discarded if not used"]
pub fn generate_rm2k_save_file(file_content: &[u8]) -> Result<String, Error> {
    let loaded = rm2k_file::load_save(file_content)?;
    Ok(to_string_pretty(&loaded.value)?)
}

/// Converts a JSON representation created with [`generate_rm2k_database_file`] back
/// to an `RPG_RT.ldb` database file.
///
/// The build (2000 vs. 2003) comes from the database's `system.ldb_id`.
///
/// # Parameters
///
/// - `file_content` - content of the JSON file created with
///   [`generate_rm2k_database_file`].
///
/// # Returns
///
/// - [`Vec<u8>`] LCF data of `file_content`.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::JsonParse`] - if parsing `file_content` JSON fails.
pub fn write_rm2k_database_file(file_content: &str) -> Result<Vec<u8>, Error> {
    write_database(file_content).map(|(bytes, _)| bytes)
}

/// [`write_rm2k_database_file`], also returning the build the database says it is, which the other files are written for.
fn write_database(file_content: &str) -> Result<(Vec<u8>, Engine), Error> {
    let database = from_str::<Database<'static>>(strip_bom(file_content))?;
    let engine = Engine::from_ldb_id(database.system.ldb_id);

    let bytes = rm2k_file::to_vec(|out| rm2k_file::save_database(&database, out, engine, SaveOpt::default(), b""));
    Ok((bytes, engine))
}

/// Generates a JSON representation of an RPG Maker 2000/2003 `RPG_RT.lmt` map tree
/// file, and returns the result, that can be converted back later with
/// [`write_rm2k_tree_map_file`].
///
/// # Parameters
///
/// - `file_content` - content of the `RPG_RT.lmt` file.
///
/// # Returns
///
/// - [`String`] JSON representation of `file_content` if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::Rm2kLoad`] - if unable to load the LCF data.
#[must_use = "the JSON representation is discarded if not used"]
pub fn generate_rm2k_tree_map_file(file_content: &[u8]) -> Result<String, Error> {
    let loaded = rm2k_file::load_tree_map(file_content)?;
    Ok(to_string_pretty(&loaded.value)?)
}

/// Converts a JSON representation created with [`generate_rm2k_tree_map_file`] back
/// to an `RPG_RT.lmt` map tree file.
///
/// `TreeMap` has no build indicator, so the caller passes `engine`.
///
/// # Parameters
///
/// - `file_content` - content of the JSON file created with
///   [`generate_rm2k_tree_map_file`].
/// - `engine` - which RPG Maker 2000/2003 build to target.
///
/// # Returns
///
/// - [`Vec<u8>`] LCF data of `file_content`.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::JsonParse`] - if parsing `file_content` JSON fails.
pub fn write_rm2k_tree_map_file(file_content: &str, engine: Engine) -> Result<Vec<u8>, Error> {
    let tree = from_str::<TreeMap<'static>>(strip_bom(file_content))?;

    Ok(rm2k_file::to_vec(|out| {
        rm2k_file::save_tree_map(&tree, out, engine, SaveOpt::default(), b"")
    }))
}

/// Generates a JSON representation of one RPG Maker 2000/2003 `MapNNNN.lmu` map
/// file, and returns the result, that can be converted back later with
/// [`write_rm2k_map_file`].
///
/// # Parameters
///
/// - `file_content` - content of the `MapNNNN.lmu` file.
///
/// # Returns
///
/// - [`String`] JSON representation of `file_content` if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::Rm2kLoad`] - if unable to load the LCF data.
#[must_use = "the JSON representation is discarded if not used"]
pub fn generate_rm2k_map_file(file_content: &[u8]) -> Result<String, Error> {
    let loaded = rm2k_file::load_map(file_content)?;
    Ok(to_string_pretty(&loaded.value)?)
}

/// Converts a JSON representation created with [`generate_rm2k_map_file`] back to a
/// `MapNNNN.lmu` map file.
///
/// See [`write_rm2k_tree_map_file`] for why `engine` is a separate parameter here.
///
/// # Parameters
///
/// - `file_content` - content of the JSON file created with [`generate_rm2k_map_file`].
/// - `engine` - which RPG Maker 2000/2003 build to target.
///
/// # Returns
///
/// - [`Vec<u8>`] LCF data of `file_content`.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::JsonParse`] - if parsing `file_content` JSON fails.
pub fn write_rm2k_map_file(file_content: &str, engine: Engine) -> Result<Vec<u8>, Error> {
    let map = from_str::<Rm2kMap<'static>>(strip_bom(file_content))?;

    Ok(rm2k_file::to_vec(|out| {
        rm2k_file::save_map(&map, out, engine, SaveOpt::default(), b"")
    }))
}

/// Generates JSON representations of older engine files (`.rxdata`, `.rvdata`, `.rvdata2`).
///
/// This function uses [`generate_file`] under the hood, and manages all system calls for you.
///
/// If `force` argument is not set, skips processing already existing files.
///
/// # Parameters
///
/// - `source_path` - Path to the directory containing RPG Maker files.
/// - `output_path` - Path to the directory where `.json` files will be created.
/// - `force` - Whether to overwrite existing JSON representations.
/// - `read_encoding` - Codepage to decode scripts in, UTF-8 if [`None`]. See [`generate_file`].
///
/// # Returns
///
/// - Nothing if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::Io`], if any I/O operation fails.
/// - [`Error::InFile`] - names the file that failed to convert, such as with [`Error::MarshalLoad`].
///
/// # Example
///
/// ```no_run
/// use rvpacker_txt_rs_lib::{json::generate, Error};
///
/// fn main() -> Result<(), Error> {
///     let result = generate("C:/Game/Data", "C:/Game/json", false, None)?;
///     Ok(())
/// }
/// ```
pub fn generate<P: AsRef<Path>, Q: AsRef<Path>>(
    source_path: P,
    output_path: Q,
    force: bool,
    read_encoding: Option<&'static encoding_rs::Encoding>,
) -> Result<(), Error> {
    let entries = read_dir(source_path.as_ref()).map_err(|e| Error::Io(source_path.as_ref().to_path_buf(), e))?;
    create_dir_all(&output_path).map_err(|e| Error::Io(output_path.as_ref().to_path_buf(), e))?;

    for entry in entries {
        let entry = entry.map_err(|e| Error::Io(source_path.as_ref().to_path_buf(), e))?;
        let filename = entry.file_name();

        // Only the engines' data files: anything else in the folder (`desktop.ini`, a backup folder) isn't Marshal.
        if !is_file(&entry)
            || Path::new(&filename)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_none_or(|ext| EngineType::from_extension(ext).is_none_or(|e| e.ruby_version().is_none()))
        {
            log::info!("{}: Not a data file. Skipped.", Path::new(&filename).display());
            continue;
        }

        let is_scripts = has_prefix(&filename.to_string_lossy(), "Scripts");

        // Scripts become Ruby source, and it is that file the existing-output check has to look at.
        let output_file_path = output_path
            .as_ref()
            .join(Path::new(&filename).with_extension(if is_scripts { "rb" } else { "json" }));

        if !force && output_file_path.exists() {
            log::info!(
                "{}: File already exists. Use force mode to overwrite.",
                output_file_path.display()
            );
            continue;
        }

        let path = entry.path();
        let content = read(&path).map_err(|e| Error::Io(path, e))?;

        let filename_str = filename.to_string_lossy();
        let output_content =
            generate_file(&content, filename_str.as_ref(), read_encoding).map_err(|e| e.in_file(&filename_str))?;

        write_data_file(&output_file_path, output_content)?;

        log::info!("{}: Successfully generated JSON.", Path::new(&filename).display());
    }

    Ok(())
}

/// Splits a Ruby source [`generate_file`] made back into its scripts.
fn parse_scripts(content: &str) -> Result<Scripts, Error> {
    // Left in, an editor's byte order mark hides the first header.
    let content = strip_bom(content);

    let mut scripts = Scripts::new(
        Vec::with_capacity(256),
        Vec::with_capacity(256),
        Vec::with_capacity(256),
    );

    let mut prev_content_start = 0;
    let mut prev_crlf = false;
    let mut read = 0;

    for script_line in content.split_inclusive('\n') {
        if script_line.starts_with(get_script_comment()) {
            let line_crlf = script_line.ends_with("\r\n");
            let header = script_line[get_script_comment().len()..]
                .strip_prefix(get_line_separator())
                .ok_or(Error::InvalidScripts("a script header has no magic number or name"))?
                .trim_end_matches(['\r', '\n']);

            let (magic_number, name) = header
                .split_once(get_line_separator())
                .ok_or(Error::InvalidScripts("a script header has no magic number or name"))?;

            scripts.numbers.push(
                magic_number
                    .parse::<i32>()
                    .map_err(|_| Error::InvalidScripts("a magic number is not an integer"))?,
            );
            scripts.names.push(name.to_string());

            if prev_content_start != 0 {
                scripts
                    .contents
                    .push(script_body(&content[prev_content_start..read], prev_crlf));
            } else if !content[..read].trim().is_empty() {
                return Err(Error::InvalidScripts("there is text before the first script header"));
            }

            prev_content_start = read + script_line.len();
            prev_crlf = line_crlf;
        }

        read += script_line.len();
    }

    // Even when empty, so an empty last script keeps its entry.
    if prev_content_start != 0 {
        scripts
            .contents
            .push(script_body(&content[prev_content_start..], prev_crlf));
    } else if !content.is_empty() {
        return Err(Error::InvalidScripts("a nonempty script export has no script header"));
    }

    Ok(scripts)
}

/// Writes `.json` representations created with [`generate`] back to their initial format.
///
/// This function uses [`write_file`] under the hood, and manages all system calls for you.
///
/// # Parameters
///
/// - `json_path` - Path to the directory containing `.json` representations.
/// - `output_path` - Path to the directory, where output files in initial format will be created.
/// - `engine_type` - XP, VX or VX Ace, to choose the file extension. For RM2K use [`write_rm2k`].
/// - `write_encoding` - Codepage to encode scripts in, UTF-8 if [`None`].
///
/// # Returns
///
/// - Nothing if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::Io`], if any I/O operation fails.
/// - [`Error::InFile`] - names the file that failed, and holds one of:
///     - [`Error::JsonParse`] - if parsing any JSON fails.
///     - [`Error::InvalidScripts`] - if a `.rb` file is not a scripts export.
/// - [`Error::UnsupportedEngine`] - if `engine_type` is not a Ruby Marshal engine (RM2K, MV/MZ, or Wolf).
/// - [`Error::UnsupportedWriteEncoding`]/[`Error::UnmappableText`] - if a script can't be encoded in `write_encoding`.
///
/// # Example
///
/// ```no_run
/// use rvpacker_txt_rs_lib::{json::write, EngineType, Error};
///
/// fn main() -> Result<(), Error> {
///     let result = write("C:/Game/json", "C:/Game/json-output", EngineType::VXAce, None);
///     Ok(())
/// }
/// ```
pub fn write<P: AsRef<Path>, Q: AsRef<Path>>(
    json_path: P,
    output_path: Q,
    engine_type: EngineType,
    write_encoding: Option<&'static encoding_rs::Encoding>,
) -> Result<(), Error> {
    if engine_type.ruby_version().is_none() {
        return Err(Error::UnsupportedEngine(engine_type.to_str()));
    }

    Base::check_write_encoding(write_encoding)?;

    let entries = read_dir(json_path.as_ref()).map_err(|e| Error::Io(json_path.as_ref().to_path_buf(), e))?;
    create_dir_all(&output_path).map_err(|e| Error::Io(output_path.as_ref().to_path_buf(), e))?;

    for entry in entries {
        let entry = entry.map_err(|e| Error::Io(json_path.as_ref().to_path_buf(), e))?;
        if !is_file(&entry) {
            continue;
        }
        let filename = entry.file_name();
        let extension = Path::new(&filename).extension().and_then(|ext| ext.to_str());
        // Every `.rb` is a scripts export: `generate` makes one of any file whose name starts with `Scripts`.
        let is_scripts = extension.is_some_and(|ext| ext.eq_ignore_ascii_case("rb"));

        if !is_scripts && extension.is_none_or(|ext| !ext.eq_ignore_ascii_case("json")) {
            continue;
        }

        let path = entry.path();
        let content = read_to_string(&path).map_err(|e| Error::Io(path, e))?;

        let output_file_path = output_path
            .as_ref()
            .join(Path::new(&filename).with_extension(engine_type.extension()));

        let written = if is_scripts {
            parse_scripts(&content).and_then(|scripts| {
                Ok(marshal_rs::dump(&Base::encode_scripts_for(
                    &scripts,
                    engine_type,
                    write_encoding,
                )?))
            })
        } else {
            write_file_for(&content, engine_type)
        }
        .map_err(|e| e.in_file(&filename.to_string_lossy()))?;

        write_data_file(&output_file_path, written)?;

        log::info!("{}: Successfully written.", Path::new(&filename).display());
    }

    Ok(())
}

/// Generates JSON representations of an RPG Maker 2000/2003 project's `RPG_RT.ldb`,
/// `RPG_RT.lmt` and `MapNNNN.lmu` files.
///
/// RM2K counterpart of [`generate`]. Each JSON keeps the original extension before `.json` (`RPG_RT.ldb.json`), since
/// `RPG_RT.ldb` and `RPG_RT.lmt` share a stem.
///
/// If `force` isn't set, skips a file whose JSON representation already exists.
///
/// # Parameters
///
/// - `source_path` - Path to the directory containing the RM2K project's files.
/// - `output_path` - Path to the directory where the `.json` files will be created.
/// - `force` - Whether to overwrite existing JSON representations.
///
/// # Returns
///
/// - Nothing if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::Io`], if any I/O operation fails.
/// - [`Error::InFile`] - names the LCF file that failed to load, and holds [`Error::Rm2kLoad`].
pub fn generate_rm2k<P: AsRef<Path>, Q: AsRef<Path>>(source_path: P, output_path: Q, force: bool) -> Result<(), Error> {
    let source_path = source_path.as_ref();
    let output_path = output_path.as_ref();

    let maps = rm2k_map_files(source_path, false)?;
    create_dir_all(output_path).map_err(|e| Error::Io(output_path.to_path_buf(), e))?;

    let write_json = |filename: &str, path: &Path, convert: fn(&[u8]) -> Result<String, Error>| -> Result<(), Error> {
        let output_file_path = output_path.join(format!("{filename}.json"));

        if !force && output_file_path.exists() {
            log::info!(
                "{}: File already exists. Use force mode to overwrite.",
                output_file_path.display()
            );

            return Ok(());
        }

        let input_name = path.file_name().and_then(|name| name.to_str()).unwrap_or(filename);
        let content = read(path).map_err(|e| Error::Io(path.to_path_buf(), e))?;
        let json = convert(&content).map_err(|e| e.in_file(input_name))?;
        write_data_file(&output_file_path, json)?;
        log::info!("{filename}: Successfully generated JSON.");

        Ok(())
    };

    let ldb_path = find_ignoring_case(source_path, "RPG_RT.ldb");

    if ldb_path.is_file() {
        write_json("RPG_RT.ldb", &ldb_path, generate_rm2k_database_file)?;
    }

    let lmt_path = find_ignoring_case(source_path, "RPG_RT.lmt");

    if lmt_path.is_file() {
        write_json("RPG_RT.lmt", &lmt_path, generate_rm2k_tree_map_file)?;
    }

    for (id, path) in maps {
        write_json(&format!("Map{id:04}.lmu"), &path, generate_rm2k_map_file)?;
    }

    Ok(())
}

/// Writes `.json` representations created with [`generate_rm2k`] back to their
/// original LCF format (`RPG_RT.ldb`, `RPG_RT.lmt`, `MapNNNN.lmu`).
///
/// `RPG_RT.ldb.json` is read first to determine the [`Engine`] (2000 vs. 2003) for the other files. Without it,
/// falls back to [`Engine::R2K`].
///
/// # Parameters
///
/// - `json_path` - Path to the directory containing the `.json` representations.
/// - `output_path` - Path to the directory where the rebuilt LCF files will be created.
///
/// # Returns
///
/// - Nothing if successful.
/// - [`Error`] otherwise.
///
/// # Errors
///
/// - [`Error::Io`], if any I/O operation fails.
/// - [`Error::InFile`] - names the file that failed to parse, and holds [`Error::JsonParse`].
pub fn write_rm2k<P: AsRef<Path>, Q: AsRef<Path>>(json_path: P, output_path: Q) -> Result<(), Error> {
    let json_path = json_path.as_ref();
    let output_path = output_path.as_ref();

    let maps = rm2k_map_files(json_path, true)?;
    create_dir_all(output_path).map_err(|e| Error::Io(output_path.to_path_buf(), e))?;

    let write_bytes = |filename: &str, bytes: Vec<u8>| -> Result<(), Error> {
        let output_file_path = output_path.join(filename);
        write_data_file(&output_file_path, bytes)?;
        log::info!("{filename}: Successfully written.");
        Ok(())
    };

    let mut engine = Engine::R2K;

    let ldb_json_path = find_ignoring_case(json_path, "RPG_RT.ldb.json");

    if ldb_json_path.is_file() {
        let input_name = ldb_json_path
            .file_name()
            .and_then(|n| n.to_str())
            .map_or_else(|| "RPG_RT.ldb.json".to_owned(), str::to_owned);
        let content = read_to_string(&ldb_json_path).map_err(|e| Error::Io(ldb_json_path, e))?;
        let (bytes, database_engine) = write_database(&content).map_err(|e| e.in_file(&input_name))?;
        engine = database_engine;

        write_bytes("RPG_RT.ldb", bytes)?;
    } else {
        log::warn!(
            "RPG_RT.ldb.json not found: the maps and the map tree are written as RPG Maker 2000, which drops fields \
             only 2003 has."
        );
    }

    let lmt_json_path = find_ignoring_case(json_path, "RPG_RT.lmt.json");

    if lmt_json_path.is_file() {
        let input_name = lmt_json_path
            .file_name()
            .and_then(|n| n.to_str())
            .map_or_else(|| "RPG_RT.lmt.json".to_owned(), str::to_owned);
        let content = read_to_string(&lmt_json_path).map_err(|e| Error::Io(lmt_json_path, e))?;
        let bytes = write_rm2k_tree_map_file(&content, engine).map_err(|e| e.in_file(&input_name))?;
        write_bytes("RPG_RT.lmt", bytes)?;
    }

    for (id, path) in maps {
        let name = format!("Map{id:04}.lmu");
        let input_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map_or_else(|| format!("{name}.json"), str::to_owned);
        let content = read_to_string(&path).map_err(|e| Error::Io(path, e))?;
        let bytes = write_rm2k_map_file(&content, engine).map_err(|e| e.in_file(&input_name))?;
        write_bytes(&name, bytes)?;
    }

    Ok(())
}

fn rm2k_map_files(directory: &Path, json: bool) -> Result<Vec<(u32, PathBuf)>, Error> {
    let mut map_ids = crate::HashSet::default();
    let mut maps = Vec::new();
    for entry in read_dir(directory).map_err(|err| Error::Io(directory.to_path_buf(), err))? {
        let entry = entry.map_err(|err| Error::Io(directory.to_path_buf(), err))?;
        if !is_file(&entry) {
            continue;
        }
        let filename = entry.file_name();
        let Some(mut name) = filename.to_str() else { continue };
        if json {
            let Some((stem, _)) = name
                .rsplit_once('.')
                .filter(|(_, ext)| ext.eq_ignore_ascii_case("json"))
            else {
                continue;
            };
            name = stem;
        }
        let Some(id) = rm2k_map_id(name) else { continue };
        if !map_ids.insert(id) {
            return Err(Error::DuplicateMap(id));
        }
        maps.push((id, entry.path()));
    }
    maps.sort_unstable_by_key(|&(id, _)| id);
    Ok(maps)
}
