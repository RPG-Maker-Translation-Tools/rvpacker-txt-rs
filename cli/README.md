# rvpacker-txt-rs CLI

Extract RPG Maker text, edit it in plain files or a spreadsheet, and build translated game files.

[Download a release](https://github.com/RPG-Maker-Translation-Tools/rvpacker-txt-rs/releases) · [Rust library](../README.md) · [GUI editor](https://github.com/RPG-Maker-Translation-Tools/rpgmtranslate-qt) · [README на русском](README-ru.md)

Extract `rvpacker-txt-rs-cli-x86_64-unknown-linux-gnu.tar.xz` on Linux or `rvpacker-txt-rs-cli-x86_64-pc-windows-msvc.7z` on Windows. Release binaries require an [x86-64-v2](https://en.wikipedia.org/wiki/X86-64#Microarchitecture_levels) CPU with AES-NI. You can also [build from source](#build-from-source).

Run `rvpacker-txt-rs --help` or `rvpacker-txt-rs <command> --help` for options. Use `-v` for more logging or `-q` for less.

## Translate a game

### 1. Find the input folder

The CLI detects the engine. Point `-i` at:

- **2000 / 2003:** the game folder, with `RPG_RT.ldb`, `RPG_RT.lmt` and `MapNNNN.lmu`.
- **XP / VX / VX Ace:** the game folder, with `Data/` or `Game.rgssad`, `Game.rgss2a`, `Game.rgss3a`.
- **MV / MZ:** the folder containing `data/` and `js/`, often `www/`, with `data/System.json`.

If only an archive is present, `read` and `json generate` unpack it **in the input folder**, even with `-o`. For legacy filenames, check [encoding settings](#text-encoding) before extraction.

### 2. Extract and edit

```sh
rvpacker-txt-rs read -i "C:/Game"
```

Open `C:/Game/translation/*.txt`. Fill in the right side of `<#>`, keeping the original text and headers intact. Here is a translated example.

```text
<!>ID<#>2
<!>NAME<#>City
<!>IN-GAME DISPLAYED NAME: City<#>Ciudad
Welcome!<#>¡Bienvenidos!
First floor\#Second floor<#>Primera planta\#Segunda planta
```

- Leave a translation empty to keep the original. If a row has several translations, the last nonempty one wins.
- Use `\#` for line breaks. Leave `<!>` comments alone except for the displayed name shown above.
- For spreadsheet editing, use [`serde`](#edit-translations-in-another-format). See the [full file format](../docs/FORMAT.md#translation-file-format) for section and duplicate rules.

### 3. Build and test

```sh
rvpacker-txt-rs write -i "C:/Game"
```

Copy the contents of `C:/Game/output/` over the corresponding files in a **test copy** of the game. The output contains rebuilt files, so keep the rest of the game.

`-i` (`--input-dir`) defaults to the current directory. To keep your work elsewhere, pass the **same** `-o` (`--output-dir`) on each command. For example, `-o "C:/Work"` puts translations in `C:/Work/translation/` and rebuilt files in `C:/Work/output/`.

## Update or clean up translations

After a game update, run `rvpacker-txt-rs read -r append -i "C:/Game"`. Run a plain `read` as well if the update adds a new file kind with no translation file yet.

- `read` creates missing translation files and leaves existing ones alone.
- `read -r append` merges new text into existing files and skips unchanged inputs. It keeps obsolete entries unless you pass `--skip-obsolete` (`--so`).
- `read -r force-append` merges again even when the inputs appear unchanged.
- `read -r force` **replaces translation files** after confirmation. Back up your work first.
- `purge` removes untranslated entries. Add `--create-ignore` to collect them in `translation/.rvpacker-ignore`.
- `read --ignore` excludes matching rows during extraction. Combine with `-r append` for existing files. A missing ignore file counts as empty.

`-r` also accepts `--read-mode` or `--mode`. See the [ignore file syntax](../docs/FORMAT.md#rvpacker-ignore) and [example](../examples/.rvpacker-ignore).

### Choose what to translate

Use these options with `read`, `write` and `purge`. Repeat the same filters on each pass.

- `-s`, `--skip-files`, `--skip` skips entire file kinds: `-s scripts,system`.
- `--skip-maps`, `--sm` skips map IDs or ranges: `--sm 0,1,5-8`.
- `--skip-events`, `--se` skips entries by file kind and ID, not map events: `--se "commonevents:1,4;items:2"`.
- `-d`, `--duplicate-mode`, `--dup-mode` with `remove` shares one translation for repeated lines within a file. The default `allow` keeps separate contexts.

File names are case-insensitive and must match exactly. For `-s`, use `map`, `actors`, `armors`, `classes`, `commonevents`, `enemies`, `items`, `skills`, `states`, `system`, `troops`, `weapons`, `scripts` (also `plugins`) or `database` (2000/2003 only).

### Project settings

`read` saves settings and hashes in `translation/.rvpacker-metadata`. Keep it with your translations. Explicit options take priority over saved values, followed by defaults.

- Use `read -m` (`--map-events`) to record event IDs, names and positions. Append preserves existing event headers.
- If the game uses a marker as literal text, choose another with `--line-separator`, `--line-break` or `--comment-prefix` on the first read.
- Changing saved markers or duplicate mode requires `read -r force`. **Back up the translation directory first.**

## Text encoding

Start with UTF-8. If a 2000/2003 or XP/VX game fails to decode, try reading the title from `Game.ini` or `RPG_RT.ini` before extracting.

```sh
rvpacker-txt-rs read -i "C:/Game" --probe-ini-title shift-jis
rvpacker-txt-rs read -i "C:/Game" --read-encoding shift-jis --use-ini-title
```

The first command only prints the title. Try another encoding if it looks wrong. An ASCII-only title gives no clue. The second command extracts text and uses the decoded title.

- `--read-encoding` decodes untagged source text and is saved for later translation runs. VX Ace usually declares its encoding.
- `--write-encoding` goes on **every write** when the target game needs a legacy codepage. Otherwise output is UTF-8. Characters outside the chosen codepage fail the write.
- `--archive-read-encoding` decodes archive filenames during automatic extraction. It defaults to the source encoding, isn't saved, and skips undecodable names with a warning.

Use labels such as `shift-jis`, `gb18030`, `euc-kr`, `big5` or `windows-1251`. UTF-16 is rejected. For 2000/2003, match the output encoding to the player's system locale or locale emulator. Windows' UTF-8 system locale also supports UTF-8 output.

**2000/2003 game title** - After `read --use-ini-title`, translate the Game Title row in `terms.txt`. When the title changes, `write` saves the updated `output/RPG_RT.ini` using the output encoding.

## Edit translations in another format

```sh
rvpacker-txt-rs serde export xlsx -i "C:/Game"
rvpacker-txt-rs serde import xlsx -i "C:/Game"
```

Edit the exported files in `serde/` between commands. **Import replaces matching files in `translation/`.** Back up edits made there first. Blank lines are lost on conversion.

Use `xlsx` or `csv` for a row per entry with one column per translation, `json` or `yaml` for tagged entries, or `xml` for an XML document. See [format details](https://docs.rs/rvpacker-txt-rs-lib/latest/rvpacker_txt_rs_lib/serde/).

## Edit game data as JSON

```sh
rvpacker-txt-rs json generate -i "C:/Game"
rvpacker-txt-rs json write -i "C:/Game"
```

Edit `json/` between commands. Rebuilt game data goes to `json-output/`. Generation skips existing exports unless you pass `-r force`.

- XP/VX/VX Ace scripts export as `Scripts.rb`. Keep the script headers.
- 2000/2003 files keep their extensions, for example `RPG_RT.ldb.json` and `RPG_RT.lmt.json`.
- MV/MZ data is already JSON. Generation skips it and `json write` rejects it.

## Work with assets and archives

### MV/MZ images and audio

```sh
rvpacker-txt-rs asset decrypt -i "C:/Game/www/img/pictures" -o "C:/Pictures"
rvpacker-txt-rs asset extract-key -f "C:/Game/www/data/System.json"
rvpacker-txt-rs asset encrypt -i "C:/Pictures" -E mz -e KEY
```

Replace `KEY` with the extracted key and choose `mv` or `mz`. These commands handle PNG, OGG and M4A files directly inside one folder. Use `-f` for one file. Decryption infers the key and skips existing outputs unless you pass `--force`. **Encryption overwrites existing output.**

### XP/VX/VX Ace archives

```sh
rvpacker-txt-rs archive decrypt -i "C:/Game" -o "C:/Unpacked"
rvpacker-txt-rs archive encrypt -i "C:/Unpacked" -e vxace -o "C:/Game/Game.rgss3a"
```

- Decrypt accepts an archive or its directory. Use `-d` (`--decrypt-files`) with colon-separated entry names to extract selected files.
- Encrypt packs `data` and `graphics` by default and asks before replacing an archive. Choose `xp`, `vx` or `vxace`. Change folders with `-E` or `--additional-encrypt-dirs`.
- Use `--encoding shift_jis` on either command for Japanese filenames in older archives.

## Build from source

With Rust 1.89 or newer, run the following from the repository root.

```sh
cargo build --release -p rvpacker-txt-rs
```

The executable is in `target/release/`. Use `--no-default-features` for the system allocator instead of mimalloc. Optional `--features gxhash` requires AES-NI or Armv8 crypto extensions. On x86-64 set `RUSTFLAGS="-C target-feature=+aes,+sse2"`.
