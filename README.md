# rvpacker-txt-rs

> **CLI was permanently moved to a [subdirectory](cli/).**

A Rust library for extracting the translatable text out of RPG Maker 2000/2003/XP/VX/VX Ace/MV/MZ data files (`.ldb`/`.lmt`/`.lmu`, `.rxdata`, `.rvdata`, `.rvdata2`, `.json`) into plain `.txt` files, and writing translated `.txt` files back into the game's original format.

It also ships a `json` module that converts the older engines' binary data files to and from JSON, independent of the translation workflow.

This library backs [RPGMTranslate GUI](https://github.com/RPG-Maker-Translation-Tools/rpgmtranslate-qt) and [rvpacker-txt-rs CLI](cli/). If you just want to translate a game, use one of those; use this crate to build your own tool.

## Installation

Requires Rust 1.89 or newer.

```bash
cargo add rvpacker-txt-rs-lib
```

## Usage

### Extract text and build a translated copy

```rust no_run
use rvpacker_txt_rs_lib::{EngineType, Error, FileFlags, Mode, Processor};
use std::path::Path;

# fn main() -> Result<(), Error> {
let mut processor = Processor {
    mode: Mode::read(),
    file_flags: FileFlags::Map | FileFlags::other(),
    ..Default::default()
};

// Extract text from `C:/Game/Data` into `.txt` files under `C:/Game/translation`.
processor.process(EngineType::VXAce, "C:/Game/Data", "C:/Game/translation", None)?;

// Translate the `.txt` files by hand, then write them back into the game's format.
processor.mode = Mode::Write;
processor.process(
    EngineType::VXAce,
    "C:/Game/Data",
    "C:/Game/translation",
    Some(Path::new("C:/Game/output")),
)?;
# Ok(())
# }
```

Run the read step first. After translating the text files, run the write step and test the rebuilt files in a copy of your game. Use `Mode::Purge` only when you intend to remove untranslated entries.

### Edit VX Ace data as JSON

Export the source data, edit the JSON, then rebuild into a separate directory. Scripts are exported as Ruby source. Existing exports are skipped with `force` set to `false`.

```rust,no_run
use rvpacker_txt_rs_lib::{json::{generate, write}, EngineType, Error};

# fn main() -> Result<(), Error> {
generate("C:/Game/Data", "C:/Game/json", false, None)?;
// After editing the exported files, rebuild them for the original engine.
write("C:/Game/json", "C:/Game/json-output", EngineType::VXAce, None)?;
# Ok(())
# }
```

## Features

`gxhash` makes the crate's [`HashMap`] and [`HashSet`] use gxhash, which needs AES-NI on x86 or the Armv8 crypto extensions. Without it, they use rapidhash. When building with `gxhash` on `x86_64`, pass `RUSTFLAGS="-C target-feature=+aes,+sse2"` (or `-C target-cpu=native`).

The optional `serde-*` features add [`serde`](https://docs.rs/rvpacker-txt-rs-lib/latest/rvpacker_txt_rs_lib/serde/index.html) converters between `.txt` files and other formats:

- `serde-csv` - CSV.
- `serde-xml` - XML.
- `serde-xlsx` - XLSX.
- `serde-yaml` - YAML.

JSON export/import (`export_json`/`import_json`) is always available. See [Serialization](#serialization-converters).

## Concepts

### Engine types

[`EngineType`] selects the binary format and JSON field naming: `MVMZ`, `VXAce`, `VX`, `XP` and `RM2K`. Nothing is auto-detected; the caller supplies it, typically by checking which of `System.json`/`System.rvdata2`/`System.rvdata`/`System.rxdata` exists, or - for `RM2K` - whether `RPG_RT.ldb` exists. [`EngineType::from_extension`] maps a data file's extension to its engine.

### File kinds

[`FileFlags`] selects which files are processed:

- `Map` - `Mapxxx.ext`.
- `System` - the system file. Ignored for RM2K, whose vocabulary is under `Database`.
- `Scripts` - `Scripts.ext` for XP/VX/VX Ace, `plugins.js` (read from `../js` next to the data directory) for MV/MZ. Ignored for RM2K.
- [`FileFlags::other()`] - `Actors`, `Armors`, `Classes`, `CommonEvents`, `Enemies`, `Items`, `Skills`, `States`, `Troops` and `Weapons`. Each of these also has its own flag. For RM2K, `Actors`, `Skills`, `Items`, `Enemies`, `Troops`, `Classes`, `CommonEvents` and `States` select the matching list of `RPG_RT.ldb`; `Armors` and `Weapons` have no list there.
- `Database` - RM2K's vocabulary (`terms.txt`, with the game title as its second section) and RPG Maker 2003 battle command names (`battlecommands.txt`). The other lists of `RPG_RT.ldb` have their own flags above. `RPG_RT.ldb` is read on every RM2K run, because its `system.ldb_id` decides the build to write.

### Text encoding

Reading and writing use separate settings: [`core::Base::set_read_encoding`]/[`core::Base::set_write_encoding`] ([`Processor::read_encoding`]/[`Processor::write_encoding`] at the higher level). Don't assume one codepage fits both.

**Reading.** XP/VX and RM2K text has no in-file encoding tag, so it is read as UTF-8 by default. For XP/VX that is almost always right, since RGSS sets Ruby's `$KCODE` to `"UTF8"`; a game whose text was saved in a legacy codepage is the exception. Text that isn't valid UTF-8 fails the read, so set the codepage once you know it. RM2K text is usually in a legacy codepage, so set it there too; nothing is guessed. VX Ace tags each string with its encoding. The library trusts that tag over `read_encoding` for text that isn't ASCII, and an unrecognized tag falls back to `read_encoding`. MV/MZ files are JSON, so they are always UTF-8 and both settings are ignored for them.

For XP/VX, [`get_ini_title`] helps find the codepage: `Game.ini`'s title is the only non-ASCII field. Decode the returned bytes with each candidate codepage and pick the one that yields sensible text. A purely ASCII title gives no signal. [`get_ini_title_rm2k`] does the same for RM2K's `RPG_RT.ini`, and [`get_system_title`] reads the title out of a `System.json` for MV/MZ.

**Writing defaults to UTF-8 on every engine.** Text that doesn't fit the source codepage (e.g. Russian written into a Shift-JIS game) would otherwise be silently replaced with numeric character references. Set the write encoding only when the translation fits a legacy codepage and the game reads that codepage. A translation the write encoding can't represent fails its file's write, and UTF-16 can't be written at all.

RM2K/2003 display text using the player's "language for non-Unicode programs" setting, not the file's declared encoding. For RM2K/2003, and for an XP/VX exception:

- If the target machine's non-Unicode codepage is UTF-8 (Windows 10 1903+, Region settings → "Beta: Use Unicode UTF-8 for worldwide language support"), the default works.
- Otherwise, set `write_encoding` to the _target language's_ codepage (e.g. Windows-1251 for Russian), and have players match it or run the game through a locale emulator such as Locale Emulator.

VX Ace (RGSS3) is Unicode-native, so the UTF-8 default works without either step.

### Modes

[`Mode`] picks the operation:

- `Mode::read()` (`Mode::Read { append: false, force: false }`) - extract text into `.txt` files. An existing translation file is left alone, and the run logs why. Use `append` or `force` to change that.
- `Mode::Read { append: true, .. }` - `append` keeps existing translations and adds new lines, for a game that received a content update. Files are skipped when their source and extraction inputs match the previous extraction. Persist [`Processor::hashes`] between runs for this to work. With duplicate removal, a change to any map makes append walk the full map set to find lines still used in unchanged maps.
- `Mode::Read { force: true, .. }` - `force` overwrites existing translation files. With `append`, it also bypasses the hash check.
- `Mode::Write` - write translated `.txt` files back into the game's original format.
- `Mode::Purge` - drop translation entries that were never filled in.

In every mode except a plain read, a translation file that doesn't exist is skipped with a warning, rather than failing the whole run.

### Duplicate handling

[`DuplicateMode`] controls repeated source lines. It only affects map and "other" files:

- `Allow` - the default. Each map/event keeps its own entries, so repeated text can have different translations per context.
- `Remove` - every occurrence shares one entry and one translation. Less repetition in the `.txt` files, but no per-context translations. The translation is still written back everywhere the line occurs.

Reads and writes must use the same setting.

## Working with project files

A plain read skips translation files that already exist. Use append mode to pick up new text and keep your translations. Keep the same duplicate handling and encoding for both passes. Run one job per translation directory.

`Mode::Write` creates `Data` for XP, VX and VX Ace, `data` and `js/plugins.js` for MV and MZ, or project files directly in the output directory for RM2K. For RM2K, include `RPG_RT.ldb` and, when processing maps, `RPG_RT.lmt` in the source directory.

Use [the Rust API reference](https://docs.rs/rvpacker-txt-rs-lib/) for processing individual files, maps and save data.

## Translation file format

A `.txt` translation file has three kinds of lines:

1. **Comment** - starts with the comment prefix (`<!>` by default). Leave it as-is.
2. **Translatable comment** - the exception: `{COMMENT_PREFIX}IN-GAME DISPLAYED NAME: Source{LINE_SEPARATOR}Translation`. It names something the player sees, so it is translated.
3. **Translatable line** - `Source{LINE_SEPARATOR}Translation`. Everything before the first separator is source; everything after is translation.

A line can carry several translations: `Source{LINE_SEPARATOR}Translation 1{LINE_SEPARATOR}Translation 2`. Append and purge keep all variants. Game writeback uses the last nonempty variant.

Line breaks in the source are normalized to a marker (`\#` by default). Use the same marker in translations rather than pressing Enter. Dialogue extraction includes blank lines. Older rows that omitted them keep working: append leaves them as they are, and writeback applies them.

Text that holds the line separator or the line break marker itself can't be told apart from the format's own markers. Pick markers the game doesn't use, with [`set_markers`].

How the files are read:

- Lines before the first `{COMMENT_PREFIX}ID` line belong to no section and are ignored, with a warning.
- A section id that appears twice fails the read, and an unreadable id line fails it too.
- A translatable line with no separator is not applied, with a warning. Append and purge keep it in the file like a comment. On write, a line with an empty translation is left untranslated.
- A line repeated within a section is one entry: the last translated copy wins, and the comments of all copies are kept.
- A UTF-8 byte order mark at the start of the file is ignored.
- Other comments you add are kept on append and purge, with the entry that follows them. When a purge removes that entry, they move to the next one it keeps in the section.
- The `{COMMENT_PREFIX}EVENT ID`, `EVENT NAME` and `EVENT POS` lines are generated with `map_events`. With duplicates allowed, an event ID scopes the following rows to that event. An empty event ID resumes map-wide rows. Appending to such a file keeps these lines even with `map_events` off.

Sample `maps.txt` with the default separator, break marker and prefix:

```txt
<!>ID<#>2
<!>NAME<#>City
<!>ORDER<#>157
<!>IN-GAME DISPLAYED NAME: City<#>Translated City
This is sample single-line text<#>This is translated sample single-line text
This is sample\#multiline text<#>This is translated sample\#multiline text
Multiple translations<#>The first one<#>The second one
```

With `DuplicateMode::Remove`, a line that repeats across `{COMMENT_PREFIX}ID` sections is kept only at its first appearance. Translations are still written back to every occurrence. This doesn't apply to system, scripts, plugin or RM2K terms files.

### Customizing the format

The comment prefix, line separator and line break marker are per-project. Set them once at startup, before processing any file:

| Setting | Default | Setter |
| --- | --- | --- |
| Comment prefix | `<!>` | [`set_comment_prefix`] |
| Line separator | `<#>` | [`set_line_separator`] |
| Line break marker | `\#` | [`set_line_break`] |

Use [`set_markers`] to set all three atomically (for instance, when swapping the line separator and line break marker).

These are process-global, not per-`Processor`/`Base`. Don't change them mid-run. Apply the same values on every run against a project, since files written under one set won't parse under another.

## `.rvpacker-ignore`

Lines listed in a `.rvpacker-ignore` file are skipped on read. The file lives in the translation directory, next to the `.txt` files. Set [`BaseFlags::Ignore`] to apply it; a missing file is the same as an empty one. Set [`BaseFlags::CreateIgnore`] on purge to collect untranslated entries into one. An existing file is loaded first and rewritten with the new entries added, and sections left empty are dropped. An unreadable existing file fails the purge before the translation files are changed. It has no effect outside a purge.

[`BaseFlags::SkipObsolete`] only matters on an append read: it drops translation entries, and whole sections, that are no longer in the game files, instead of keeping them at the end of their section.

The file is a sequence of sections. A header names the target file (and, unless duplicates are removed, the entry id); every line until the next header is an entry:

```text
<!>Ignore Entry<#>Items: 1
Torch
Silver shilling
<!>Glob<#>*soul
<!>Ignore Entry<#>Weapons: 1
makeshift2
```

A plain line matches exactly. A line written `<!>Glob<#>pattern` matches as a shell-style pattern: `*` for any run of characters, `?` for one character, everything else literal.

With `DuplicateMode::Remove` the `: id` suffix is ignored on read, and the section applies to the whole file (system, scripts and plugin sections always keep their id). With `DuplicateMode::Allow` the id must match the entry's id. A purge always writes the id, so the same file works under either mode. RM2K headers use the RM2K kind names, such as `Rm2kItems: 1`. There are no comments. Blank lines and lines before the first header are dropped; every other line that isn't a header is an entry.

An ignore file can only deny, so an allowlist (translate only these names) has no equivalent.

[`examples/.rvpacker-ignore`](https://github.com/RPG-Maker-Translation-Tools/rvpacker-txt-rs/blob/main/examples/.rvpacker-ignore) is a worked example.

## Hashing

[`content_hash`] hashes a file's bytes, seeded by the duplicate mode. It always uses rapidhash, so the result is the same on every CPU and whether or not `gxhash` is enabled. [`Processor::hashes`] stores extraction hashes and shared input fingerprints between runs. Persist the whole map per project. Write and purge leave it alone.

## Serialization (converters)

The [`serde`](crate::serde) module converts a translation `.txt` file to and from other formats. Each `export_*` takes the `.txt` content and returns the format, and each `import_*` takes the format and returns `.txt` content:

- `export_json`/`import_json` - always available. An array of entries, each tagged `comment` or `translation`.
- `export_csv`/`import_csv` - `serde-csv`. One row per entry, with the translation count and then each translation as a column. A text cell a spreadsheet would read as a formula (starting with `=`, `+`, `-`, `@`, `\t`, or `\r`) gets a `'` in front, which the import removes, so opening the CSV in Excel can't mangle or run it.
- `export_xlsx`/`import_xlsx` - `serde-xlsx`. The CSV layout, on sheet 1, with every cell stored as text, so none needs the `'`. Export returns the workbook's bytes.
- `export_xml`/`import_xml` - `serde-xml`. An `<entries>` document.
- `export_yaml`/`import_yaml` - `serde-yaml`. The JSON structure in YAML.

Each function's docs give the exact schema. Blank lines are not kept: an exported and re-imported file comes back without them.

## Tests

Tests use default RPG Maker projects for XP, VX, VX Ace, MV and MZ. The RM2K tests use [OFF English Translation 3.0](https://www.mediafire.com/file/sx1kyo89yu0dko1/OFF_English_3.0.zip/file).

## Support

[Me](https://github.com/savannstm), the maintainer of this project, is a poor college student from Eastern Europe.

If you could, please consider supporting us through:

- [Boosty](https://boosty.to/mcdeimos) (has lower fees)
- [Ko-fi](https://ko-fi.com/savannstm)

Even if you don't, we will still continue working on the project anyways.

## License

Licensed under [WTFPL](https://www.wtfpl.net/).
