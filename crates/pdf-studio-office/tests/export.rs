use pdf_studio_office::*;
use quick_xml::{events::Event, Reader};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};
fn run(text: &str) -> OfficeRun {
    OfficeRun {
        text: text.into(),
        font_family: Some("Arial & Friends".into()),
        size: 14.,
        bold: true,
        ..Default::default()
    }
}
fn model() -> OfficeDocument {
    OfficeDocument {
        title: "Quarterly <review> & café".into(),
        pages: vec![
            OfficePage {
                width: 600.,
                height: 800.,
                text: vec![
                    OfficeText {
                        id: "heading".into(),
                        bounds: [40., 700., 560., 750.],
                        rotation_degrees: 0.,
                        runs: vec![run("Heading <&> café\n第二行")],
                        alignment: OfficeAlignment::Center,
                    },
                    OfficeText {
                        id: "cell-a".into(),
                        bounds: [40., 600., 280., 640.],
                        rotation_degrees: 0.,
                        runs: vec![run("Item")],
                        alignment: OfficeAlignment::Left,
                    },
                    OfficeText {
                        id: "cell-b".into(),
                        bounds: [300., 600., 540., 640.],
                        rotation_degrees: 0.,
                        runs: vec![run("Value")],
                        alignment: OfficeAlignment::Left,
                    },
                ],
                tables: vec![OfficeTable {
                    id: "table-1".into(),
                    bounds: [40., 500., 540., 640.],
                    rows: vec![
                        vec![
                            OfficeCell {
                                runs: vec![run("Item")],
                            },
                            OfficeCell {
                                runs: vec![run("Value")],
                            },
                        ],
                        vec![
                            OfficeCell {
                                runs: vec![run("=HYPERLINK(\"https://example.test\")")],
                            },
                            OfficeCell {
                                runs: vec![run("café & <xml>")],
                            },
                        ],
                    ],
                    source_ids: vec!["cell-a".into(), "cell-b".into()],
                    reviewed: true,
                }],
                omitted_objects: vec![OfficeOmittedObject {
                    id: "image-1".into(),
                    kind: "image".into(),
                    reason: "Original image has no requested editable-text representation.".into(),
                }],
            },
            OfficePage {
                width: 400.,
                height: 400.,
                text: vec![OfficeText {
                    id: "last".into(),
                    bounds: [20., 20., 300., 80.],
                    rotation_degrees: 15.,
                    runs: vec![run("Last page")],
                    alignment: OfficeAlignment::Left,
                }],
                tables: vec![],
                omitted_objects: vec![],
            },
        ],
    }
}
fn parts(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts = BTreeMap::new();
    for index in 0..archive.len() {
        let mut part = archive.by_index(index).unwrap();
        let mut value = String::new();
        part.read_to_string(&mut value).unwrap();
        parts.insert(part.name().into(), value);
    }
    parts
}
fn validate(parts: &BTreeMap<String, String>) {
    assert!(parts.contains_key("[Content_Types].xml"));
    assert!(parts.contains_key("_rels/.rels"));
    for (name, xml) in parts {
        let mut reader = Reader::from_str(xml);
        let mut root_count = 0;
        let mut depth = 0;
        let mut ids = BTreeSet::new();
        loop {
            match reader
                .read_event()
                .unwrap_or_else(|e| panic!("{name}: {e}"))
            {
                Event::Start(_) => {
                    if depth == 0 {
                        root_count += 1;
                    }
                    depth += 1;
                }
                Event::End(_) => depth -= 1,
                Event::Empty(ref element) => {
                    if depth == 0 {
                        root_count += 1;
                    }
                    if element.name().as_ref() == b"Relationship" {
                        let attributes = element
                            .attributes()
                            .map(|a| {
                                let a = a.unwrap();
                                (
                                    String::from_utf8(a.key.as_ref().to_vec()).unwrap(),
                                    a.unescape_value().unwrap().into_owned(),
                                )
                            })
                            .collect::<BTreeMap<_, _>>();
                        assert!(
                            ids.insert(attributes["Id"].clone()),
                            "duplicate relationship id in {name}"
                        );
                        assert!(!attributes.contains_key("TargetMode"));
                        let base = if name == "_rels/.rels" {
                            String::new()
                        } else {
                            name.split("/_rels/").next().unwrap().to_owned()
                        };
                        let mut path = base
                            .split('/')
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect::<Vec<_>>();
                        for component in attributes["Target"].split('/') {
                            match component {
                                ".." => {
                                    assert!(path.pop().is_some());
                                }
                                "." | "" => {}
                                other => path.push(other.into()),
                            }
                        }
                        assert!(
                            parts.contains_key(&path.join("/")),
                            "{name} has dangling relationship {:?}",
                            attributes
                        );
                    }
                }
                Event::DocType(_) => panic!("unexpected DTD in {name}"),
                Event::Eof => break,
                _ => {}
            }
        }
        assert_eq!(depth, 0, "unbalanced XML in {name}");
        assert_eq!(root_count, 1, "invalid XML root in {name}");
    }
}
#[test]
fn all_office_formats_are_well_formed_packages_with_resolved_internal_relationships() {
    let input = model();
    for format in [OfficeFormat::Docx, OfficeFormat::Xlsx, OfficeFormat::Pptx] {
        let result = export(&input, format, &OfficeExportOptions::default()).unwrap();
        let parts = parts(&result.bytes);
        validate(&parts);
        assert!(result
            .report
            .findings
            .iter()
            .any(|f| f.code == "object.omitted"));
        assert_eq!(result.report.tables, 1);
        assert_eq!(
            export(&input, format, &OfficeExportOptions::default())
                .unwrap()
                .bytes,
            result.bytes,
            "export should be deterministic"
        );
        if let Some(directory) = std::env::var_os("PDF_STUDIO_OFFICE_ARTIFACT_DIR") {
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(
                directory.join(format!("editable.{}", result.extension)),
                &result.bytes,
            )
            .unwrap();
            std::fs::write(
                directory.join(format!("{}.json", result.extension)),
                serde_json::to_vec_pretty(&result.report).unwrap(),
            )
            .unwrap();
        }
    }
}
#[test]
fn tables_stay_editable_and_cells_never_become_formulas() {
    let input = model();
    let result = export(&input, OfficeFormat::Xlsx, &OfficeExportOptions::default()).unwrap();
    let package = parts(&result.bytes);
    let sheet = &package["xl/worksheets/sheet1.xml"];
    assert!(sheet.contains("t=\"inlineStr\""));
    assert!(!sheet.contains("<f>"));
    assert!(sheet.contains("=HYPERLINK(&quot;https://example.test&quot;)"));
    assert!(sheet.contains("café &amp; &lt;xml&gt;"));
    assert_eq!(result.report.omitted_objects, 3);
    assert!(result
        .report
        .findings
        .iter()
        .any(|f| f.code == "xlsx.non_table_text_omitted"));
    let result = export(&input, OfficeFormat::Pptx, &OfficeExportOptions::default()).unwrap();
    let package = parts(&result.bytes);
    assert!(package["ppt/slides/slide1.xml"].contains("<a:tbl>"));
    assert!(package["ppt/slides/slide1.xml"]
        .contains("uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\""));
    assert!(!package["ppt/slides/slide1.xml"].contains("name=\"cell-a\""));
    assert!(package["ppt/slides/slide2.xml"].contains("rot=\"20700000\""));
}
#[test]
fn inferred_tables_require_explicit_review_or_an_export_option() {
    let mut input = model();
    input.pages[0].tables[0].reviewed = false;
    assert!(matches!(
        export(&input, OfficeFormat::Xlsx, &OfficeExportOptions::default()),
        Err(OfficeError::NoReviewedTables)
    ));
    let options = OfficeExportOptions {
        allow_unreviewed_tables: true,
    };
    let result = export(&input, OfficeFormat::Xlsx, &options).unwrap();
    assert_eq!(result.report.tables, 1);
    assert!(result
        .report
        .findings
        .iter()
        .any(|f| f.code == "table.geometric_candidate"));
    let result = export(&input, OfficeFormat::Docx, &OfficeExportOptions::default()).unwrap();
    assert_eq!(result.report.tables, 0);
    assert_eq!(result.report.text_objects, 4);
    assert!(!parts(&result.bytes)["word/document.xml"].contains("<w:tbl>"));
}
#[test]
fn malformed_geometry_xml_controls_and_inconsistent_table_models_fail_closed() {
    let mut input = model();
    input.pages[0].text[0].runs[0].text = "bad\0text".into();
    assert!(export(&input, OfficeFormat::Docx, &Default::default()).is_err());
    let mut input = model();
    input.pages[0].width = f64::NAN;
    assert!(export(&input, OfficeFormat::Pptx, &Default::default()).is_err());
    let mut input = model();
    input.pages[0].tables[0].rows[1].pop();
    assert!(export(&input, OfficeFormat::Xlsx, &Default::default()).is_err());
    let mut input = model();
    input.pages[0].tables[0].source_ids.push("missing".into());
    assert!(export(&input, OfficeFormat::Docx, &Default::default()).is_err());
    let mut input = model();
    input.pages[0].tables[0].rows[0][0].runs[0].text = "x".repeat(32768);
    assert!(matches!(
        export(&input, OfficeFormat::Xlsx, &Default::default()),
        Err(OfficeError::Limit(_))
    ));
}

#[test]
fn hostile_expansion_and_geometry_are_bounded_before_serializing() {
    let mut input = model();
    input.pages[0].text[0].runs[0].text = "\n".repeat(300_000);
    assert!(matches!(
        export(&input, OfficeFormat::Pptx, &Default::default()),
        Err(OfficeError::Limit(_))
    ));
    let mut input = model();
    input.pages[0].width = f64::MIN_POSITIVE;
    assert!(export(&input, OfficeFormat::Pptx, &Default::default()).is_err());
    let mut input = model();
    input.pages[0].text[0].bounds = [-1e7, 0., 1e7, 100.];
    assert!(matches!(
        export(&input, OfficeFormat::Pptx, &Default::default()),
        Err(OfficeError::Limit(_))
    ));
    let mut input = model();
    let mut duplicate = input.pages[0].tables[0].clone();
    duplicate.id = "overlapping".into();
    input.pages[0].tables.push(duplicate);
    assert!(export(&input, OfficeFormat::Docx, &Default::default()).is_err());
    let mut input = model();
    input.pages[0].tables[0].rows[0][0].runs[0].size = 1000.;
    let result = export(&input, OfficeFormat::Xlsx, &Default::default()).unwrap();
    assert!(result
        .report
        .findings
        .iter()
        .any(|f| f.code == "xlsx.font_size_clamped"));
    assert!(parts(&result.bytes)["xl/worksheets/sheet1.xml"].contains("<sz val=\"409.55\"/>"));
}
