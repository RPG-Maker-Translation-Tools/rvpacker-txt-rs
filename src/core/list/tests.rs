use super::ats_dialogue_prefix_len;

#[test]
fn a_tile_prefix_ends_after_its_tag() {
    assert_eq!(ats_dialogue_prefix_len(r"\nbtHello"), Some(4));
    assert_eq!(ats_dialogue_prefix_len(r"\nbltHello"), Some(5));
}

#[test]
fn an_actor_prefix_ends_after_its_bracket() {
    assert_eq!(ats_dialogue_prefix_len(r"\et[1]Hi"), Some(6));
    assert_eq!(ats_dialogue_prefix_len(r"\et[12]Hi"), Some(7));
}

#[test]
fn an_actor_prefix_must_close_by_byte_nine() {
    assert_eq!(ats_dialogue_prefix_len(r"\et[12345]Hi"), Some(10));
    assert_eq!(ats_dialogue_prefix_len(r"\et[123456]Hi"), None);
    assert_eq!(ats_dialogue_prefix_len(r"\et[1"), None);
}

#[test]
fn other_text_has_no_prefix() {
    assert_eq!(ats_dialogue_prefix_len("Hello"), None);
    assert_eq!(ats_dialogue_prefix_len(r"\et"), None);
}
