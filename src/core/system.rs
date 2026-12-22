//! System settings, vocabulary and the game title.
//!
//! [`Base::process_system`] takes `System.json` or `System.r*data`.
//!
//! ```
//! use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
//!
//! let system = br#"{"gameTitle":"Quest","currencyUnit":"Gold"}"#;
//! let mut base = Base::new(Mode::read(), EngineType::MVMZ);
//! let rows = base.process_system(system, None)?.expect("some text");
//! assert!(std::str::from_utf8(rows.as_ref()).unwrap().contains("Quest"));
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

use super::{Base, SYSTEM_GAME_TITLE_ID, parse_rpgm_file};
use crate::{
    CommentPos, ProcessedData,
    marshal_compat::Value,
    types::{Error, RPGMFileType},
};
use std::borrow::Cow;

impl Base {
    /// Sets the game title for RPG Maker XP, VX and VX Ace, whose title may only live in `Game.ini`.
    ///
    /// Overrides the title found in the system file. Find the title's encoding with [`get_ini_title`](crate::get_ini_title).
    ///
    /// # Parameters
    ///
    /// `title` - UTF-8 encoded [`&str`] title.
    pub fn set_game_title(&mut self, title: &str) {
        self.game_title = title.to_string();
    }

    /// The title set through [`Base::set_game_title`]. After an RM2K write, its translation from `terms.txt`, for
    /// the caller to put into `RPG_RT.ini`.
    #[must_use]
    pub fn game_title(&self) -> &str {
        &self.game_title
    }

    /// Processes the RPG Maker system file content.
    ///
    /// # Parameters
    ///
    /// - `content` - Content of the file that's being processed.
    /// - `translation` - Translation file contents. Ignored with [`crate::Mode::Read`], required otherwise.
    ///
    /// # Returns
    ///
    /// - Nothing if `mode` is [`crate::Mode::Write`] and no translation exists.
    /// - [`ProcessedData`], which contains RPG Maker data if `mode` is [`crate::Mode::Write`] and translation data otherwise.
    /// - [`Error`], if unable to parse the content.
    ///
    /// # Errors
    ///
    /// - [`Error::MarshalLoad`] - if unable to load the Marshal data.
    /// - [`Error::JsonParse`] - if unable to parse the JSON data.
    /// - [`Error::NoTranslation`] - if mode is not [`crate::Mode::Read`], and no translation was passed.
    ///
    /// # Panics
    ///
    /// May panic if passed content is not `System`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use rvpacker_txt_rs_lib::{core::Base, Mode, EngineType, Error};
    /// use std::fs::read;
    ///
    /// fn main() -> Result<(), Box<dyn std::error::Error>> {
    ///     let mut base = Base::new(Mode::read(), EngineType::VXAce);
    ///
    ///     let system_file_content = read("C:/Game/Data/System.rvdata2")?;
    ///     base.process_system(&system_file_content, None)?;
    ///     Ok(())
    /// }
    /// ```
    pub fn process_system(
        &mut self,
        content: &[u8],
        translation: Option<&str>,
    ) -> Result<Option<ProcessedData>, Error> {
        self.reset();
        self.file_type = RPGMFileType::System;
        self.initialize_translation(translation)?;

        if self.mode.is_purge() {
            return Ok(Some(self.finish_translation()));
        }

        let mut data = parse_rpgm_file(content, self.engine_type)?;
        let mut processed = false;

        for (entry_id, entry_name) in [
            "Armor Types",
            "Elements",
            "Skill Types",
            "Weapon Types",
            "Equip Types",
            "Terms",
            "Currency Unit",
            "Game Title",
        ]
        .into_iter()
        .enumerate()
        {
            let id = entry_id as u32 + 1;

            if self.get_translation_map(id).is_break() {
                if self.mode.is_write()
                    && id == SYSTEM_GAME_TITLE_ID
                    && !self.game_title.is_empty()
                    && !self
                        .skip_events
                        .get(&self.file_type)
                        .is_some_and(|ids| ids.contains(&id))
                {
                    // The caller's title replaces the file's whether or not `system.txt` translates the line.
                    processed = true;
                    self.process_game_title(&mut data.root());
                }

                continue;
            }

            processed = true;

            if self.mode.is_read() {
                self.update_metadata(id, &[(CommentPos::Name, entry_name)]);
            }

            let mut root = data.root();

            if id <= 5 {
                let label = [
                    self.labels.armor_types,
                    self.labels.elements,
                    self.labels.skill_types,
                    self.labels.weapon_types,
                    self.labels.equip_types,
                ][id as usize - 1];

                let Some(mut array) = root.member(label) else {
                    continue;
                };

                array.for_each_element_mut(0, |value| self.process_value(value));
            } else if id == 6 {
                self.process_terms(&mut root);
            } else if id == 7 {
                self.process_currency_unit(&mut root);
            } else {
                self.process_game_title(&mut root);
            }

            if !self.mode.is_write() {
                self.flush_translation(id);
            }
        }

        // Text that failed to decode fails this file, before anything of it is written.

        Self::take_decode_error()?;

        if !processed && (self.mode.is_write() || self.mode.is_default()) {
            return Ok(None);
        }

        Ok(Some(self.finish(data)))
    }

    fn process_terms(&mut self, system_value: &mut Value<'_>) {
        let Some(mut terms) = system_value.member(self.labels.terms) else {
            return;
        };

        terms.for_each_member_mut(|key, value| {
            if key == "messages" {
                value.for_each_member_mut(|_, value| self.process_value(value));
            } else if value.is_container() {
                value.for_each_element_mut(0, |value| self.process_value(value));
            } else {
                self.process_value(value);
            }
        });
    }

    fn process_value(&mut self, value: &mut Value<'_>) {
        if self.mode.is_write() {
            let Some(extracted) = self.extract_string(value, true) else {
                return;
            };

            if let Some(translated) = self.get_key(&extracted) {
                let translated = translated.to_string();
                self.write_translated(value, translated);
            }

            return;
        }

        let Some(text) = self.extract_string(value, true) else {
            return;
        };

        // Purge never gets here: `get_translation_map` breaks before any value is visited.
        self.insert_string(text);
    }

    fn process_currency_unit(&mut self, system_value: &mut Value<'_>) {
        let label = self.labels.currency_unit;

        if let Some(mut value) = system_value.member(label) {
            self.process_value(&mut value);
        }
    }

    fn process_game_title(&mut self, system_value: &mut Value<'_>) {
        if self.mode.is_write() {
            let Some(mut value) = system_value.member(self.labels.game_title) else {
                return;
            };

            // The title set through `set_game_title` wins; without one, the title is translated like any other line.
            let title = if self.game_title.is_empty() {
                let Some(current) = self.extract_string(&value, true) else {
                    return;
                };

                let Some(translated) = self.get_key(&current) else {
                    return;
                };

                translated.to_string()
            } else {
                self.game_title.clone()
            };

            self.write_translated(&mut value, title);
        } else {
            // User previously set the game title through set_game_title
            if !self.game_title.is_empty() {
                let title = self.game_title.clone();
                self.insert_string(Cow::Owned(title));
                return;
            }

            if let Some(game_title_value) = system_value.member(self.labels.game_title) {
                let Some(game_title) = self.extract_string(&game_title_value, true) else {
                    return;
                };

                self.insert_string(game_title);
            }
        }
    }
}
