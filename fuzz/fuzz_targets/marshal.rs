use encoding_rs::SHIFT_JIS;
use rvpacker_txt_rs_lib::json::{generate_file, write_file};

/// Marshal bytes -> JSON -> Marshal -> JSON must be stable. `Scripts` produces Ruby text, not JSON, so it has no way back.
/// The kind and the codepage of untagged strings come from the last byte, without consuming it, so that any real file
/// is a seed: `% 3` picks the kind, `/ 3 & 1` `Shift_JIS` over UTF-8.
fn main() {
    rvpacker_txt_rs_lib::core::fuzz_warm_up();
    afl::fuzz!(|input: &[u8]| run(input));
}

fn run(input: &[u8]) {
    let selector = input.last().copied().unwrap_or(0);
    let name = ["Actors.rxdata", "Save01.rvdata2", "Scripts.rxdata"][usize::from(selector % 3)];
    let encoding = ((selector / 3) & 1 != 0).then_some(SHIFT_JIS);
    let file = input;

    let Ok(json) = generate_file(file, name, encoding) else {
        return;
    };
    if name.starts_with("Scripts") {
        return;
    }

    let dumped = write_file(&json).expect("own JSON must convert back");
    let json_again = match generate_file(&dumped, name, encoding) {
        // Known limit of marshal-rs's JSON: it drops the wrapper Ruby 1.9 needs around a binary non-ASCII symbol.
        Err(error) if error.to_string().contains("non-ASCII symbol with no encoding") => return,
        result => result.expect("own Marshal output must load"),
    };
    assert!(json == json_again, "JSON is not stable across a Marshal round trip");
}
