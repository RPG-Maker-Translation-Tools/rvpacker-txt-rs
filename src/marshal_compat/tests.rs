use super::*;

#[test]
fn set_string_replaces_marshal_object_member() {
    let mut arena = Arena::builder();
    let name = arena.push_string("Old".to_owned());
    let actor = arena
        .push_object(b"RPG::Actor".to_vec(), &[(b"@name".to_vec(), name)])
        .unwrap();
    arena.set_root(actor);
    let bytes = marshal_rs::dump(&arena);

    let mut data = RpgmData::from_marshal(&bytes, EngineType::VXAce).unwrap();
    let mut root = data.root();
    let mut field = root.member("name").unwrap();
    field.set_string("New".to_owned());
    assert_eq!(field.utf8_str(), Some("New"));

    let saved = data.into_bytes();
    let reloaded = marshal_rs::load(&saved).unwrap();
    assert_eq!(
        ValueRef::root(&reloaded).get("name").and_then(|v| v.as_str()),
        Some("New")
    );
}

#[test]
fn utf8_str_rejects_ascii_byte_utf16_strings() {
    for (bytes, enc_name) in [(b"A\x00".as_slice(), b"UTF-16LE".as_slice()), (b"\x00A", b"UTF-16BE")] {
        let mut arena = Arena::builder();
        let val = arena.push_str_with_encoding_name(bytes.to_vec(), enc_name);
        arena.set_root(val);
        let dumped = marshal_rs::dump(&arena);

        let mut data = RpgmData::from_marshal(&dumped, EngineType::VXAce).unwrap();
        let root = data.root();
        assert_eq!(root.utf8_str(), None);
    }
}
