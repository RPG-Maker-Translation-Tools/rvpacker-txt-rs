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
