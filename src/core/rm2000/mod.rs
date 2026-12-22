//! RPG Maker 2000/2003 support, via `rm2k-lib`.
//!
//! Structurally different enough from the JSON/Marshal engines - typed structs
//! with `Cow<[u8]>` text instead of a dynamic cursor, one `.ldb` database file
//! instead of per-entity files, no `Scripts`/`Plugins` - that it doesn't route
//! through [`crate::marshal_compat::Value`] at all. These modules implement
//! their own extraction/injection directly against `rm2k-lib`'s structs, while
//! reusing everything engine-agnostic on [`super::Base`]: translation
//! bookkeeping, ignore files, duplicate handling, txt serialization.
//!
//! ```no_run
//! use rvpacker_txt_rs_lib::{EngineType, Mode, Processor};
//!
//! let mut project = Processor::new(Mode::read());
//! project.process(EngineType::RM2K, "Game", "Game/translation", None)?;
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

mod database;
mod event_list;
mod map;

pub use map::{Rm2kTree, Rm2kTreeIndex};

use super::{Base, string_is_only_symbols};
use crate::{
    CommentPos, ProcessedData,
    types::{Error, RPGMFileType},
};
use rm2k::{
    diag::{DiagKind, DiagSink, Diagnostic, NullSink},
    error::ReadError,
    file::Loaded,
};
use std::borrow::Cow;

/// Loads an LCF file. With `strict`, anything the loader had to recover from fails the load: a write would otherwise
/// save the repaired data over the original. Without it, damage is repaired quietly, which is enough to read text.
pub fn load_lcf<'a, T>(
    content: &'a [u8],
    strict: bool,
    load: impl FnOnce(&'a [u8], &mut dyn DiagSink) -> Result<Loaded<'a, T>, ReadError>,
) -> Result<Loaded<'a, T>, ReadError> {
    #[derive(Default)]
    struct Loss(Option<Diagnostic>);

    impl DiagSink for Loss {
        fn push(&mut self, diag: Diagnostic) {
            if !matches!(diag.kind, DiagKind::UnknownChunk) {
                self.0.get_or_insert(diag);
            }
        }

        fn latched(&self) -> Option<Diagnostic> {
            self.0
        }
    }

    if !strict {
        return load(content, &mut NullSink);
    }

    let mut loss = Loss::default();
    let loaded = load(content, &mut loss)?;
    loss.0.map_or(Ok(loaded), |diag| Err(ReadError::Strict(diag)))
}

impl Base {
    /// Ends one `RPG_RT.ldb` section: the translation data on read and purge, nothing on write, where the caller's
    /// struct was patched in place.
    fn finish_rm2k_section(&mut self, processed: bool) -> Result<Option<ProcessedData>, Error> {
        // Text that failed to decode fails this file, before anything of it is written.
        Self::take_decode_error()?;

        if self.mode.is_write() || (!processed && self.mode.is_default()) {
            return Ok(None);
        }

        Ok(Some(self.finish_translation()))
    }

    pub(super) fn process_rm2k_list<T>(
        &mut self,
        file_type: RPGMFileType,
        list: &mut rm2k::field::List<T>,
        translation: Option<&str>,
        id_of: fn(&T) -> i32,
        name_of: fn(&T) -> &[u8],
        mut process_entity: impl FnMut(&mut Self, &mut T) -> Result<(), Error>,
    ) -> Result<Option<ProcessedData>, Error> {
        self.reset();
        self.file_type = file_type;
        self.initialize_translation(translation)?;

        let mut processed = false;

        for entity in list.iter_mut() {
            let id = id_of(entity) as u32;

            if self.get_translation_map(id).is_break() {
                if self.mode.is_purge() {
                    processed = true;
                }

                continue;
            }

            processed = true;

            if self.mode.is_read() {
                let name_text = self.decode_text(name_of(entity));
                self.update_metadata(id, &[(CommentPos::Name, name_text.as_str())]);
            }

            process_entity(self, entity)?;

            if !self.mode.is_write() {
                self.flush_translation(id);
            }
        }

        self.finish_rm2k_section(processed)
    }

    /// Processes one `Cow<[u8]>` text field shared by an rm2k struct: extracts
    /// it on read, or looks up and writes its translation back on write.
    ///
    /// Skips empty/symbols-only text the same way [`string_is_only_symbols`] guards
    /// every other engine's simple fields.
    pub(super) fn process_rm2k_string_field(&mut self, field: &mut rm2k::field::DbStr<'_>) {
        if field.is_empty() {
            return;
        }

        let text = self.decode_text(field.as_bytes());
        let trimmed = text.trim();

        if trimmed.is_empty() || string_is_only_symbols(trimmed) {
            return;
        }

        if self.mode.is_write() {
            if let Some(translated) = self.get_key(&text)
                && self.should_write_translation(&text, &translated.translation)
            {
                let bytes = self.encode_text(&translated.translation);
                *field = rm2k::field::DbStr::from_vec(bytes);
                self.write_hits += 1;
            }
        } else {
            self.insert_string(Cow::Owned(text));
        }
    }
}

/// Emits a public `process_*` method that walks an indexed rm2k entity list,
/// translating `name` (used for the section's metadata comment too) plus
/// whichever other text fields the caller lists - the same shape as
/// `core::other::process_array`'s `variable_pairs` table, just generated per
/// entity kind instead of shared, since rm2k's entities don't share a common
/// field set the way MV/VX's do.
///
/// Unlike `process_other`, translations are read back per section rather than
/// per physical file: `RPG_RT.ldb` bundles every entity kind into one file, so
/// each section resets and re-initializes `self.translation` from its own
/// `translation` argument, exactly as if it were its own file. On
/// [`Mode::Write`] the entity list is mutated in place and `Ok(None)` is
/// returned - the caller collects every section's mutations onto one shared
/// [`rm2k::rpg::Database`] and re-serializes it once, after every section ran.
macro_rules! rm2k_entity_pass {
    ($(#[$meta:meta])* $fn_name:ident, $file_type:expr, $ty:ty, { $($field:ident),+ $(,)? } $(, easyrpg_msg { $($efield:ident),+ $(,)? })?) => {
        impl Base {
            $(#[$meta])*
            /// # Errors
            ///
            /// Returns [`Error`] if the translation file can't be read or parsed, or a text field fails to decode.
            pub fn $fn_name(
                &mut self,
                list: &mut rm2k::field::List<$ty>,
                translation: Option<&str>,
            ) -> Result<Option<ProcessedData>, Error> {
                self.process_rm2k_list(
                    $file_type,
                    list,
                    translation,
                    |entity| entity.id,
                    |entity| entity.name.as_bytes(),
                    |base, entity| {
                        $( base.process_rm2k_string_field(&mut entity.$field); )+
                        $( $(
                            if entity.$efield.as_bytes() != b"default_message" {
                                base.process_rm2k_string_field(&mut entity.$efield);
                            }
                        )+ )?
                        Ok(())
                    },
                )
            }
        }
    };
}

pub(crate) use rm2k_entity_pass;
