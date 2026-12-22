use anyhow::{Context, Result, anyhow, bail};
use clap::{
    ArgAction, Args, Parser, Subcommand, ValueEnum,
    builder::{PossibleValuesParser, TypedValueParser},
    crate_version, value_parser,
};
use clap_verbosity_flag::{InfoLevel, Verbosity};
use encoding_rs::{Encoding, UTF_8};
use rvpacker_lib::{
    BaseFlags, DEFAULT_COMMENT_PREFIX, DEFAULT_LINE_BREAK, DEFAULT_LINE_SEPARATOR, HashMap, Mode, Processor,
    RPGMFileType, RVPACKER_METADATA_FILE, find_ignoring_case, get_comment_prefix, get_ini_title, get_ini_title_rm2k,
    get_line_break, get_line_separator, json,
    processors::write_translation_file,
    serde::{
        export_csv, export_json, export_xlsx, export_xml, export_yaml, import_csv, import_json, import_xlsx,
        import_xml, import_yaml,
    },
    try_set_markers,
    types::{DuplicateMode, EngineType, FileFlags},
};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeMap};
use serde_json::{from_str, to_string};
use std::{
    fs::{File, create_dir_all, read, read_dir, read_to_string},
    io::{BufRead, BufReader, stdin},
    mem::take,
    path::{Path, PathBuf},
    str::FromStr,
    time::Instant,
};

mod archive;
mod asset;

use archive::{ArchiveCommand, execute as execute_archive, extract_entries};
use asset::{AssetCommand, execute as execute_asset};

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Largest index accepted, so a range can't expand into billions of entries.
const MAX_INDEX: u32 = 65536;

/// Parses `0,1,5-8` into the indices it spells out. Empty parts are ignored.
fn parse_indices(s: &str) -> Result<Vec<u32>, String> {
    let mut indices = Vec::new();

    for part in s.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        if let Some((a, b)) = part.split_once('-') {
            let (a, b) = (a.trim(), b.trim());
            let start = a
                .parse::<u32>()
                .map_err(|e| format!("Invalid start of range `{a}`: {e}"))?;
            let end = b
                .parse::<u32>()
                .map_err(|e| format!("Invalid end of range `{b}`: {e}"))?;

            if start > end {
                return Err(format!("Range `{part}` is reversed (start > end)"));
            }

            if end > MAX_INDEX {
                return Err(format!("Range `{part}` goes above the index limit of {MAX_INDEX}"));
            }

            indices.extend(start..=end);
        } else {
            let index = part
                .parse::<u32>()
                .map_err(|e| format!("Invalid integer `{part}`: {e}"))?;

            if index > MAX_INDEX {
                return Err(format!("Index `{part}` is above the index limit of {MAX_INDEX}"));
            }

            indices.push(index);
        }
    }

    Ok(indices)
}

#[derive(Clone, Debug)]
pub struct SkipMaps(pub Vec<u32>);

impl FromStr for SkipMaps {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_indices(s).map(SkipMaps)
    }
}

/// Raw file-kind name, not yet an [`RPGMFileType`]: the engine that gives it meaning isn't known at parse time.
/// See [`resolve_file_type`].
#[derive(Clone, Debug)]
pub struct SkipEvents(pub Vec<(String, Vec<u32>)>);

impl FromStr for SkipEvents {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut result = Vec::new();

        for section in s.split(';').map(str::trim).filter(|section| !section.is_empty()) {
            let Some((file, indices)) = section.split_once(':') else {
                return Err(format!("Invalid section `{section}`, expected `file:0,1,..`"));
            };

            result.push((file.trim().to_string(), parse_indices(indices)?));
        }

        Ok(Self(result))
    }
}

const SKIP_EVENT_NAMES: &str = "actors, armors, classes, commonevents, enemies, items, skills, states, troops, weapons";
const RM2K_SKIP_EVENT_NAMES: &str =
    "actors, battlecommands, classes, commonevents, enemies, items, skills, states, terms, troops";

/// Resolves a `--skip-events` file-kind name to the engine's [`RPGMFileType`] variant.
///
/// Names must match exactly: prefix matching would let a typo like `acts` mean `actors`. An unknown name is an error,
/// since skipping nothing silently would leave events in the output that the user meant to skip.
fn resolve_file_type(name: &str, engine_type: EngineType) -> Result<RPGMFileType, String> {
    let is_rm2k = engine_type == EngineType::RM2K;
    let pick = |non_rm2k, rm2k| if is_rm2k { rm2k } else { non_rm2k };

    let file_type = match name.to_ascii_lowercase().as_str() {
        "actors" => pick(RPGMFileType::Actors, RPGMFileType::Rm2kActors),
        "classes" => pick(RPGMFileType::Classes, RPGMFileType::Rm2kClasses),
        "commonevents" => pick(RPGMFileType::Events, RPGMFileType::Rm2kCommonEvents),
        "enemies" => pick(RPGMFileType::Enemies, RPGMFileType::Rm2kEnemies),
        "items" => pick(RPGMFileType::Items, RPGMFileType::Rm2kItems),
        "skills" => pick(RPGMFileType::Skills, RPGMFileType::Rm2kSkills),
        "states" => pick(RPGMFileType::States, RPGMFileType::Rm2kStates),
        "troops" => pick(RPGMFileType::Troops, RPGMFileType::Rm2kTroops),
        "armors" if !is_rm2k => RPGMFileType::Armors,
        "weapons" if !is_rm2k => RPGMFileType::Weapons,
        "terms" if is_rm2k => RPGMFileType::Rm2kTerms,
        "battlecommands" if is_rm2k => RPGMFileType::Rm2kBattleCommands,
        _ => {
            let expected = if is_rm2k {
                RM2K_SKIP_EVENT_NAMES
            } else {
                SKIP_EVENT_NAMES
            };

            return Err(format!(
                "`{name}` is not a file kind with events to skip for this engine. Expected one of: {expected}"
            ));
        }
    };

    Ok(file_type)
}

#[derive(Clone, Copy, Debug)]
pub struct FFlags(pub FileFlags);

impl FromStr for FFlags {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut flags = FileFlags::empty();

        for name in s.split(',').map(str::trim).filter(|name| !name.is_empty()) {
            flags.insert(resolve_file_kind(name)?);
        }

        Ok(Self(flags))
    }
}

const FILE_KIND_NAMES: &str = "map, actors, armors, classes, commonevents, enemies, items, skills, states, system, \
                               troops, weapons, scripts, plugins, database";

/// Resolves a `--skip-files` name, ignoring case. Names must match exactly: prefix matching would let a typo like
/// `actress` mean actors.
fn resolve_file_kind(name: &str) -> Result<FileFlags, String> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "actors" => FileFlags::Actors,
        "armors" => FileFlags::Armors,
        "classes" => FileFlags::Classes,
        "commonevents" => FileFlags::CommonEvents,
        "database" => FileFlags::Database,
        "enemies" => FileFlags::Enemies,
        "items" => FileFlags::Items,
        "map" => FileFlags::Map,
        "plugins" | "scripts" => FileFlags::Scripts,
        "skills" => FileFlags::Skills,
        "states" => FileFlags::States,
        "system" => FileFlags::System,
        "troops" => FileFlags::Troops,
        "weapons" => FileFlags::Weapons,
        _ => {
            return Err(format!(
                "`{name}` is not a file kind. Expected one of: {FILE_KIND_NAMES}"
            ));
        }
    })
}

/// A bare file name has an empty parent, which is not a usable directory.
pub(crate) fn parent_or_dot(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Parses a codepage by its WHATWG label (`shift-jis`, `windows-1251`, ...).
///
/// Rejects non-ASCII-compatible codepages (UTF-16 and friends): decoding game text as one silently produces garbage.
/// Game files often carry no encoding, so the user has to name one. The `euc-kr` label is UHC/CP949.
pub(crate) fn parse_encoding(label: &str) -> Result<&'static Encoding, String> {
    let encoding = Encoding::for_label(label.as_bytes()).ok_or_else(|| format!("`{label}` is not a known encoding"))?;

    if !encoding.is_ascii_compatible() {
        return Err(format!(
            "`{label}` is not ASCII-compatible, so it can't be used for game text"
        ));
    }

    Ok(encoding)
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    #[serde(default)]
    duplicate_mode: DuplicateMode,
    line_separator: Option<String>,
    line_break: Option<String>,
    comment_prefix: Option<String>,
    /// Canonical WHATWG label, so it round-trips through [`Encoding::for_label`].
    /// Also needed on write: source lines are looked up in the `.txt`, which must be decoded the same way it was produced.
    read_encoding: Option<String>,
    /// Whether `read` recorded event headers. `append`/`purge` regenerate the files and would drop them otherwise.
    /// Absent in older metadata, meaning off.
    #[serde(default)]
    map_events: bool,
    /// Whether `read` used `--use-ini-title` (with `--read-encoding`) to override the game title.
    #[serde(default)]
    use_ini_title: bool,
    #[serde(serialize_with = "serialize_sorted_hashes")]
    hashes: Option<HashMap<String, u64>>,
}

pub(crate) fn confirm(prompt: &str, mut reader: impl BufRead) -> std::io::Result<bool> {
    println!("{prompt}");
    let mut input = String::with_capacity(4);
    reader.read_line(&mut input)?;
    Ok(input.trim_end() == "Y")
}

// serde's serialize_with hands the field over as &Option<T>, so the reference has to stay.
#[allow(clippy::ref_option)]
fn serialize_sorted_hashes<S>(hashes: &Option<HashMap<String, u64>>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    match hashes {
        Some(map) => {
            let mut entries: Vec<(&String, &u64)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let mut m = serializer.serialize_map(Some(entries.len()))?;
            for (k, v) in entries {
                m.serialize_entry(k, v)?;
            }
            m.end()
        }
        None => serializer.serialize_none(),
    }
}

/// Resolves a codepage's canonical WHATWG label (as stored in `.rvpacker-metadata`, from [`Encoding::name`]) back to
/// an [`Encoding`], for [`Processor::read_encoding`]/[`Processor::write_encoding`].
fn resolve_encoding(label: Option<&str>) -> Option<&'static Encoding> {
    let label = label?;
    match parse_encoding(label) {
        Ok(encoding) => Some(encoding),
        Err(reason) => {
            eprintln!("warning: {reason}; ignoring it");
            None
        }
    }
}

fn apply_format_overrides(
    line_separator: Option<&String>,
    line_break: Option<&String>,
    comment_prefix: Option<&String>,
) -> Result<(), anyhow::Error> {
    if line_separator.is_none() && line_break.is_none() && comment_prefix.is_none() {
        return Ok(());
    }

    let leak = |value: &String| Box::leak(value.clone().into_boxed_str()) as &'static str;
    try_set_markers(
        line_separator.map_or_else(get_line_separator, leak),
        line_break.map_or_else(get_line_break, leak),
        comment_prefix.map_or_else(get_comment_prefix, leak),
    )?;

    Ok(())
}

#[derive(Args, Debug)]
struct SharedArgs {
    /// Skips processing specified file kinds, separated by comma. Names must match exactly, ignoring case:
    /// `map`, `actors`, `armors`, `classes`, `commonevents`, `enemies`, `items`, `skills`, `states`, `system`, `troops`,
    /// `weapons`, `scripts`, `database` (RM2K only). `plugins` is the same as `scripts`.
    #[arg(
        short,
        long,
        alias = "skip",
        value_name = "FILES",
        display_order = 94,
        default_value = "",
        value_parser = value_parser!(FFlags)
    )]
    skip_files: FFlags,

    /// Skips processing specified maps, separated by comma.
    #[arg(
        long,
        alias = "sm",
        value_name = "MAP_INDICES",
        value_parser = value_parser!(SkipMaps),
        default_value = ""
    )]
    skip_maps: SkipMaps,

    /// Skips specified events. Has no effect on maps.
    /// Syntax: `file:0,1,..;file:0,1,..`. File names must match exactly, ignoring case: `actors`, `commonevents`, ...
    /// An unknown name is an error. RM2K takes its own set of names.
    #[arg(
        long,
        alias = "se",
        value_name = "EVENT_INDICES",
        value_parser = value_parser!(SkipEvents),
        default_value = ""
    )]
    skip_events: SkipEvents,

    /// Controls how to handle duplicates in text. Defaults to `allow`.
    /// Left unset, the value recorded in `.rvpacker-metadata` is used.
    #[arg(
        short,
        long,
        alias = "dup-mode",
        display_order = 93,
        value_parser = PossibleValuesParser::new(["allow", "remove"]).map(|s| DuplicateMode::from_str(&s).unwrap())
    )]
    duplicate_mode: Option<DuplicateMode>,
}

#[derive(Args, Debug)]
#[allow(clippy::struct_excessive_bools)]
struct ReadArgs {
    /// How to handle existing translation files.
    /// `default` - Leaves existing translation files alone, and writes only the missing ones.
    /// `append` - Adds new game text not already present, skips files unchanged since the last read, and keeps translations for text no longer in the game (see `--skip-obsolete`).
    /// `force` - Rewrites existing translation files, after asking for confirmation.
    /// `force-append` - `append` plus `force`, which bypasses the hash check.
    #[arg(
        short,
        long,
        alias = "mode",
        default_value = "default",
        value_name = "MODE",
        display_order = 3,
        value_parser = PossibleValuesParser::new(["default", "append", "force", "force-append"]).map(|s| Mode::from_str(&s).unwrap())
    )]
    read_mode: Mode,

    #[arg(short = 'S', long, hide = true, action = ArgAction::SetTrue)]
    silent: bool,

    /// Ignore entries from `.rvpacker-ignore` file.
    #[arg(short = 'I', long, action = ArgAction::SetTrue)]
    ignore: bool,

    /// With `append`, drops translations for text no longer in the game, instead of keeping them.
    #[arg(long, alias = "so", action = ArgAction::SetTrue)]
    skip_obsolete: bool,

    /// Records where in the map events each line comes from. Recorded in `.rvpacker-metadata`, so `append`/`purge` keep it.
    #[arg(short, long, alias = "me", action = ArgAction::SetTrue)]
    map_events: bool,

    /// Prints `Game.ini`'s (or, if absent, `RPG_RT.ini`'s) title decoded with the given encoding, to help find `--read-encoding`.
    #[arg(long, value_name = "ENCODING", value_parser = parse_encoding)]
    probe_ini_title: Option<&'static Encoding>,

    /// Overrides the system file's title with the one decoded from `Game.ini`/`RPG_RT.ini` using `--read-encoding`.
    /// Opt-in: a wrong encoding silently corrupts the title.
    #[arg(long, action = ArgAction::SetTrue)]
    use_ini_title: bool,

    #[command(flatten)]
    shared: SharedArgs,
}

#[derive(Args, Debug)]
struct PurgeArgs {
    /// Creates an ignore file from purged lines, to prevent their further appearance when reading with `--mode append`
    #[arg(short, long, action = ArgAction::SetTrue, display_order = 23)]
    create_ignore: bool,

    /// Keeps map event headers. Not needed if `read` used `--map-events`, which is recorded in `.rvpacker-metadata`.
    #[arg(short, long, alias = "me", action = ArgAction::SetTrue)]
    map_events: bool,

    #[command(flatten)]
    shared: SharedArgs,
}

#[derive(Debug, Subcommand)]
enum JsonSubcommand {
    /// Generates JSON representations of older engines' files in `json` directory
    Generate {
        /// `default` - Skips files whose JSON already exists. `force` - Overwrites them
        #[arg(
            short,
            long,
            alias = "mode",
            default_value = "default",
            value_name = "MODE",
            value_parser = PossibleValuesParser::new(["default", "force"]).map(|s| Mode::from_str(&s).unwrap())
        )]
        read_mode: Mode,
    },

    /// Writes JSON representations of older engines' files from `json` directory back to original files
    Write,
}

/// A structured format translation `.txt` files can be exported to/imported from - see [`SerdeSubcommand`].
#[derive(Clone, Copy, Debug, ValueEnum)]
enum SerdeFormat {
    Json,
    Csv,
    Xml,
    Xlsx,
    Yaml,
}

impl SerdeFormat {
    const fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
            Self::Xml => "xml",
            Self::Xlsx => "xlsx",
            Self::Yaml => "yaml",
        }
    }
}

#[derive(Debug, Subcommand)]
enum SerdeSubcommand {
    /// Exports translation `.txt` files to a structured format, for editing in external tools (spreadsheet
    /// editors, XML/YAML-aware editors, ...)
    Export {
        /// Format to export the translation files to
        format: SerdeFormat,
    },

    /// Imports a structured format created with `serde export` back into translation `.txt` files
    Import {
        /// Format to import the translation files from
        format: SerdeFormat,
    },
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Parses game files to `.txt` format, and decrypts any `.rgss` archive if it's present
    Read(ReadArgs),

    /// Writes translated game files to the output directory
    Write(SharedArgs),

    /// Purges lines without translation from translation files
    Purge(PurgeArgs),

    /// JSON generation and writing commands
    Json {
        #[command(subcommand)]
        subcommand: JsonSubcommand,
    },

    /// Exports/imports translation files to/from structured formats
    /// (JSON, CSV, XML, XLSX, YAML)
    Serde {
        #[command(subcommand)]
        subcommand: SerdeSubcommand,
    },

    /// Decrypts/encrypts RPG Maker MV/MZ audio and image assets, without any game parsing. Uses `-i`/`-o` as directories
    Asset {
        #[command(subcommand)]
        command: AssetCommand,
    },

    /// Decrypts/encrypts RPG Maker XP/VX/VX Ace `.rgss` archives, without any game parsing. Uses `-i`/`-o` as paths
    Archive {
        #[command(subcommand)]
        subcommand: ArchiveCommand,
    },
}

/// Parses RPG Maker 2000/2003/XP/VX/VX Ace/MV/MZ game text to `.txt` files and writes them back. MV/MZ/XP/VX/VX Ace read
/// the `data`/`Data` directory and decrypt any `.rgss` archive; RPG Maker 2000/2003 read `RPG_RT.ldb` from the input directory.
/// Translation files go in `translation`.
#[derive(Debug, Parser)]
#[command(version = crate_version!(), next_line_help = true, term_width = 120)]
struct Cli {
    /// Input directory containing the game files. For MV/MZ, pass the `www` folder.
    #[arg(short, long, global = true, default_value = "./", value_name = "INPUT_PATH", value_parser = value_parser!(PathBuf), display_order = 1)]
    input_dir: PathBuf,

    /// Output directory to output files to
    #[arg(short, long, global = true, value_name = "OUTPUT_PATH", value_parser = value_parser!(PathBuf), display_order = 2)]
    output_dir: Option<PathBuf>,

    /// Separator between the source and translation columns. Defaults to `<#>`; unset uses the value in `.rvpacker-metadata`.
    #[arg(long, global = true, value_name = "SEPARATOR", display_order = 4)]
    line_separator: Option<String>,

    /// Marker that line breaks are normalized to in translation files. Defaults to `\#`; unset uses the value in `.rvpacker-metadata`.
    #[arg(long, global = true, value_name = "BREAK", display_order = 5)]
    line_break: Option<String>,

    /// Prefix marking a translation line as a comment (`ID`, `NAME`, ignore entries, ...). Defaults to `<!>`; unset uses the value in `.rvpacker-metadata`.
    #[arg(long, global = true, value_name = "PREFIX", display_order = 6)]
    comment_prefix: Option<String>,

    /// Codepage to decode the game's own text with. Needed for RPG Maker 2000/2003 and XP/VX `Scripts.*`, which store
    /// no encoding; unset and unrecorded, text is read as UTF-8 and text that isn't valid in it fails the run. VX Ace rarely needs it.
    ///
    /// Also used on write, to decode source lines when looking them up. `--probe-ini-title`/`--use-ini-title` help find
    /// the value: the `Game.ini` title is written in the same codepage as the rest of the game's text.
    ///
    /// Independent of `--write-encoding`. Unset, the value recorded in `.rvpacker-metadata` is used.
    #[arg(long, global = true, value_name = "ENCODING", value_parser = parse_encoding, display_order = 7)]
    read_encoding: Option<&'static Encoding>,

    /// Codepage to encode translated text with when writing. Unset writes UTF-8, which can't silently mangle a translation.
    ///
    /// Only set this if the target engine has no Unicode text rendering (RPG Maker 2000/2003, XP, VX), the translation
    /// fits the codepage, and the player's system uses it too. Characters that can't be represented fail the file's
    /// write instead of being silently replaced.
    ///
    /// Independent of `--read-encoding`. Never recorded in `.rvpacker-metadata`, so pass it on every `write`.
    #[arg(long, global = true, value_name = "ENCODING", value_parser = parse_encoding, display_order = 8)]
    write_encoding: Option<&'static Encoding>,

    /// Codepage the file names inside a `.rgss` archive decode with, when `read` or `json generate` extracts it. Unset,
    /// `--read-encoding` is used.
    ///
    /// Not recorded in `.rvpacker-metadata`, as the archive is extracted once, when the system file is missing.
    #[arg(long, global = true, value_name = "ENCODING", value_parser = parse_encoding, display_order = 9)]
    archive_read_encoding: Option<&'static Encoding>,

    #[command(subcommand)]
    command: Command,

    #[command(flatten)]
    verbosity: Verbosity<InfoLevel>,
}

fn parse_metadata(metadata_file_path: &Path) -> Result<Option<Metadata>> {
    if !metadata_file_path.exists() {
        return Ok(None);
    }

    let metadata_file_content =
        read_to_string(metadata_file_path).with_context(|| metadata_file_path.display().to_string())?;
    let metadata = from_str(&metadata_file_content).with_context(|| metadata_file_path.display().to_string())?;
    Ok(Some(metadata))
}

struct Session<'a> {
    engine_type: EngineType,

    input_dir: PathBuf,
    system_file_path: PathBuf,
    game_ini_path: PathBuf,
    rpg_rt_ini_path: PathBuf,
    metadata_file_path: PathBuf,

    source_path: PathBuf,
    translation_path: PathBuf,

    archive_path: Option<PathBuf>,
    output_dir: PathBuf,

    line_separator: Option<String>,
    line_break: Option<String>,
    comment_prefix: Option<String>,
    /// The codepage's canonical WHATWG label - see [`Metadata::read_encoding`].
    read_encoding: Option<String>,
    write_encoding: Option<&'static Encoding>,
    archive_read_encoding: Option<&'static Encoding>,

    start_time: &'a mut Instant,
}

impl<'a> Session<'a> {
    pub fn new(cli: &mut Cli, start_time: &'a mut Instant) -> Result<Self, anyhow::Error> {
        let input_dir = take(&mut cli.input_dir);

        if !input_dir.exists() {
            bail!("Input directory does not exist.");
        }

        let output_dir = take(&mut cli.output_dir).unwrap_or_else(|| input_dir.clone());

        if !output_dir.exists() {
            bail!("Output directory does not exist.");
        }

        let translation_path = output_dir.join("translation");
        let metadata_file_path = translation_path.join(RVPACKER_METADATA_FILE);

        // 2000/2003 keep their files at the project root with no `data`/`Data` directory, so check `RPG_RT.ldb` first.
        let rm2k_database_path = find_ignoring_case(&input_dir, "RPG_RT.ldb");

        let (engine_type, source_path, system_file_path, archive_path) = if rm2k_database_path.exists() {
            (EngineType::RM2K, input_dir.clone(), rm2k_database_path, None)
        } else {
            // Archive-only games get their data directory when `read` extracts the archive.
            let source_path = find_ignoring_case(&input_dir, "Data");

            let archive = |name| {
                let path = find_ignoring_case(&input_dir, name);
                path.exists().then_some(path)
            };

            let type_paths = [
                (EngineType::MVMZ, find_ignoring_case(&source_path, "System.json"), None),
                (
                    EngineType::VXAce,
                    find_ignoring_case(&source_path, "System.rvdata2"),
                    archive("Game.rgss3a"),
                ),
                (
                    EngineType::VX,
                    find_ignoring_case(&source_path, "System.rvdata"),
                    archive("Game.rgss2a"),
                ),
                (
                    EngineType::XP,
                    find_ignoring_case(&source_path, "System.rxdata"),
                    archive("Game.rgssad"),
                ),
            ];

            let Some((engine_type, system_file_path, archive_path)) =
                type_paths
                    .into_iter()
                    .find_map(|(engine_type, system_file_path, archive_path)| {
                        if !system_file_path.exists() && archive_path.is_none() {
                            return None;
                        }

                        Some((engine_type, system_file_path, archive_path))
                    })
            else {
                bail!(
                    "Couldn't determine game engine. Check the existence of `System` file inside `data`/`Data` \
                     directory, `.rgss` archive, or `RPG_RT.ldb` in the input directory ({}).",
                    input_dir.display()
                );
            };

            (engine_type, source_path, system_file_path, archive_path)
        };

        let game_ini_path = find_ignoring_case(&input_dir, "Game.ini");
        let rpg_rt_ini_path = find_ignoring_case(&input_dir, "RPG_RT.ini");

        let line_separator = take(&mut cli.line_separator);
        let line_break = take(&mut cli.line_break);
        let comment_prefix = take(&mut cli.comment_prefix);
        let read_encoding = take(&mut cli.read_encoding).map(|e| e.name().to_string());
        let write_encoding = take(&mut cli.write_encoding);
        let archive_read_encoding = take(&mut cli.archive_read_encoding);

        Ok(Self {
            engine_type,
            input_dir,
            system_file_path,
            game_ini_path,
            rpg_rt_ini_path,
            metadata_file_path,
            source_path,
            translation_path,
            archive_path,
            output_dir,
            line_separator,
            line_break,
            comment_prefix,
            read_encoding,
            write_encoding,
            archive_read_encoding,
            start_time,
        })
    }

    /// Reads the raw title bytes from `Game.ini`, or from `RPG_RT.ini` on RM2K.
    fn read_ini_title(&self) -> Result<Vec<u8>, anyhow::Error> {
        if self.engine_type.is_mvmz() {
            bail!(
                "`Game.ini`/`RPG_RT.ini` title parsing has no effect on MV/MZ, which carries its title in \
                 `System.json`"
            );
        }

        if self.engine_type == EngineType::RM2K {
            if self.rpg_rt_ini_path.exists() {
                let content =
                    read(&self.rpg_rt_ini_path).with_context(|| self.rpg_rt_ini_path.display().to_string())?;
                return Ok(get_ini_title_rm2k(&content)?);
            }

            bail!("{} does not exist.", self.rpg_rt_ini_path.display());
        }

        if self.game_ini_path.exists() {
            let content = read(&self.game_ini_path).with_context(|| self.game_ini_path.display().to_string())?;
            Ok(get_ini_title(&content)?)
        } else if self.rpg_rt_ini_path.exists() {
            let content = read(&self.rpg_rt_ini_path).with_context(|| self.rpg_rt_ini_path.display().to_string())?;
            Ok(get_ini_title_rm2k(&content)?)
        } else {
            bail!(
                "Neither {} nor {} exists.",
                self.game_ini_path.display(),
                self.rpg_rt_ini_path.display()
            );
        }
    }

    fn ini_game_title(&self, use_ini_title: bool, encoding: Option<&'static Encoding>) -> String {
        if !use_ini_title {
            return String::new();
        }

        let Some(encoding) = encoding else {
            eprintln!("warning: --use-ini-title has no effect without --read-encoding, which decodes the title");
            return String::new();
        };

        match self.read_ini_title() {
            Ok(title) => {
                let (title, _, had_errors) = encoding.decode(&title);

                if had_errors {
                    eprintln!(
                        "warning: decoding the title as {} produced replacement characters - this is probably not the \
                         right encoding",
                        encoding.name()
                    );
                }

                title.into_owned()
            }
            Err(err) => {
                eprintln!("warning: {err}");
                String::new()
            }
        }
    }

    /// Decodes `Game.ini`'s (or, if absent, `RPG_RT.ini`'s) title with
    /// `encoding` and prints it, for `--probe-ini-title`. Reads nothing else.
    fn print_ini_title(&self, encoding: &'static Encoding) -> Result<(), anyhow::Error> {
        let title_bytes = self.read_ini_title()?;
        let (title, _, had_errors) = encoding.decode(&title_bytes);

        println!("{title}");

        if had_errors {
            eprintln!("warning: decoding produced replacement characters - this is probably not the right encoding");
        }

        Ok(())
    }

    /// Turns the `--skip-events` names into the file kinds the library keys its skip lists by.
    /// Fails on the first unknown name.
    fn skip_event_kinds(&self, skip_events: SkipEvents) -> Result<Vec<(RPGMFileType, Vec<u32>)>, anyhow::Error> {
        skip_events
            .0
            .into_iter()
            .map(|(name, ids)| {
                let file_type = resolve_file_type(&name, self.engine_type).map_err(|error| anyhow!(error))?;
                Ok((file_type, ids))
            })
            .collect()
    }

    /// The file kinds to process: all but the skipped ones. `database` exists only in RM2K, so skipping it on any other
    /// engine is an error.
    fn file_flags(&self, skip_files: FFlags) -> Result<FileFlags, anyhow::Error> {
        if self.engine_type != EngineType::RM2K && skip_files.0.contains(FileFlags::Database) {
            bail!("`database` is an RM2K-only file kind, and this game is not RM2K. Remove it from `--skip-files`.");
        }

        Ok(FileFlags::all() & !skip_files.0)
    }

    /// Precedence: explicit command-line flag, then `.rvpacker-metadata`, then defaults. Recorded format settings win
    /// over anything the user didn't ask for. A recorded `hashes` passes through untouched.
    fn merge_metadata(
        &self,
        duplicate_mode: Option<DuplicateMode>,
        map_events: bool,
        recorded: Option<Metadata>,
    ) -> Metadata {
        let recorded = recorded.unwrap_or_default();

        Metadata {
            duplicate_mode: duplicate_mode.unwrap_or(recorded.duplicate_mode),
            line_separator: self.line_separator.clone().or(recorded.line_separator),
            line_break: self.line_break.clone().or(recorded.line_break),
            comment_prefix: self.comment_prefix.clone().or(recorded.comment_prefix),
            read_encoding: self.read_encoding.clone().or(recorded.read_encoding),
            // A flag can only turn the headers on. To turn them off, delete `.rvpacker-metadata`.
            map_events: map_events || recorded.map_events,
            use_ini_title: recorded.use_ini_title,
            hashes: recorded.hashes,
        }
    }

    fn load_metadata(
        &self,
        duplicate_mode: Option<DuplicateMode>,
        map_events: bool,
        read_mode: Option<Mode>,
    ) -> Result<(Metadata, Option<&'static Encoding>)> {
        let recorded = match parse_metadata(&self.metadata_file_path) {
            Ok(recorded) => recorded,
            Err(error) if read_mode.is_some_and(Mode::is_default) => {
                eprintln!("warning: ignoring the unreadable `.rvpacker-metadata`: {error:#}");
                None
            }
            Err(error) => return Err(error),
        };
        let mut resolved_saved: Option<Option<&'static Encoding>> = None;
        if read_mode.is_some_and(|mode| mode.is_append() || mode.is_default_default())
            && let Some(saved) = &recorded
        {
            for (name, requested, current) in [
                (
                    "line separator",
                    &self.line_separator,
                    saved.line_separator.as_deref().unwrap_or(DEFAULT_LINE_SEPARATOR),
                ),
                (
                    "line break",
                    &self.line_break,
                    saved.line_break.as_deref().unwrap_or(DEFAULT_LINE_BREAK),
                ),
                (
                    "comment prefix",
                    &self.comment_prefix,
                    saved.comment_prefix.as_deref().unwrap_or(DEFAULT_COMMENT_PREFIX),
                ),
            ] {
                if requested.as_deref().is_some_and(|value| value != current) {
                    bail!("Translation files use `{current}` as the {name}. Pass `-r force` to rebuild them.");
                }
            }
            if duplicate_mode.is_some_and(|mode| mode != saved.duplicate_mode) {
                bail!("Translation files use a different duplicate mode. Pass `-r force` to rebuild them.");
            }
            let current_encoding = saved.read_encoding.as_deref().unwrap_or("UTF-8");
            let saved_resolved = resolve_encoding(saved.read_encoding.as_deref());
            resolved_saved = Some(saved_resolved);
            let saved_encoding = saved_resolved.unwrap_or(UTF_8);
            if let Some(requested) = self.read_encoding.as_deref()
                && resolve_encoding(Some(requested)) != Some(saved_encoding)
            {
                bail!(
                    "Translation files use `{current_encoding}` as the read encoding. Pass `-r force` to rebuild them."
                );
            }
            if map_events && !saved.map_events && read_mode.is_some_and(Mode::is_default_default) {
                bail!(
                    "Translation files were read without `--map-events`. Pass `-r force` or `-r append` to add event headers."
                );
            }
        }
        let metadata = self.merge_metadata(duplicate_mode, map_events, recorded);
        apply_format_overrides(
            metadata.line_separator.as_ref(),
            metadata.line_break.as_ref(),
            metadata.comment_prefix.as_ref(),
        )?;
        let resolved_read_encoding = match (self.read_encoding.as_deref(), resolved_saved) {
            (None, Some(resolved)) => resolved,
            _ => resolve_encoding(metadata.read_encoding.as_deref()),
        };
        Ok((metadata, resolved_read_encoding))
    }

    /// Extracts the `.rgss` archive into the input directory unless the system file already exists. Names decode with
    /// `--archive-read-encoding`, else `read_encoding` (UTF-8 if neither is set). Undecodable entries are skipped with a
    /// warning rather than written under a colliding name.
    fn extract_archive(&mut self, read_encoding: Option<&'static Encoding>) -> Result<(), anyhow::Error> {
        let Some(archive_path) = &self.archive_path else {
            return Ok(());
        };

        if self.system_file_path.exists() {
            return Ok(());
        }

        let encoding = self.archive_read_encoding.or(read_encoding).unwrap_or(UTF_8);
        // Entries are decrypted one at a time as they're read, so the archive itself never has to fit in memory.
        let mut archive = BufReader::new(File::open(archive_path).with_context(|| archive_path.display().to_string())?);
        let canonical_archive = archive_path.canonicalize().ok();
        let skipped = extract_entries(
            &mut archive,
            &self.input_dir,
            encoding,
            None,
            "input directory",
            canonical_archive.as_deref(),
        )?;

        if skipped > 0 {
            eprintln!(
                "warning: {skipped} archive entries were skipped. If they matter, pass the right codepage to \
                 `--archive-read-encoding` and run again."
            );
        }

        // The archive itself decides the `data`/`Data` casing on case-sensitive filesystems.
        if let Some(extracted_data) = Some(find_ignoring_case(&self.input_dir, "Data")).filter(|p| p.is_dir()) {
            self.source_path = extracted_data;
            if let Some(name) = self.system_file_path.file_name().and_then(|name| name.to_str()) {
                self.system_file_path = find_ignoring_case(&self.source_path, name);
            }
        }

        Ok(())
    }

    pub fn execute_read(&mut self, args: ReadArgs, confirmation: impl BufRead) -> Result<(), anyhow::Error> {
        if let Some(encoding) = args.probe_ini_title {
            return self.print_ini_title(encoding);
        }

        let silent = args.silent;
        let ignore = args.ignore;
        let skip_obsolete = args.skip_obsolete;
        let use_ini_title = args.use_ini_title;
        let read_mode = args.read_mode;
        let cli_map_events = args.map_events;

        let SharedArgs {
            skip_files,
            duplicate_mode,
            skip_maps,
            skip_events,
        } = args.shared;

        let file_flags = self.file_flags(skip_files)?;
        // Resolved before anything is prompted or written, so a typo fails the run without side effects.
        let skip_events = self.skip_event_kinds(skip_events)?;

        let Mode::Read { append, force } = read_mode else {
            unreachable!("the read-mode parser only accepts `Read` variants")
        };

        let (
            Metadata {
                duplicate_mode,
                line_separator,
                line_break,
                comment_prefix,
                read_encoding,
                map_events,
                use_ini_title: recorded_use_ini_title,
                hashes,
            },
            resolved_read_encoding,
        ) = self.load_metadata(duplicate_mode, cli_map_events, Some(read_mode))?;

        if force && !append && !silent {
            let start = Instant::now();
            // Non-zero exit, so a script can't mistake a read that never ran for a successful one.
            if !confirm(
                "WARNING! Force mode will forcefully rewrite all your translation files. Input 'Y' to continue.",
                confirmation,
            )? {
                bail!("Aborted.");
            }

            // The time spent waiting for the answer isn't the tool's.
            *self.start_time += start.elapsed();
        }

        self.extract_archive(resolved_read_encoding)?;

        let mut flags = BaseFlags::empty();
        flags.set(BaseFlags::Ignore, ignore);
        flags.set(BaseFlags::SkipObsolete, skip_obsolete);

        let mut processor = Processor {
            mode: read_mode,
            file_flags,
            flags,
            duplicate_mode,
            game_title: self.ini_game_title(use_ini_title, resolved_read_encoding),
            hashes: hashes.unwrap_or_default(),
            skip_maps: skip_maps.0,
            skip_events,
            map_events,
            read_encoding: resolved_read_encoding,
            write_encoding: None,
        };

        processor.process(self.engine_type, &self.source_path, &self.translation_path, None)?;

        let metadata = Metadata {
            duplicate_mode,
            line_separator,
            line_break,
            comment_prefix,
            read_encoding,
            map_events,
            use_ini_title: recorded_use_ini_title || (use_ini_title && resolved_read_encoding.is_some()),
            hashes: Some(processor.hashes),
        };

        write_translation_file(&self.metadata_file_path, to_string(&metadata)?)?;

        Ok(())
    }

    pub fn execute_write(&self, args: SharedArgs) -> Result<(), anyhow::Error> {
        if !self.translation_path.exists() {
            bail!("`{}` directory does not exist.", self.translation_path.display());
        }

        let SharedArgs {
            skip_files,
            duplicate_mode,
            skip_maps,
            skip_events,
        } = args;

        let file_flags = self.file_flags(skip_files)?;
        let skip_events = self.skip_event_kinds(skip_events)?;

        // Event headers are comments in the translation files, `write` has nothing to do with them.
        let (
            Metadata {
                duplicate_mode,
                use_ini_title,
                ..
            },
            resolved_read_encoding,
        ) = self.load_metadata(duplicate_mode, false, None)?;

        let mut processor = Processor {
            mode: Mode::Write,
            file_flags,
            flags: BaseFlags::empty(),
            duplicate_mode,
            skip_maps: skip_maps.0,
            skip_events,
            read_encoding: resolved_read_encoding,
            write_encoding: self.write_encoding,
            ..Default::default()
        };

        // RM2K looks up the translation in terms.txt by the source INI title.
        let source_title = self.ini_game_title(
            use_ini_title
                && self.engine_type == EngineType::RM2K
                && file_flags.contains(FileFlags::Database)
                && self.rpg_rt_ini_path.exists(),
            processor.read_encoding.or(Some(UTF_8)),
        );
        processor.game_title.clone_from(&source_title);

        let output = self.output_dir.join("output");
        processor.process(
            self.engine_type,
            &self.source_path,
            &self.translation_path,
            Some(&output),
        )?;

        if !processor.game_title.is_empty() && processor.game_title != source_title {
            self.write_rm2k_title(&output, &processor.game_title).with_context(|| {
                format!(
                    "game files were already written to {}, but updating RPG_RT.ini failed",
                    output.display()
                )
            })?;
        }

        Ok(())
    }

    fn write_rm2k_title(&self, output: &Path, title: &str) -> Result<()> {
        if title.contains(['\r', '\n', '\0']) {
            bail!("RPG_RT.ini requires a single-line GameTitle without NUL bytes.");
        }
        let encoding = self.write_encoding.unwrap_or(UTF_8);
        let (encoded, _, unmappable) = encoding.encode(title);
        if unmappable {
            bail!("Cannot encode RPG_RT.ini GameTitle as {}.", encoding.name());
        }

        let mut ini = read(&self.rpg_rt_ini_path).with_context(|| self.rpg_rt_ini_path.display().to_string())?;
        let has_bom = ini.starts_with(b"\xef\xbb\xbf");
        if has_bom && encoding != UTF_8 {
            // Drop the UTF-8 BOM when writing a legacy codepage so BOM-aware tools don't decode it as UTF-8.
            ini.drain(..3);
        }
        let start = if has_bom && encoding == UTF_8 { 3 } else { 0 };
        let mut offset = start;
        for line in ini[start..].split(|&byte| matches!(byte, b'\r' | b'\n')) {
            if let Some(eq) = line.iter().position(|&byte| byte == b'=')
                && line[..eq].trim_ascii().eq_ignore_ascii_case(b"GameTitle")
            {
                ini.splice(offset + eq + 1..offset + line.len(), encoded.iter().copied());
                create_dir_all(output)?;
                write_translation_file(&output.join("RPG_RT.ini"), ini)?;
                return Ok(());
            }
            offset += line.len() + 1;
        }
        bail!("Missing GameTitle in {}.", self.rpg_rt_ini_path.display())
    }

    pub fn execute_purge(&self, args: PurgeArgs) -> Result<(), anyhow::Error> {
        if !self.translation_path.exists() {
            bail!("`{}` directory does not exist.", self.translation_path.display());
        }

        let SharedArgs {
            skip_files,
            duplicate_mode,
            skip_maps,
            skip_events,
        } = args.shared;

        let file_flags = self.file_flags(skip_files)?;
        let skip_events = self.skip_event_kinds(skip_events)?;
        let create_ignore = args.create_ignore;

        // Without the headers on, purge rewrites the map files and drops the ones `read --map-events` wrote.
        let (
            Metadata {
                duplicate_mode,
                map_events,
                ..
            },
            resolved_read_encoding,
        ) = self.load_metadata(duplicate_mode, args.map_events, None)?;

        let mut flags = BaseFlags::empty();
        flags.set(BaseFlags::CreateIgnore, create_ignore);

        let mut processor = Processor {
            mode: Mode::Purge,
            file_flags,
            flags,
            duplicate_mode,
            skip_maps: skip_maps.0,
            skip_events,
            map_events,
            read_encoding: resolved_read_encoding,
            write_encoding: None,
            ..Default::default()
        };

        processor.process(self.engine_type, &self.source_path, &self.translation_path, None)?;

        Ok(())
    }

    pub fn execute_json(&mut self, subcommand: &JsonSubcommand) -> Result<(), anyhow::Error> {
        use json::{generate, generate_rm2k, write, write_rm2k};

        let json_path = self.output_dir.join("json");
        let json_output_path = self.output_dir.join("json-output");

        if self.engine_type == EngineType::RM2K {
            reject_unsupported_encoding_flags(
                self.read_encoding.is_some(),
                self.write_encoding.is_some(),
                self.archive_read_encoding.is_some(),
                (false, false, false),
                |flag| format!("`{flag}` is not supported for RPG Maker 2000/2003 JSON commands."),
            )?;

            match subcommand {
                JsonSubcommand::Generate { read_mode } => {
                    let force = matches!(read_mode, Mode::Read { force: true, .. });
                    generate_rm2k(&self.source_path, &json_path, force)?;
                }
                JsonSubcommand::Write => {
                    write_rm2k(json_path, json_output_path)?;
                }
            }

            return Ok(());
        }

        let (_, read_encoding) = self.load_metadata(None, false, None)?;

        match subcommand {
            JsonSubcommand::Generate { read_mode } => {
                let force = matches!(read_mode, Mode::Read { force: true, .. });
                self.extract_archive(read_encoding)?;
                generate(&self.source_path, &json_path, force, read_encoding)?;
            }
            JsonSubcommand::Write => {
                write(json_path, json_output_path, self.engine_type, self.write_encoding)?;
            }
        }

        Ok(())
    }

    /// Directory that holds files exported by `serde export`/read back by `serde import` -
    /// mirrors the `json`/`json-output` convention [`Session::execute_json`] uses.
    fn serde_dir(&self) -> PathBuf {
        self.output_dir.join("serde")
    }

    pub fn execute_serde(&self, subcommand: &SerdeSubcommand) -> Result<(), anyhow::Error> {
        if !self.translation_path.exists() {
            bail!("`{}` directory does not exist.", self.translation_path.display());
        }

        let _ = self.load_metadata(None, false, None)?;

        let serde_path = self.serde_dir();

        match subcommand {
            SerdeSubcommand::Export { format } => {
                let exported =
                    collect_serde_files(&self.translation_path, "txt", &serde_path, format.extension(), |path| {
                        let content = read_to_string(path).with_context(|| path.display().to_string())?;
                        match format {
                            SerdeFormat::Json => export_json(&content).map(String::into_bytes),
                            SerdeFormat::Csv => export_csv(&content).map(String::into_bytes),
                            SerdeFormat::Xml => export_xml(&content).map(String::into_bytes),
                            SerdeFormat::Xlsx => export_xlsx(&content),
                            SerdeFormat::Yaml => export_yaml(&content).map(String::into_bytes),
                        }
                        .map_err(|e| anyhow!("{}: {e}", path.display()))
                    })?;
                create_dir_all(&serde_path)?;
                write_serde_files(exported, "exported")?;
            }
            SerdeSubcommand::Import { format } => {
                if !serde_path.exists() {
                    bail!(
                        "`{}` directory does not exist. Run `serde export` first.",
                        serde_path.display()
                    );
                }

                let imported =
                    collect_serde_files(&serde_path, format.extension(), &self.translation_path, "txt", |path| {
                        let text = || read_to_string(path).with_context(|| path.display().to_string());
                        match format {
                            SerdeFormat::Json => import_json(&text()?),
                            SerdeFormat::Csv => import_csv(&text()?),
                            SerdeFormat::Xml => import_xml(&text()?),
                            SerdeFormat::Xlsx => import_xlsx(&read(path).with_context(|| path.display().to_string())?),
                            SerdeFormat::Yaml => import_yaml(&text()?),
                        }
                        .map(String::into_bytes)
                        .map_err(|e| anyhow!("{}: {e}", path.display()))
                    })?;

                if imported.is_empty() {
                    bail!(
                        "No files matched the format `{}` in `{}`.",
                        format.extension(),
                        serde_path.display()
                    );
                }

                write_serde_files(imported, "imported")?;
            }
        }

        Ok(())
    }
}

/// Converts every matching file in `source_dir` before writing anything, so a broken file doesn't leave `output_dir`
/// half-written.
fn collect_serde_files(
    source_dir: &Path,
    source_ext: &'static str,
    output_dir: &Path,
    output_ext: &str,
    convert: impl Fn(&Path) -> Result<Vec<u8>>,
) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut converted = Vec::new();
    for entry in read_dir(source_dir)? {
        let path = entry?.path();
        if !path.is_file() || asset::matching_extension(&path, &[source_ext]).is_none() {
            continue;
        }
        let output_path = output_dir.join(path.file_name().unwrap()).with_extension(output_ext);
        converted.push((output_path, convert(&path)?));
    }
    Ok(converted)
}

fn write_serde_files(files: Vec<(PathBuf, Vec<u8>)>, verb: &str) -> Result<()> {
    for (output_path, bytes) in files {
        write_translation_file(&output_path, bytes)?;
        println!("{}: Successfully {verb}.", output_path.display());
    }
    Ok(())
}

fn reject_unsupported_encoding_flags(
    has_read: bool,
    has_write: bool,
    has_archive: bool,
    allowed: (bool, bool, bool),
    message: impl Fn(&str) -> String,
) -> Result<()> {
    for (present, is_allowed, flag) in [
        (has_read, allowed.0, "--read-encoding"),
        (has_write, allowed.1, "--write-encoding"),
        (has_archive, allowed.2, "--archive-read-encoding"),
    ] {
        if present && !is_allowed {
            bail!("{}", message(flag));
        }
    }
    Ok(())
}

fn reject_session_flags(cli: &Cli, subcommand: &str) -> Result<()> {
    for (present, flag) in [
        (cli.line_separator.is_some(), "--line-separator"),
        (cli.line_break.is_some(), "--line-break"),
        (cli.comment_prefix.is_some(), "--comment-prefix"),
    ] {
        if present {
            bail!("`{flag}` is not supported by `{subcommand}`.");
        }
    }
    let hint = if subcommand == "archive" {
        " Use `--encoding` for archive subcommands."
    } else {
        ""
    };
    reject_unsupported_encoding_flags(
        cli.read_encoding.is_some(),
        cli.write_encoding.is_some(),
        cli.archive_read_encoding.is_some(),
        (false, false, false),
        |flag| format!("`{flag}` is not supported by `{subcommand}`.{hint}"),
    )
}

fn reject_encoding_flags(cli: &Cli) -> Result<()> {
    let (subcommand, allowed) = match &cli.command {
        Command::Read(_) => ("read", (true, false, true)),
        Command::Write(_) => ("write", (true, true, false)),
        Command::Purge(_) => ("purge", (false, false, false)),
        Command::Json {
            subcommand: JsonSubcommand::Generate { .. },
        } => ("json generate", (true, false, true)),
        Command::Json {
            subcommand: JsonSubcommand::Write,
        } => ("json write", (false, true, false)),
        Command::Serde { .. } => ("serde", (false, false, false)),
        Command::Asset { .. } | Command::Archive { .. } => return Ok(()),
    };
    reject_unsupported_encoding_flags(
        cli.read_encoding.is_some(),
        cli.write_encoding.is_some(),
        cli.archive_read_encoding.is_some(),
        allowed,
        |flag| format!("`{flag}` is not supported by `{subcommand}`."),
    )
}

fn main() -> Result<()> {
    let mut start_time = Instant::now();
    let mut cli = Cli::parse();

    tracing_subscriber::fmt()
        .without_time()
        .with_target(false)
        .with_level(true)
        .with_thread_names(false)
        .with_thread_ids(false)
        .with_ansi(true)
        .with_max_level(cli.verbosity)
        .init();

    // These commands don't read a game, so they run before `Session` looks for one in the input directory.
    if let Command::Asset { command } = &cli.command {
        reject_session_flags(&cli, "asset")?;
        execute_asset(command, &cli.input_dir, cli.output_dir.as_deref())?;
        println!("Elapsed: {:.2}s", start_time.elapsed().as_secs_f32());
        return Ok(());
    }

    if let Command::Archive { subcommand } = &cli.command {
        reject_session_flags(&cli, "archive")?;
        execute_archive(subcommand, &cli.input_dir, cli.output_dir.as_deref())?;
        println!("Elapsed: {:.2}s", start_time.elapsed().as_secs_f32());
        return Ok(());
    }

    reject_encoding_flags(&cli)?;
    let mut session = Session::new(&mut cli, &mut start_time)?;

    match cli.command {
        Command::Read(args) => session.execute_read(args, stdin().lock())?,
        Command::Write(args) => session.execute_write(args)?,
        Command::Purge(args) => session.execute_purge(args)?,
        Command::Json { subcommand } => session.execute_json(&subcommand)?,
        Command::Serde { subcommand } => session.execute_serde(&subcommand)?,
        Command::Asset { .. } | Command::Archive { .. } => unreachable!("handled before `Session` is created"),
    }

    println!("Elapsed: {:.2}s", start_time.elapsed().as_secs_f32());
    Ok(())
}

#[cfg(test)]
mod tests;
