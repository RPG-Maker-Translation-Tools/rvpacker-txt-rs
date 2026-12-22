# Developer tools

Run from the repository root.

## [`bench_synthetic.rs`](bench_synthetic.rs)

Generates MV/MZ data and reports median, minimum and maximum read and write times. **Each run replaces `target/bench-fixture/`.**

```sh
cargo run --profile opt --example bench_synthetic
cargo run --profile opt --example bench_synthetic -- 0 0 7 50000
```

Arguments after `--` are the map count, events per map, runs and extra unique strings. Defaults are `300 60 7 0`. Use at least one run. The second command measures 50,000 strings of 3 to 8,192 characters without the regular maps.

To compare rapidhash with gxhash, use the same arguments and compiler flags for both builds. On an x86-64 CPU with AES-NI, set `RUSTFLAGS="-C target-feature=+aes,+sse2"` in your environment before running both commands.

```sh
cargo run --profile opt --example bench_synthetic
cargo run --profile opt --features gxhash --example bench_synthetic
```

## [`corpus_harness.rs`](corpus_harness.rs)

Discovers real games across `F:\WOLF` and `~/Documents/{MV,MZ,XP,VX,VXAce}-corpus` programmatically, runs full CLI (`asset`, `archive`, `read`/`write`/`purge`, multi-column translations, `append`/`force-append`, `serde`, `json`) and Wolf library checks in a single temp directory cleaned after every game, and never prints corpus paths or game names.

```sh
cargo build --profile opt -p rvpacker-txt-rs
cargo run --release --example corpus_harness
cargo run --release --example corpus_harness -- --bench
cargo run --release --example corpus_harness -- --only mv --cli target/opt/rvpacker-txt-rs.exe
```

Flags:
- `--cli <path>` — path to `rvpacker-txt-rs` CLI binary (defaults to `target/opt/rvpacker-txt-rs[.exe]`).
- `--only <wolf|mv|mz|xp|vx|vxace>` — run only one corpus.
- `--limit <N>` — cap games per corpus.
- `--bench` — measure read/write totals and medians per corpus instead of running the full test matrix.
- `--fail-fast` — stop on first failure.
- `--log <path>` — mirror output to a log file.
