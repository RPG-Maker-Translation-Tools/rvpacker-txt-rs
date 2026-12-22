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
