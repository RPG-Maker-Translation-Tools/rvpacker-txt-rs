use super::{JsonDoc, NodeId};
use proptest::{collection::btree_map, prelude::*, test_runner::Config as ProptestConfig};
use serde_json::Value;

// Scalars, arrays and objects. Floats are left out, since `JsonDoc` has no accessor for them.
fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        any::<String>().prop_map(Value::String),
    ];

    leaf.prop_recursive(4, 48, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            btree_map(any::<String>(), inner, 0..4).prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

// `JsonDoc` gives no kind for an object, and `members` is empty for every node that isn't one, so an object is any
// node that is neither a scalar nor an array.
fn is_object(doc: &JsonDoc, id: NodeId) -> bool {
    !doc.is_null(id)
        && !doc.is_array(id)
        && doc.as_bool(id).is_none()
        && doc.as_i64(id).is_none()
        && doc.as_str(id).is_none()
}

// Whether the node at `id` reads back as `value`, through the same accessors the rest of the crate uses.
fn holds(doc: &JsonDoc, id: NodeId, value: &Value) -> bool {
    match value {
        Value::Null => doc.is_null(id),
        Value::Bool(expected) => doc.as_bool(id) == Some(*expected),
        Value::Number(number) => doc.as_i64(id) == number.as_i64(),
        Value::String(expected) => doc.as_str(id) == Some(expected.as_str()),
        Value::Array(items) => {
            doc.is_array(id)
                && doc.len(id) == items.len()
                && items
                    .iter()
                    .enumerate()
                    .all(|(index, item)| doc.at(id, index).is_some_and(|child| holds(doc, child, item)))
        }
        Value::Object(map) => {
            if !is_object(doc, id) {
                return false;
            }

            let mut members = doc.members(id);
            let matches = map.iter().all(|(key, item)| {
                members
                    .next()
                    .is_some_and(|(name, child)| name == key.as_str() && holds(doc, child, item))
            });
            matches && members.next().is_none()
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(if cfg!(miri) { 1 } else { 256 }))]

    // Every document `serde_json` writes reads back as the value it was written from.
    #[test]
    fn parser_reads_what_serde_json_writes(value in json_value()) {
        let text = serde_json::to_vec(&value).unwrap();
        let doc = JsonDoc::parse(text).unwrap();
        prop_assert!(holds(&doc, doc.root(), &value));
    }
}

#[test]
fn reads_and_splices_without_touching_the_rest() {
    let source = br#"{ "a": [1, -2.5e3, true, null], "b" : "x\"y\u00e9\ud83d\ude00", "c": "plain" }"#;
    let mut doc = JsonDoc::parse(source.to_vec()).unwrap();
    let root = doc.root();

    let a = doc.member(root, "a").unwrap();
    assert_eq!(doc.len(a), 4);
    assert_eq!(doc.as_i64(doc.at(a, 0).unwrap()), Some(1));
    assert_eq!(doc.as_i64(doc.at(a, 1).unwrap()), None);
    assert_eq!(doc.as_bool(doc.at(a, 2).unwrap()), Some(true));
    assert!(doc.is_null(doc.at(a, 3).unwrap()));
    assert_eq!(doc.as_str(doc.member(root, "b").unwrap()), Some("x\"yé😀"));

    let c = doc.member(root, "c").unwrap();
    doc.set_string(c, "new \"line\"\n\u{8}\u{c}\u{1}".to_owned());
    assert_eq!(doc.as_str(c), Some("new \"line\"\n\u{8}\u{c}\u{1}"));

    let written = String::from_utf8(doc.into_bytes()).unwrap();
    assert_eq!(
        written,
        r#"{ "a": [1, -2.5e3, true, null], "b" : "x\"y\u00e9\ud83d\ude00", "c": "new \"line\"\n\b\f\u0001" }"#
    );
}

#[test]
fn rejects_malformed_input() {
    for bad in [
        &b"[1,]"[..],
        b"{\"a\" 1}",
        b"[\"\x01\"]",
        b"tru",
        b"[1] 2",
        b"\"\\ud800\"",
        b"\"\\uD800\"",
        b"01",
        b"[",
        b"{",
        b"[1}",
        b"{\"a\":1]",
        b"\"\\u12",
        b"\"\\ud800\\u0041\"",
        b"\"\\uD800\\u0041\"",
        b"\"\\n\x01\"",
        b"\"\\n",
        b"\"\\",
        b"[-]",
        b"-",
        b"1.",
        b"1e",
        b"1e+",
        b"\"\\q\"",
        b"\"\\uZZZZ\"",
        b"\"unterminated",
        b"\"raw\x01unterminated",
        b"",
        b"[\"\xff\"]",
    ] {
        assert!(
            JsonDoc::parse(bad.to_vec()).is_err(),
            "{:?} parsed",
            String::from_utf8_lossy(bad)
        );
    }

    let Err(invalid_hex) = JsonDoc::parse(br#""\uZZZZ""#.to_vec()) else {
        panic!("expected invalid escape error");
    };
    assert!(invalid_hex.to_string().contains("invalid escape"), "{invalid_hex}");

    let Err(unterminated) = JsonDoc::parse(br#""unterminated"#.to_vec()) else {
        panic!("expected unterminated string error");
    };
    assert!(
        unterminated.to_string().contains("unterminated string"),
        "{unterminated}"
    );

    let Err(ctrl) = JsonDoc::parse(b"\"raw\x01unterminated".to_vec()) else {
        panic!("expected control character error");
    };
    assert!(ctrl.to_string().contains("control character in string"), "{ctrl}");
}

#[test]
fn decodes_slash_backspace_and_form_feed_escapes() {
    let doc = JsonDoc::parse(br#""a\/b\bc\fd""#.to_vec()).unwrap();
    assert_eq!(doc.as_str(doc.root()), Some("a/b\u{8}c\u{c}d"));
}

#[test]
fn the_last_replacement_of_a_string_is_the_one_written() {
    let mut doc = JsonDoc::parse(br#"["a\tb\r"]"#.to_vec()).unwrap();
    let text = doc.at(doc.root(), 0).unwrap();
    assert_eq!(doc.as_str(text), Some("a\tb\r"));

    doc.set_string(text, "first".to_owned());
    doc.set_string(text, "c\td\r".to_owned());

    assert_eq!(doc.as_str(text), Some("c\td\r"));
    assert_eq!(doc.into_bytes(), br#"["c\td\r"]"#);
}

// 2 million bytes takes Miri hours; the parser's iterative design is the same at any depth.
#[test]
#[cfg_attr(miri, ignore = "2 million bytes takes hours under Miri")]
fn deep_nesting_does_not_overflow() {
    let source = [vec![b'['; 1_000_000], vec![b']'; 1_000_000]].concat();
    assert!(JsonDoc::parse(source).is_ok());
}
