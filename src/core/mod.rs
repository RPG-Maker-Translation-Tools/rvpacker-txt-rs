//! Building blocks for reading, writing and purging RPG Maker files.
//!
//! [`Base`] holds the state shared by every file kind - mode, flags, the parsed
//! translation, the accumulated output - and exposes one method per file kind:
//! [`Base::process_map`], [`Base::process_other`], [`Base::process_system`],
//! [`Base::process_scripts`] and [`Base::process_plugins`].
//!
//! Maps are the one kind processed as a run rather than one shot, because they
//! share a single translation file: [`Base::begin_maps`], then
//! [`Base::process_map`] per file, then [`Base::finish_maps`].
//!
//! For the usual case of processing a whole game directory, use
//! [`Processor`](crate::Processor) instead; it drives all of these and handles
//! the file system.

mod base;
pub mod entity;
mod file;
mod ignore;
mod list;
mod map;
mod other;
mod plugin;
/// `rm2000` to avoid colliding with the `rm2k` crate name
mod rm2000;
mod script;
mod system;
pub mod text;
mod translation;
mod wolf;

pub use base::Base;

/// Builds the lazy regexes and their match caches before the fuzz loop forks, so the first input in each fork runs the
/// same code as the ones after it.
#[cfg(any(fuzzing, feature = "fuzzing"))]
#[doc(hidden)]
pub fn fuzz_warm_up() {
    other::warm_up();
    plugin::warm_up();
    script::warm_up();
    let _ = crate::get_line_separator();
}
pub use entity::{
    PathSegment, Rm2kDatabase, Rm2kEntity, get_entity_values, get_rm2k_entity_name, get_rm2k_system_graphic_name,
};
pub use file::{
    filter_maps, filter_other, filter_rm2k_maps, find_ignoring_case, get_ini_title, get_ini_title_rm2k,
    get_system_title, parse_ignore,
};
pub(crate) use file::{is_file, rm2k_map_id};
pub use ignore::{Glob, IgnoreEntry};

pub(crate) use crate::marshal_compat::parse_rpgm_file;
pub(crate) use map::MapWalk;
pub(crate) use rm2000::{Rm2kMapWalk, Rm2kTree, Rm2kTreeIndex, load_lcf};
pub(crate) use text::{
    CustomReplace, LineSplitter, TranslationLine, push_entries, push_metadata, string_is_only_symbols,
};
pub(crate) use translation::FlushedLines;
pub(crate) use wolf::{WOLF_DATABASES, WolfEncodings, WolfSource};

use crate::types::CommentPos;

/// Index of the display-name slot in a metadata [`Comments`](crate::Comments).
pub(crate) const DISPLAY_NAME_POS: usize = CommentPos::DisplayName as usize;

/// Id of the last section of a System file, `Game Title`, which a purge leaves as it is.
pub(crate) const SYSTEM_GAME_TITLE_ID: u32 = 8;

/// Id of the game title section of the RM2K `terms.txt`, which a purge leaves as it is too.
pub(crate) const RM2K_GAME_TITLE_ID: u32 = 2;
