use super::{compress_units, decompress_units};

#[test]
fn decompression_stops_at_the_unit_limit() {
    // One repeated unit makes every phrase the one its own code defines; the cycle makes literals and back references.
    for units in [
        vec![u16::from(b'a'); 1000],
        "abcab".repeat(200).encode_utf16().collect(),
    ] {
        let compressed = compress_units(&units);

        assert_eq!(
            decompress_units(compressed.as_bytes(), units.len()).as_deref(),
            Some(units.as_slice())
        );
        assert_eq!(decompress_units(compressed.as_bytes(), units.len() - 1), None);
    }
}

#[test]
fn get_save_summary_rejects_wolf_as_invalid_save() {
    let err = super::get_save_summary(b"not marshal", crate::EngineType::Wolf, None).unwrap_err();
    assert!(matches!(err, crate::Error::InvalidSave), "{err:?}");
}

#[test]
fn from_marshal_falls_back_to_sp_when_mp_is_nil() {
    let mut arena = marshal_rs::Arena::builder();
    let actor_id = arena.push_fixnum(1);
    let mp = arena.push_nil();
    let sp = arena.push_fixnum(42);
    let actor = arena
        .push_object(
            b"Game_Actor".to_vec(),
            &[
                (b"@actor_id".to_vec(), actor_id),
                (b"@mp".to_vec(), mp),
                (b"@sp".to_vec(), sp),
            ],
        )
        .unwrap();
    let nil = arena.push_nil();
    let data = arena.push_array(&[nil, actor]).unwrap();
    let actors = arena
        .push_object(b"Game_Actors".to_vec(), &[(b"@data".to_vec(), data)])
        .unwrap();
    arena.set_root(actors);
    let raw = marshal_rs::dump(&arena);

    let summary = super::get_save_summary(&raw, crate::EngineType::XP, None).unwrap();
    assert_eq!(summary.actors[0].mp, 42);
}

#[test]
fn base64_value_recognizes_padding() {
    assert_eq!(super::base64_value(b'='), Some(64));
}

#[test]
fn from_marshal_rejects_empty_slice() {
    let err = super::from_marshal(&[], None).unwrap_err();
    assert!(matches!(err, crate::Error::InvalidSave), "{err:?}");
}

#[test]
fn from_marshal_rejects_non_save_arena() {
    let mut non_save = marshal_rs::Arena::builder();
    let obj = non_save.push_object(b"Some_Other_Class".to_vec(), &[]).unwrap();
    non_save.set_root(obj);
    let err = super::from_marshal(&[non_save], None).unwrap_err();
    assert!(matches!(err, crate::Error::InvalidSave), "{err:?}");
}

#[test]
fn from_marshal_keeps_first_game_actors_root() {
    // Duplicate Game_Actors roots: the first one wins.
    let make_actors = |hp: i32| {
        let mut arena = marshal_rs::Arena::builder();
        let actor_id = arena.push_fixnum(1);
        let hp_val = arena.push_fixnum(hp);
        let actor = arena
            .push_object(
                b"Game_Actor".to_vec(),
                &[(b"@actor_id".to_vec(), actor_id), (b"@hp".to_vec(), hp_val)],
            )
            .unwrap();
        let nil = arena.push_nil();
        let data = arena.push_array(&[nil, actor]).unwrap();
        let actors = arena
            .push_object(b"Game_Actors".to_vec(), &[(b"@data".to_vec(), data)])
            .unwrap();
        arena.set_root(actors);
        arena
    };
    let summary = super::from_marshal(&[make_actors(111), make_actors(222)], None).unwrap();
    assert_eq!(summary.actors[0].hp, 111);
}

/// Bit-level LZ-string writer in `Decoder`'s LSB-first bit order within each 6-bit base64 digit.
struct TestLzWriter {
    output: Vec<u8>,
    value: u32,
    position: u32,
}

impl TestLzWriter {
    fn new() -> Self {
        Self {
            output: Vec::new(),
            value: 0,
            position: 0,
        }
    }

    fn push_bits(&mut self, bits: u32, count: u32) {
        const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for shift in 0..count {
            self.value = (self.value << 1) | ((bits >> shift) & 1);
            self.position += 1;
            if self.position == 6 {
                self.output.push(ALPHABET[self.value as usize]);
                self.value = 0;
                self.position = 0;
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        while self.position != 0 {
            self.push_bits(0, 1);
        }
        let padded = self.output.len().next_multiple_of(4);
        self.output.resize(padded, b'=');
        self.output
    }
}

/// Builds a stream that exceeds `MAX_DICTIONARY_ENTRIES`. When `emit_backref` is false, every step emits an 8-bit
/// literal (2 dictionary entries per step, hitting the literal-marker cap). When true, one back-reference shifts
/// parity by 1 so the post-push cap is hit instead.
fn build_overflow_dictionary_stream(emit_backref: bool) -> Vec<u8> {
    let mut writer = TestLzWriter::new();
    let mut dict_len = 3usize;
    let mut enlarge_in = 4u32;
    let mut num_bits = 3u32;

    // First literal: 2-bit marker 0, 8-bit unit 'a'.
    writer.push_bits(0, 2);
    writer.push_bits(u32::from(b'a'), 8);
    dict_len += 1; // 4

    let mut did_backref = false;
    while dict_len <= super::MAX_DICTIONARY_ENTRIES + 1 {
        if emit_backref && !did_backref {
            // Back-reference to code 3 (first literal 'a'): adds 1 entry instead of 2, flipping parity.
            writer.push_bits(3, num_bits);
            did_backref = true;
        } else {
            writer.push_bits(0, num_bits);
            writer.push_bits(u32::from(b'a'), 8);
            enlarge_in -= 1;
            dict_len += 1;
            if enlarge_in == 0 {
                enlarge_in = 1 << num_bits;
                num_bits += 1;
            }
        }
        dict_len += 1;
        enlarge_in -= 1;
        if enlarge_in == 0 {
            enlarge_in = 1 << num_bits;
            num_bits += 1;
        }
    }
    writer.finish()
}

#[test]
#[cfg_attr(miri, ignore = "allocates tens of millions of dictionary entries")]
fn decompress_units_enforces_max_dictionary_entries_cap() {
    for emit_backref in [false, true] {
        let stream = build_overflow_dictionary_stream(emit_backref);
        assert_eq!(
            decompress_units(&stream, super::MAX_DECOMPRESSED_UNITS),
            None,
            "emit_backref={emit_backref}"
        );
    }
}
