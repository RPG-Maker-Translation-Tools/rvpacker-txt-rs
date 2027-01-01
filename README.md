# rvpacker-txt-rs

Extract game dialogue and database text into editable `.txt` files, then rebuild translated game files from Rust. Supports RPG Maker 2000 through MZ and unpacked Wolf RPG Editor projects.

If you just want to use it on a game, use:

- [Command line interface](https://github.com/RPG-Maker-Translation-Tools/rvpacker-txt-rs/blob/main/cli/README.md)
- [RPGMTranslate GUI](https://github.com/RPG-Maker-Translation-Tools/rpgmtranslate-qt) - full-blown RPG Maker translation tool.

## Releases

Download the Windows or Linux bundle from [Releases](https://github.com/rpg-maker-translation-tools/rvpacker-txt-rs/releases).

## Installation

Requires Rust 1.89 or newer.

```sh
cargo add rvpacker-txt-rs-lib
```

### Features

| Feature | Gives you |
| --- | --- |
| _(none)_ | Every engine, with JSON translation exchange. |
| `serde-csv` | CSV translation export and import. |
| `serde-xlsx` | XLSX translation export and import. |
| `serde-xml` | XML translation export and import. |
| `serde-yaml` | YAML translation export and import. |
| `gxhash` | Maps and sets hash with gxhash instead of rapidhash. |

Export and import omit blank lines. `gxhash` requires AES-NI on x86 or Armv8 crypto extensions. On x86-64 set `RUSTFLAGS="-C target-feature=+aes,+sse2"`. `content_hash` stays the same across builds.

## Usage

### Extract and rebuild a game

Use `Processor` for a directory on disk. This VX Ace example selects maps and database entries. Omit `file_flags` to process all supported files, including system text and scripts.

```rust,no_run
use rvpacker_txt_rs_lib::{EngineType, Error, FileFlags, Mode, Processor};
use std::path::Path;

fn main() -> Result<(), Error> {
    let mut project = Processor {
        file_flags: FileFlags::Map | FileFlags::other(),
        ..Processor::new(Mode::read())
    };
    let source = "Game/Data";
    let translations = "Game/translation";

    project.process(EngineType::VXAce, source, translations, None)?;

    // Run this part after editing the translation files.
    project.mode = Mode::Write;
    project.process(EngineType::VXAce, source, translations, Some(Path::new("Game/output")))?;
    Ok(())
}
```

Edit the [translation rows](#translation-file-format) between passes. Reuse the same markers, duplicate mode and source encoding. Run one job per translation directory. Test the rebuilt files in a **copy** of the game.

### Examples and tests

- [Examples guide](https://github.com/RPG-Maker-Translation-Tools/rvpacker-txt-rs/blob/main/examples/README.md)
- [Test guide](https://github.com/RPG-Maker-Translation-Tools/rvpacker-txt-rs/blob/main/tests/README.md)

### Choose the source directory

Pass the engine explicitly. `EngineType::from_extension("rvdata2")` returns `Some(EngineType::VXAce)`. The source directory holds, and rebuilt files land in the output directory:

- `XP`, `VX`, `VXAce`: `.rxdata`, `.rvdata` or `.rvdata2` files. Written to `Data/`.
- `MVMZ`: `System.json` in `data/`, with plugins in the adjacent `js/`. Written to `data/` and `js/plugins.js`.
- `RM2K`: `RPG_RT.ldb` and, for maps, `RPG_RT.lmt` and `MapNNNN.lmu`. Written directly to the output directory.
- `Wolf`: the unpacked `Data/` contents, including `BasicData/` and `.mps` maps. Written to `Data/`.

Combine `FileFlags` with `|`. Use `Map` for maps, `System` for system text and `Scripts` for Ruby scripts or MV/MZ plugins. `other()` groups actors, armors, classes, common events, enemies, items, skills, states, troops and weapons. Each has its own flag.

- **2000/2003** uses `Database` for vocabulary, the game title in `terms.txt` and 2003 battle commands. Select other lists individually or with `other()`. Armors, weapons, system and scripts have no separate files. To update `RPG_RT.ini`, supply the source `game_title` before writing and save the returned title yourself.
- **Wolf** uses `Map`, `CommonEvents`, `Database` and `System`.

### Update an existing translation

`Processor::mode` selects the operation. A forced read without `append` **replaces existing translations**.

Append, write and purge skip missing translation files. Use a plain read to create them. Append keeps obsolete entries unless you set `BaseFlags::SkipObsolete`.

Save and restore the entire `Processor::hashes` map per project to skip unchanged inputs. With duplicate removal, changing one map can require checking all maps.

### Text encoding

Set `Processor::read_encoding` for the source and `write_encoding` for the target independently. Invalid source text or unrepresentable translations fail the operation. UTF-16 output is unsupported.

- **MV/MZ** is always UTF-8.
- **VX Ace** string tags take precedence. UTF-8 output works by default.
- **XP/VX**: start with UTF-8. For legacy games, try decoding the bytes from `get_ini_title` with candidate codepages.
- **2000/2003** usually needs a legacy source codepage. Check `get_ini_title_rm2k`. UTF-8 output requires a compatible system locale. Otherwise choose the target language's codepage and match it on the player's system or locale emulator.
- **Wolf** UTF-8 files stay UTF-8. Legacy files default to Shift-JIS.

An ASCII-only title cannot identify a codepage. For MV/MZ, `get_system_title` reads the title from `System.json`.

### Translation file format

```text
<!>ID<#>2
<!>NAME<#>City
Welcome!<#>¡Bienvenidos!
First floor\#Second floor<#>Primera planta\#Segunda planta
```

Edit the text **after** `<#>`. Leave it empty to keep the original. Use `\#` for a line break. Keep `<!>` headers intact.

If the game contains a literal marker, choose unused strings with `set_markers` **before processing**. Markers are process-wide.

To exclude rows, place `.rvpacker-ignore` beside the translations and set `BaseFlags::Ignore` on read.

The [format reference](https://github.com/RPG-Maker-Translation-Tools/rvpacker-txt-rs/blob/main/docs/FORMAT.md) covers variants, duplicate modes, sections and the ignore file.

## Support

[Me](https://github.com/savannstm), the maintainer of this project, is a poor college student from Eastern Europe.

If you could, please consider supporting us through:

- [Boosty](https://boosty.to/mcdeimos) (has lower fees)
- [Ko-fi](https://ko-fi.com/savannstm)

Even if you don't, we will still continue working on the project anyways.

## License

Choose [WTFPL](https://www.wtfpl.net/) if you want freedom or [0BSD](https://github.com/RPG-Maker-Translation-Tools/rvpacker-txt-rs/blob/main/LICENSE-0BSD) if you have a lawyer.
