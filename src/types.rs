//! Choose which files [`crate::Processor`] should translate and how to handle repeated text.
//!
//! ```
//! use rvpacker_txt_rs_lib::{DuplicateMode, EngineType, FileFlags, Mode, Processor};
//!
//! let engine = EngineType::from_extension("rvdata2");
//! assert_eq!(engine, Some(EngineType::VXAce));
//!
//! let mut project = Processor::new(Mode::read());
//! project.file_flags = FileFlags::Map | FileFlags::CommonEvents;
//! project.duplicate_mode = DuplicateMode::Allow;
//! project.map_events = true; // Allow different translations in each map event.
//! ```
//!
//! Keep the same [`DuplicateMode`] on write. [`BaseFlags`] controls ignore lists and
//! obsolete translations. [`RPGMFileType`] identifies a file kind when skipping entries.
//!
//! [`crate::core::Base`] returns [`ProcessedData`] for in-memory work.
//! [`Error::innermost`] exposes the cause of a failure inside a file.

use crate::{get_line_separator, get_map_display_name_comment_prefix, get_map_order_comment, get_name_comment};
use bitflags::bitflags;
use indexmap::{IndexMap, IndexSet};
use num_enum::{FromPrimitive, IntoPrimitive, TryFromPrimitive};
use serde::{Deserialize, Serialize, Serializer};
use smallvec::SmallVec;
use std::{borrow::Cow, convert::Infallible, hash::BuildHasher, io, ops::Deref, path::PathBuf, str::FromStr};
use strum::{Display, EnumIs, EnumIter, IntoStaticStr, VariantNames};
use thiserror::Error;

pub use crate::hasher::{FastBuildHasher, HashMap, HashMapExt, HashSet, HashSetExt};

pub(crate) type IndexSetGx<K> = IndexSet<K, FastBuildHasher>;
pub(crate) type IndexMapGx<K, V> = IndexMap<K, V, FastBuildHasher>;

pub(crate) type IgnoreMap = IndexMapGx<String, crate::core::IgnoreEntry>;

pub(crate) type Comments = SmallVec<[String; 3]>;
pub(crate) type Lines = IndexSetGx<String>;

/// Keyed on the denormalized source text, borrowed from [`Base`](crate::core::Base)'s
/// own copy of the current translation `.txt` buffer wherever no substitution was
/// needed to produce it - see [`Base::initialize_translation`](crate::core::Base) for
/// the safety argument behind the `'static` lifetime.
pub(crate) type TranslationMap = IndexMapGx<Cow<'static, str>, TranslationEntry>;

/// 401 - Dialogue line.
///
/// 101 - Start of the dialogue line. (**XP ENGINE ONLY!**)
///
/// 102 - Dialogue choices array.
///
/// 402 - One of the dialogue choices from the array. (**WRITE ONLY!**)
///
/// 405 - Credits lines. (**probably NEWER ENGINES ONLY!**)
///
/// 356 - System line, special text. (TODO: that one needs clarification)
///
/// 655 - Line displayed in shop - from an external script. (**OLDER ENGINES ONLY!**)
///
/// 324, 320 - Some used in-game line. (**probably NEWER ENGINES ONLY!**)
#[derive(Clone, Copy, EnumIs, FromPrimitive)]
#[repr(u32)]
pub(crate) enum Code {
    Dialogue = 401,
    DialogueStart = 101,
    Credit = 405,
    ChoiceArray = 102,
    Choice = 402,
    System = 356,
    Misc1 = 320,
    Misc2 = 324,
    Shop = 655,
    /// The speaker name of an MZ 101 command. Not a command code of its own.
    Speaker = u32::MAX,
    #[num_enum(default)]
    Bad = 0,
}

impl Code {
    pub const fn is_any_misc(self) -> bool {
        matches!(self, Self::Misc1 | Self::Misc2)
    }

    pub const fn is_any_dialogue(self) -> bool {
        matches!(self, Self::Dialogue | Self::DialogueStart | Self::Credit)
    }
}

#[derive(Clone, Copy, EnumIs)]
#[repr(u8)]
pub(crate) enum Variable {
    Name,
    Nickname,
    Description,
    Message1,
    Message2,
    Message3,
    Message4,
    Note,
}

impl Variable {
    pub const fn is_any_message(self) -> bool {
        matches!(self, Self::Message1 | Self::Message2 | Self::Message3 | Self::Message4)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Labels {
    pub display_name: &'static str,
    pub events: &'static str,
    pub pages: &'static str,
    pub list: &'static str,
    pub code: &'static str,
    pub parameters: &'static str,
    pub name: &'static str,
    pub nickname: &'static str,
    pub description: &'static str,
    pub message1: &'static str,
    pub message2: &'static str,
    pub message3: &'static str,
    pub message4: &'static str,
    pub note: &'static str,
    pub armor_types: &'static str,
    pub elements: &'static str,
    pub skill_types: &'static str,
    pub terms: &'static str,
    pub weapon_types: &'static str,
    pub game_title: &'static str,
    pub equip_types: &'static str,
    pub currency_unit: &'static str,
}

impl Labels {
    /// The fifteen labels that are identical on every engine, plus the seven
    /// that are not.
    const fn with_varying(
        display_name: &'static str,
        armor_types: &'static str,
        skill_types: &'static str,
        terms: &'static str,
        weapon_types: &'static str,
        game_title: &'static str,
        currency_unit: &'static str,
    ) -> Self {
        Self {
            display_name,
            armor_types,
            skill_types,
            terms,
            weapon_types,
            game_title,
            currency_unit,

            events: "events",
            pages: "pages",
            list: "list",
            code: "code",
            parameters: "parameters",
            name: "name",
            nickname: "nickname",
            description: "description",
            message1: "message1",
            message2: "message2",
            message3: "message3",
            message4: "message4",
            note: "note",
            elements: "elements",
            equip_types: "equipTypes",
        }
    }

    pub const fn new(engine_type: EngineType) -> Self {
        match engine_type {
            // MV/MZ name their JSON fields in camelCase.
            EngineType::MVMZ => Self::with_varying(
                "displayName",
                "armorTypes",
                "skillTypes",
                "terms",
                "weaponTypes",
                "gameTitle",
                "currencyUnit",
            ),
            // XP calls the terms section "words"; VX and VX Ace call it "terms".
            EngineType::XP => Self::with_varying(
                "display_name",
                "armor_types",
                "skill_types",
                "words",
                "weapon_types",
                "game_title",
                "currency_unit",
            ),
            _ => Self::with_varying(
                "display_name",
                "armor_types",
                "skill_types",
                "terms",
                "weapon_types",
                "game_title",
                "currency_unit",
            ),
        }
    }
}

impl Default for Labels {
    fn default() -> Self {
        Self::new(EngineType::MVMZ)
    }
}

#[derive(
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    EnumIs,
    EnumIter,
    Display,
    IntoStaticStr,
    TryFromPrimitive,
    IntoPrimitive,
    Serialize,
    Deserialize,
)]
#[serde(into = "u8", try_from = "u8")]
#[repr(u8)]
#[non_exhaustive]
/// The kind of RPG Maker file a name belongs to. Used to key skips and ignore entries, and to pick how a file is processed.
pub enum RPGMFileType {
    /// Matches no known file name. Never processed.
    #[default]
    Invalid,
    /// `Actors.ext`.
    Actors,
    /// `Armors.ext`.
    Armors,
    /// `Classes.ext`.
    Classes,
    /// `CommonEvents.ext`. The name is `Events` for historical reasons.
    Events,
    /// `Enemies.ext`.
    Enemies,
    /// `Items.ext`.
    Items,
    /// `Mapxxx.ext`.
    Map,
    /// `Skills.ext`.
    Skills,
    /// `States.ext`.
    States,
    /// `System.ext`.
    System,
    /// `Troops.ext`.
    Troops,
    /// `Weapons.ext`.
    Weapons,
    /// `Scripts.ext`.
    Scripts,
    /// `plugins.js`.
    Plugins,
    /// RM2K's `MapNNNN.lmu`.
    Rm2kMap,
    /// RM2K's actors list in `RPG_RT.ldb`.
    Rm2kActors,
    /// RM2K's skills list in `RPG_RT.ldb`.
    Rm2kSkills,
    /// RM2K's items list in `RPG_RT.ldb`.
    Rm2kItems,
    /// RM2K's enemies list in `RPG_RT.ldb`.
    Rm2kEnemies,
    /// RM2K's troops list in `RPG_RT.ldb`.
    Rm2kTroops,
    /// RM2K's classes list in `RPG_RT.ldb` (RPG Maker 2003 only).
    Rm2kClasses,
    /// RM2K's common events list in `RPG_RT.ldb`.
    Rm2kCommonEvents,
    /// RM2K's states list in `RPG_RT.ldb`.
    Rm2kStates,
    /// RM2K's terms (vocabulary) section in `RPG_RT.ldb`.
    Rm2kTerms,
    /// RPG Maker 2003 battle command names in `RPG_RT.ldb`.
    Rm2kBattleCommands,
    /// Wolf RPG Editor's `.mps` maps.
    WolfMap,
    /// Wolf RPG Editor's `CommonEvent.dat`.
    WolfCommonEvents,
    /// Wolf RPG Editor's three databases.
    WolfDatabase,
    /// Wolf RPG Editor's `Game.dat`.
    WolfSystem,
}

impl RPGMFileType {
    /// Identifies the file kind from a file name, comparing the first three bytes case-insensitively. Unknown names give [`RPGMFileType::Invalid`].
    #[must_use]
    pub fn from_filename(filename: &str) -> Self {
        let Ok(file_type) = Self::from_str(filename);
        file_type
    }

    /// Whether this is a per-entity file kind, such as `Actors` or `Enemies`.
    #[must_use]
    pub const fn is_other(self) -> bool {
        matches!(
            self,
            Self::Actors
                | Self::Armors
                | Self::Classes
                | Self::Events
                | Self::Enemies
                | Self::Items
                | Self::Skills
                | Self::States
                | Self::Troops
                | Self::Weapons
                | Self::Rm2kActors
                | Self::Rm2kSkills
                | Self::Rm2kItems
                | Self::Rm2kEnemies
                | Self::Rm2kTroops
                | Self::Rm2kClasses
                | Self::Rm2kCommonEvents
                | Self::Rm2kStates
                | Self::Rm2kBattleCommands
        )
    }

    /// Whether this is a map file or a per-entity file, as opposed to system, scripts, plugins or the RM2K terms.
    #[must_use]
    pub const fn is_main(self) -> bool {
        self.is_any_map() || self.is_other()
    }

    /// Whether this is a map file, for either engine family.
    #[must_use]
    pub const fn is_any_map(self) -> bool {
        matches!(self, Self::Map | Self::Rm2kMap)
    }

    /// Whether this is a single-section file: system, scripts, plugins or RM2K terms. Duplicate removal doesn't apply to these.
    #[must_use]
    pub const fn is_misc(self) -> bool {
        matches!(
            self,
            Self::System | Self::Plugins | Self::Scripts | Self::Rm2kTerms | Self::WolfSystem
        )
    }

    #[allow(clippy::match_same_arms)]
    pub(crate) const fn txt_filename(self) -> &'static str {
        match self {
            Self::Invalid => "invalid.txt",
            Self::Actors | Self::Rm2kActors => "actors.txt",
            Self::Armors => "armors.txt",
            Self::Classes | Self::Rm2kClasses => "classes.txt",
            Self::Events | Self::Rm2kCommonEvents => "commonevents.txt",
            Self::Enemies | Self::Rm2kEnemies => "enemies.txt",
            Self::Items | Self::Rm2kItems => "items.txt",
            Self::Map | Self::Rm2kMap => "maps.txt",
            Self::Skills | Self::Rm2kSkills => "skills.txt",
            Self::States | Self::Rm2kStates => "states.txt",
            Self::System => "system.txt",
            Self::Troops | Self::Rm2kTroops => "troops.txt",
            Self::Weapons => "weapons.txt",
            Self::Scripts => "scripts.txt",
            Self::Plugins => "plugins.txt",
            Self::Rm2kTerms => "terms.txt",
            Self::Rm2kBattleCommands => "battlecommands.txt",
            Self::WolfMap => "maps.txt",
            Self::WolfCommonEvents => "commonevents.txt",
            Self::WolfDatabase => "database.txt",
            Self::WolfSystem => "system.txt",
        }
    }
}

impl FromStr for RPGMFileType {
    type Err = Infallible;

    /// Matches on the first three bytes lowercased in place. Byte-wise rather than
    /// `value[0..3].to_lowercase()`, which allocated per call and panicked outright
    /// if byte 3 was not a character boundary.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let bytes = value.as_bytes();

        if bytes.len() < 3 {
            return Ok(Self::Invalid);
        }

        let prefix = [
            bytes[0].to_ascii_lowercase(),
            bytes[1].to_ascii_lowercase(),
            bytes[2].to_ascii_lowercase(),
        ];

        Ok(match &prefix {
            b"act" => Self::Actors,
            b"arm" => Self::Armors,
            b"cla" => Self::Classes,
            b"com" => Self::Events,
            b"ene" => Self::Enemies,
            b"ite" => Self::Items,
            b"map" => Self::Map,
            b"ski" => Self::Skills,
            b"sta" => Self::States,
            b"sys" => Self::System,
            b"tro" => Self::Troops,
            b"wea" => Self::Weapons,
            b"scr" => Self::Scripts,
            b"plu" => Self::Plugins,
            b"bat" => Self::Rm2kBattleCommands,
            _ => Self::Invalid,
        })
    }
}

pub(crate) trait IndexSetExt {
    fn with_capacity(capacity: usize) -> Self;
}

impl<K, S: BuildHasher + Default> IndexSetExt for IndexSet<K, S> {
    fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_and_hasher(capacity, S::default())
    }
}

pub(crate) trait IndexMapExt {
    fn with_capacity(capacity: usize) -> Self;
}

impl<K, V, S: BuildHasher + Default> IndexMapExt for IndexMap<K, V, S> {
    fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_and_hasher(capacity, S::default())
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TranslationEntry {
    pub comments: Vec<Cow<'static, str>>,
    pub translation: Cow<'static, str>,
}

impl Deref for TranslationEntry {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.translation
    }
}

/// Every error the library returns.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// Invalid translation-file markers.
    #[error("{0}")]
    InvalidMarker(&'static str),
    /// A file couldn't be read or written. Holds the path.
    #[error("{0}: IO error occurred: {1}")]
    Io(PathBuf, io::Error),
    /// A Marshal (`.rxdata`/`.rvdata`/`.rvdata2`) file couldn't be parsed.
    #[error("Loading RPG Maker data failed with: {0}")]
    MarshalLoad(#[from] marshal_rs::ReadError),
    /// A JSON (MV/MZ) file couldn't be parsed.
    #[error("Parsing JSON data failed with: {0}")]
    JsonParse(#[from] serde_json::Error),
    /// An RPG Maker 2000/2003 (`.ldb`/`.lmt`/`.lmu`/`.lsd`) file couldn't be parsed.
    #[error("Loading RPG Maker 2000/2003 data failed with: {0}")]
    Rm2kLoad(#[from] rm2k::error::ReadError),
    /// A Wolf RPG Editor file couldn't be read or written.
    #[error("Processing Wolf RPG data failed with: {0}")]
    Wolf(#[from] fenriir::error::WolfError),
    /// No title was found in the `Game.ini` or system file.
    #[error("Title couldn't be found. Ensure you've passed right `Game.ini` or `System.json` file.")]
    NoTitle,
    /// A write, append or purge run has no translation to work from.
    #[error("Processing mode is not default read, but no translation was supplied.")]
    NoTranslation,
    /// A map was processed before [`Base::begin_maps`](crate::core::Base::begin_maps).
    #[error("`begin_maps` must be called before processing a map.")]
    MapsNotBegun,
    /// A path into a data file doesn't resolve to a value. Holds the path.
    #[error("`{0}` does not resolve to a value in the file.")]
    InvalidPath(String),
    /// The bytes are not a save file of the requested engine.
    #[error("The file is not a valid save file of this engine.")]
    InvalidSave,
    /// A `Scripts` file has a malformed entry. Holds what was wrong.
    #[error("The file is not a valid scripts file: {0}")]
    InvalidScripts(&'static str),
    /// A `plugins.js` file couldn't be parsed. Holds what was wrong.
    #[error("The file is not a valid plugins file: {0}")]
    InvalidPlugins(&'static str),
    /// A metadata line in a translation `.txt` file (such as `<!>ID`) is malformed. Holds the 1-based line number.
    #[error("The translation file is malformed at line {0}.")]
    InvalidTranslation(usize),
    /// A translation `.txt` file has two sections with the same id. The second would replace the first, losing its
    /// entries, so the file is rejected.
    #[error("Section {id} appears twice in the translation file; the second one starts at line {line}.")]
    DuplicateSection {
        /// The repeated id.
        id: u32,
        /// The 1-based line number of the second id line.
        line: usize,
    },
    /// Two map files use the same numeric ID.
    #[error("Map ID {0} occurs in multiple files.")]
    DuplicateMap(u32),
    /// A translated RPG Maker 2000/2003 message exceeded one message box.
    #[error(
        "An RPG Maker 2000/2003 message has {lines} translated lines. A message box holds at most four. The message \
         starts with: {source_text:?}"
    )]
    Rm2kDialogueTooLong {
        /// How many lines the translation has.
        lines: usize,
        /// The source text of the message, to find it in the translation file.
        source_text: String,
    },
    /// A file couldn't be parsed. Names the file and holds the parse error. Returned by
    /// [`Processor`](crate::Processor) and the directory functions of [`json`](crate::json); the lower-level functions
    /// return the bare error.
    #[error("{file}: {source}")]
    InFile {
        /// The file that failed to parse.
        file: String,
        /// What went wrong.
        source: Box<Self>,
    },
    /// Source text isn't valid in the read encoding. `text` is shown with the undecodable bytes replaced, to find it by.
    /// `file` is empty until the processor that knows which file was being read fills it in.
    #[error("Text{} is not valid {encoding}: \"{text}\". Set the read encoding to the codepage the game was made in.", if .file.is_empty() { String::new() } else { format!(" in {}", .file) })]
    InvalidText {
        /// The encoding the text was decoded in.
        encoding: &'static str,
        /// The offending text.
        text: String,
        /// The file the text came from, if known.
        file: String,
    },
    /// Translated text has characters the write encoding cannot represent, which would be written as `&#1234;` instead.
    /// `file` is empty until the processor that knows which file was being written fills it in.
    #[error("Text{} cannot be written in {encoding}: \"{text}\". {}", if .file.is_empty() { String::new() } else { format!(" in {}", .file) }, if *.encoding == "Shift_JIS" { "Remove the characters Shift_JIS doesn't have: Wolf RPG Editor 2.x games can't show them in any encoding." } else { "Use UTF-8 as the write encoding, or a codepage that has all of its characters." })]
    UnmappableText {
        /// The encoding the text was to be written in.
        encoding: &'static str,
        /// The offending text.
        text: String,
        /// The file the text is for, if known.
        file: String,
    },
    /// The write encoding can't be encoded into: UTF-16 and the like only decode, and `encoding_rs` would write UTF-8
    /// in their place.
    #[error("{encoding} cannot be used as the write encoding. Use UTF-8, or a legacy codepage.")]
    UnsupportedWriteEncoding {
        /// The rejected encoding.
        encoding: &'static str,
    },
    /// The function doesn't work with this engine. Holds the engine's name.
    #[error("{0} is not supported by this function.")]
    UnsupportedEngine(&'static str),
}

impl Error {
    /// The error under any [`Error::InFile`] wrappers, so `match err.innermost()` sees the same variants whether the
    /// error comes from a [`Processor`](crate::Processor) or from a lower-level function.
    #[must_use]
    pub fn innermost(&self) -> &Self {
        let mut error = self;

        while let Self::InFile { source, .. } = error {
            error = source;
        }

        error
    }

    /// Wraps an error about the translation file's own content in [`Error::InFile`], naming it `file`.
    #[must_use]
    pub(crate) fn in_translation(self, file: &str) -> Self {
        if matches!(self, Self::InvalidTranslation(_) | Self::DuplicateSection { .. }) {
            return Self::InFile {
                file: file.to_owned(),
                source: Box::new(self),
            };
        }

        self
    }

    /// Names `file` as the source of an [`Error::InvalidText`] that doesn't name one yet, and wraps a parse error of
    /// the file in [`Error::InFile`].
    #[must_use]
    pub(crate) fn in_file(mut self, name: &str) -> Self {
        if matches!(
            self,
            Self::MarshalLoad(_)
                | Self::JsonParse(_)
                | Self::Rm2kLoad(_)
                | Self::Wolf(_)
                | Self::Rm2kDialogueTooLong { .. }
                | Self::InvalidScripts(_)
                | Self::InvalidPlugins(_)
        ) {
            return Self::InFile {
                file: name.to_owned(),
                source: Box::new(self),
            };
        }

        if let Self::InvalidText { file, .. } | Self::UnmappableText { file, .. } = &mut self
            && file.is_empty()
        {
            name.clone_into(file);
        }

        self
    }
}

impl Serialize for Error {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.to_string().serialize(serializer)
    }
}

/// What to do with a game's files.
///
/// Reading is the only operation with options, so they sit on that variant
/// rather than in a second enum:
///
/// - `append` keeps the translations already in the `.txt` files and adds text
///   that is new since the last read, for a game that got a content update.
///   Files whose content hash is unchanged since the last read are skipped.
/// - `force` overwrites files that already exist and, with `append`, bypasses
///   the hash check. A plain read without `force` leaves an existing translation
///   file alone.
#[derive(Clone, Copy, Debug, Deserialize, EnumIs, Serialize, VariantNames)]
#[serde(into = "u8", try_from = "u8")]
#[strum(serialize_all = "lowercase")]
#[repr(u8)]
pub enum Mode {
    /// Extract text from the game's files into `.txt` files.
    Read {
        /// Keep existing translations and add text that is new since the last read.
        append: bool,
        /// Overwrite existing files, and with `append` bypass the hash check.
        force: bool,
    },
    /// Write translated text back into the game's files.
    Write,
    /// Drop entries that have no translation.
    Purge,
}

impl Mode {
    /// A plain read: no appending, no forcing.
    #[must_use]
    pub const fn read() -> Self {
        Self::Read {
            append: false,
            force: false,
        }
    }

    /// Reading without appending, forced or not.
    #[must_use]
    pub const fn is_default(self) -> bool {
        matches!(self, Self::Read { append: false, .. })
    }

    /// Reading with appending, forced or not.
    #[must_use]
    pub const fn is_append(self) -> bool {
        matches!(self, Self::Read { append: true, .. })
    }

    /// Reading without appending and without forcing.
    #[must_use]
    pub const fn is_default_default(self) -> bool {
        matches!(
            self,
            Self::Read {
                append: false,
                force: false
            }
        )
    }

    /// Reading with appending but without forcing.
    #[must_use]
    pub const fn is_append_default(self) -> bool {
        matches!(
            self,
            Self::Read {
                append: true,
                force: false
            }
        )
    }
}

impl Default for Mode {
    fn default() -> Self {
        Self::read()
    }
}

/// Reads occupy 0..=3, with bit 0 as `force` and bit 1 as `append`.
impl From<Mode> for u8 {
    fn from(value: Mode) -> Self {
        match value {
            Mode::Read { append, force } => Self::from(force) | (Self::from(append) << 1),
            Mode::Write => 4,
            Mode::Purge => 5,
        }
    }
}

impl TryFrom<u8> for Mode {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Ok(match value {
            0..=3 => Self::Read {
                append: value & 0b10 != 0,
                force: value & 0b01 != 0,
            },
            4 => Self::Write,
            5 => Self::Purge,
            _ => return Err("Expected a number from 0 to 5"),
        })
    }
}

impl FromStr for Mode {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "default" | "read" => Self::read(),
            "append" => Self::Read {
                append: true,
                force: false,
            },
            "force" => Self::Read {
                append: false,
                force: true,
            },
            "force-append" => Self::Read {
                append: true,
                force: true,
            },
            "write" => Self::Write,
            "purge" => Self::Purge,
            _ => {
                return Err("Expected `default`, `append`, `force`, `force-append`, `write` or `purge` string");
            }
        })
    }
}

#[derive(
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    EnumIs,
    TryFromPrimitive,
    IntoPrimitive,
    Deserialize,
    Serialize,
    VariantNames,
)]
#[serde(into = "u8", try_from = "u8")]
#[strum(serialize_all = "lowercase")]
#[repr(u8)]
/// Sets, what to do with duplicates. Works only for map and other files.
///
/// - [`DuplicateMode::Allow`]: Default. Each map/event keeps its own entries, so repeated lines can have different translations.
/// - [`DuplicateMode::Remove`]: One entry per line, shared everywhere it occurs. Use only when duplicates bloat the files.
pub enum DuplicateMode {
    /// See the type docs. The default, for [`Processor`](crate::Processor) and [`Base`](crate::core::Base) alike.
    #[default]
    Allow,
    /// See the type docs.
    Remove,
}

impl FromStr for DuplicateMode {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "allow" => Self::Allow,
            "remove" => Self::Remove,
            _ => return Err("Expected `allow` or `remove` string"),
        })
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, EnumIs, Default, TryFromPrimitive, IntoPrimitive, Deserialize, Serialize,
)]
#[serde(into = "u8", try_from = "u8")]
#[repr(u8)]
/// Defines engine type of the processed game.
///
/// - [`EngineType::MVMZ`] - used for MV/MZ.
/// - [`EngineType::VXAce`], [`EngineType::VX`] and [`EngineType::XP`] are self-explanatory.
pub enum EngineType {
    #[default]
    /// MV/MZ
    MVMZ,
    /// VX Ace (RGSS3).
    VXAce,
    /// VX (RGSS2).
    VX,
    /// XP (RGSS1).
    XP,
    /// RPG Maker 2000/2003.
    RM2K,
    /// Wolf RPG Editor.
    Wolf,
}

impl EngineType {
    /// The engine a data file's extension belongs to, or [`None`] for an extension no engine uses.
    ///
    /// `json` maps to [`EngineType::MVMZ`] and `lmu`/`ldb`/`lmt` to [`EngineType::RM2K`]. The Ruby Marshal extensions are
    /// distinct per engine. Other extensions, including `.txt`, return [`None`].
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "json" => Some(Self::MVMZ),
            "rxdata" => Some(Self::XP),
            "rvdata" => Some(Self::VX),
            "rvdata2" => Some(Self::VXAce),
            "lmu" | "ldb" | "lmt" => Some(Self::RM2K),
            "mps" => Some(Self::Wolf),
            _ => None,
        }
    }

    /// The engine's display name, such as `"VX Ace"`. [`Display`](std::fmt::Display) writes the same string.
    #[must_use]
    pub const fn to_str(self) -> &'static str {
        match self {
            Self::MVMZ => "MV/MZ",
            Self::VX => "VX",
            Self::VXAce => "VX Ace",
            Self::XP => "XP",
            Self::RM2K => "RPG Maker 2000/2003",
            Self::Wolf => "Wolf RPG",
        }
    }

    /// The per-entity file extension used to name individual data files.
    ///
    /// # Panics
    ///
    /// Panics for [`EngineType::RM2K`], whose files (`RPG_RT.ldb`/`.lmt`/`.lmu`)
    /// don't follow the "one extension per entity file" convention the other
    /// engines use - rm2k projects are routed through their own filesystem logic
    /// instead of this method.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Self::MVMZ => "json",
            Self::VXAce => "rvdata2",
            Self::VX => "rvdata",
            Self::XP => "rxdata",
            Self::RM2K => unreachable!("RM2K projects are not addressed by a single per-entity extension"),
            Self::Wolf => unreachable!("Wolf projects are not addressed by a single per-entity extension"),
        }
    }

    pub(crate) const fn ruby_version(self) -> Option<marshal_rs::RubyVersion> {
        match self {
            Self::XP | Self::VX => Some(marshal_rs::RubyVersion::V1_8_1),
            Self::VXAce => Some(marshal_rs::RubyVersion::V1_9_2),
            Self::MVMZ | Self::RM2K | Self::Wolf => None,
        }
    }
}

impl std::fmt::Display for EngineType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.to_str())
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
    #[serde(into = "u16", try_from = "u16")]
    #[repr(transparent)]
    /// The flags select which kinds of files are processed. Besides one flag per "other" file (`Actors`, `Armors`, ...), there are:
    /// - [`FileFlags::Map`] - enables `Mapxxx.ext` files processing.
    /// - [`FileFlags::other`] - enables processing files other than `Map`, `System`, `Scripts` and `plugins`.
    /// - [`FileFlags::System`] - enables `System.txt` file processing.
    /// - [`FileFlags::Scripts`] - enables `Scripts.ext`/`plugins.js` file processing, based on engine type.
    /// - [`FileFlags::Database`] - enables RM2K's vocabulary and RPG Maker 2003 battle command names. The other lists of
    ///   `RPG_RT.ldb` have the flags of [`FileFlags::other`].
        pub struct FileFlags: u16 {
        /// `Mapxxx.ext` files.
        const Map = 1 << 0;

        /// `Actors.ext` file.
        const Actors = 1 << 1;

        /// `Armors.ext` file.
        const Armors = 1 << 2;

        /// `Classes.ext` file.
        const Classes = 1 << 3;

        /// `CommonEvents.ext` file.
        const CommonEvents = 1 << 4;

        /// `Enemies.ext` file.
        const Enemies = 1 << 5;

        /// `Items.ext` file.
        const Items = 1 << 6;

        /// `Skills.ext` file.
        const Skills = 1 << 7;

        /// `States.ext` file.
        const States = 1 << 8;

        /// `Troops.ext` file.
        const Troops = 1 << 9;

        /// `Weapons.ext` file.
        const Weapons = 1 << 10;

        /// `System.ext` file.
        const System = 1 << 11;

        /// `Scripts.ext`/`plugins.js` file.
        const Scripts = 1 << 12;

        /// Terms, game title and RPG Maker 2003 battle commands. Only meaningful for [`EngineType::RM2K`].
        const Database = 1 << 13;
    }
}

impl FileFlags {
    /// Every per-entity file kind: [`FileFlags::Actors`] through [`FileFlags::Weapons`].
    ///
    /// Excludes [`FileFlags::Map`], [`FileFlags::System`], [`FileFlags::Scripts`] and [`FileFlags::Database`].
    #[must_use]
    pub const fn other() -> Self {
        Self::Actors
            .union(Self::Armors)
            .union(Self::Classes)
            .union(Self::CommonEvents)
            .union(Self::Enemies)
            .union(Self::Items)
            .union(Self::Skills)
            .union(Self::States)
            .union(Self::Troops)
            .union(Self::Weapons)
    }
}

impl FromStr for FileFlags {
    type Err = &'static str;

    /// Derived from [`RPGMFileType`] rather than repeating its filename table.
    ///
    /// `"database"` is handled directly: it has no `RPGMFileType` variant of its
    /// own (every RM2K entity kind - actors, skills, ... - keys its own
    /// [`RPGMFileType::Rm2k*`](RPGMFileType) variant instead), and RM2K files
    /// don't reach [`RPGMFileType::from_str`]'s first-three-bytes filename
    /// matching, since `RPG_RT.ldb` bundles every kind into one file.
    #[allow(clippy::match_same_arms)]
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.eq_ignore_ascii_case("database") {
            return Ok(Self::Database);
        }

        let Ok(file_type) = RPGMFileType::from_str(s);

        Ok(match file_type {
            RPGMFileType::Actors => Self::Actors,
            RPGMFileType::Armors => Self::Armors,
            RPGMFileType::Classes => Self::Classes,
            RPGMFileType::Events => Self::CommonEvents,
            RPGMFileType::Enemies => Self::Enemies,
            RPGMFileType::Items => Self::Items,
            RPGMFileType::Map | RPGMFileType::Rm2kMap => Self::Map,
            RPGMFileType::Skills => Self::Skills,
            RPGMFileType::States => Self::States,
            RPGMFileType::System => Self::System,
            RPGMFileType::Troops => Self::Troops,
            RPGMFileType::Weapons => Self::Weapons,
            RPGMFileType::Scripts | RPGMFileType::Plugins => Self::Scripts,
            RPGMFileType::Invalid => {
                return Err("FileFlags require valid RPG Maker data file name to parse from.");
            }
            // The rest of the RM2K variants are assigned directly by the rm2k
            // processing path, never parsed from a filename - they don't reach
            // `RPGMFileType::from_str`.
            RPGMFileType::Rm2kActors
            | RPGMFileType::Rm2kSkills
            | RPGMFileType::Rm2kItems
            | RPGMFileType::Rm2kEnemies
            | RPGMFileType::Rm2kTroops
            | RPGMFileType::Rm2kClasses
            | RPGMFileType::Rm2kCommonEvents
            | RPGMFileType::Rm2kStates
            | RPGMFileType::Rm2kTerms
            | RPGMFileType::Rm2kBattleCommands
            | RPGMFileType::WolfDatabase => Self::Database,
            // Assigned directly by the Wolf processing path
            RPGMFileType::WolfMap => Self::Map,
            RPGMFileType::WolfCommonEvents => Self::CommonEvents,
            RPGMFileType::WolfSystem => Self::System,
        })
    }
}

impl TryFrom<u16> for FileFlags {
    type Error = String;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        Ok(Self::from_bits_truncate(value))
    }
}

impl From<FileFlags> for u16 {
    fn from(value: FileFlags) -> Self {
        value.bits()
    }
}

impl Default for FileFlags {
    fn default() -> Self {
        Self::all()
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
    #[serde(into = "u8", try_from = "u8")]
    #[repr(transparent)]
    /// Indicates different modes of processing the text.
    ///
    /// Check each flag to see what it does.
    pub struct BaseFlags: u8 {
        /// Use ignore entries from `.rvpacker-ignore` file.
        ///
        /// Prior to using this function, you may need to create `.rvpacker-ignore` file by purging with [`BaseFlags::CreateIgnore`] argument.
        ///
        /// Only used on reads with [`Mode::Read`] to bypass entries that were previously purged.
        const Ignore = 1 << 0;

        /// Create `.rvpacker-ignore` file with ignore entries from purged entries.
        ///
        /// Only used on purge.
        const CreateIgnore = 1 << 1;

        /// Skip obsolete entries and sections that are not in game files anymore. Only used on an append read; otherwise they
        /// are kept at the end of their section.
        const SkipObsolete = 1 << 2;
    }
}

impl Default for BaseFlags {
    fn default() -> Self {
        Self::empty()
    }
}

impl TryFrom<u8> for BaseFlags {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Ok(Self::from_bits_truncate(value))
    }
}

impl From<BaseFlags> for u8 {
    fn from(value: BaseFlags) -> Self {
        value.bits()
    }
}

/// Holds either RPG Maker file data ([`ProcessedData::RPGMData`]) or translation data ([`ProcessedData::TranslationData`]).
///
/// [`AsRef<[u8]>`] is implemented for this type, so that you can get the data without `match`ing this enum.
pub enum ProcessedData {
    /// The game file's bytes, produced by [`Mode::Write`].
    RPGMData(Vec<u8>),
    /// The `.txt` translation file's bytes, produced by [`Mode::Read`] and [`Mode::Purge`].
    TranslationData(Vec<u8>),
}

impl AsRef<[u8]> for ProcessedData {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::RPGMData(vec) | Self::TranslationData(vec) => vec,
        }
    }
}

/// Holds magic numbers, contents, and script names from the `Scripts.ext` file.
pub struct Scripts {
    /// Each script's magic number, in file order.
    pub numbers: Vec<i32>,
    /// Each script's decompressed Ruby source, in file order.
    pub contents: Vec<String>,
    /// Each script's name, in file order.
    pub names: Vec<String>,
}

impl Scripts {
    /// Builds a `Scripts` from its three lists, one entry per script in file order.
    #[must_use]
    pub const fn new(numbers: Vec<i32>, contents: Vec<String>, names: Vec<String>) -> Self {
        Self {
            numbers,
            contents,
            names,
        }
    }
}

/// Whether `line` is the metadata line `marker` opens: the marker alone, or followed by the line separator. A user
/// comment that merely starts with the same letters, such as `<!>IDEAS`, is not.
pub(crate) fn is_marker_line(line: &str, marker: &str) -> bool {
    line.strip_prefix(marker)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(get_line_separator()))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum CommentPos {
    None = -1,
    Name,
    Order,
    DisplayName,
}

impl CommentPos {
    pub fn from_str(str: &str) -> Self {
        if is_marker_line(str, get_name_comment()) {
            Self::Name
        } else if is_marker_line(str, get_map_order_comment()) {
            Self::Order
        } else if str.starts_with(get_map_display_name_comment_prefix()) {
            Self::DisplayName
        } else {
            Self::None
        }
    }
}
