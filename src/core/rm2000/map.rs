//! 2000/2003 maps, which share one `maps.txt`.
//!
//! Read the map tree once, then call `begin_rm2k_maps`, `process_rm2k_map` per map and `finish_rm2k_maps` on
//! [`Base`](crate::core::Base).
//!
//! ```no_run
//! use rvpacker_txt_rs_lib::{EngineType, Mode, core::Base};
//!
//! let tree = std::fs::read("Game/RPG_RT.lmt").unwrap();
//! let map = std::fs::read("Game/Map0001.lmu").unwrap();
//! let tree = rm2k::file::load_tree_map(&tree).unwrap().value;
//!
//! let mut base = Base::new(Mode::read(), EngineType::RM2K);
//! base.begin_rm2k_maps(None)?;
//! base.process_rm2k_map("Map0001.lmu", &map, &tree)?;
//! let rows = base.finish_rm2k_maps();
//! # Ok::<(), rvpacker_txt_rs_lib::Error>(())
//! ```

use super::{super::CustomReplace, super::translation::event_header_lines, Base, load_lcf};
use crate::{
    CommentPos, ProcessedData,
    types::{Error, HashMap, HashMapExt, RPGMFileType},
};
use rm2k::{
    engine::SaveOpt,
    file,
    rpg::{MapInfo, TreeMap},
};

/// Precomputed `RPG_RT.lmt` map-id and tree-order lookup tables, cached on [`Base`] across a run of maps.
pub struct Rm2kTreeIndex {
    /// Map id to its position in `tree.maps`. The first of a repeated id wins.
    by_id: HashMap<i64, usize>,
    /// Map id to its position in `tree.tree_order`, likewise.
    order: HashMap<i32, usize>,
}

impl Rm2kTreeIndex {
    pub(crate) fn indexed(tree: &TreeMap<'_>) -> Self {
        let mut by_id = HashMap::with_capacity(tree.maps.len());
        let mut order = HashMap::with_capacity(tree.tree_order.len());

        for (position, info) in tree.maps.iter().enumerate() {
            by_id.entry(i64::from(info.id)).or_insert(position);
        }

        for (position, &id) in tree.tree_order.iter().enumerate() {
            order.entry(id).or_insert(position);
        }

        Self { by_id, order }
    }
}

/// The `RPG_RT.lmt` map tree paired with its lookup index.
pub struct Rm2kTree<'t, 'i, 'a> {
    tree: &'t TreeMap<'a>,
    index: &'i Rm2kTreeIndex,
}

impl<'t, 'i, 'a> Rm2kTree<'t, 'i, 'a> {
    pub(crate) const fn new(tree: &'t TreeMap<'a>, index: &'i Rm2kTreeIndex) -> Self {
        Self { tree, index }
    }

    /// The tree entry of map `id` and the map's position in the tree order, or [`None`] for a map the tree doesn't list.
    fn info(&self, id: u32) -> Option<(&'t MapInfo<'a>, usize)> {
        let info = &self.tree.maps[*self.index.by_id.get(&i64::from(id))?];
        Some((info, self.index.order.get(&info.id).copied().unwrap_or_default()))
    }

    pub(crate) fn lists(&self, id: u32) -> bool {
        self.info(id).is_some()
    }
}

/// What [`Base::walk_rm2k_map`] found in one map, for [`Base::process_parsed_rm2k_map`] to record.
pub struct Rm2kMapWalk {
    /// On read, the map's text in order.
    found: Vec<String>,
    /// On read with `map_events`, where each event's text starts in `found`, and the event's header.
    events: Vec<(usize, Vec<String>)>,
    /// Whether any event had commands to walk.
    visited: bool,
    /// On write, how many of its lines were translated, as in [`MapWalk`](super::super::map::MapWalk).
    lookup_hits: u32,
    /// On write, the patched map, serialized.
    saved: Vec<u8>,
    /// The first text of this map that didn't decode.
    decode_error: Option<Error>,
}

impl Base {
    /// Prepares this base to process a run of `MapNNNN.lmu` files.
    ///
    /// Mirrors [`Base::begin_maps`] - maps share one `maps.txt`, so they're
    /// processed as a run: call this, then [`Base::process_rm2k_map`] per file,
    /// then [`Base::finish_rm2k_maps`].
    ///
    /// # Parameters
    ///
    /// - `translation` - Translation file contents for maps. Ignored with [`crate::Mode::Read`], required otherwise.
    ///
    /// # Errors
    ///
    /// - [`Error::NoTranslation`] - if mode is not [`crate::Mode::Read`], and no translation was passed.
    pub fn begin_rm2k_maps(&mut self, translation: Option<&str>) -> Result<(), Error> {
        self.reset();
        self.file_type = RPGMFileType::Rm2kMap;
        self.initialize_translation(translation)
    }

    /// Returns the translation data accumulated after processing multiple maps.
    ///
    /// Returns the actual data only with [`crate::Mode::Read`] or [`crate::Mode::Purge`].
    pub fn finish_rm2k_maps(&mut self) -> ProcessedData {
        self.finish_translation()
    }

    /// Processes one `MapNNNN.lmu` file's content.
    ///
    /// [`Base::begin_rm2k_maps`] must be called first.
    ///
    /// # Parameters
    ///
    /// - `filename` - Filename of the file that's being processed.
    /// - `content` - Content of the file that's being processed.
    /// - `tree` - The parsed `RPG_RT.lmt` map tree, supplying each map's name and
    ///   order - the rm2k counterpart of `MapInfos.*`.
    ///
    /// # Errors
    ///
    /// - [`Error::MapsNotBegun`] - if [`Base::begin_rm2k_maps`] was not called first.
    /// - [`Error::Rm2kLoad`] - if unable to load the map data.
    pub fn process_rm2k_map(
        &mut self,
        filename: &str,
        content: &[u8],
        tree: &TreeMap<'_>,
    ) -> Result<Option<ProcessedData>, Error> {
        if self.file_type != RPGMFileType::Rm2kMap {
            return Err(Error::MapsNotBegun);
        }

        let index = self.rm2k_tree.take().unwrap_or_else(|| Rm2kTreeIndex::indexed(tree));
        let id = Self::parse_map_id(filename);
        let saved = {
            let tree_ref = Rm2kTree::new(tree, &index);
            self.process_parsed_rm2k_map(id, content, &tree_ref, None)
        };
        self.rm2k_tree = Some(index);

        Ok(saved?.map(ProcessedData::RPGMData))
    }

    /// Whether [`Base::process_parsed_rm2k_map`] will get as far as walking map `id`, so a caller walking maps ahead
    /// of time can skip the rest. Read-only, so it can be asked from several threads at once.
    pub(crate) fn rm2k_map_needs_walk(&self, id: u32, tree: &Rm2kTree<'_, '_, '_>) -> bool {
        tree.lists(id)
            && !self.mode.is_purge()
            && !self.map_unwritable(id)
            && !self.skip_maps.contains(&id)
            && !self
                .skip_events
                .get(&self.file_type)
                .is_some_and(|ids| ids.contains(&id))
    }

    /// Parses and walks one map with `self` only borrowed, so several maps can be walked at once: patches and
    /// serializes it on write, collects its text on read. [`Base::process_parsed_rm2k_map`] records the result.
    pub(crate) fn walk_rm2k_map(&self, id: u32, content: &[u8]) -> Result<Rm2kMapWalk, Error> {
        // Drop anything a task that ran earlier on this thread left behind.
        Self::take_thread_decode_error();

        let loaded = load_lcf(content, self.mode.is_write(), file::load_map_with)?;
        let mut map = loaded.value;

        let mut walker = self.walker(self.translation.maps.get(&id));
        let mut events = Vec::new();
        let mut visited = false;

        for event in map.events.iter_mut() {
            if event.pages.iter().all(|page| page.event_commands.0.is_empty()) {
                continue;
            }

            if self.map_events && !self.mode.is_write() {
                let event_name = self.decode_text(event.name.as_bytes());
                let event_name = event_name.normalize();

                events.push((
                    walker.found.len(),
                    event_header_lines(event.id, &event_name, event.x, event.y),
                ));
            }

            if self.mode.is_write() {
                let event_id = event.id as u32;
                walker.event_id = self
                    .translation
                    .event_headers
                    .get(&id)
                    .and_then(|headers| headers.contains_key(&event_id).then_some(event_id));
            }

            for page in event.pages.iter_mut() {
                if page.event_commands.0.is_empty() {
                    continue;
                }

                visited = true;
                walker.process_rm2k_event_list(&mut page.event_commands)?;
            }
        }

        let mut saved = Vec::new();

        // A map nothing will be written for (see process_parsed_rm2k_map) isn't worth serializing.
        if self.mode.is_write() && visited && walker.hits.get() > 0 {
            let opt = SaveOpt { preserve_header: true };

            // `Vec<u8>` is a statically infallible `Sink`.
            file::save_map(&map, &mut saved, self.rm2k_engine, opt, loaded.header).unwrap();
        }

        Ok(Rm2kMapWalk {
            found: walker.found,
            events,
            visited,
            lookup_hits: walker.hits.get(),
            saved,
            decode_error: Self::take_thread_decode_error(),
        })
    }

    /// Records map `id`, walking it here unless `prepared` already holds its walk. Returns the patched map's bytes on
    /// write.
    pub(crate) fn process_parsed_rm2k_map(
        &mut self,
        id: u32,
        content: &[u8],
        tree: &Rm2kTree<'_, '_, '_>,
        prepared: Option<Rm2kMapWalk>,
    ) -> Result<Option<Vec<u8>>, Error> {
        if self.file_type != RPGMFileType::Rm2kMap {
            return Err(Error::MapsNotBegun);
        }

        // A map absent from the tree is unused, same as a map missing from
        // `MapInfos` on MV/VX.
        let Some((map_info, order)) = tree.info(id) else {
            return Ok(None);
        };

        if self.get_translation_map(id).is_break() || self.map_unwritable(id) {
            return Ok(None);
        }

        let mut walk = match prepared {
            Some(walk) => walk,
            None => self.walk_rm2k_map(id, content)?,
        };

        // Text that failed to decode fails this file, before anything of it is written.
        if let Some(error) = walk.decode_error.take() {
            return Err(error);
        }

        // As for MV/MZ maps: a map with no matching translated lines is not written.
        if self.mode.is_write() && walk.lookup_hits == 0 {
            return Ok(None);
        }

        Self::take_decode_error()?;

        if !walk.visited {
            return Ok(None);
        }

        if self.mode.is_read() {
            let name = Self::decode_bytes_with(map_info.name.as_bytes(), self.read_encoding)
                .map_err(|err| err.in_file("RPG_RT.lmt"))?;
            let order = order.to_string();

            self.update_metadata(
                id,
                &[(CommentPos::Name, name.as_str()), (CommentPos::Order, order.as_str())],
            );
        }

        self.replay_events(id, walk.found, walk.events);

        if self.mode.is_write() {
            Ok(Some(walk.saved))
        } else {
            self.flush_translation(id);
            Ok(None)
        }
    }
}
