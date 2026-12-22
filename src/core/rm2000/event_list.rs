//! Event commands of 2000/2003 maps and common events.
//!
//! `process_rm2k_commonevents` of [`Base`](crate::core::Base) walks them.
//!
//! ```no_run
//! use rvpacker_txt_rs_lib::{EngineType, Mode, Processor};
//!
//! let mut project = Processor::new(Mode::read());
//! project.process(EngineType::RM2K, "Game", "Game/translation", None)?;
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

use super::super::list::Walker;
use super::{Base, string_is_only_symbols};
use crate::Error;
use rm2k::{
    field::DbStr,
    raw::{EventCommand, EventCommandList},
    rpg::enums::EventCommandCode as Code,
};
use smallvec::SmallVec;

impl Walker<'_> {
    /// The rm2k analogue of `core::list::process_list`/`join_dialogue_lines`.
    ///
    /// `EventCommandList` is a flat `Vec<EventCommand { code, indent, string,
    /// parameters }>`, structurally close to MV's `list` array but without the
    /// `member`/`at` indirection a [`crate::marshal_compat::Value`] cursor needs -
    /// fields are mutated directly.
    ///
    /// A `ShowMessage`(10110) followed by its `ShowMessage_2`(20110) lines is one
    /// dialogue box split across lines, so they're grouped and joined exactly
    /// like MV/VX's code-401/405 runs; the next `ShowMessage` starts a new box. `ShowChoiceOption`(20140) commands are
    /// each their own list entry (unlike MV, where choices are one array
    /// parameter), so they're translated individually.
    pub(super) fn process_rm2k_event_list(&mut self, commands: &mut EventCommandList<'_>) -> Result<(), Error> {
        let mut dialogue_lines: SmallVec<[String; 4]> = SmallVec::with_capacity(4);
        let mut dialogue_line_indices: SmallVec<[usize; 4]> = SmallVec::with_capacity(4);
        let mut replacements: Vec<(usize, Vec<u8>)> = Vec::new();
        let mut extra_lines = Vec::new();

        for index in 0..commands.0.len() {
            let code = commands.0[index].code;
            let is_dialogue = code == Code::SHOW_MESSAGE.0 || code == Code::SHOW_MESSAGE_2.0;

            // `SHOW_MESSAGE` opens a new box, so it ends the previous one even though both are dialogue.
            if (!is_dialogue || code == Code::SHOW_MESSAGE.0) && !dialogue_lines.is_empty() {
                self.join_rm2k_dialogue_lines(
                    commands,
                    &dialogue_lines,
                    &dialogue_line_indices,
                    &mut replacements,
                    &mut extra_lines,
                )?;
                dialogue_lines.clear();
                dialogue_line_indices.clear();
            }

            if is_dialogue {
                let text = self.decode_text(commands.0[index].string.as_bytes());

                dialogue_lines.push(text);
                if self.mode.is_write() {
                    dialogue_line_indices.push(index);
                }

                continue;
            }

            // A choice option, or the name or title a hero is given: each carries one visible string.
            if code == Code::SHOW_CHOICE_OPTION.0
                || code == Code::CHANGE_HERO_NAME.0
                || code == Code::CHANGE_HERO_TITLE.0
            {
                let text = self.decode_text(commands.0[index].string.as_bytes());

                if string_is_only_symbols(&text) {
                    continue;
                }

                if self.mode.is_write() {
                    if let Some(translated) = self.get_key(&text) {
                        let bytes = self.encode_text(&translated.translation);
                        replacements.push((index, bytes));
                    }
                } else {
                    self.found.push(text);
                }
            }
        }

        if !dialogue_lines.is_empty() {
            self.join_rm2k_dialogue_lines(
                commands,
                &dialogue_lines,
                &dialogue_line_indices,
                &mut replacements,
                &mut extra_lines,
            )?;
        }

        for (index, bytes) in replacements {
            commands.0[index].string = DbStr::from_vec(bytes);
        }

        if !extra_lines.is_empty() {
            let mut rebuilt = Vec::with_capacity(commands.0.len() + extra_lines.len());
            let mut extra_lines = extra_lines.into_iter().peekable();

            for (index, command) in std::mem::take(&mut commands.0).into_iter().enumerate() {
                rebuilt.push(command);
                while let Some((_, line)) = extra_lines.next_if(|(after, _)| *after == index) {
                    rebuilt.push(line);
                }
            }

            commands.0 = rebuilt;
        }
        Ok(())
    }

    fn join_rm2k_dialogue_lines<'a>(
        &mut self,
        commands: &EventCommandList<'a>,
        dialogue_lines: &[String],
        indices: &[usize],
        replacements: &mut Vec<(usize, Vec<u8>)>,
        extra_lines: &mut Vec<(usize, EventCommand<'a>)>,
    ) -> Result<(), Error> {
        let joined = dialogue_lines.join("\n");
        if string_is_only_symbols(&joined) {
            return Ok(());
        }

        if !self.mode.is_write() {
            self.found.push(joined);
            return Ok(());
        }

        let (translation, keep_blank_slots) = self.dialogue_translation(&joined, dialogue_lines);
        let Some(translation) = translation else {
            return Ok(());
        };
        let lines = super::super::text::canonical_newlines(&translation.translation);
        let mut translated = lines.split('\n');
        let count = translated.clone().count();
        if count > 4 {
            return Err(Error::Rm2kDialogueTooLong {
                lines: count,
                source_text: joined,
            });
        }

        let slots = if keep_blank_slots {
            dialogue_lines.iter().filter(|s| !s.is_empty()).count()
        } else {
            indices.len()
        };
        let remaining = count.saturating_sub(slots);
        if remaining > 0 && indices.len() + remaining > 4 {
            return Err(Error::Rm2kDialogueTooLong {
                lines: indices.len() + remaining,
                source_text: joined,
            });
        }

        let mut last_filled_index = None;
        for (&index, source) in indices.iter().zip(dialogue_lines) {
            if !keep_blank_slots || !source.is_empty() {
                replacements.push((index, self.encode_text(translated.next().unwrap_or(" "))));
                last_filled_index = Some(index);
            }
        }

        if let Some(after_index) = if keep_blank_slots {
            last_filled_index.or_else(|| indices.last().copied())
        } else {
            indices.last().copied()
        } {
            let indent = commands.0[after_index].indent;
            extra_lines.extend(translated.map(|line| {
                (
                    after_index,
                    EventCommand {
                        code: Code::SHOW_MESSAGE_2.0,
                        indent,
                        string: DbStr::from_vec(self.encode_text(line)),
                        parameters: Vec::new(),
                    },
                )
            }));
        }
        Ok(())
    }
}

impl Base {
    /// [`Walker::process_rm2k_event_list`] on the selected translation map, recording what it found.
    pub(super) fn process_rm2k_event_list(&mut self, commands: &mut EventCommandList<'_>) -> Result<(), Error> {
        let mut walker = self.walker(self.selected_translation_map());
        walker.process_rm2k_event_list(commands)?;

        let hits = walker.hits.get();
        let found = walker.found;
        self.write_hits += hits;
        self.replay(found);
        Ok(())
    }
}
