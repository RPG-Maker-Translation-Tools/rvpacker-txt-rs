# Library tests

Run commands from the repository root. The standard suite uses bundled fixtures. Only the [Wolf game checks](#wolf-rpg-editor-games) need external game folders.

| Goal | Command |
| --- | --- |
| Run unit tests, integration tests and doctests | `cargo test -p rvpacker-txt-rs-lib` |
| Run only the unit tests under `src/` | `cargo test --lib` |
| Run one integration suite | `cargo test --test maps` |
| List tests in a suite | `cargo test --test save -- --list` |
| Run one named test | `cargo test --test save mvmz_summary -- --exact` |
| Run documentation examples | `cargo test --doc` |

For any suite below, use the filename without `.rs` after `--test`.

## Choose an integration suite

### Translation files and settings

| Suite | What it checks |
| --- | --- |
| [text.rs](text.rs) | Line breaks, translation columns, symbol filtering and ignore-file wildcard matching. |
| [format.rs](format.rs) | Ignore sections, filenames, game titles and serialized option values. |
| [config.rs](config.rs) | Marker setters, getters and validation. |
| [custom_markers.rs](custom_markers.rs) | Extraction and writeback with custom separators, line breaks and comment prefixes. |
| [serde.rs](serde.rs) | Translation file export, import and malformed input across [enabled formats](#optional-features). |

Marker settings apply to the whole process. Keeping `config` and `custom_markers` in separate test binaries isolates their changes.

### Game files and processing

| Suite | What it checks |
| --- | --- |
| [lifecycle.rs](lifecycle.rs) | End-to-end `Processor` runs on bundled XP, VX, VX Ace, MV and MZ projects. Uses `target/lifecycle/` for scratch files. |
| [roundtrip.rs](roundtrip.rs) | Extracting, editing, writing and purging small MV/MZ JSON samples in memory. |
| [maps.rs](maps.rs) | Translations landing by map and event id, map caching, display names, ordering and skipped maps. |
| [marshal_extraction.rs](marshal_extraction.rs) | Ruby Marshal text extraction, event scopes, XP and VX Ace strings and malformed data. |
| [scripts_and_plugins.rs](scripts_and_plugins.rs) | Ruby script decoding and filtering, plugin parameters and system titles. |
| [json.rs](json.rs) | Binary game data converted to JSON and back, including Ruby script exports and 2000/2003 data. |
| [rm2k.rs](rm2k.rs) | 2000/2003 database, map tree and map processing using [OFF English Translation 3.0](https://www.mediafire.com/file/sx1kyo89yu0dko1/OFF_English_3.0.zip/file) data bundled in `tests/RM2K/`. |
| [save.rs](save.rs) | MV compression, cross-engine save summaries and invalid or missing fields. |
| [wolf_real_games.rs](wolf_real_games.rs) | Byte-for-byte writeback and translated text recovery from [local Wolf games](#wolf-rpg-editor-games). |

### Errors and regressions

| Suite | What it checks |
| --- | --- |
| [processor_errors.rs](processor_errors.rs) | Errors identify the affected file, failed runs preserve hashes and failed writes avoid partial output. |
| [regressions.rs](regressions.rs) | Previously reported bugs and inputs that triggered crashes during fuzzing. Runs without a fuzzing toolchain. |

## Optional features

JSON translation conversion is always enabled. To test CSV, XML, XLSX and YAML together, run the following. Drop `--test serde` to run the full suite with these features.

```sh
cargo test --test serde --features serde-csv,serde-xml,serde-xlsx,serde-yaml
```

The `gxhash` unit tests require AES-NI on x86 or Armv8 crypto extensions. On x86-64, set `RUSTFLAGS="-C target-feature=+aes,+sse2"` in your environment before running `cargo test --lib --features gxhash hasher::tests`.

## Wolf RPG Editor games

Set `WOLF_TEST_GAMES` to one or more game folders separated by semicolons, even on Unix. Without it the test returns successfully **without checking any games**.

```powershell
$env:WOLF_TEST_GAMES = 'F:/Games/First;F:/Games/Second'
cargo test --release --test wolf_real_games -- --nocapture
```

```sh
WOLF_TEST_GAMES="./games/first;./games/second" cargo test --release --test wolf_real_games -- --nocapture
```

The test unpacks each game into a temporary directory. It writes the original text back and compares files byte for byte. It then marks every translation and extracts the rebuilt files again to verify the marks survived.

## Regenerate fixtures

The generated files are checked in. Run these Ruby scripts only when changing the fixtures. They overwrite files beside each script. Update the corresponding test expectations at the same time.

| Command | Generated data | Verify with |
| --- | --- | --- |
| `ruby tests/fixtures/saves/generate.rb` | XP and VX Ace saves | `cargo test --test save` |
| `ruby tests/fixtures/vxace-text/generate.rb` | VX Ace `Map001.rvdata2` and `MapInfos.rvdata2` | `cargo test --test marshal_extraction vxace_text` |
