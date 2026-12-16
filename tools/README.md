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
