//! Walk event command lists and extract or replace the text they show.
//!
//! Maps, common events and troops go through it, as here with [`Base::process_other`](crate::core::Base::process_other).
//!
//! ```
//! use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
//!
//! let events = br#"[null,{"id":1,"name":"","list":[
//!     {"code":401,"indent":0,"parameters":["Hello!"]},{"code":0,"indent":0,"parameters":[]}]}]"#;
//! let mut base = Base::new(Mode::read(), EngineType::MVMZ);
//! let rows = base.process_other("CommonEvents.json", events, None)?.expect("one line");
//! assert!(std::str::from_utf8(rows.as_ref()).unwrap().contains("Hello!<#>"));
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

use super::{Base, string_is_only_symbols};
use crate::{
    marshal_compat::Value,
    types::{Code, TranslationEntry, TranslationMap},
};
use smallvec::SmallVec;
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ops::Deref,
};

/// Walks event command lists with [`Base`] only borrowed, so several maps can be walked at once.
///
/// On read it collects the text it finds instead of inserting it, and [`Base::replay`] inserts it afterwards, in
/// order - the same inserts a walk with `&mut Base` would have made. On write it only looks translations up and
/// patches the document it walks.
pub(super) struct Walker<'b> {
    base: &'b Base,
    /// The translations of the entry being walked, for [`Walker::get_key`] when duplicates are allowed.
    map: Option<&'b TranslationMap>,
    pub(super) event_id: Option<u32>,
    /// On read, the text found so far, in order.
    pub(super) found: Vec<String>,
    /// On write, how many lines of the walk were translated. Counted through `&self`, so a `Cell`.
    pub(super) hits: Cell<u32>,
    /// Scratch for the event-scoped key of [`Walker::get_key`], reused across lookups.
    key_buf: RefCell<String>,
}

impl Deref for Walker<'_> {
    type Target = Base;

    fn deref(&self) -> &Base {
        self.base
    }
}

impl Base {
    /// A [`Walker`] that looks translations up in `map`.
    pub(super) const fn walker<'b>(&'b self, map: Option<&'b TranslationMap>) -> Walker<'b> {
        Walker {
            base: self,
            map,
            event_id: None,
            found: Vec::new(),
            hits: Cell::new(0),
            key_buf: RefCell::new(String::new()),
        }
    }

    /// Inserts text a [`Walker`] found, as if it had been inserted while walking.
    pub(super) fn replay(&mut self, found: impl IntoIterator<Item = String>) {
        for text in found {
            self.insert_string(Cow::Owned(text));
        }
    }
}

/// Whether `parsed`, read from `source`, is all of it: then `source` can be recorded as it is instead of copied.
/// On read `parsed` only ever borrows from `source`, so the same length means the same text.
const fn is_whole(parsed: &str, source: &str) -> bool {
    parsed.len() == source.len()
}

fn legacy_dialogue_source(lines: &[String]) -> Option<String> {
    lines.iter().any(String::is_empty).then(|| {
        lines
            .iter()
            .map(String::as_str)
            .filter(|line| !line.is_empty())
            .collect::<SmallVec<[&str; 4]>>()
            .join("\n")
    })
}

impl<'b> Walker<'b> {
    pub(super) fn get_key(&self, key: &str) -> Option<&'b TranslationEntry> {
        let entry = self
            .event_id
            .filter(|_| self.duplicate_mode.is_allow())
            .and_then(|id| {
                // Borrowed only for this lookup, and `get_key` never re-enters itself.
                let mut scoped = self.key_buf.borrow_mut();
                super::translation::event_key_into(&mut scoped, id, &super::text::canonical_newlines(key));
                self.map?.get(scoped.as_str())
            })
            .or_else(|| self.base.lookup(self.map, key));

        if entry.is_some() && self.mode.is_write() {
            self.hits.set(self.hits.get() + 1);
        }

        entry
    }

    pub(super) fn dialogue_translation(&self, joined: &str, lines: &[String]) -> (Option<&'b TranslationEntry>, bool) {
        Self::dialogue_translation_with(joined, lines, |key| self.get_key(key))
    }

    fn dialogue_translation_with<T>(
        joined: &str,
        lines: &[String],
        mut resolve: impl FnMut(&str) -> Option<T>,
    ) -> (Option<T>, bool) {
        if let Some(exact) = resolve(joined) {
            return (Some(exact), false);
        }
        let legacy = legacy_dialogue_source(lines);
        (legacy.as_deref().and_then(resolve), legacy.is_some())
    }

    pub(super) fn found(&mut self, text: Cow<'_, str>) {
        if !self.mode.is_write() {
            self.found.push(text.into_owned());
        }
    }

    /// Returns a borrow of `parameter` itself on read, when nothing had to be
    /// stripped off it - the common case - so the caller doesn't have to pay for a
    /// clone it may not need.
    pub(super) fn process_parameter<'a>(&self, code: Code, mut parameter: &'a str) -> Option<Cow<'a, str>> {
        if string_is_only_symbols(parameter) {
            return None;
        }

        // Markup cut off around the translatable text, and put back around its translation on write.
        let mut prefix = "";
        let mut shop_literal = None;

        // Advanced Text System is a VX Ace plugin; its prefixes are recognised
        // by their own markup, so no game identifier is involved.
        if code.is_any_dialogue()
            && self.engine_type.is_vx_ace()
            && let Some(i) = ats_dialogue_prefix_len(parameter)
        {
            if string_is_only_symbols(&parameter[i..]) {
                return None;
            }

            if self.mode.is_write() {
                prefix = &parameter[..i];
            }

            if !parameter.starts_with(r"\et") {
                parameter = &parameter[i..];
            }
        }

        if code.is_shop() {
            // On MV/MZ, 655 continues a Script command (355), which is code, not text.
            if self.engine_type.is_mvmz() || !parameter.contains("shop_talk") {
                return None;
            }

            let (_, actual_string) = parameter.split_once('=')?;
            let literal = actual_string.trim();
            let quote = literal.chars().next()?;
            if !matches!(quote, '\'' | '"') {
                return None;
            }
            let without_quotes = literal.strip_prefix(quote)?.strip_suffix(quote)?;
            shop_literal = Some((
                &parameter[..parameter.len() - actual_string.trim_start().len()],
                quote,
                &parameter[parameter.trim_end().len()..],
            ));

            if string_is_only_symbols(without_quotes)
                || Base::is_escaped(literal.len() - 1, literal)
                || without_quotes
                    .match_indices(quote)
                    .any(|(index, _)| !Base::is_escaped(index, without_quotes))
            {
                return None;
            }

            parameter = without_quotes;
        }

        if self.mode.is_write() {
            self.get_key(parameter).map(|t| {
                let prefix = if t.translation.starts_with(prefix) { "" } else { prefix };
                Cow::Owned(if let Some((assignment, quote, suffix)) = shop_literal {
                    let escaped = super::script::escape_quote(&t.translation, quote);
                    format!("{assignment}{quote}{escaped}{quote}{suffix}")
                } else {
                    format!("{prefix}{}", t.translation)
                })
            })
        } else {
            Some(Cow::Borrowed(parameter))
        }
    }

    /// Applies an already-processed parameter, produced by [`Base::process_parameter`].
    pub(super) fn process_param(&mut self, value: &mut Value<'_>, parsed: Cow<'_, str>) {
        if self.mode.is_write() {
            self.write_translated(value, parsed.into_owned());
        } else {
            self.found(parsed);
        }
    }

    pub(super) fn join_dialogue_lines(
        &mut self,
        list: &mut Value<'_>,
        dialogue_lines: &[String],
        dialogue_line_indices: &[usize],
    ) {
        let joined = dialogue_lines.join("\n");

        if self.mode.is_write() {
            let (translation, keep_blank_slots) = Self::dialogue_translation_with(&joined, dialogue_lines, |key| {
                self.process_parameter(Code::Dialogue, key).map(Cow::into_owned)
            });
            let Some(translation) = translation else {
                return;
            };
            let translation = super::text::canonical_newlines(&translation);
            let selected = dialogue_line_indices
                .iter()
                .zip(dialogue_lines)
                .filter(|(_, source)| !keep_blank_slots || !source.is_empty());
            let mut translated = translation.splitn(selected.clone().count(), '\n');

            for (&index, _) in selected {
                let Some(mut item) = list.at(index) else { continue };
                let Some(mut params) = item.member(self.labels.parameters) else {
                    continue;
                };
                let Some(mut slot) = params.at(0) else { continue };

                self.write_translated(&mut slot, translated.next().unwrap_or(" ").to_owned());
            }
        } else if let Some(parsed) = self.process_parameter(Code::Dialogue, &joined) {
            if is_whole(&parsed, &joined) {
                drop(parsed);
                self.found.push(joined);
            } else {
                self.found(parsed);
            }
        }
    }

    /// Processes the list of objects found in `Map`, `CommonEvents` and `Troops` files.
    ///
    /// # Parameters
    ///
    /// - `list` - the `list` array [`Value`] cursor.
    ///
    // Splitting this would rewrite working code, and the lint is about length only.
    #[allow(clippy::too_many_lines)]
    pub(super) fn process_list(&mut self, list: &mut Value<'_>) {
        let mut dialogue_lines = SmallVec::<[String; 4]>::new();
        let mut dialogue_line_indices = SmallVec::<[usize; 4]>::new();

        // Indexed rather than iterated, because `join_dialogue_lines` needs `list`
        // itself while we're partway through it.
        for item_idx in 0..list.len() {
            // A malformed command without a code is treated like an unknown one.
            let code = list
                .at(item_idx)
                .and_then(|mut item| item.member(self.labels.code)?.as_int())
                .and_then(|code| u32::try_from(code).ok())
                .map_or(Code::Bad, Code::from);

            // Outside XP, 101 only opens a message box. On MZ it also holds the speaker's name.
            let code = if code.is_dialogue_start() && !self.engine_type.is_xp() {
                if self.engine_type.is_mvmz() {
                    Code::Speaker
                } else {
                    Code::Bad
                }
            } else {
                code
            };

            if !dialogue_lines.is_empty() && (!code.is_any_dialogue() || code.is_dialogue_start()) {
                self.join_dialogue_lines(list, &dialogue_lines, &dialogue_line_indices);
                dialogue_lines.clear();
                dialogue_line_indices.clear();
            }

            if code.is_bad() || (code.is_choice() && !self.mode.is_write()) {
                continue;
            }

            let Some(mut item) = list.at(item_idx) else { continue };
            let Some(mut parameters) = item.member(self.labels.parameters) else {
                continue;
            };

            if parameters.len() == 0 {
                continue;
            }

            let value_index = if code.is_speaker() {
                4
            } else {
                usize::from(code.is_any_misc() || code.is_choice())
            };

            if code.is_choice_array() {
                let Some(mut choices) = parameters.at(value_index) else {
                    continue;
                };

                for choice_idx in 0..choices.len() {
                    let Some(mut choice) = choices.at(choice_idx) else {
                        continue;
                    };
                    let Some(text) = self.extract_string(&choice, true).map(Cow::into_owned) else {
                        continue;
                    };

                    if let Some(parsed) = self.process_parameter(code, &text) {
                        if !self.mode.is_write() && is_whole(&parsed, &text) {
                            drop(parsed);
                            self.found.push(text);
                        } else {
                            self.process_param(&mut choice, parsed);
                        }
                    }
                }
            } else {
                let Some(mut value) = parameters.at(value_index) else {
                    continue;
                };

                let Some(parameter_string) = self.extract_string(&value, false) else {
                    continue;
                };
                if !code.is_any_dialogue() && parameter_string.is_empty() {
                    continue;
                }
                let parameter_string = parameter_string.into_owned();

                if code.is_any_dialogue() {
                    dialogue_lines.push(parameter_string);

                    if self.mode.is_write() {
                        dialogue_line_indices.push(item_idx);
                    }
                } else if let Some(parsed) = self.process_parameter(code, &parameter_string) {
                    if !self.mode.is_write() && is_whole(&parsed, &parameter_string) {
                        drop(parsed);
                        self.found.push(parameter_string);
                    } else {
                        self.process_param(&mut value, parsed);
                    }
                }
            }
        }

        if !dialogue_lines.is_empty() {
            self.join_dialogue_lines(list, &dialogue_lines, &dialogue_line_indices);
        }
    }
}

/// Byte index just past an Advanced Text System dialogue prefix, or [`None`] if the line carries none.
///
/// The VX Ace Advanced Text System plugin prefixes dialogue with the tile the textbox should appear above (`\nbt`,
/// `\nblt`) or the actor speaking (`\et[n]`). None of it is translatable text, so it is stripped before the line reaches
/// the translation file and restored on write - except `\et[n]`, which stays in the source line and is restored only if
/// the translation dropped it.
fn ats_dialogue_prefix_len(string: &str) -> Option<usize> {
    if string.starts_with(r"\et[") {
        // The id is at least one byte, and the bracket closes by byte 9.
        let id_end = r"\et[".len() + 1;
        let close = string
            .as_bytes()
            .get(id_end..)?
            .iter()
            .take(10 - id_end)
            .position(|&b| b == b']')?;

        Some(id_end + close + 1)
    } else if string.starts_with(r"\nbt") {
        Some(r"\nbt".len())
    } else if string.starts_with(r"\nblt") {
        Some(r"\nblt".len())
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
