use rvpacker_txt_rs_lib::{
    EngineType, FileFlags, Mode, Processor,
    serde::{export_json, import_json},
};
use std::{
    fs::{create_dir_all, read_to_string, remove_dir_all},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Real translation files, read once for the whole test binary.
fn translations() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();

    DIR.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let out = root.join("target/serde/translation");

        let _ = remove_dir_all(&out);
        create_dir_all(&out).expect("could not create the directory");

        let mut processor = Processor {
            mode: Mode::Read {
                append: false,
                force: true,
            },
            file_flags: FileFlags::all(),
            ..Default::default()
        };

        processor
            .process(EngineType::XP, root.join("tests/RMXP/Data"), &out, None)
            .expect("could not read the fixture");

        out
    })
}

fn sample(name: &str) -> String {
    read_to_string(translations().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The same file with every entry translated, for the columns to be non-empty.
fn translated(name: &str) -> String {
    let text = sample(name);
    let mut output = String::with_capacity(text.len() * 2);

    for line in text.lines() {
        output.push_str(line);

        if let Some(source) = line.strip_suffix("<#>")
            && !source.is_empty()
        {
            output.push_str("перевод");
        }

        output.push('\n');
    }

    // The reader leaves no trailing newline, so neither does this.
    output.pop();
    output
}

/// Files that between them cover comments, metadata, multi-line entries and
/// Ruby source.
const SAMPLES: [&str; 4] = ["items.txt", "maps.txt", "system.txt", "scripts.txt"];

/// Hand-written cases the fixtures do not produce.
const EDGE_CASES: [(&str, &str); 6] = [
    ("a single entry", "source<#>"),
    ("a filled entry", "source<#>translation"),
    ("several translation columns", "source<#>first<#>second<#>third"),
    ("an empty middle column", "source<#><#>third"),
    ("a line break marker", r"first line\#second line<#>первая\#вторая"),
    (
        "text that looks like the old comment syntax",
        "<!-- not a comment --><#>translated",
    ),
];

fn cases() -> Vec<(String, String)> {
    let mut cases: Vec<(String, String)> = SAMPLES
        .into_iter()
        .flat_map(|name| {
            [
                (name.to_owned(), sample(name)),
                (format!("{name} (translated)"), translated(name)),
            ]
        })
        .collect();

    cases.extend(
        EDGE_CASES
            .into_iter()
            .map(|(name, content)| (name.to_owned(), content.to_owned())),
    );

    cases
}

#[test]
fn json_round_trips() {
    for (name, content) in cases() {
        let exported = export_json(&content).expect("export failed");
        let imported = import_json(&exported).expect("import failed");

        assert_eq!(imported, content, "{name} changed across a JSON round trip");
    }
}

#[test]
fn the_json_export_is_valid_json() {
    let exported = export_json(&sample("items.txt")).expect("export failed");
    let value: serde_json::Value = serde_json::from_str(&exported).expect("not valid JSON");

    let entries = value.as_array().expect("the export is not an array");
    assert!(!entries.is_empty());

    for entry in entries {
        let kind = entry["type"].as_str().expect("an entry has no type");
        assert!(
            kind == "comment" || kind == "translation",
            "unexpected entry type {kind}"
        );
    }
}

#[cfg(feature = "serde-yaml")]
#[test]
fn yaml_round_trips() {
    use rvpacker_txt_rs_lib::serde::{export_yaml, import_yaml};

    for (name, content) in cases() {
        let exported = export_yaml(&content).expect("export failed");
        let imported = import_yaml(&exported).expect("import failed");

        assert_eq!(imported, content, "{name} changed across a YAML round trip");
    }
}

#[cfg(feature = "serde-csv")]
#[test]
fn csv_round_trips() {
    use rvpacker_txt_rs_lib::serde::{export_csv, import_csv};

    for (name, content) in cases() {
        let exported = export_csv(&content).expect("export failed");
        let imported = import_csv(&exported).expect("import failed");

        assert_eq!(imported, content, "{name} changed across a CSV round trip");
    }
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_round_trips() {
    use rvpacker_txt_rs_lib::serde::{export_xml, import_xml};

    for (name, content) in cases() {
        let exported = export_xml(&content).expect("export failed");
        let imported = import_xml(&exported).expect("import failed");

        assert_eq!(imported, content, "{name} changed across an XML round trip");
    }
}

#[cfg(feature = "serde-xlsx")]
#[test]
fn xlsx_round_trips() {
    use rvpacker_txt_rs_lib::serde::{export_xlsx, import_xlsx};

    for (name, content) in cases() {
        let exported = export_xlsx(&content).expect("export failed");
        let imported = import_xlsx(&exported).expect("import failed");

        assert_eq!(imported, content, "{name} changed across an XLSX round trip");
    }
}

/// Found by fuzzing (`fuzz/`): a `\r` at the end of the text was taken for a CRLF line ending and dropped, so every
/// round trip lost one more.
#[test]
fn a_carriage_return_at_the_end_of_the_text_survives_a_round_trip() {
    let text = "\u{12}\u{10}\r\r";
    let exported = export_json(text).unwrap();
    assert_eq!(import_json(&exported).unwrap(), text);
}

/// Found by fuzzing (`fuzz/`): a comment line ending in `\r` kept that `\r`, which the next export read as a line
/// ending, so the second round trip differed from the first.
#[cfg(feature = "serde-csv")]
#[test]
fn a_comment_ending_in_a_carriage_return_settles_after_one_round_trip() {
    use rvpacker_txt_rs_lib::serde::{export_csv, import_csv};

    let once = import_csv(&export_csv("'\n#\r\r\n.\r\r\r").unwrap()).unwrap();
    let twice = import_csv(&export_csv(&once).unwrap()).unwrap();
    assert_eq!(once, twice);
    assert_eq!(once, "'\n#\n.\r\r\r");
}

#[cfg(feature = "serde-csv")]
#[test]
fn a_count_that_is_not_a_number_is_an_error() {
    use rvpacker_txt_rs_lib::serde::import_csv;

    let csv = "type,source,translation_count,translation_1\ntranslation,Hello,two,Hola\n";
    assert!(import_csv(csv).unwrap_err().to_string().contains("translation_count"));

    let missing_cols = "type,source,translation_count\ntranslation,Hello,1\n";
    assert!(
        import_csv(missing_cols)
            .unwrap_err()
            .to_string()
            .contains("translation_count")
    );
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_entries_need_a_source_and_comments_may_be_plain_text() {
    use rvpacker_txt_rs_lib::serde::import_xml;

    let without_source =
        "<entries><entry><translations><translation>Hola</translation></translations></entry></entries>";
    let err = import_xml(without_source).unwrap_err();
    assert!(err.to_string().contains("<source>"), "{err}");

    let plain = "<entries><comment>Plain &amp; text</comment></entries>";
    assert_eq!(import_xml(plain).unwrap(), "Plain & text");
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_comment_with_a_cdata_end_marker_round_trips() {
    use rvpacker_txt_rs_lib::serde::{export_xml, import_xml};

    let content = "<!> see [[a]]> and ]]>]]> twice\nsource<#>translation";

    assert_eq!(
        import_xml(&export_xml(content).expect("export failed")).expect("import failed"),
        content
    );
}

#[cfg(feature = "serde-csv")]
#[test]
fn csv_cells_a_spreadsheet_would_run_are_guarded_and_restored() {
    use rvpacker_txt_rs_lib::serde::{export_csv, import_csv};

    let content = "-- Chapter 1 --<#>=== Title ===\n=HYPERLINK(\"http://x\")<#>+10 \
                   HP\n'-quoted<#>@user\n'plain<#>''=two\n<!> -note";
    let exported = export_csv(content).expect("export failed");

    let mut reader = csv::ReaderBuilder::new().from_reader(exported.as_bytes());
    for record in reader.records() {
        let record = record.expect("valid csv record");
        for cell in &record {
            assert!(
                !cell.starts_with(['=', '+', '-', '@']),
                "unguarded spreadsheet formula cell: {cell:?}"
            );
        }
    }

    assert_eq!(import_csv(&exported).expect("import failed"), content);
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_empty_elements_and_character_references_are_read() {
    use rvpacker_txt_rs_lib::serde::import_xml;

    let xml = "<entries><entry><source/><translations><translation/></translations></entry><entry><source>a&#x41;&amp;\
               &lt;</source><translations><translation>x</translation></translations></entry></entries>";

    assert_eq!(import_xml(xml).unwrap(), "<#>\naA&<<#>x");
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_cdata_is_read_in_source_and_translation_fields() {
    let xml = "<entries><entry><source><![CDATA[Hello < world]]></source><translations><translation><![CDATA[Good & \
               day]]></translation></translations></entry></entries>";
    assert_eq!(
        rvpacker_txt_rs_lib::serde::import_xml(xml).unwrap(),
        "Hello < world<#>Good & day"
    );
}

#[test]
fn blank_lines_are_not_exported() {
    let exported = export_json("<!>ID<#>1\n\n  \na<#>b\n").unwrap();

    assert_eq!(import_json(&exported).unwrap(), "<!>ID<#>1\na<#>b");
}

#[cfg(feature = "serde-xml")]
#[test]
fn self_closing_xml_elements_are_read_and_unknown_ones_rejected() {
    use rvpacker_txt_rs_lib::serde::import_xml;

    assert_eq!(import_xml("<entries/>").unwrap(), "");
    assert_eq!(
        import_xml(
            "<entries><comment/><entry><source>a</source><translations/></entry><entry><source>b</source><translation/\
             ></entry></entries>"
        )
        .unwrap(),
        "\na\nb<#>"
    );
    assert!(import_xml("<entries><entry/></entries>").is_err());
    assert!(import_xml("<entries><entry><sauce/></entry></entries>").is_err());
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_rejects_unclosed_entries_document() {
    use rvpacker_txt_rs_lib::serde::import_xml;

    let truncated =
        "<entries><entry><source>Hi</source><translations><translation>Salut</translation></translations></entry>";
    assert!(import_xml(truncated).is_err());
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_rejects_duplicate_source_nested_comment_and_trailing_elements() {
    use rvpacker_txt_rs_lib::serde::import_xml;

    for bad in [
        "<entries><entry><source>A</source><source>B</source></entry></entries>",
        "<entries><entry><source>A</source><source/></entry></entries>",
        "<entries><entry><source>A</source><comment>note</comment></entry></entries>",
        "<entries/><entry><source>A</source></entry>",
    ] {
        assert!(import_xml(bad).is_err(), "{bad}");
    }

    let dup_err = import_xml("<entries><entry><source>A</source><source/></entry></entries>").unwrap_err();
    assert!(
        dup_err.to_string().contains("an <entry> has more than one <source>"),
        "{dup_err}"
    );
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_reads_direct_translation_element_without_translations_wrapper() {
    use rvpacker_txt_rs_lib::serde::import_xml;

    let xml = "<entries><entry><source>Hi</source><translation>Salut</translation></entry></entries>";
    assert_eq!(import_xml(xml).unwrap(), "Hi<#>Salut");
}

#[cfg(feature = "serde-xlsx")]
#[test]
fn xlsx_import_skips_blank_rows() {
    use rvpacker_txt_rs_lib::serde::import_xlsx;

    let mut workbook = rust_xlsxwriter::Workbook::new();
    let sheet = workbook.add_worksheet();
    for (col, header) in ["type", "source", "translation_count", "translation_1"]
        .into_iter()
        .enumerate()
    {
        sheet.write_string(0, col as u16, header).unwrap();
    }
    // Row 1 (leading) and row 3 (intermediate) are left blank on purpose.
    sheet.write_string(2, 0, "translation").unwrap();
    sheet.write_string(2, 1, "Hello").unwrap();
    sheet.write_string(2, 2, "1").unwrap();
    sheet.write_string(2, 3, "Bonjour").unwrap();
    sheet.write_string(4, 0, "comment").unwrap();
    sheet.write_string(4, 1, "<!> note").unwrap();

    let bytes = workbook.save_to_buffer().unwrap();
    assert_eq!(import_xlsx(&bytes).unwrap(), "Hello<#>Bonjour\n<!> note");
}

#[cfg(feature = "serde-csv")]
#[test]
fn csv_import_rejects_unknown_row_type() {
    use rvpacker_txt_rs_lib::serde::import_csv;

    let csv = "type,source,translation_count,translation_1\ncoment,Hello,1,Bonjour\n";
    let err = import_csv(csv).unwrap_err();
    assert!(err.to_string().contains("unknown row type"), "{err}");
}

#[test]
fn json_import_accepts_utf8_bom() {
    use rvpacker_txt_rs_lib::serde::import_json;

    let json = "\u{feff}[{\"type\":\"translation\",\"source\":\"Hello\",\"translations\":[\"Bonjour\"]}]";
    assert_eq!(import_json(json).unwrap(), "Hello<#>Bonjour");
}

/// The blank line is dropped, which puts the BOM first, where it must not be read as the file's own.
#[test]
fn a_bom_that_starts_a_later_line_survives() {
    let first = import_json(&export_json("\n\u{feff}source").unwrap()).unwrap();
    let second = import_json(&export_json(&first).unwrap()).unwrap();

    assert_eq!(first, second);
    assert!(first.ends_with("\u{feff}source"));
}

#[cfg(feature = "serde-xlsx")]
#[test]
fn xlsx_export_rejects_text_it_would_corrupt() {
    use rvpacker_txt_rs_lib::serde::{export_xlsx, import_xlsx};

    for text in ["_x000A\0", "_x000A\r", "a_x00e9\u{1b}b", "_x0041\u{ffff}"] {
        assert!(export_xlsx(text).is_err(), "{text:?}");
    }
    for text in ["_x000A", "_x000A_", "_x000A\t", "_x00G0\0", "_x000\0", "a\0b"] {
        let exported = export_xlsx(text).unwrap();
        assert_eq!(import_xlsx(&exported).unwrap(), text, "{text:?}");
    }
}

#[test]
fn a_line_break_typed_into_a_cell_stays_in_its_row() {
    let json = r#"[{"type":"translation","source":"Hello","translations":["line1\nline2"]}]"#;

    assert_eq!(import_json(json).unwrap(), r"Hello<#>line1\#line2");
}

#[cfg(feature = "serde-csv")]
#[test]
fn csv_import_requires_expected_header_and_accepts_bom() {
    use rvpacker_txt_rs_lib::serde::import_csv;

    for bad in ["", "not a csv", "wrong,header,here\n", "translation,Hello,1,Hola\n"] {
        assert!(import_csv(bad).is_err(), "{bad:?}");
    }

    let with_bom = "\u{feff}type,source,translation_count,translation_1\ntranslation,Hello,1,Hola\n";
    assert_eq!(import_csv(with_bom).unwrap(), "Hello<#>Hola");
}

#[cfg(feature = "serde-xlsx")]
#[test]
fn xlsx_import_validates_header_cell_types_and_counts() {
    use rvpacker_txt_rs_lib::serde::import_xlsx;

    let save = |build: &dyn Fn(&mut rust_xlsxwriter::Worksheet)| {
        let mut workbook = rust_xlsxwriter::Workbook::new();
        let sheet = workbook.add_worksheet();
        build(sheet);
        workbook.save_to_buffer().unwrap()
    };

    // Empty sheet and headerless sheet.
    assert!(import_xlsx(&save(&|_| {})).is_err());
    assert!(
        import_xlsx(&save(&|ws| {
            ws.write_string(0, 0, "translation").unwrap();
            ws.write_string(0, 1, "Hello").unwrap();
            ws.write_string(0, 2, "1").unwrap();
            ws.write_string(0, 3, "Hola").unwrap();
        }))
        .is_err()
    );

    let with_header = |build: &dyn Fn(&mut rust_xlsxwriter::Worksheet)| {
        save(&|ws| {
            for (col, name) in ["type", "source", "translation_count", "translation_1"]
                .into_iter()
                .enumerate()
            {
                ws.write_string(0, col as u16, name).unwrap();
            }
            build(ws);
        })
    };

    // Non-text cells in text columns.
    assert!(
        import_xlsx(&with_header(&|ws| {
            ws.write_string(1, 0, "translation").unwrap();
            ws.write_number(1, 1, 42.0).unwrap();
            ws.write_string(1, 2, "1").unwrap();
            ws.write_string(1, 3, "x").unwrap();
        }))
        .is_err()
    );
    assert!(
        import_xlsx(&with_header(&|ws| {
            ws.write_string(1, 0, "translation").unwrap();
            ws.write_string(1, 1, "Hello").unwrap();
            ws.write_string(1, 2, "1").unwrap();
            ws.write_boolean(1, 3, true).unwrap();
        }))
        .is_err()
    );

    // Comment row with a filled translation cell.
    assert!(
        import_xlsx(&with_header(&|ws| {
            ws.write_string(1, 0, "comment").unwrap();
            ws.write_string(1, 1, "<!> note").unwrap();
            ws.write_string(1, 2, "0").unwrap();
            ws.write_string(1, 3, "oops").unwrap();
        }))
        .is_err()
    );

    // `translation_count` greater than available cells.
    assert!(
        import_xlsx(&with_header(&|ws| {
            ws.write_string(1, 0, "translation").unwrap();
            ws.write_string(1, 1, "Hello").unwrap();
            ws.write_string(1, 2, "5").unwrap();
            ws.write_string(1, 3, "Hola").unwrap();
        }))
        .is_err()
    );

    // Filled cell past `translation_count`.
    assert!(
        import_xlsx(&with_header(&|ws| {
            ws.write_string(1, 0, "translation").unwrap();
            ws.write_string(1, 1, "Hello").unwrap();
            ws.write_string(1, 2, "0").unwrap();
            ws.write_string(1, 3, "extra").unwrap();
        }))
        .is_err()
    );
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_import_rejects_stray_text_outside_elements() {
    use rvpacker_txt_rs_lib::serde::import_xml;

    let xml = "<entries>stray<comment>note</comment></entries>";
    let err = import_xml(xml).unwrap_err();
    assert!(err.to_string().contains("outside of any element"), "{err}");
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_export_escapes_cr_in_comments() {
    use rvpacker_txt_rs_lib::serde::{export_xml, import_xml};

    let xml = export_xml("<!>note\rwith cr").unwrap();
    assert!(!xml.contains("<![CDATA["), "{xml:?}");
    assert!(!xml.contains('\r'), "{xml:?}");
    assert_eq!(import_xml(&xml).unwrap(), "<!>note\rwith cr");
}

#[cfg(feature = "serde-xml")]
#[test]
fn xml_import_strips_leading_bom() {
    use rvpacker_txt_rs_lib::serde::{export_xml, import_xml};

    let xml = format!("\u{feff}{}", export_xml("Hello<#>Hola").unwrap());
    assert_eq!(import_xml(&xml).unwrap(), "Hello<#>Hola");
}

#[cfg(feature = "serde-yaml")]
#[test]
fn yaml_import_strips_leading_bom() {
    use rvpacker_txt_rs_lib::serde::import_yaml;

    let yaml = "\u{feff}- type: comment\n  text: '<!>hi'\n";
    assert_eq!(import_yaml(yaml).unwrap(), "<!>hi");
}

#[cfg(feature = "serde-csv")]
#[test]
fn csv_import_rejects_bad_header_columns_and_orphan_translation_cells() {
    use rvpacker_txt_rs_lib::serde::import_csv;

    assert!(import_csv("type,wrong,translation_count\n").is_err());
    assert!(import_csv("type,source,wrong\n").is_err());
    assert!(import_csv("type,source,translation_count,translation_1\n,,,orphan\n").is_err());
}
