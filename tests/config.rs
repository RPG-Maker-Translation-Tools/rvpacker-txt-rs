use rvpacker_txt_rs_lib::{
    DEFAULT_COMMENT_PREFIX, DEFAULT_LINE_BREAK, DEFAULT_LINE_SEPARATOR, core::text::CustomReplace, get_comment_prefix,
    get_line_break, get_line_separator, set_comment_prefix, set_line_break, set_line_separator, set_markers,
    try_set_markers,
};

#[test]
fn setters_update_getters_and_keep_earlier_results_valid() {
    assert_eq!(get_comment_prefix(), DEFAULT_COMMENT_PREFIX);
    assert_eq!(get_line_separator(), DEFAULT_LINE_SEPARATOR);
    assert_eq!(get_line_break(), DEFAULT_LINE_BREAK);

    // Used before the setter runs, so a value cached on first use would show up below.
    assert_eq!(r"a\#b".denormalize(), "a\nb");

    // A `&'static str` taken before a setter runs must stay readable afterwards.
    let old_prefix = get_comment_prefix();

    set_comment_prefix("##");
    set_line_separator("<SEP>");
    set_line_break("<BR>");

    assert_eq!(get_comment_prefix(), "##");
    assert_eq!(get_line_separator(), "<SEP>");
    assert_eq!(get_line_break(), "<BR>");
    assert_eq!(old_prefix, DEFAULT_COMMENT_PREFIX);
    assert_eq!("a<BR>b".denormalize(), "a\nb");
    assert_eq!("a\nb".normalize(), "a<BR>b");

    // Each setter changes only its own field.
    set_comment_prefix("//");
    assert_eq!(get_line_separator(), "<SEP>");
    assert_eq!(get_line_break(), "<BR>");

    assert!(try_set_markers("|", "|", "!!").is_err());
    assert!(try_set_markers("|", "BR", "\n").is_err());
    assert_eq!(get_line_separator(), "<SEP>");
    assert_eq!(get_line_break(), "<BR>");
    assert_eq!(get_comment_prefix(), "//");

    // Swapping separator and line break atomically succeeds.
    set_markers(DEFAULT_LINE_BREAK, DEFAULT_LINE_SEPARATOR, DEFAULT_COMMENT_PREFIX);
    assert_eq!(get_line_separator(), DEFAULT_LINE_BREAK);
    assert_eq!(get_line_break(), DEFAULT_LINE_SEPARATOR);
    assert_eq!(get_comment_prefix(), DEFAULT_COMMENT_PREFIX);
}

#[test]
#[should_panic(expected = "the line break marker must be non-empty and on one line")]
fn set_line_break_rejects_carriage_return() {
    set_line_break("\r");
}
