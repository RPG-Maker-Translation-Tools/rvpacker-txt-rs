# Library examples

Run commands from the repository root. To check every example without running it, use `cargo check --examples`.

`text`, `entity`, `save` and `serde` use in-memory samples. **Use a test copy** for disk operations. For `read`, `write` and `purge`, pass `mvmz` and the MV/MZ data directory or `rm2k` and the 2000/2003 project root. Append the source encoding label for non-UTF-8 RM2K data (for example, `windows-1252`). Keep translations and output separate from the input.

`core_rm2k` accepts a game directory and optional encoding label. It expects `RPG_RT.ldb`, `RPG_RT.lmt`, `Map0001.lmu` and `Map0002.lmu`. Omit the encoding for UTF-8.

## [`basic.rs`](basic.rs)

Extract a VX Ace game's maps and database, then rebuild them. The same flow as the [README](../README.md#usage).

```sh
cargo run --example basic -- Game/Data Game/translation Game/output
```

## [`text.rs`](text.rs)

Set a custom column separator, then pick the last filled translation and convert line breaks for display and storage.

```sh
cargo run --example text
```

## [`entity.rs`](entity.rs)

Read an actor's name and nickname from MV/MZ `Actors.json` in one lookup.

```sh
cargo run --example entity
```

## [`save.rs`](save.rs)

Create a small MV save and read the current map and party gold.

```sh
cargo run --example save
```

## [`serde.rs`](serde.rs)

Edit one translation in JSON while preserving the header and other variants.

```sh
cargo run --example serde
```

## [`read.rs`](read.rs)

Extract text to `translation/`. Shows file filters, event IDs, duplicate handling, encoding and hashes for later updates.

```sh
cargo run --example read -- mvmz Game/www/data Game/translation
cargo run --example read -- rm2k Game2000 Game2000/translation
```

## [`write.rs`](write.rs)

After you edit the translations, rebuild game files in `output/`.

```sh
cargo run --example write -- mvmz Game/www/data Game/translation Game/output
cargo run --example write -- rm2k Game2000 Game2000/translation Game2000/output
```

## [`purge.rs`](purge.rs)

**Remove untranslated entries** and add them to `.rvpacker-ignore`. Back up `translation/` first.

See the [sample ignore file](.rvpacker-ignore) for exact matches and wildcard patterns.

```sh
cargo run --example purge -- mvmz Game/www/data Game/translation
cargo run --example purge -- rm2k Game2000 Game2000/translation
```

## [`core.rs`](core.rs)

Use `core::Base` with VX Ace maps, actors, system and scripts in `Game/Data` and MV/MZ plugins in `Game/www/js/plugins.js`. Shows how multiple maps share `maps.txt`.

```sh
cargo run --example core -- Game/Data
cargo run --example core -- Game/www/js/plugins.js
```

## [`core_rm2k.rs`](core_rm2k.rs)

Read the 2000/2003 map tree, maps and database, then apply a translation in memory.

```sh
cargo run --example core_rm2k -- "C:/Game2000" shift-jis
```

## [`json.rs`](json.rs)

Export VX Ace files from `Game/Data` to `Game/json` as JSON and Ruby, then rebuild them in `Game/json-output`. Also converts individual files.

```sh
cargo run --example json -- Game/Data Game/json Game/json-output
```
