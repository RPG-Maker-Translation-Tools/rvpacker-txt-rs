## Unreleased

## 20.1.1

### Changed

- Licensed under `WTFPL OR 0BSD`, at your option, instead of WTFPL only.

### Fixed

- Fixed UPX in CI producing shit non-working MSVC binary.

## 20.1.0

### Added

- Added `try_set_markers` to report invalid markers without panicking.
- RM2K `process_rm2k_skills` and `process_rm2k_items` now extract and write EasyRPG custom battle messages.

### Changed

- `Mode::Purge` in `Processor` and `Base` no longer reads or requires source game files.
- `Append` accepts a missing `.rvpacker-ignore` and skips loading unchanged database translations, unused maps, and skipped maps.
- `RPGMFileType::is_other`, `is_main`, and `is_any_map` now include the corresponding Wolf RPG variants.
- `string_is_only_symbols` now skips non-ASCII whitespace such as full-width spaces (`U+3000`).

### Fixed

- **Scripts & plugins:**
  - Empty scripts and plugins no longer steal a same-named non-empty section's ID on `write` or `append`.
  - Ruby script extraction now treats interpolation sequences as literal text in double quotes and matches `=begin`/`=end` only at column 0 followed by whitespace or end-of-line (even with quotes on `=end`).
  - VX Ace `encode_scripts_for` now tags legacy-encoded script names with `write_encoding`, and `Base::decode_scripts` honors declared body encodings on fallback.
  - `plugins.js` parsing now skips JS comments containing `=` or `]` before `[` (preserving them on write-back) and ignores `//`/`/*` inside string literals.
- **Maps, messages & encodings:**
  - Appending to a map without `map_events` preserves existing `<!>EVENT ID/NAME/POS` headers without mutating `Base::map_events`, and unvisited maps no longer lose translated display-name metadata on `append`.
  - Unscoped map lines starting with `\0<event_id>\0` stay unscoped on `append` and `purge`, and legacy blank-line fallback no longer steals an active dialogue's translation.
  - Marshal `MapInfos` entries mapped to `nil` are treated as unused maps, and `ISO-2022-JP`-tagged Marshal strings decode properly even when 7-bit ASCII.
  - Multiline `message1..4` writes preserve per-line leading indentation and keep blank translated lines empty.
  - Identity-translation write suppression now checks differing read/write encodings on Wolf RPG and avoids rewriting unchanged map display names.
  - `Error::UnmappableText` no longer reports a Wolf RPG Editor 2.x hint for non-Wolf `Shift_JIS` errors.
  - `get_ini_title` and `get_ini_title_rm2k` strip a leading UTF-8 BOM, and concurrent marker setter calls no longer lose updates.
- **RM2K & Wolf RPG:**
  - RM2K strict writes reject `BadMagic` headers, check the 4-line dialogue limit before mutating commands, report `RPG_RT.ldb` on `Error::UnmappableText`, and skip re-serializing unchanged maps.
  - Empty RM2K database lists and empty Wolf RPG files rewrite `.txt` output on `append` with `BaseFlags::SkipObsolete`.
  - Wolf RPG preserves skipped empty sections on `append` with `SkipObsolete`, skips directory symlinks during map discovery, bounds malformed `.project` allocations, keeps non-ASCII 2.x map names UTF-8, decodes 2.x sound-asset paths with the active read encoding, preserves lone `\r` line breaks without doubling `\r` in CRLF, and no longer drops player-facing text ending in asset extensions.
- **JSON, Serde & Saves:**
  - `json::write` rejects `EngineType::Wolf` with `Error::UnsupportedEngine`, preserves trailing `\r` in LF-exported Ruby scripts, and no longer creates empty output directories when input cannot be read; `json::generate_file` checks `Scripts`/`Save` prefixes on the file name only.
  - `json::write_rm2k` matches `RPG_RT.ldb.json`/`RPG_RT.lmt.json` case-insensitively, ignores same-named directories, and reports the actual matched filename on error.
  - Deeply nested RPG Maker JSON data and saves write back without hitting recursion limits.
  - `serde::import_csv`, `import_xml`, and `import_yaml` strip a leading UTF-8 BOM; CSV/XLSX imports validate header rows, and XLSX export rejects text it would corrupt (`_xHHHH` + control char).
  - `save::get_save_summary` skips `nil` entries in `Game_Party.@actors`.

### CLI

- RM2K `write` saves translated game titles into `output/RPG_RT.ini` (stripping a leading UTF-8 BOM) when `--use-ini-title` was used on `read`.
- Rejects changes to saved markers, duplicate mode, or `read_encoding` unless rebuilding with `read -r force`, and rejects enabling `--map-events` on a plain `read` over existing files.
- `read --read-encoding utf-8` matches default UTF-8 metadata, and `read -r force-append` no longer prompts with a destructive-overwrite warning.
- `archive` and `asset` reject unsupported global format/encoding flags; `json generate`/`json write` on RM2K reject inapplicable encoding flags and ignore unreadable `.rvpacker-metadata`.
- `archive decrypt -d` rejects empty file entries; `archive encrypt` validates input directories before prompting, prompts on dangling symlinks, refuses to overwrite `<output>.tmp`, and resolves nested `--additional-encrypt-dirs` case-insensitively on Unix.
- `asset extract-key` validates `System.json`'s `encryptionKey` (rejecting empty or malformed keys), shares 256 KiB capped prefix reads with `asset decrypt`, and batch `asset` processing runs in deterministic sorted order.
- `serde export` converts all files before writing atomically, avoiding partial exports on error.

## 20.0.0

### Breaking

- Removed the unused `FieldNames` trait (`FileFlags::FIELDS`).
- Aligned `Base::begin_rm2k_maps` / `Base::process_rm2k_map` with `Base::begin_maps` / `Base::process_map` (moving the optional `translation` argument to `begin_rm2k_maps`) and cached the `RPG_RT.lmt` lookup index across RM2K map runs.

- `Error` and `RPGMFileType` are `#[non_exhaustive]`, so a `match` on them needs a wildcard arm. Added `Error::DuplicateMap`, `Error::Rm2kDialogueTooLong` and `RPGMFileType::Rm2kBattleCommands`.
- Removed the `FileFlags::map()`-style function forms. Use the constants, such as `FileFlags::Map`. Removed `core::IgnoreEntry::with_capacity`; use `IgnoreEntry::default()`.
- `set_line_separator` and `set_line_break` panic if both markers would be equal, and every marker setter panics on a marker containing a carriage return. To swap the markers, use the new `set_markers`.
- `Base::process_rm2k_map` requires `Base::begin_rm2k_maps` (`Error::MapsNotBegun` otherwise).
- Errors about a malformed translation file and `json::write` parse errors come wrapped in `Error::InFile` with the file name, so matching `Error::InvalidTranslation` or `Error::DuplicateSection` directly no longer works. Match `error.innermost()` instead. `get_save_summary` returns `Error::InvalidSave` for files that are not saves.
- Script rebuilds reject nonempty files with missing headers and text before the first script header. A `Scripts` file that holds no array is rejected, and all scripts of one file may unpack to at most 256 MiB together.
- Map discovery rejects duplicate map IDs, RM2K writeback rejects a file that `rm2k-lib` had to repair (reading accepts it), RM2K translations longer than four lines produce `Error::Rm2kDialogueTooLong`, which holds the message's source text and stops the write, so maps written before it stay in the output, and the binary JSON converter rejects MV/MZ output.
- Purge drops sections left with nothing: their `ID`, `NAME` and `ORDER` lines go too, and so do untranslated map display names. It refuses to overwrite an unreadable ignore file, and unreadable folder entries fail the run.
- CSV and XLSX import reject translations typed into comment rows, filled cells past `translation_count`, and dates; XLSX import also rejects number, boolean and error cells. XML import rejects incomplete files, non-XML files, unknown elements, and stray text. Line breaks inside a cell are imported as they are: type the line break marker.
- `Processor::hashes` is an opaque cache: it also holds internal keys, which start with a dot, and is cleared when the crate version or an extraction input changes, `Processor::game_title` among them. Files are re-read once after an upgrade. Set the source title again before a read.
- Translation files: dialogue rows keep blank lines, maps can hold `EVENT ID`, `EVENT NAME` and `EVENT POS` lines that scope the rows after them, and RM2K projects with battle commands get `battlecommands.txt`. Files made by an older version still work. A tool that edits the files itself must leave unknown comment lines in place.
- MV/MZ script continuation lines (command 655) are code, not text, and are no longer extracted. Append moves existing rows for them to the leftovers, and writeback stops applying them. MZ speaker names, and XP/VX/VX Ace text containing `---` in the middle, are extracted as new rows.
- A missing `.rvpacker-ignore` no longer fails a run with `BaseFlags::Ignore`; it is treated as empty.

### Added

- RPG Maker 2003 battle command names round-trip through `battlecommands.txt`.
- Maps can keep distinct translations for each event.
- Added `set_markers` to update the line separator, line break marker and comment prefix atomically (allowing `--line-separator` and `--line-break` defaults to be swapped).
- Added `Error::innermost`, which sees through `Error::InFile` wrappers.
- Re-exported `find_ignoring_case` at the crate root and under `core`.
- The save summary reads native MZ saves.
- `"read".parse::<Mode>()` works.
- Added `processors::write_translation_file`, which writes a translation file through a synced temporary file and a rename.

### Changed

- Fuzz targets now share the main Cargo workspace, lockfile and lint settings.
- Loaded Marshal files via `marshal_rs::load_as` / `load_many_as` using Ruby `1.8.1` for XP/VX and Ruby `1.9.2` for VX Ace.
- Avoided overwriting `RPG_RT.ldb` during RM2K `Write` runs when loaded `.txt` files have no applied translations, and avoided creating an empty `output/js` directory during MV/MZ `Write` runs when `plugins.txt` has no translations.
- Skipped reloading and rewriting `maps.txt` in `DuplicateMode::Allow` incremental `append` runs when `MapInfos`/`RPG_RT.lmt` and all maps are unchanged.
- Loaded `RPG_RT.lmt` non-strictly on `Mode::Write` since it is never saved back.
- Made `EngineType::from_extension` case-insensitive.
- Kept explicit `UTF-8` `read_encoding` on the zero-copy UTF-8 path for Marshal strings and scripts, and avoided redundant ignore-map key building when not reading with `BaseFlags::Ignore`.
- Fuzzing runs daily for three hours per target in its own workflow. It now covers Wolf RPG files, append reads, ignore files, duplicate removal and Shift_JIS, with dictionaries for the translation format.

- Purge keeps completed translations for removed entries, puts the comments of a removed line with the next line it keeps under that line's event header, and keeps the untranslated RM2K game title, as on other engines.
- A purge that fails partway has already recorded the removed lines in `.rvpacker-ignore`, and `Mode::Purge` with `BaseFlags::CreateIgnore` omits empty or unchanged `.rvpacker-ignore` rewrites.
- Append refreshes text when extraction inputs or map metadata change (even after a game write), keeps lines the game no longer has in their file order instead of reshuffling them on every run, and keeps the rows of dialogues translated before blank lines were kept.
- Appending with `map_events` off to a file made with it on keeps the per-event translations.
- Overlapping translation jobs serialize their updates and use separate temporary files.
- `Mode::Write` skips redundant map reads, metadata updates and translation flushes, and skips unmodified maps whose `IN-GAME DISPLAYED NAME` translation no longer matches the map's display name.
- RM2K export skips existing destinations before parsing their sources, and RM2K writeback preserves existing output when selected translation files are missing.
- Added RM2K dialogue lines use continuation commands, and VX Ace dialogue respects the selected output encoding.
- A game title set by the caller is written even when its line in `system.txt` is untranslated.
- `json::write` handles every `.rb` file as scripts, `json` batch walkers skip matching subdirectories, and XLSX export formats text columns as text.
- `Processor`, `filter_maps`, `filter_other`, `json::generate` and `json::generate_file` match game file names and extensions case-insensitively on case-sensitive filesystems.
- Append hash caching ignores the order of `Processor::skip_maps` and `Processor::skip_events`, and with `DuplicateMode::Remove` an append read no longer holds every map file in memory while checking for changes.
- Saving through a symbolic link keeps the link, and Unix file permissions are kept.

### Fixed

- Pruned deleted maps' hashes under `DuplicateMode::Allow` so restoring a previously removed map re-extracts it on `append` reads.
- Stopped extracting write-only `402` (`Code::Choice`) branch labels during reads and editor-only RM2K troop and common event names as translatable lines.
- Ignored trailing whitespace on `<!>EVENT ID` metadata lines so event scoping is preserved, fixed deduplicated `append` reads emitting empty section and `EVENT ID` headers when a map's lines are already owned by a skipped map, and cleared stale `<!>NAME` and `<!>IN-GAME DISPLAYED NAME` metadata headers on `append` reads when the source name or display name becomes empty.
- Fixed parsing `NAME`/`ORDER` metadata when `comment_prefix` contains `line_separator`.
- Returned updated output on `append` reads (such as with `BaseFlags::SkipObsolete`) when data files, `plugins.js`, or `Scripts` contain no remaining extracted lines.
- Restored `Processor::game_title` alongside `Processor::hashes` if a `Processor::process` run fails.
- Stopped truncating 64-bit integers to `i32` in `core::get_entity_values`.
- Fixed VX Ace `Scripts.rvdata2` decoding to honor its declared UTF-8 encoding even when a legacy `read_encoding` is set, and stripped trailing `\r\n` when writing CRLF-edited `Scripts.rb` files back to `Scripts.rxdata`/`.rvdata`/`.rvdata2`.
- Avoided doubling leading whitespace on `message1`..`message4` writeback when the translation already includes it.
- Skipped empty or whitespace-only values under `LATIN*` keys and supported UTF-8 BOM right before `plugins = [...]` declarations in `plugins.js`.
- Required exact `Ignore Entry` header markers in `.rvpacker-ignore` and restricted event-header comment handling to map translation files.
- Skipped `rm2k-lib`'s `"default_term"` sentinel on EasyRPG database term fields during RM2K extraction and writeback.
- Rejected self-closing `<entry/>` elements without `<source>` in `serde::import_xml`, stripped UTF-8 BOM in `serde::import_json`, and rejected CSV and XLSX rows whose `translation_count` exceeds the row's translation columns instead of truncating them.
- Append and purge preserve alternate translations and translation file lines that lack a separator, and no longer strip the `<#>` separator from rows with an empty source.
- Multiline text and display names on eventless maps round-trip; message boxes preserve blank lines; names containing line breaks stay on one comment line; and custom separators containing `:` parse correctly.
- Shared Ruby strings keep every occurrence, and Ruby writeback preserves shop quoting and unnamed script translations, escapes trailing backslashes, and rewrites large scripts in one pass. Battle messages retain their leading whitespace.
- Cached append keeps translations still used in another map, duplicate removal respects separate system, script, plugin and RM2K terms sections, and with duplicates removed, append no longer repeats the lines of skipped maps and entries under other sections.
- A line repeated within a section no longer lets an empty copy erase its translation, and with duplicates removed, append no longer replaces a translated line with an empty copy of it.
- Append keeps a removed map's translated display name when its last translation column is empty, and stale display-name translations leave renamed maps alone.
- A blank or broken line no longer erases the comments and map display name translation above the next entry, and a comment that only starts like a metadata line (`<!>IDEAS`, `<!>NAMES`) no longer fails the whole file.
- A byte order mark no longer drops the first `.rvpacker-ignore` section or the first script of a `.rb` export, and JSON conversion accepts a byte order mark.
- Map discovery ignores backups, `RPG_RT.ldb` and `RPG_RT.lmt` are found whatever their case, RM2K map names are matched case-insensitively, and linked data files are processed.
- VX Ace catalog names honor their encoding tags, and unrecognized VX Ace encoding tags fall back to `read_encoding`.
- Repeated `skip_events` kinds are combined, changing `Base::engine_type` takes effect, and a decoding error no longer carries over to the next file.
- JSON conversion names the file that failed to convert, and RM2K decoding errors name `RPG_RT.ldb` or `RPG_RT.lmt`.
- Translation imports preserve multiline variants and XML CDATA, and CSV and XLSX imports skip empty rows.
- Updated RM2K loading for `rm2k-lib` v2 (`DiagSink::latched`), skipped JS comments when locating `$plugins =` in `plugins.js` (a comment after the plugin array no longer fails the parse), rejected duplicate `<source>`, `<comment>` inside `<entry>`, and trailing elements in XML import, and avoided reading and hashing deduplicated maps twice on cached append.
- Fixed exporting and importing a translation file could lose a U+FEFF character that starts a line after blank lines.
- Fixed a build error when reading party members from XP, VX and VX Ace saves.

### CLI

- Release builds now check the package version, run tests and verify packaging tool downloads.
- Validated `--line-separator`, `--line-break` and `--comment-prefix` (and `.rvpacker-metadata` marker values) before applying them atomically with `set_markers`, fixing panics on invalid markers or swapped defaults.
- Plain `read` now preserves recorded file hashes of untouched translation files in `.rvpacker-metadata` instead of clearing them.
- `archive encrypt` deduplicates directories listed under different casings (e.g. `-E data` and `--additional-encrypt-dirs data`) on Windows.
- Resolved game/archive/INI/data directory names case-insensitively and refreshed `source_path` after extracting an archive, so archive-only games with lowercase `data/` work on case-sensitive filesystems.
- `archive encrypt` resolves standard asset directories case-insensitively on case-sensitive filesystems.
- `json generate` and `json write` read `.rvpacker-metadata` for unset format markers and `--read-encoding`.
- Rejected non-ASCII-compatible `readEncoding` values loaded from `.rvpacker-metadata`.
- Refused pre-existing symlinks along extracted destination paths in `archive decrypt` and archive-backed `read`/`json generate`.
- `serde export` and `serde import` apply `.rvpacker-metadata` and CLI format marker overrides (`--line-separator`, `--line-break`, `--comment-prefix`), and `serde import` locks and writes `.txt` files atomically.
- `json generate` and `json write` respect `-o`/`--output-dir`.
- `read` acquires `.rvpacker-lock` around reading and writing `.rvpacker-metadata` atomically.
- `purge` fails when the `translation` directory does not exist instead of creating an empty lock directory.
- Updated `asset` subcommands for `rpgm-asset-decrypter-lib` v6.0.0 (`set_key_from_content`, `validate_content`, `encrypt_in_place`).
- Metadata files without `duplicateMode` now load.
- Index and range values above 65,536 are rejected with an error.
- `--skip-files database` is accepted only for RM2K and fails with an error on other engines.
- `serde import` fails with an error when no file matches the format.
- `archive encrypt` removes its temporary file when it fails.
- `archive decrypt` writes nothing when an entry would escape the output folder, such as with `..` components or absolute paths.
- `archive encrypt -o` now appends the archive filename for non-existent output directories and trailing slashes instead of misinterpreting them as file names.
- `serde export` and `serde import` match file extensions case-insensitively.

## 19.0.1

### serde

- A carriage return at the end of a line is a line ending, so the CSV, XML, JSON, YAML and XLSX exports drop it. Text that ends a line in a carriage return no longer changes on each export and import.

## 19.0.0

### Breaking

- `core::Base::new` uses `DuplicateMode::Allow`, as `Processor` does. Set `duplicate_mode` to `Remove` if you relied on the old default.
- Map and event ids are `u32`, so `Processor::skip_maps`, `Processor::skip_events`, `Base::skip_maps`, `Base::skip_events` and `Base::parse_map_id` use `u32` instead of `u16`. Ids above 65,535 work.
- `content_hash` always uses rapidhash instead of gxhash, so every hash you stored from an earlier version is invalid: the first append after upgrading re-reads every file once, and the new hashes must be stored in place of the old.
- `Mode::Write` with no `output_path` writes to `./output` instead of the current directory.
- `read_encoding: None` used to guess each text's encoding, for XP/VX and RM2K/2003. It now means UTF-8 everywhere, and nothing is guessed. That includes `get_rm2k_entity_name` and `get_rm2k_system_graphic_name`, which decode UTF-8 for `None`. Text that doesn't decode fails with `Error::InvalidText`.
- `Error` has seven new variants: `InvalidText`, `UnmappableText`, `InFile`, `DuplicateSection`, `MapsNotBegun`, `UnsupportedWriteEncoding` and `UnsupportedEngine`. Exhaustive `match` statements need new arms.
- `core::Base::set_write_encoding` returns `Result`, and fails with `Error::UnsupportedWriteEncoding` for an encoding that can only decode, such as UTF-16. `Processor::process` returns the same error for such a `write_encoding`.
- `core::get_entity_values` takes a `read_encoding` after the engine and decodes untagged Marshal text with it.
- `json::generate_file` and `json::generate` take a `read_encoding` for `Scripts`, and `json::write` takes a `write_encoding`. `json::write` with `EngineType::RM2K` returns `Error::UnsupportedEngine` instead of panicking.
- A translation file with two sections of the same id fails with `Error::DuplicateSection`, instead of the second replacing the first.
- The sections of `Scripts` and `plugins.js` are matched to the game's scripts and plugins by name, not position, so inserting or reordering one no longer shifts the translations after it. New entries get ids past the existing ones. A translation file made by an earlier version is matched by its `<!>NAME` lines.
- A trailing `if(...)` on XP/VX/VX Ace text is part of the text instead of being cut off, so existing translations of such lines no longer match. `core::text::ends_with_if_index` is removed.
- VX Ace `\et[n]` speaker codes stay in the source text instead of being cut off, so existing translations of those lines no longer match. Append, then translate them again.
- `set_line_separator`, `set_line_break` and `set_comment_prefix` panic on an empty value or one with a line feed.

### Translation files

- A line before the first `<!>ID` line is logged instead of ignored silently.
- A file saved with a byte order mark, as Notepad does, no longer loses its first section.
- Append keeps what the game no longer has, instead of dropping it: translations of removed entries (under their own `<!>ID` header, not the previous section's), whole sections of removed entries and maps (after the others, unless `BaseFlags::SkipObsolete` is set), and comments after a section's last entry or in a section without entries.
- Files are written through a temporary file, flushed, then renamed, so an interrupted write keeps the previous file. This applies to translation files, game data files and `json` output.

### Reading and writing

- XP/VX text, map names and display names that happen to be valid UTF-8 honour `read_encoding`. A VX Ace string's declared encoding wins over bytes that happen to be valid UTF-8.
- Text that can't be encoded in `write_encoding` fails the file with `Error::UnmappableText`, instead of writing `&#NNNN;`.
- XP/VX message boxes, choices, event text and script names are written as raw bytes, not encoding-tagged strings, and `write_encoding` applies to them.
- Fixed untranslated event text being erased on write, a map's display name being blanked when it has no translation, `shop_talk` lines losing the space after `=`, and a translation that already starts with a VX Ace speaker prefix getting it twice.
- Fixed a map or entry whose only text is a line shared with another one (duplicates removed) being left untranslated on write.
- Fixed the last message box of every XP event list being skipped, and an entry with no name not being processed.
- The game title in `system.txt` is written back for engines that keep it in the system file. A `game_title` still wins, and is written in `write_encoding`.

### Ignore file

- Fixed `BaseFlags::CreateIgnore` rewriting `.rvpacker-ignore` outside a purge.
- Fixed RM2K terms entries not matching when duplicates are removed.
- Fixed a purge with duplicates removed and `BaseFlags::Ignore` writing a collapsed section next to the per-id ones.
- Fixed `?` in a glob matching one byte instead of one character, and a literal `*` in the text consuming a wildcard.
- Lines are listed in a stable order.

### Scripts and plugins

- `plugins.js` is written back with its layout and comments, changing only the translated strings. A `=` in a comment above the list, or a missing `var $plugins`, no longer breaks it.
- Plugin parameters nested more than 256 levels fail with `Error::InvalidPlugins`. They used to fail at 128 levels with `Error::JsonParse`.
- Fixed a quote in a translated script string ending the Ruby literal early. It is escaped now.
- Fixed `plugins.js` not being found for source paths `.` and `..`, and a panic when the path has no parent.

### MV/MZ

- Files are written back with their original formatting, changing only the translated strings, instead of minified, and keep a byte order mark.
- Fixed `MapNNN.json` files left over from deleted maps (`null` in `MapInfos`) being processed.

### RM2K/2003

- Hero names and titles set by events (`Change Hero Name`, `Change Hero Title`) are extracted and translated.
- Message boxes that hold only symbols are no longer extracted, as on the other engines.
- `skip_maps`, `skip_events` and the ignore flags (`BaseFlags::Ignore`, `CreateIgnore`) now work.
- Fixed append dropping the translations of unchanged maps, user comments under a section header moving or duplicating on each append, two consecutive message boxes merging into one entry, and `maps.txt` losing a map's `<!>ID` with `map_events`.
- After a write, `Processor::game_title` holds the translated title from `terms.txt`, for `RPG_RT.ini`. It is no longer forgotten after the first read on the same `Base`.
- `RPG_RT.ldb` and `RPG_RT.lmt` load errors name the file.
- Added `core::Rm2kDatabase`, which loads `RPG_RT.ldb` once for many name lookups.

### Processor and core

- `Processor::process` returns data file parse errors as `Error::InFile`, naming the file. A purge no longer creates an empty output directory.
- `Processor::process` no longer empties `skip_maps` and `skip_events`, so a second call keeps them. A failed run puts `hashes` back, so the next append doesn't skip files that never reached a translation.
- `Base::process_map` before `begin_maps` returns `Error::MapsNotBegun` instead of panicking.
- Fixed `set_line_break` having no effect on `denormalize` once it had been used.
- `filter_other` no longer picks up `Statistics.json` or `Items_backup.json`. The `Game.ini` title is no longer read from a longer key such as `TitleFont=`.
- Added a `gxhash` feature: without it the crate builds without AES-NI/Armv8 crypto and maps and sets use rapidhash.

### json

- `json::generate` checks `Scripts.rb`, not `Scripts.json`, before overwriting without `force`, skips stray files such as `desktop.ini`, and takes separate types for its source and output paths (as do `generate_rm2k` and `write_rm2k`).
- `Scripts.rb` round trips exactly: CRLF line endings and empty scripts are no longer turned into LF and a lone newline. JSON made by an earlier version loses one trailing newline per script that ended with one.
- `json::write_rm2k` warns when `RPG_RT.ldb.json` is missing, since the maps are then written as RPG Maker 2000.

### save

- A file without the `LcfSaveData` header fails with `Error::InvalidSave` instead of reading as an empty RM2K/2003 save.
- `get_save_summary` honours the encoding a VX Ace string declares.

### serde

- CSV and XLSX import fail when a row's `translation_count` is not a number. XML import fails on an `<entry>` with no `<source>`, and keeps comment text that isn't wrapped in CDATA.
- A carriage return at the end of the text survives an export and import.
- The CSV export puts a `'` in front of cells a spreadsheet would read as a formula (starting with `=`, `+`, `-`, `@`, a tab or a carriage return), and the import removes it.
- Fixed an XML export of a comment containing `]]>` being malformed.

### Performance and robustness

- Files are processed in parallel on rayon's pool (wrap calls in `rayon::ThreadPool::install` to limit threads).
- Writing no longer parses maps that have no translation.
- Fixed panics on malformed event commands and event lists in map and other data files. Such commands are skipped.
