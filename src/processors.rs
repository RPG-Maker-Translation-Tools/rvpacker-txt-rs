//! Extract and rebuild a game's files on disk with [`Processor`].
//!
//! ```no_run
//! use rvpacker_txt_rs_lib::{EngineType, Mode, Processor};
//! use std::path::Path;
//!
//! let mut project = Processor::new(Mode::read());
//! let engine = EngineType::MVMZ;
//! let source = "Game/www/data";
//! let translations = "Game/translation";
//!
//! project.process(engine, source, translations, None)?;
//!
//! // After editing the .txt files, rebuild into a separate directory.
//! project.mode = Mode::Write;
//! project.process(engine, source, translations, Some(Path::new("Game/output")))?;
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```
//!
//! For a game update, use `Mode::Read { append: true, force: false }`.
//! Persist [`Processor::hashes`] between reads to skip unchanged files.
//! Run only one job per translation directory.
//!
//! See [`write_translation_file`] for saving editor changes, [`content_hash`] for
//! fingerprinting a single file and [`crate::core::Base`] for in-memory processing.

use crate::{
    ProcessedData, RPGMFileType,
    constants::RVPACKER_IGNORE_FILE,
    core::{
        Base, Rm2kTree, Rm2kTreeIndex, WOLF_DATABASES, WolfEncodings, WolfSource, filter_maps, filter_other,
        filter_rm2k_maps, find_ignoring_case, parse_ignore,
    },
    get_comment_prefix, get_line_break, get_line_separator,
    marshal_compat::parse_rpgm_file,
    types::{BaseFlags, DuplicateMode, EngineType, Error, FileFlags, HashMap, Mode},
};
use log::{debug, info, warn};
use rayon::prelude::*;
use rm2k::engine::{Engine, SaveOpt};
use std::{
    cell::Cell,
    fs::{DirEntry, OpenOptions, create_dir_all, read, read_dir, read_to_string, remove_file, rename},
    io::Write,
    mem::take,
    ops::{ControlFlow, Range},
    path::{Component, Path, PathBuf},
    str::FromStr,
    sync::atomic::{AtomicU64, Ordering},
};

/// Reads, writes and purges RPG Maker translation files, handling all system calls.
///
/// This is a plain struct with public fields: set the ones you need and call
/// [`Processor::process`]. [`Processor::mode`] decides which operation runs, so
/// the same struct covers all three.
///
/// Files are read, parsed and walked on rayon's global thread pool, with the
/// results recorded in file order, so the output is the same on any number of
/// threads. To limit the threads, call [`Processor::process`] inside
/// `rayon::ThreadPool::install`. Don't run two jobs on the same translation
/// directory at once: nothing guards against it.
///
/// # Example
///
/// ```no_run
/// use rvpacker_txt_rs_lib::{EngineType, FileFlags, Mode, Processor};
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let mut processor = Processor {
///         mode: Mode::Read { append: false, force: true },
///         file_flags: FileFlags::Map | FileFlags::other(),
///         ..Default::default()
///     };
///
///     processor.process(
///         EngineType::VXAce,
///         "C:/Game/Data",
///         "C:/Game/translation",
///         None,
///     )?;
///
///     // Writing back needs an output directory and the same options.
///     processor.mode = Mode::Write;
///     processor.process(
///         EngineType::VXAce,
///         "C:/Game/Data",
///         "C:/Game/translation",
///         Some("C:/Game/output".as_ref()),
///     )?;
///
///     Ok(())
/// }
/// ```
#[derive(Default)]
pub struct Processor {
    /// Which operation to perform. See [`Mode`].
    pub mode: Mode,

    /// Which RPG Maker files to process. See [`FileFlags`].
    pub file_flags: FileFlags,

    /// How to process the text. See [`BaseFlags`].
    ///
    /// Must match the flags used on read when writing or purging.
    pub flags: BaseFlags,

    /// What to do with duplicate lines. See [`DuplicateMode`].
    ///
    /// Must match the mode used on read when writing or purging.
    pub duplicate_mode: DuplicateMode,

    /// Overrides the game title in the system file.
    ///
    /// XP/VX/VX Ace games may only carry their title in `Game.ini`, which is not
    /// necessarily UTF-8. Decode it yourself - see
    /// [`get_ini_title`](crate::get_ini_title) - and set it here. On read it is
    /// recorded as the title's source text. On write it replaces the title in the
    /// system file, so set it to the translated title (an empty one leaves the
    /// file's title alone). RM2K differs: a write replaces it with its translation
    /// from `terms.txt`, since only the caller can put it into `RPG_RT.ini`. Set the source title again before the
    /// next read or purge with the same processor, or the translation is taken for it.
    pub game_title: String,

    /// Extraction hashes keyed by lowercased file stem, with internal keys for shared inputs (they start with a dot).
    ///
    /// Treat it as an opaque cache: persist and restore the whole map, and never read the keys as a list of files. It is
    /// emptied when the crate version or an extraction input changes, so the next read extracts every file again.
    ///
    /// With [`Mode::Read`] in append mode (without `force`), a file whose hash matches is skipped as unchanged. Set these
    /// from a previous read to enable that, and read them back afterwards to persist them.
    pub hashes: HashMap<String, u64>,

    /// Map ids to leave untouched. On append and purge the existing translation of these maps is carried over as it is;
    /// on a first read and on write they are skipped.
    pub skip_maps: Vec<u32>,

    /// Per-file entry ids to leave untouched, like [`Processor::skip_maps`]. For [`RPGMFileType::Map`] and
    /// [`RPGMFileType::Rm2kMap`] the ids are map ids.
    pub skip_events: Vec<(RPGMFileType, Vec<u32>)>,

    /// Whether to record event metadata - id, name and coordinates - before each
    /// event's text.
    ///
    /// With duplicates allowed, appending to a `maps.txt` that has this metadata keeps recording it even when this is
    /// off, since its translations are stored per event.
    pub map_events: bool,

    /// The codepage untagged source text is decoded in, UTF-8 if [`None`].
    ///
    /// XP/VX (pre-1.9 Ruby) and RM2K text carries no in-file encoding
    /// indicator. For XP/VX the default is almost always right: RGSS sets
    /// Ruby's `$KCODE` to `"UTF8"`, so the engine stores and reads its text as
    /// UTF-8. There can be exceptions, such as a game whose text was saved in a
    /// legacy codepage - then set this from a codepage the caller already knows.
    /// RM2K text is usually in a legacy codepage, so set it (e.g. from `RPG_RT.ini`). Text that isn't valid in it
    /// fails the run with [`Error::InvalidText`]; nothing is guessed.
    ///
    /// Independent of [`Processor::write_encoding`] - see that field's docs
    /// for why reusing one setting for both directions would be wrong.
    pub read_encoding: Option<&'static encoding_rs::Encoding>,

    /// Forces *encoding* of translated text written back to the source
    /// format, instead of always writing plain UTF-8.
    ///
    /// `None` (the default) always writes UTF-8, which is the only choice
    /// that cannot silently corrupt a translation written in a different
    /// script than the source game's own text. For XP and VX that is also what
    /// the engine expects: RGSS sets Ruby's `$KCODE` to `"UTF8"`, so it stores
    /// and reads its text as UTF-8. There can be exceptions, such as a game
    /// whose text is in a legacy codepage. RM2K/2003 has no such default and
    /// renders through the OS's legacy ANSI codepage. Override this only when
    /// the target game reads a legacy codepage and the translation stays within
    /// a script that codepage can represent - the player then also needs their
    /// system (or a locale emulator) set to that same codepage. See the "Text
    /// encoding" section of the crate documentation.
    pub write_encoding: Option<&'static encoding_rs::Encoding>,
}

impl Processor {
    /// Creates a [`Processor`] for `mode`, with every other option left at its default.
    ///
    /// # Example
    ///
    /// ```
    /// use rvpacker_txt_rs_lib::{Mode, Processor};
    ///
    /// let processor = Processor::new(Mode::Purge);
    /// ```
    #[must_use]
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            ..Default::default()
        }
    }

    /// Runs the operation selected by [`Processor::mode`].
    ///
    /// # Parameters
    ///
    /// - `engine_type` - engine the source files belong to.
    /// - `source_path` - directory holding the RPG Maker data files.
    /// - `translation_path` - directory holding (or to hold) the `.txt` files.
    /// - `output_path` - where to write rebuilt data files. Only used by
    ///   [`Mode::Write`]. `None` means `./output`.
    ///
    /// # Errors
    ///
    /// - [`Error::Io`] - if any I/O operation fails.
    /// - [`Error::JsonParse`] - if parsing any JSON fails.
    /// - [`Error::MarshalLoad`] - if loading any Marshal byte stream fails.
    /// - [`Error::InFile`] - wraps a parse error with the file's name. For a malformed translation file, it holds
    ///   [`Error::InvalidTranslation`] or [`Error::DuplicateSection`].
    /// - [`Error::InvalidText`]/[`Error::UnmappableText`] - if source text doesn't decode in [`Processor::read_encoding`],
    ///   or a translation doesn't encode in [`Processor::write_encoding`].
    /// - [`Error::UnsupportedWriteEncoding`] - if `write_encoding` can't be written, such as UTF-16.
    pub fn process(
        &mut self,
        engine_type: EngineType,
        source_path: impl AsRef<Path>,
        translation_path: impl AsRef<Path>,
        output_path: Option<&Path>,
    ) -> Result<(), Error> {
        let (source_path, translation_path) = (source_path.as_ref(), translation_path.as_ref());
        // Hashes are recorded as files load, before the run is known to succeed. A caller that persists them after a
        // failed run would make the next append skip files whose text never reached a translation.
        let hashes = self.mode.is_read().then(|| self.hashes.clone());
        let game_title = self.game_title.clone();
        let result = self.process_inner(engine_type, source_path, translation_path, output_path);

        if result.is_err() {
            if let Some(hashes) = hashes {
                self.hashes = hashes;
            }
            self.game_title = game_title;
        }

        result
    }

    /// A [`Base`] set up from this processor's options.
    fn new_base(&self, engine_type: EngineType) -> Result<Base, Error> {
        let mut base = Base::new(self.mode, engine_type);
        base.flags = self.flags;
        base.map_events = self.map_events;
        base.duplicate_mode = self.duplicate_mode;
        // A kind may be listed more than once, as by a caller passing one pair per command line flag.
        for (kind, ids) in &self.skip_events {
            base.skip_events.entry(*kind).or_default().extend(ids);
        }
        base.set_read_encoding(self.read_encoding);
        base.set_write_encoding(self.write_encoding)?;

        // The ignore file is only created by a purge.
        if !self.mode.is_purge() {
            base.flags.remove(BaseFlags::CreateIgnore);
        }

        Ok(base)
    }

    fn process_inner(
        &mut self,
        engine_type: EngineType,
        source_path: &Path,
        translation_path: &Path,
        output_path: Option<&Path>,
    ) -> Result<(), Error> {
        if self.file_flags.is_empty() {
            return Ok(());
        }

        let output_path = output_path.unwrap_or_else(|| Path::new(DEFAULT_OUTPUT_DIR));

        let mut base = self.new_base(engine_type)?;

        let mode = base.mode;
        let flags = base.flags;

        if !mode.is_write() {
            create_dir_all(translation_path).map_err(|err| Error::Io(translation_path.to_path_buf(), err))?;
        }

        let ignore_file_path = translation_path.join(RVPACKER_IGNORE_FILE);
        let ignore_hash = if flags.intersects(BaseFlags::CreateIgnore | BaseFlags::Ignore) {
            read_ignore_file(&mut base, &ignore_file_path)?
        } else {
            None
        };
        let ignore_state = IgnoreWriteState::new(&base, ignore_hash.is_some());

        if mode.is_read() {
            self.update_extraction_context(&base, engine_type, ignore_hash);
        }

        if matches!(engine_type, EngineType::RM2K | EngineType::Wolf) {
            if engine_type == EngineType::RM2K {
                self.process_rm2k(&mut base, source_path, translation_path, output_path, &ignore_state)?;
            } else {
                self.process_wolf(&mut base, source_path, translation_path, output_path, &ignore_state)?;
            }

            if flags.contains(BaseFlags::CreateIgnore) {
                ignore_state.finish(&base, &ignore_file_path)?;
            }

            return Ok(());
        }

        let data_output_path = output_path.join(if engine_type.is_mvmz() { "data" } else { "Data" });

        let run = Run {
            mode,
            extension: engine_type.extension(),
            source_path,
            translation_path,
            output_path,
            data_output_path,
            pre_msg: mode_pre_msg(mode),
            post_msg: mode_post_msg(mode),
            ignore_state: &ignore_state,
        };

        let entries = if !mode.is_purge() && self.file_flags.intersects(FileFlags::Map | FileFlags::other()) {
            dir_entries(source_path)?
        } else {
            Vec::new()
        };

        if self.file_flags.contains(FileFlags::Map) {
            self.process_maps(&mut base, &run, engine_type, &entries)?;
        }

        if self.file_flags.intersects(FileFlags::other()) {
            self.process_other(&mut base, &run, engine_type, &entries)?;
        }

        if self.file_flags.contains(FileFlags::System) {
            let filename = format!("System.{}", run.extension);
            let source_file = find_ignoring_case(run.source_path, &filename);
            let output_file = run
                .data_output_path
                .join(source_file.file_name().unwrap_or_else(|| filename.as_ref()));
            base.set_game_title(&self.game_title);

            self.process_single(
                &mut base,
                &run,
                "system.txt",
                source_file,
                &output_file,
                &filename,
                Base::process_system,
            )?;
        }

        if self.file_flags.contains(FileFlags::Scripts) {
            self.process_scripts_or_plugins(&mut base, &run, engine_type, source_path)?;
        }

        if flags.contains(BaseFlags::CreateIgnore) {
            ignore_state.finish(&base, &ignore_file_path)?;
        }

        Ok(())
    }

    fn process_scripts_or_plugins(
        &mut self,
        base: &mut Base,
        run: &Run<'_>,
        engine_type: EngineType,
        source_path: &Path,
    ) -> Result<(), Error> {
        if engine_type.is_mvmz() {
            // `plugins.js` sits in `js`, next to the data directory. Derive the parent lexically when `source_path`
            // ends in a normal component so reading rewritten plugins does not require an empty `data` directory.
            let fallback;
            let game_dir = if let Some(Component::Normal(_)) = source_path.components().next_back() {
                match source_path.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => parent,
                    _ => Path::new("."),
                }
            } else {
                fallback = source_path.join("..");
                &fallback
            };
            let js_dir = find_ignoring_case(game_dir, "js");
            let plugins_path = find_ignoring_case(&js_dir, "plugins.js");
            let js_output_path = run
                .output_path
                .join(js_dir.file_name().unwrap_or_else(|| "js".as_ref()));
            let plugins_output_path =
                js_output_path.join(plugins_path.file_name().unwrap_or_else(|| "plugins.js".as_ref()));

            self.process_single(
                base,
                run,
                "plugins.txt",
                plugins_path,
                &plugins_output_path,
                "plugins.js",
                Base::process_plugins,
            )
        } else {
            let filename = format!("Scripts.{}", run.extension);
            let source_file = find_ignoring_case(run.source_path, &filename);
            let output_file = run
                .data_output_path
                .join(source_file.file_name().unwrap_or_else(|| filename.as_ref()));

            self.process_single(
                base,
                run,
                "scripts.txt",
                source_file,
                &output_file,
                &filename,
                Base::process_scripts,
            )
        }
    }

    fn update_extraction_context(&mut self, base: &Base, engine_type: EngineType, ignore_hash: Option<u64>) {
        let mut skip_maps = self.skip_maps.clone();
        skip_maps.sort_unstable();
        skip_maps.dedup();

        let mut skip_events: Vec<(u8, u32)> = self
            .skip_events
            .iter()
            .flat_map(|(kind, ids)| ids.iter().map(move |&id| (*kind as u8, id)))
            .collect();
        skip_events.sort_unstable();
        skip_events.dedup();

        let context = format!(
            "{:?}",
            (
                // An upgrade may extract more text from unchanged files.
                env!("CARGO_PKG_VERSION"),
                engine_type,
                base.flags.bits(),
                self.read_encoding.map(encoding_rs::Encoding::name),
                self.map_events,
                &skip_maps,
                &skip_events,
                &self.game_title,
                get_comment_prefix(),
                get_line_separator(),
                get_line_break(),
                ignore_hash,
            )
        );
        let hash = content_hash(self.duplicate_mode, context.as_bytes());
        // Names stay under 16 bytes: RPGMTranslate keeps them in records of that size, and drops longer ones
        if self.hashes.get(".context") != Some(&hash) {
            self.hashes.clear();
            self.hashes.insert(".context".to_owned(), hash);
        }
    }

    /// Reads, walks and records every map, then writes the maps or `maps.txt`.
    fn process_maps(
        &mut self,
        base: &mut Base,
        run: &Run<'_>,
        engine_type: EngineType,
        entries: &[DirEntry],
    ) -> Result<(), Error> {
        let mode = run.mode;
        let translation_file_path = run.translation_path.join("maps.txt");

        if skip_translation_file(mode, &translation_file_path) {
            return Ok(());
        }

        if mode.is_purge() {
            let translation = load_translation(mode, &translation_file_path)?;
            base.skip_maps = self.skip_maps.iter().copied().collect();
            base.begin_maps(&[], translation.as_deref())
                .map_err(|e| e.in_translation("maps.txt"))?;
            return self.end_map_run(
                base,
                (mode, false),
                &[],
                &translation_file_path,
                run.ignore_state,
                Base::finish_maps,
            );
        }

        let mapinfos_path = find_ignoring_case(run.source_path, &format!("MapInfos.{}", run.extension));
        let mapinfos = read(&mapinfos_path).map_err(|e| Error::Io(mapinfos_path, e))?;
        let maps = map_paths(filter_maps(entries.iter(), run.extension))?;
        let Some((mode, same_count)) = self.begin_map_run(mode, &mapinfos, &maps)? else {
            return Ok(());
        };

        let translation = load_translation(mode, &translation_file_path)?;

        base.skip_maps = self.skip_maps.iter().copied().collect();

        base.begin_maps(&mapinfos, translation.as_deref()).map_err(|e| {
            e.in_translation("maps.txt")
                .in_file(&format!("MapInfos.{}", run.extension))
        })?;

        let data_output_path = &run.data_output_path;
        let all_skipped = self.run_map_chunks(
            base,
            mode,
            &maps,
            Base::map_needs_parse,
            |base, filename, content| {
                let mut map_data = parse_rpgm_file(content, engine_type)?;
                let walk = base.walk_map(Base::parse_map_id(filename), &mut map_data);
                Ok(Some((map_data, walk)))
            },
            Base::process_parsed_map,
            |filename, map_data| {
                if !mode.is_write() {
                    return Ok(());
                }

                let output_path = data_output_path.join(filename);
                write_data_file(&output_path, map_data.into_bytes())
            },
        )?;

        self.end_map_run(
            base,
            (mode, same_count && all_skipped),
            &maps,
            &translation_file_path,
            run.ignore_state,
            Base::finish_maps,
        )
    }

    /// Runs the parallel load/walk -> sequential record -> parallel write/drop pipeline shared by MV/VX/Ace and RM2K
    /// maps. Returns whether every map was skipped.
    #[allow(clippy::too_many_arguments)]
    fn run_map_chunks<P: Send, O: Send>(
        &mut self,
        base: &mut Base,
        mode: Mode,
        maps: &[PathBuf],
        needs_work: impl Fn(&Base, u32) -> bool,
        prepare: impl Fn(&Base, &str, &[u8]) -> Result<Option<P>, Error> + Sync,
        mut process: impl FnMut(&mut Base, u32, &[u8], Option<P>) -> Result<Option<O>, Error>,
        write_one: impl Fn(String, O) -> Result<(), Error> + Sync,
    ) -> Result<bool, Error> {
        // Decided up front for every map, from the state before any of them is processed.
        let needs_work: Vec<bool> = maps
            .iter()
            .map(|path| {
                let filename = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                needs_work(base, Base::parse_map_id(filename))
            })
            .collect();

        // The loaders compare against the hashes from before this run, while the sequential stage records
        // the new ones.
        let old_hashes = if mode.is_append_default() {
            self.hashes.clone()
        } else {
            HashMap::default()
        };
        let duplicate_mode = self.duplicate_mode;
        let pre_msg = mode_pre_msg(mode);
        let post_msg = mode_post_msg(mode);

        let load_chunk = |base: &Base, range: Range<usize>| -> Result<Vec<Loaded<P>>, Error> {
            load_map_chunk(
                maps,
                &needs_work,
                range,
                duplicate_mode,
                mode,
                &old_hashes,
                |filename, content| prepare(base, filename, content),
            )
        };

        // Serializing/writing patched maps and dropping big parsed documents run in parallel.
        let finish_chunk = |done: Vec<(String, O)>| -> Result<(), Error> {
            done.into_par_iter()
                .try_for_each(|(filename, out)| write_one(filename, out))
        };

        // Recording what the walks found stays sequential and in map order, which keeps the output identical.
        let mut all_skipped = true;
        run_chunked(
            base,
            maps.len(),
            load_chunk,
            |base, map| {
                let filename = map.filename;
                let id = Base::parse_map_id(&filename);

                debug!("{filename}: {pre_msg}");

                // Still processed when skipped, so the existing translation is carried into the maps file.
                let skipped = if mode.is_read() && map.skipped_unused {
                    true
                } else {
                    record_hash(&mut self.hashes, mode, &filename, map.hash).is_break()
                };
                all_skipped &= skipped;

                if skipped {
                    base.skip_maps.insert(id);
                }

                let output = process(base, id, &map.content, map.prepared).map_err(|e| e.in_file(&filename))?;

                if skipped {
                    info!("{filename}: Skipped.");
                } else {
                    info!("{filename}: {post_msg}");
                }

                Ok(output.map(|out| (filename, out)))
            },
            finish_chunk,
        )?;

        Ok(all_skipped)
    }

    /// The start of a run over a map set: how the maps are read given what the hashes say changed, and whether their
    /// count is the same as on the last read. [`None`] when no map changed, so nothing needs reading.
    /// `catalog` is the file listing the maps (`MapInfos`, `RPG_RT.lmt`).
    fn begin_map_run(&mut self, mode: Mode, catalog: &[u8], maps: &[PathBuf]) -> Result<Option<(Mode, bool)>, Error> {
        let mode = map_cache_mode(&mut self.hashes, self.duplicate_mode, mode, catalog);
        let same_count = record_map_count(&mut self.hashes, mode, maps.len());

        Ok(
            shared_map_cache_mode(&mut self.hashes, self.duplicate_mode, mode, maps, same_count)?
                .map(|mode| (mode, same_count)),
        )
    }

    /// The end of a run over a map set: unless writing, or an append that found every map unchanged (`unchanged`),
    /// saves the translation file `finish` builds.
    fn end_map_run(
        &mut self,
        base: &mut Base,
        (mode, unchanged): (Mode, bool),
        maps: &[PathBuf],
        translation_file_path: &Path,
        ignore_state: &IgnoreWriteState,
        finish: impl FnOnce(&mut Base) -> ProcessedData,
    ) -> Result<(), Error> {
        if mode.is_write() || mode.is_append_default() && unchanged {
            return Ok(());
        }

        if mode.is_read() && !self.duplicate_mode.is_remove() {
            prune_removed_map_hashes(&mut self.hashes, maps);
        }

        let ProcessedData::TranslationData(contents) = finish(base) else {
            unreachable!("a map run finishes with translation data")
        };

        save_translation(base, translation_file_path, contents, ignore_state)
    }

    /// Processes the one-file-per-entity data files (`Actors`, `Items`, ...) selected by the file flags.
    fn process_other(
        &mut self,
        base: &mut Base,
        run: &Run<'_>,
        engine_type: EngineType,
        entries: &[DirEntry],
    ) -> Result<(), Error> {
        let mode = run.mode;

        if mode.is_purge() {
            for (flag, file_type) in [
                (FileFlags::Actors, RPGMFileType::Actors),
                (FileFlags::Armors, RPGMFileType::Armors),
                (FileFlags::Classes, RPGMFileType::Classes),
                (FileFlags::CommonEvents, RPGMFileType::Events),
                (FileFlags::Enemies, RPGMFileType::Enemies),
                (FileFlags::Items, RPGMFileType::Items),
                (FileFlags::Skills, RPGMFileType::Skills),
                (FileFlags::States, RPGMFileType::States),
                (FileFlags::Troops, RPGMFileType::Troops),
                (FileFlags::Weapons, RPGMFileType::Weapons),
            ] {
                if !self.file_flags.contains(flag) {
                    continue;
                }
                let txt_name = file_type.txt_filename();
                let translation_file_path = run.translation_path.join(txt_name);
                if skip_translation_file(mode, &translation_file_path) {
                    continue;
                }
                let translation = load_translation(mode, &translation_file_path)?;
                let data = base
                    .purge_translation(file_type, translation.as_deref().unwrap_or_default())
                    .map_err(|e| e.in_translation(txt_name))?;
                save_translation(base, &translation_file_path, data, run.ignore_state)?;
                info!("{txt_name}: {}", run.post_msg);
            }
            return Ok(());
        }

        let mut jobs = Vec::new();

        for entry in filter_other(entries.iter(), run.extension) {
            let path = entry.path();
            let filename = path.file_name().and_then(|p| p.to_str()).unwrap();

            let file_flag = FileFlags::from_str(filename).unwrap();

            if !self.file_flags.contains(file_flag) {
                continue;
            }

            debug!("{filename}: {}", run.pre_msg);

            let translation_file_path = run
                .translation_path
                .join(Path::new(&filename.to_ascii_lowercase()).with_extension("txt"));

            if skip_translation_file(mode, &translation_file_path) {
                continue;
            }

            jobs.push((path, translation_file_path));
        }

        // A handful of files, so all of them load at once, in parallel; processing stays sequential.
        let loaded = {
            let hashes = &self.hashes;
            let duplicate_mode = self.duplicate_mode;

            jobs.into_par_iter()
                .map(|(path, translation_file_path)| {
                    let file = Loaded::load(&path, duplicate_mode, mode, hashes, |_, content| {
                        parse_rpgm_file(content, engine_type).map(Some)
                    })?;
                    let translation = if file.prepared.is_some() {
                        load_translation(mode, &translation_file_path)?
                    } else {
                        None
                    };
                    Ok((file, translation, translation_file_path))
                })
                .collect::<Result<Vec<_>, Error>>()?
        };

        for (file, translation, translation_file_path) in loaded {
            let filename = file.filename;

            if record_hash(&mut self.hashes, mode, &filename, file.hash).is_break() {
                continue;
            }

            let data = base
                .process_parsed_other(&filename, &file.content, file.prepared, translation.as_deref())
                .map_err(|e| {
                    let name = translation_file_path.file_name().unwrap_or_default().to_string_lossy();
                    e.in_translation(&name).in_file(&filename)
                })?;

            run.emit(
                base,
                data,
                &run.data_output_path.join(&filename),
                &translation_file_path,
            )?;

            info!("{filename}: {}", run.post_msg);
        }

        Ok(())
    }

    /// Processes one file that has a translation file of its own: `System`, `Scripts` or `plugins.js`.
    ///
    /// `hash_name` is both the name the file's hash is kept under and the name in logs and errors.
    #[allow(clippy::too_many_arguments)]
    fn process_single(
        &mut self,
        base: &mut Base,
        run: &Run<'_>,
        translation_name: &str,
        source_file_path: PathBuf,
        output_file_path: &Path,
        hash_name: &str,
        process: impl FnOnce(&mut Base, &[u8], Option<&str>) -> Result<Option<ProcessedData>, Error>,
    ) -> Result<(), Error> {
        let mode = run.mode;
        let translation_file_path = run.translation_path.join(translation_name);

        if skip_translation_file(mode, &translation_file_path) {
            return Ok(());
        }

        debug!("{translation_name}: {}", run.pre_msg);

        let content = if mode.is_purge() {
            Vec::new()
        } else {
            let content = read(&source_file_path).map_err(|e| Error::Io(source_file_path, e))?;

            if hash_content(&mut self.hashes, self.duplicate_mode, mode, &content, hash_name).is_break() {
                return Ok(());
            }

            content
        };

        let translation = load_translation(mode, &translation_file_path)?;

        let data = process(base, &content, translation.as_deref())
            .map_err(|e| e.in_translation(translation_name).in_file(hash_name))?;

        run.emit(base, data, output_file_path, &translation_file_path)?;

        info!("{hash_name}: {}", run.post_msg);

        Ok(())
    }

    /// Runs the operation selected by [`Processor::mode`] against a Wolf RPG Editor game, whose `source_path` is
    /// its unpacked `Data` directory. Changed files are written under `output_path/Data`.
    fn process_wolf(
        &mut self,
        base: &mut Base,
        source_path: &Path,
        translation_path: &Path,
        output_path: &Path,
        ignore_state: &IgnoreWriteState,
    ) -> Result<(), Error> {
        let mode = base.mode;
        let encodings = WolfEncodings {
            read: self.read_encoding,
            write: self.write_encoding,
        };
        let output_path = output_path.join("Data");
        let basic_path = find_ignoring_case(source_path, "BasicData");
        base.skip_maps = self.skip_maps.iter().copied().collect();

        // The file's path relative to the data directory, if the game has it
        let basic_file = |name: &str| -> Result<Option<WolfSource>, Error> {
            let path = find_ignoring_case(&basic_path, name);

            if !path.is_file() {
                return Ok(None);
            }

            let content = read(&path).map_err(|e| Error::Io(path.clone(), e))?;
            let relative = path.strip_prefix(source_path).unwrap_or(&path);
            Ok(Some((relative.to_string_lossy().replace('\\', "/"), content)))
        };

        for (flag, file_type) in [
            (FileFlags::Map, RPGMFileType::WolfMap),
            (FileFlags::CommonEvents, RPGMFileType::WolfCommonEvents),
            (FileFlags::Database, RPGMFileType::WolfDatabase),
            (FileFlags::System, RPGMFileType::WolfSystem),
        ] {
            let name = file_type.txt_filename();
            let translation_file_path = translation_path.join(name);

            if !self.file_flags.contains(flag) || skip_translation_file(mode, &translation_file_path) {
                continue;
            }

            let sources = if mode.is_purge() {
                Vec::new()
            } else {
                match file_type {
                    RPGMFileType::WolfMap => {
                        let mut maps = Vec::new();
                        // `MapData` is only where the editor puts them by default
                        collect_wolf_maps(source_path, source_path, &mut maps)?;
                        // Directory order differs between systems, and a map the game doesn't number goes by its place
                        maps.sort_unstable_by(|a, b| a.0.cmp(&b.0));

                        // The system database numbers the maps, so it goes along
                        if !maps.is_empty()
                            && let Some(dat) = basic_file("SysDatabase.dat")?
                            && let Some(project) = basic_file("SysDatabase.project")?
                        {
                            maps.push(dat);
                            maps.push(project);
                        }

                        maps
                    }
                    RPGMFileType::WolfCommonEvents => basic_file("CommonEvent.dat")?.into_iter().collect(),
                    RPGMFileType::WolfDatabase => {
                        let mut databases = Vec::with_capacity(WOLF_DATABASES.len() * 2);

                        for database in WOLF_DATABASES {
                            if let Some(dat) = basic_file(&format!("{database}.dat"))?
                                && let Some(project) = basic_file(&format!("{database}.project"))?
                            {
                                databases.push(dat);
                                databases.push(project);
                            }
                        }

                        databases
                    }
                    _ => basic_file("Game.dat")?.into_iter().collect(),
                }
            };

            if !mode.is_purge() && sources.is_empty() {
                warn!("{name}: The game has no files for it. Skipping.");
                continue;
            }

            if mode.is_read() {
                let mut hashes = Vec::with_capacity(sources.len() * 16);

                for (path, content) in &sources {
                    hashes.extend(content_hash(self.duplicate_mode, path.as_bytes()).to_le_bytes());
                    hashes.extend(content_hash(self.duplicate_mode, content).to_le_bytes());
                }

                if hash_content(&mut self.hashes, self.duplicate_mode, mode, &hashes, name).is_break() {
                    continue;
                }
            }

            let translation = load_translation(mode, &translation_file_path)?;
            let (data, written) = base
                .process_wolf_files(file_type, &sources, translation.as_deref(), encodings)
                .map_err(|e| e.in_translation(name))?;

            for (index, content) in written {
                write_data_file(&output_path.join(&sources[index].0), content)?;
            }

            if let Some(data) = data {
                save_translation(base, &translation_file_path, data, ignore_state)?;
            }

            info!("{name}: {}", mode_post_msg(mode));
        }

        Ok(())
    }

    /// Runs the operation selected by [`Processor::mode`] against an RPG Maker
    /// 2000/2003 project.
    ///
    /// Rm2k's layout doesn't fit the rest of [`Processor::process`]: every file
    /// (`RPG_RT.ldb`, `RPG_RT.lmt`, `MapNNNN.lmu`) lives at the project root
    /// rather than in a `Data` subdirectory, there's no `Scripts`/`Plugins`
    /// equivalent, and the entire "other" file set is one `RPG_RT.ldb`
    /// producing several txt files instead of several source files each
    /// producing one. [`Processor::process`] dispatches here in a single
    /// branch instead of threading `engine_type == EngineType::RM2K` through
    /// the MV/VX flow below.
    ///
    /// # Errors
    ///
    /// As [`Processor::process`], plus [`Error::Rm2kLoad`] if loading any
    /// `.ldb`/`.lmt`/`.lmu` fails.
    fn process_rm2k(
        &mut self,
        base: &mut Base,
        source_path: &Path,
        translation_path: &Path,
        output_path: &Path,
        ignore_state: &IgnoreWriteState,
    ) -> Result<(), Error> {
        let mode = base.mode;

        if mode.is_purge() {
            base.skip_maps = self.skip_maps.iter().copied().collect();

            for (flag, file_type) in [
                (FileFlags::Map, RPGMFileType::Rm2kMap),
                (FileFlags::Actors, RPGMFileType::Rm2kActors),
                (FileFlags::Skills, RPGMFileType::Rm2kSkills),
                (FileFlags::Items, RPGMFileType::Rm2kItems),
                (FileFlags::Enemies, RPGMFileType::Rm2kEnemies),
                (FileFlags::Troops, RPGMFileType::Rm2kTroops),
                (FileFlags::Classes, RPGMFileType::Rm2kClasses),
                (FileFlags::CommonEvents, RPGMFileType::Rm2kCommonEvents),
                (FileFlags::States, RPGMFileType::Rm2kStates),
                (FileFlags::Database, RPGMFileType::Rm2kTerms),
                (FileFlags::Database, RPGMFileType::Rm2kBattleCommands),
            ] {
                let txt_name = file_type.txt_filename();
                let translation_file_path = translation_path.join(txt_name);
                if self.file_flags.contains(flag) && !skip_translation_file(mode, &translation_file_path) {
                    let translation = load_translation(mode, &translation_file_path)?;
                    let data = base
                        .purge_translation(file_type, translation.as_deref().unwrap_or_default())
                        .map_err(|e| e.in_translation(txt_name))?;
                    save_translation(base, &translation_file_path, data, ignore_state)?;
                    info!("{txt_name}: {}", mode_post_msg(mode));
                }
            }

            return Ok(());
        }

        // Read unconditionally: even a map-only run needs the database's
        // `system.ldb_id` to know whether to write 2000 or 2003 fields.
        let ldb_path = find_ignoring_case(source_path, "RPG_RT.ldb");
        let ldb_name = ldb_path.file_name().unwrap_or_default().to_owned();
        let ldb_content = read(&ldb_path).map_err(|e| Error::Io(ldb_path, e))?;
        let strict_ldb = mode.is_write() && self.file_flags.intersects(RM2K_DATABASE_FLAGS);
        let mut database = crate::core::load_lcf(&ldb_content, strict_ldb, rm2k::file::load_database_with)
            .map_err(|e| Error::from(e).in_file("RPG_RT.ldb"))?;
        let engine = Engine::from_ldb_id(database.value.system.ldb_id);
        base.set_rm2k_engine(engine);
        base.set_game_title(&self.game_title);

        if self.file_flags.contains(FileFlags::Map) {
            self.process_rm2k_maps(base, source_path, translation_path, output_path, ignore_state)?;
        }

        self.process_rm2k_database(
            base,
            &mut database,
            &ldb_content,
            engine,
            translation_path,
            &output_path.join(&ldb_name),
            ignore_state,
        )
    }

    /// [`Processor::process_maps`] for the `MapNNNN.lmu` files of an RM2K project.
    fn process_rm2k_maps(
        &mut self,
        base: &mut Base,
        source_path: &Path,
        translation_path: &Path,
        output_path: &Path,
        ignore_state: &IgnoreWriteState,
    ) -> Result<(), Error> {
        let translation_file_path = translation_path.join("maps.txt");

        if skip_translation_file(base.mode, &translation_file_path) {
            return Ok(());
        }

        let entries = dir_entries(source_path)?;
        let lmt_path = find_ignoring_case(source_path, "RPG_RT.lmt");
        let lmt_content = read(&lmt_path).map_err(|e| Error::Io(lmt_path, e))?;
        let maps = map_paths(filter_rm2k_maps(entries.iter()))?;
        let Some((mode, same_count)) = self.begin_map_run(base.mode, &lmt_content, &maps)? else {
            return Ok(());
        };

        let tree = crate::core::load_lcf(&lmt_content, false, rm2k::file::load_tree_map_with)
            .map_err(|e| Error::from(e).in_file("RPG_RT.lmt"))?;

        let translation = load_translation(mode, &translation_file_path)?;

        base.skip_maps = self.skip_maps.iter().copied().collect();
        base.begin_rm2k_maps(translation.as_deref())
            .map_err(|e| e.in_translation("maps.txt"))?;

        let tree_index = Rm2kTreeIndex::indexed(&tree.value);
        let tree_index = Rm2kTree::new(&tree.value, &tree_index);

        let all_skipped = self.run_map_chunks(
            base,
            mode,
            &maps,
            |base, id| base.rm2k_map_needs_walk(id, &tree_index),
            |base, filename, content| base.walk_rm2k_map(Base::parse_map_id(filename), content).map(Some),
            |base, id, content, prepared| base.process_parsed_rm2k_map(id, content, &tree_index, prepared),
            |filename, bytes| {
                let out_path = output_path.join(filename);
                write_data_file(&out_path, bytes)
            },
        )?;

        self.end_map_run(
            base,
            (mode, same_count && all_skipped),
            &maps,
            &translation_file_path,
            ignore_state,
            Base::finish_rm2k_maps,
        )
    }

    /// Processes the sections of `RPG_RT.ldb` that the file flags select, each with a translation file of its own, and
    /// on write saves the patched database to `output_file_path`.
    #[allow(clippy::too_many_arguments)]
    fn process_rm2k_database(
        &mut self,
        base: &mut Base,
        database: &mut rm2k::file::Loaded<'_, rm2k::rpg::Database<'_>>,
        ldb_content: &[u8],
        engine: Engine,
        translation_path: &Path,
        output_file_path: &Path,
        ignore_state: &IgnoreWriteState,
    ) -> Result<(), Error> {
        let mode = base.mode;

        if self.file_flags.intersects(RM2K_DATABASE_FLAGS) {
            let mut database_hash = None;
            let mut written = false;
            // Every section shares this shape: load its own txt (translations
            // aren't bundled - `RPG_RT.ldb` holds every entity kind, so each
            // kind gets treated as if it were its own file, same as MV/VX's
            // `Actors.*`/`Skills.*`/...), mutate the shared `database` in
            // place, and - on read/purge - write the section's own txt back.
            macro_rules! db_section {
                ($($field:ident).+, $method:ident, $stem:literal, $flag:expr) => {{
                    let translation_file_path = translation_path.join(concat!($stem, ".txt"));

                    if self.file_flags.contains($flag)
                        && !skip_translation_file(mode, &translation_file_path)
                        && (!mode.is_read()
                            || !record_hash(
                                &mut self.hashes,
                                mode,
                                $stem,
                                *database_hash.get_or_insert_with(|| content_hash(self.duplicate_mode, ldb_content)),
                            )
                            .is_break())
                    {
                        let translation = load_translation(mode, &translation_file_path)?;
                        let data = base
                            .$method(&mut database.value.$($field).+, translation.as_deref())
                            .map_err(|e| {
                                // Only source text fails to decode or unmapped text fails to encode for the database.
                                let file = if matches!(e, Error::InvalidText { .. } | Error::UnmappableText { .. }) {
                                    "RPG_RT.ldb"
                                } else {
                                    concat!($stem, ".txt")
                                };
                                e.in_translation(concat!($stem, ".txt")).in_file(file)
                            })?;
                        written |= base.write_hits > 0;

                        if let Some(data) = data {
                            save_translation(base, &translation_file_path, data, ignore_state)?;
                        }

                        info!(concat!($stem, ".txt: {}"), mode_post_msg(mode));
                    }
                }};
            }

            db_section!(actors, process_rm2k_actors, "actors", FileFlags::Actors);
            db_section!(skills, process_rm2k_skills, "skills", FileFlags::Skills);
            db_section!(items, process_rm2k_items, "items", FileFlags::Items);
            db_section!(enemies, process_rm2k_enemies, "enemies", FileFlags::Enemies);
            db_section!(troops, process_rm2k_troops, "troops", FileFlags::Troops);
            db_section!(classes, process_rm2k_classes, "classes", FileFlags::Classes);
            db_section!(
                commonevents,
                process_rm2k_commonevents,
                "commonevents",
                FileFlags::CommonEvents
            );
            db_section!(states, process_rm2k_states, "states", FileFlags::States);
            db_section!(terms, process_rm2k_terms, "terms", FileFlags::Database);
            if engine.is_2k3() && !database.value.battlecommands.commands.is_empty() {
                db_section!(
                    battlecommands.commands,
                    process_rm2k_battle_commands,
                    "battlecommands",
                    FileFlags::Database
                );
            }

            // `RPG_RT.ldb` has no title field; hand the translated title back for the caller's `RPG_RT.ini`.
            if mode.is_write() {
                if self.file_flags.contains(FileFlags::Database) {
                    base.game_title().clone_into(&mut self.game_title);
                }
                if written {
                    let opt = SaveOpt { preserve_header: true };
                    let bytes = rm2k::file::to_vec(|out| {
                        rm2k::file::save_database(&database.value, out, engine, opt, database.header)
                    });

                    write_data_file(output_file_path, bytes)?;
                }
            }
        }

        Ok(())
    }
}

/// Every `.mps` under `directory`, with its path relative to `root`.
fn collect_wolf_maps(directory: &Path, root: &Path, maps: &mut Vec<WolfSource>) -> Result<(), Error> {
    if !directory.is_dir() {
        return Ok(());
    }

    for entry in dir_entries(directory)? {
        let path = entry.path();

        if entry.file_type().map_err(|e| Error::Io(path.clone(), e))?.is_dir() {
            collect_wolf_maps(&path, root, maps)?;
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mps"))
        {
            let content = read(&path).map_err(|e| Error::Io(path.clone(), e))?;
            let relative = path.strip_prefix(root).unwrap_or(&path);
            maps.push((relative.to_string_lossy().replace('\\', "/"), content));
        }
    }

    Ok(())
}

/// Every entry of `directory`. One that can't be read fails the run, rather than being left out of it silently.
fn dir_entries(directory: &Path) -> Result<Vec<DirEntry>, Error> {
    read_dir(directory)
        .and_then(Iterator::collect)
        .map_err(|e| Error::Io(directory.to_path_buf(), e))
}

fn map_paths<'a>(entries: impl Iterator<Item = &'a DirEntry>) -> Result<Vec<PathBuf>, Error> {
    let mut previous = None;
    entries
        .map(|entry| {
            let id = Base::parse_map_id(entry.file_name().to_str().unwrap_or_default());
            if previous.replace(id) == Some(id) {
                return Err(Error::DuplicateMap(id));
            }
            Ok(entry.path())
        })
        .collect()
}

/// The key a file's hash is kept under: its stem, lowercased.
fn hash_key(filename: &str) -> String {
    filename[..filename.find('.').unwrap_or(filename.len())].to_ascii_lowercase()
}

/// Hashes a file's content, seeded by the duplicate mode.
///
/// Always rapidhash, never the map hasher: the sums are persisted, so they must not depend on the CPU (gxhash differs
/// between x86 and Arm) or on the `gxhash` feature.
#[must_use]
pub const fn content_hash(duplicate_mode: DuplicateMode, content: &[u8]) -> u64 {
    rapidhash::v3::rapidhash_v3_seeded(content, &rapidhash::v3::RapidSecrets::seed(duplicate_mode as u64))
}

/// Records `hash` for `filename`, signaling whether the caller should skip the file because it's unchanged since
/// the last read (only in append-without-force mode).
fn record_hash(hashes: &mut HashMap<String, u64>, mode: Mode, filename: &str, hash: u64) -> ControlFlow<()> {
    if !mode.is_read() {
        return ControlFlow::Continue(());
    }
    let unchanged = hashes.insert(hash_key(filename), hash) == Some(hash);

    if unchanged && mode.is_append_default() {
        info!(
            "{filename} hasn't changed since the last read. Skipping it. Set `force` on the read mode, if you want to \
             forcefully append data."
        );

        return ControlFlow::Break(());
    }

    ControlFlow::Continue(())
}

fn map_cache_mode(
    hashes: &mut HashMap<String, u64>,
    duplicate_mode: DuplicateMode,
    mode: Mode,
    catalog: &[u8],
) -> Mode {
    if mode.is_read() {
        let hash = content_hash(duplicate_mode, catalog);
        let catalog_changed = hashes.insert(".map-catalog".to_owned(), hash) != Some(hash);
        if mode.is_append() && catalog_changed {
            return Mode::Read {
                append: true,
                force: true,
            };
        }
    }

    mode
}

#[allow(clippy::too_many_arguments)]
fn load_map_chunk<P: Send>(
    maps: &[PathBuf],
    needs_work: &[bool],
    range: Range<usize>,
    duplicate_mode: DuplicateMode,
    mode: Mode,
    old_hashes: &HashMap<String, u64>,
    prepare: impl Fn(&str, &[u8]) -> Result<Option<P>, Error> + Sync,
) -> Result<Vec<Loaded<P>>, Error> {
    maps[range.clone()]
        .par_iter()
        .zip(&needs_work[range])
        .map(|(path, &needs)| {
            if !needs && (duplicate_mode.is_allow() || !mode.is_read()) {
                return Ok(Loaded::skipped(path));
            }

            let step = |filename: &str, content: &[u8]| {
                if !needs {
                    return Ok(None);
                }
                prepare(filename, content)
            };

            Loaded::load(path, duplicate_mode, mode, old_hashes, step)
        })
        .collect()
}

fn record_map_count(hashes: &mut HashMap<String, u64>, mode: Mode, count: usize) -> bool {
    if !mode.is_read() {
        return false;
    }

    let count = count as u64;
    hashes.insert(".map-count".to_owned(), count) == Some(count)
}

/// With shared lines the map set is one cache unit: an unchanged map can still use a line removed from a changed one.
/// On an append read, hashes the maps in parallel without keeping their bytes, stopping on the first changed map so
/// unchanged maps don't keep getting hashed twice. Returns [`None`] when no map changed, and so nothing needs reading.
fn shared_map_cache_mode(
    hashes: &mut HashMap<String, u64>,
    duplicate_mode: DuplicateMode,
    mode: Mode,
    maps: &[PathBuf],
    same_count: bool,
) -> Result<Option<Mode>, Error> {
    if !mode.is_read() || !duplicate_mode.is_remove() {
        return Ok(Some(mode));
    }

    if mode.is_append_default() && same_count {
        enum Check {
            Changed,
            Io(Error),
        }

        match maps.par_iter().try_for_each(|path| {
            let content = read(path).map_err(|err| Check::Io(Error::Io(path.clone(), err)))?;
            let filename = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
            if hashes.get(&hash_key(filename)) == Some(&content_hash(duplicate_mode, &content)) {
                Ok(())
            } else {
                Err(Check::Changed)
            }
        }) {
            Ok(()) => return Ok(None),
            Err(Check::Changed) => {}
            Err(Check::Io(err)) => return Err(err),
        }
    }

    // Forget removed filenames so a later replacement with the same map count can't match a stale hash.
    hashes.retain(|key, _| !is_map_hash_key(key));
    if mode.is_append() {
        return Ok(Some(Mode::Read {
            append: true,
            force: true,
        }));
    }

    Ok(Some(mode))
}

fn is_map_hash_key(key: &str) -> bool {
    key.strip_prefix("map").is_some_and(|id| id.parse::<u32>().is_ok())
}

/// Drops hashes of map files no longer present so restoring an unchanged map later re-extracts it.
fn prune_removed_map_hashes(hashes: &mut HashMap<String, u64>, maps: &[PathBuf]) {
    let active: crate::HashSet<String> = maps
        .iter()
        .map(|path| hash_key(path.file_name().and_then(|name| name.to_str()).unwrap_or_default()))
        .collect();
    hashes.retain(|key, _| !is_map_hash_key(key) || active.contains(key));
}

/// Writes a translation file through a temporary sibling and a rename, keeping the old file intact on crash.
///
/// Translations are the user's work and only exist in these files, so the temporary file is synced before renaming.
///
/// # Errors
///
/// Returns [`Error::Io`] if writing, syncing, or renaming the temporary file fails.
pub fn write_translation_file(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), Error> {
    write_file(path, contents, true)
}

/// A game data file, which may be the one the run read from. Not synced: there can be thousands, and a lost one is
/// written again by the next run.
pub(crate) fn write_data_file(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), Error> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        create_dir_all(parent).map_err(|e| Error::Io(parent.to_path_buf(), e))?;
    }
    write_file(path, contents, false)
}

/// Writes beside `path` and renames over it, so a crash never leaves `path` cut off.
fn write_file(path: &Path, contents: impl AsRef<[u8]>, sync: bool) -> Result<(), Error> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    // Symlink following/resolution is intentionally omitted and must never be re-added.
    if path.symlink_metadata().is_ok_and(|metadata| metadata.is_symlink()) {
        warn!("{}: Target is a symlink. Skipping.", path.display());
        return Ok(());
    }

    let (temp_path, mut file) = loop {
        let mut temp_path = path.as_os_str().to_owned();
        let serial = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        temp_path.push(format!(".{}.{}.tmp", std::process::id(), serial));
        match OpenOptions::new().write(true).create_new(true).open(&temp_path) {
            Ok(file) => break (PathBuf::from(temp_path), file),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(Error::Io(PathBuf::from(temp_path), err)),
        }
    };

    // Sync translations before the rename so a completed rename keeps their data on power loss.
    let written = file
        .write_all(contents.as_ref())
        .and_then(|()| if sync { file.sync_all() } else { Ok(()) });
    drop(file);

    let result = written
        .map_err(|err| Error::Io(temp_path.clone(), err))
        .and_then(|()| rename(&temp_path, path).map_err(|err| Error::Io(path.to_path_buf(), err)));
    if result.is_err() {
        let _ = remove_file(&temp_path);
    }
    result
}

/// [`record_hash`] for content hashed right here.
fn hash_content(
    hashes: &mut HashMap<String, u64>,
    duplicate_mode: DuplicateMode,
    mode: Mode,
    content: &[u8],
    filename: &str,
) -> ControlFlow<()> {
    if mode.is_read() {
        return record_hash(hashes, mode, filename, content_hash(duplicate_mode, content));
    }
    ControlFlow::Continue(())
}

/// Loads `total` files a chunk at a time - one file per thread, so only that many parsed documents are held at once -
/// and records them one by one, in order. The chunk after the one being recorded loads while the one before it
/// finishes, which is where a patched file is serialized and written.
fn run_chunked<P: Send, D: Send>(
    base: &mut Base,
    total: usize,
    load_chunk: impl Fn(&Base, Range<usize>) -> Result<Vec<Loaded<P>>, Error> + Sync,
    mut record: impl FnMut(&mut Base, Loaded<P>) -> Result<Option<D>, Error>,
    finish_chunk: impl Fn(Vec<D>) -> Result<(), Error> + Sync,
) -> Result<(), Error> {
    let chunk_len = rayon::current_num_threads();
    let chunk_count = total.div_ceil(chunk_len);
    let range = |index: usize| index * chunk_len..total.min((index + 1) * chunk_len);

    let mut loaded = if chunk_count == 0 {
        Vec::new()
    } else {
        load_chunk(base, range(0))?
    };

    for index in 0..chunk_count {
        let mut done = Vec::with_capacity(loaded.len());

        for file in take(&mut loaded) {
            if let Some(item) = record(base, file)? {
                done.push(item);
            }
        }

        let base = &*base;
        let (next, finished) = rayon::join(
            || {
                (index + 1 < chunk_count)
                    .then(|| load_chunk(base, range(index + 1)))
                    .transpose()
            },
            || finish_chunk(done),
        );

        finished?;
        loaded = next?.unwrap_or_default();
    }

    Ok(())
}

/// Loads the ignore file into `base`. A missing file is not an error: there is nothing to ignore yet.
fn read_ignore_file(base: &mut Base, path: &Path) -> Result<Option<u64>, Error> {
    match read_to_string(path) {
        Ok(content) => {
            base.ignore.map = parse_ignore(&content, base.duplicate_mode, base.mode.is_read());
            Ok(Some(content_hash(base.duplicate_mode, content.as_bytes())))
        }

        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),

        Err(err) => Err(Error::Io(path.to_path_buf(), err)),
    }
}

struct IgnoreWriteState {
    written_lines: Cell<usize>,
    existed: bool,
    wrote: Cell<bool>,
}

impl IgnoreWriteState {
    fn new(base: &Base, existed: bool) -> Self {
        Self {
            written_lines: Cell::new(Self::line_count(base)),
            existed,
            wrote: Cell::new(false),
        }
    }

    fn line_count(base: &Base) -> usize {
        base.ignore.map.values().map(crate::core::IgnoreEntry::len).sum()
    }

    fn sync_if_dirty(&self, base: &Base, path: &Path) -> Result<(), Error> {
        let count = Self::line_count(base);
        if count > self.written_lines.get() {
            write_ignore_file(base, path)?;
            self.written_lines.set(count);
            self.wrote.set(true);
        }
        Ok(())
    }

    fn finish(&self, base: &Base, path: &Path) -> Result<(), Error> {
        if self.existed && !self.wrote.get() {
            write_ignore_file(base, path)?;
        }
        Ok(())
    }
}

/// Writes a rebuilt translation file, then what a purge dropped so far into the ignore file beside it, so a failure
/// later in the run can't lose those lines.
fn save_translation(
    base: &Base,
    path: &Path,
    contents: impl AsRef<[u8]>,
    ignore_state: &IgnoreWriteState,
) -> Result<(), Error> {
    write_translation_file(path, contents)?;

    // Only a purge keeps the flag.
    if base.flags.contains(BaseFlags::CreateIgnore) {
        ignore_state.sync_if_dirty(base, &path.with_file_name(RVPACKER_IGNORE_FILE))?;
    }

    Ok(())
}

/// Writes the entries a purge collected into the ignore file.
fn write_ignore_file(base: &Base, path: &Path) -> Result<(), Error> {
    let mut contents = String::new();

    // A section is created for every id as it's processed, but only gains lines if something under it was actually
    // purged - most ids keep their translation and leave it empty. Writing those out produced a header with nothing
    // under it.
    for (file, lines) in base.ignore.map.iter().filter(|(_, lines)| !lines.is_empty()) {
        contents.push_str(file);
        contents.push('\n');

        for line in lines.lines() {
            contents.push_str(&line);
            contents.push('\n');
        }
    }
    write_translation_file(path, contents)
}

/// Where [`Mode::Write`] puts rebuilt files when the caller names no output directory.
const DEFAULT_OUTPUT_DIR: &str = "output";

// Each section is hashed on its own, under its stem: one read of some of them must not make the others look
// unchanged to a later append.
const RM2K_DATABASE_FLAGS: FileFlags = FileFlags::Database
    .union(FileFlags::Actors)
    .union(FileFlags::Skills)
    .union(FileFlags::Items)
    .union(FileFlags::Enemies)
    .union(FileFlags::Troops)
    .union(FileFlags::Classes)
    .union(FileFlags::CommonEvents)
    .union(FileFlags::States);

/// The paths and messages shared by every step of one non-RM2K run.
struct Run<'a> {
    mode: Mode,
    extension: &'static str,
    source_path: &'a Path,
    translation_path: &'a Path,
    output_path: &'a Path,
    data_output_path: PathBuf,
    pre_msg: &'static str,
    post_msg: &'static str,
    ignore_state: &'a IgnoreWriteState,
}

impl Run<'_> {
    /// Writes land next to the source data, everything else lands in the `.txt`.
    fn emit(
        &self,
        base: &Base,
        data: Option<ProcessedData>,
        rpgm_output_path: &Path,
        translation_file_path: &Path,
    ) -> Result<(), Error> {
        let Some(data) = data else {
            return Ok(());
        };

        if self.mode.is_write() {
            write_data_file(rpgm_output_path, data)
        } else {
            save_translation(base, translation_file_path, data, self.ignore_state)
        }
    }
}

/// What the parallel stage of [`Processor::process`] hands to the sequential one, per file: the file and whatever
/// `prepare` made of it.
struct Loaded<P> {
    filename: String,
    content: Vec<u8>,
    hash: u64,
    skipped_unused: bool,
    /// [`None`] when the file is skipped as unchanged, or `prepare` had nothing to do.
    prepared: Option<P>,
}

impl<P> Loaded<P> {
    fn skipped(path: &Path) -> Self {
        Self {
            filename: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_owned(),
            content: Vec::new(),
            hash: 0,
            skipped_unused: true,
            prepared: None,
        }
    }

    /// Reads and hashes one file, then lets `prepare` - parsing, say - work on it unless it is skipped as unchanged.
    /// Touches nothing shared but `hashes`, which it only reads, so files load in parallel.
    fn load(
        path: &Path,
        duplicate_mode: DuplicateMode,
        mode: Mode,
        hashes: &HashMap<String, u64>,
        prepare: impl FnOnce(&str, &[u8]) -> Result<Option<P>, Error>,
    ) -> Result<Self, Error> {
        let content = read(path).map_err(|e| Error::Io(path.to_path_buf(), e))?;
        // The filters only pass UTF-8 names.
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();

        let hash = if mode.is_read() {
            content_hash(duplicate_mode, &content)
        } else {
            0
        };

        // Mirrors `record_hash`: each file has its own key, so reading the old hashes here sees what it would.
        let unchanged = mode.is_append_default() && hashes.get(&hash_key(&filename)) == Some(&hash);

        let prepared = if unchanged {
            None
        } else {
            prepare(&filename, &content).map_err(|e| e.in_file(&filename))?
        };

        Ok(Self {
            filename,
            content: if unchanged { Vec::new() } else { content },
            hash,
            skipped_unused: false,
            prepared,
        })
    }
}

fn load_translation(mode: Mode, path: &Path) -> Result<Option<String>, Error> {
    if mode.is_default() {
        return Ok(None);
    }

    read_to_string(path)
        .map_err(|e| Error::Io(path.to_path_buf(), e))
        .map(Some)
}

/// Whether to leave a translation file alone, logging why: a plain read without force must not clobber an existing
/// one, and every other mode needs one to exist. A missing file is skipped rather than failing the whole run.
fn skip_translation_file(mode: Mode, path: &Path) -> bool {
    let exists = path.exists();

    if mode.is_default_default() && exists {
        info!(
            "{}: File already exists. Use append mode to append text or force mode to overwrite.",
            path.display()
        );
        true
    } else if !mode.is_default() && !exists {
        warn!("{}: Translation file does not exist. Skipping.", path.display());
        true
    } else {
        false
    }
}

const fn mode_pre_msg(mode: Mode) -> &'static str {
    match mode {
        Mode::Read { .. } => "Started reading.",
        Mode::Write => "Started writing.",
        Mode::Purge => "Started purging.",
    }
}

const fn mode_post_msg(mode: Mode) -> &'static str {
    match mode {
        Mode::Read { .. } => "Successfully read.",
        Mode::Write => "Successfully written.",
        Mode::Purge => "Successfully purged.",
    }
}
