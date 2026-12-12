//! Generates a large synthetic MV/MZ game, then times a full read and a full write of it.
//!
//! Run once per hasher and compare:
//!   cargo run --profile opt --example `bench_synthetic`
//!   cargo run --profile opt --features gxhash --example `bench_synthetic`
//! (`RUSTFLAGS="-C target-cpu=native"` or `+aes` is needed for gxhash.)
//! Args: [maps=300] [`events_per_map=60`] [runs=7] [`stress_strings=0`]
//! e.g. `-- 0 0 7 50000` for only ~50k unique strings of 3..8192 chars.

// The sizes printed and generated here are far inside `f64`'s exact range.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use rvpacker_txt_rs_lib::{EngineType, Error, FileFlags, Mode, Processor};
use std::{
    env::args,
    fmt::Write as _,
    fs::{create_dir_all, read_dir, read_to_string, remove_dir_all, write},
    path::Path,
    time::Instant,
};

fn main() -> Result<(), Error> {
    let mut argv = args().skip(1).map(|arg| arg.parse::<usize>().unwrap());
    let maps = argv.next().unwrap_or(300);
    let events = argv.next().unwrap_or(60);
    let runs = argv.next().unwrap_or(7);
    let strings = argv.next().unwrap_or(0);

    let root = Path::new("target/bench-fixture");
    let data = root.join("data");
    let translation = root.join("translation");
    let output = root.join("output");
    if root.exists() {
        remove_dir_all(root).unwrap();
    }
    create_dir_all(&data).unwrap();

    let bytes = generate(&data, maps, events, strings);
    println!(
        "hasher: {} | fixture: {maps} maps x {events} events, {:.1} MiB",
        if cfg!(feature = "gxhash") { "gxhash" } else { "default" },
        bytes as f64 / 1_048_576.0
    );

    let mut read_times = Vec::new();
    let mut write_times = Vec::new();
    for _ in 0..runs {
        let _ = remove_dir_all(&translation);
        let _ = remove_dir_all(&output);

        let mut reader = Processor {
            mode: Mode::read(),
            file_flags: FileFlags::Map | FileFlags::System | FileFlags::other(),
            ..Default::default()
        };
        let start = Instant::now();
        reader.process(EngineType::MVMZ, &data, &translation, None)?;
        read_times.push(start.elapsed().as_secs_f64() * 1000.0);

        // Fill every empty translation so the write has real work to do.
        for entry in read_dir(&translation).unwrap() {
            let path = entry.unwrap().path();
            let text = read_to_string(&path).unwrap();
            let mut out = String::with_capacity(text.len() * 2);
            for line in text.lines() {
                match line.strip_suffix("<#>") {
                    Some(source) => writeln!(out, "{source}<#>T: {source}").unwrap(),
                    None => writeln!(out, "{line}").unwrap(),
                }
            }
            write(path, out).unwrap();
        }

        let mut writer = Processor {
            mode: Mode::Write,
            file_flags: FileFlags::Map | FileFlags::System | FileFlags::other(),
            ..Default::default()
        };
        let start = Instant::now();
        writer.process(EngineType::MVMZ, &data, &translation, Some(&output))?;
        write_times.push(start.elapsed().as_secs_f64() * 1000.0);
    }

    report("read ", &mut read_times);
    report("write", &mut write_times);
    Ok(())
}

fn report(label: &str, times: &mut [f64]) {
    times.sort_by(f64::total_cmp);
    println!(
        "{label}: median {:.1} ms | min {:.1} ms | max {:.1} ms",
        times[times.len() / 2],
        times[0],
        times[times.len() - 1]
    );
}

/// Writes the fixture and returns its size in bytes. Every 4th line repeats across maps so duplicate handling is exercised.
fn generate(data: &Path, maps: usize, events: usize, strings: usize) -> usize {
    let extra_maps = strings.div_ceil(1000);
    let mut total = 0;
    let mut put = |name: &str, content: String| {
        total += content.len();
        write(data.join(name), content).unwrap();
    };

    let mut infos = String::from("[null");
    for id in 1..=maps + extra_maps {
        write!(
            infos,
            ",{{\"id\":{id},\"name\":\"Area {id}\",\"order\":{id},\"parentId\":0}}"
        )
        .unwrap();
    }
    infos.push(']');
    put("MapInfos.json", infos);

    for map in 1..=maps {
        let mut json = format!("{{\"displayName\":\"Region {map}\",\"events\":[null");
        for event in 1..=events {
            write!(
                json,
                ",{{\"id\":{event},\"name\":\"EV{event:03}\",\"x\":{},\"y\":{},\"pages\":[{{\"list\":[",
                event % 50,
                event % 40
            )
            .unwrap();
            for line in 0..6 {
                let key = if line % 4 == 0 { 0 } else { map * 1000 + event };
                write!(
                    json,
                    "{{\"code\":101,\"parameters\":[\"\",0,0,2]}},{{\"code\":401,\"parameters\":[\"Dialogue \
                     {key}-{line}: the quick brown fox jumps over the lazy dog.\"]}},"
                )
                .unwrap();
            }
            json.push_str("{\"code\":102,\"parameters\":[[\"Yes\",\"No\"],1]},{\"code\":0,\"parameters\":[]}]}]}");
        }
        json.push_str("]}");
        put(&format!("Map{map:03}.json"), json);
    }

    put(
        "System.json",
        String::from(
            r#"{"gameTitle":"Synthetic","currencyUnit":"G","terms":{"basic":["Level","Lv"],"commands":["Fight","Escape"],"params":["Max HP"],"messages":{"victory":"%1 was victorious!"}}}"#,
        ),
    );
    // `strings` unique dialogue lines (1000 per map), log-uniformly sized from 3 to 8192 chars.
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    for map in maps + 1..=maps + extra_maps {
        let mut json = String::from(r#"{"displayName":"Stress","events":[null"#);
        for event in 1..=50 {
            write!(
                json,
                r#",{{"id":{event},"name":"EV{event:03}","x":1,"y":1,"pages":[{{"list":["#
            )
            .unwrap();
            for line in 0..20 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let len = (3.0 * (8192.0_f64 / 3.0).powf((state >> 11) as f64 / (1u64 << 53) as f64)) as usize;
                let mut text = format!("{map}-{event}-{line} ");
                while text.len() < len {
                    text.push_str("lorem ipsum dolor sit amet ");
                }
                text.truncate(len.max(3));
                write!(json, r#"{{"code":401,"parameters":["{text}"]}},"#).unwrap();
            }
            json.push_str(r#"{"code":0,"parameters":[]}]}]}"#);
        }
        json.push_str("]}");
        put(&format!("Map{map:03}.json"), json);
    }

    for file in [
        "CommonEvents",
        "Troops",
        "Tilesets",
        "Animations",
        "Classes",
        "Actors",
        "Items",
        "Weapons",
        "Armors",
        "Skills",
        "Enemies",
        "States",
    ] {
        let mut json = String::from("[null");
        for id in 1..=2000 {
            write!(
                json,
                ",{{\"id\":{id},\"name\":\"{file} {id}\",\"nickname\":\"nick {id}\",\"description\":\"Description of \
                 {file} {id}.\\nSecond line.\",\"note\":\"\"}}"
            )
            .unwrap();
        }
        json.push(']');
        put(&format!("{file}.json"), json);
    }
    total
}
