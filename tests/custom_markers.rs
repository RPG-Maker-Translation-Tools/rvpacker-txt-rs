//! Separators and markers chosen by the caller. A single test in its own binary:
//! the markers live in process-global configuration, so concurrent tests here would race.

use rvpacker_txt_rs_lib::{
    DuplicateMode, EngineType, Mode,
    core::{Base, parse_ignore},
    serde::{export_json, import_json},
    set_line_separator, set_markers,
};

#[test]
fn custom_markers_work_end_to_end() {
    set_line_separator("::");

    let ignore = parse_ignore("<!>Ignore Entry::Items: 3\nPotion\n", DuplicateMode::Remove, true);
    assert_eq!(ignore.keys().next().unwrap(), "<!>Ignore Entry::Items");

    set_markers(" => ", "<BR>", "## ");

    let items = br#"[null,{"id":1,"name":"Potion","description":"Line1\nLine2","note":""}]"#;
    let read = Base::new(Mode::read(), EngineType::MVMZ)
        .process_other("Items.json", items, None)
        .unwrap()
        .unwrap();
    let txt = std::str::from_utf8(read.as_ref()).unwrap();
    assert_eq!(txt, "## ID => 1\n## NAME => Potion\nPotion => \nLine1<BR>Line2 => ");

    let translated = txt
        .replace("Potion => ", "Potion => Зелье")
        .replace("Line1<BR>Line2 => ", "Line1<BR>Line2 => Стр1<BR>Стр2");

    let json = export_json(&translated).unwrap();
    assert_eq!(import_json(&json).unwrap(), translated);

    let written = Base::new(Mode::Write, EngineType::MVMZ)
        .process_other("Items.json", items, Some(&translated))
        .unwrap()
        .unwrap();
    let written_str = std::str::from_utf8(written.as_ref()).unwrap();
    assert!(written_str.contains("Зелье"), "{written_str}");
    assert!(written_str.contains(r"Стр1\nСтр2"), "{written_str}");

    let purged = Base::new(Mode::Purge, EngineType::MVMZ)
        .process_other("Items.json", items, Some(&format!("{translated}\nOld => ")))
        .unwrap()
        .unwrap();
    let purged_str = std::str::from_utf8(purged.as_ref()).unwrap();
    assert_eq!(purged_str, translated);
}
