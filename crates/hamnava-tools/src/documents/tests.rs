// Fixture builders assemble XML by hand; format! keeps them readable.
#![allow(clippy::format_push_string, clippy::format_collect)]

use super::*;
use crate::error::ToolsError;
use crate::files::PAGE_CHARS;
use crate::paths::PathGuard;
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use std::io::{Cursor, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;

fn setup() -> (tempfile::TempDir, PathGuard) {
    let dir = tempfile::tempdir().unwrap();
    let guard = PathGuard::new(vec![dir.path().to_path_buf()], vec![]);
    (dir, guard)
}

fn path_str(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn zip_of(entries: &[(&str, String)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(body.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn docx_with(paragraphs: &[&str]) -> Vec<u8> {
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let body: String = paragraphs
        .iter()
        .map(|p| format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", xml_escape(p)))
        .collect();
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    zip_of(&[
        ("[Content_Types].xml", content_types.to_string()),
        ("_rels/.rels", rels.to_string()),
        ("word/document.xml", document),
    ])
}

fn xlsx_with(sheets: &[(&str, &[&[&str]])]) -> Vec<u8> {
    let mut overrides = String::new();
    let mut sheet_tags = String::new();
    let mut rel_tags = String::new();
    let mut entries: Vec<(String, String)> = Vec::new();
    for (index, (name, rows)) in sheets.iter().enumerate() {
        let number = index + 1;
        overrides.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{number}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        ));
        sheet_tags.push_str(&format!(
            r#"<sheet name="{}" sheetId="{number}" r:id="rId{number}"/>"#,
            xml_escape(name)
        ));
        rel_tags.push_str(&format!(
            r#"<Relationship Id="rId{number}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{number}.xml"/>"#
        ));
        let mut data = String::new();
        for (row_index, row) in rows.iter().enumerate() {
            let row_number = row_index + 1;
            data.push_str(&format!(r#"<row r="{row_number}">"#));
            for (col_index, cell) in row.iter().enumerate() {
                let column = char::from(b'A' + u8::try_from(col_index).unwrap());
                data.push_str(&format!(
                    r#"<c r="{column}{row_number}" t="inlineStr"><is><t>{}</t></is></c>"#,
                    xml_escape(cell)
                ));
            }
            data.push_str("</row>");
        }
        entries.push((
            format!("xl/worksheets/sheet{number}.xml"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#
            ),
        ));
    }
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{overrides}</Types>"#
    );
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{sheet_tags}</sheets></workbook>"#
    );
    let workbook_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rel_tags}</Relationships>"#
    );
    let mut all: Vec<(&str, String)> = vec![
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", rels.to_string()),
        ("xl/workbook.xml", workbook),
        ("xl/_rels/workbook.xml.rels", workbook_rels),
    ];
    for (name, body) in &entries {
        all.push((name.as_str(), body.clone()));
    }
    zip_of(&all)
}

fn pdf_document(sentence: &str) -> Document {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal(sentence)]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let leaf_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
    });
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![leaf_id.into()],
        "Count" => 1,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc
}

fn pdf_with(sentence: &str) -> Vec<u8> {
    let mut doc = pdf_document(sentence);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn assert_plain_unsupported(result: Result<Page, ToolsError>, what: &str) {
    match result {
        Err(ToolsError::Unsupported(sentence)) => {
            assert!(!sentence.is_empty(), "{what}: empty sentence");
            assert!(
                sentence.ends_with('.'),
                "{what}: not a sentence: {sentence}"
            );
            let lower = sentence.to_lowercase();
            for internal in ["lopdf", "zip", "calamine", "panick", "xml"] {
                assert!(
                    !lower.contains(internal),
                    "{what}: leaks `{internal}`: {sentence}"
                );
            }
        }
        Err(other) => panic!("{what}: expected Unsupported, got {other:?}"),
        Ok(_) => panic!("{what}: expected Unsupported, got a page"),
    }
}

#[tokio::test]
async fn text_from_a_docx_contains_its_sentence() {
    let (dir, guard) = setup();
    std::fs::write(
        dir.path().join("memo.docx"),
        docx_with(&["Quarterly review", "The harvest was good this year."]),
    )
    .unwrap();
    let page = read_document(&guard, &path_str(dir.path(), "memo.docx"), 0)
        .await
        .unwrap();
    assert!(page.text.contains("The harvest was good this year."));
    assert!(page.text.contains("Quarterly review"));
    assert_eq!(page.next_offset, None);
    assert!(
        page.text.lines().any(|line| line == "Quarterly review"),
        "one paragraph per line"
    );
}

#[tokio::test]
async fn text_from_an_xlsx_has_sheet_headings_and_tab_separated_rows() {
    let (dir, guard) = setup();
    let budget: &[&[&str]] = &[&["Item", "Cost"], &["Paper", "12"]];
    let people: &[&[&str]] = &[&["Name", "Role"], &["Ada", "Engineer"]];
    std::fs::write(
        dir.path().join("book.xlsx"),
        xlsx_with(&[("Budget", budget), ("People", people)]),
    )
    .unwrap();
    let page = read_document(&guard, &path_str(dir.path(), "book.xlsx"), 0)
        .await
        .unwrap();
    let lines: Vec<&str> = page.text.lines().map(str::trim_end).collect();
    assert!(lines.contains(&"# Budget"), "text was: {:?}", page.text);
    assert!(lines.contains(&"# People"), "text was: {:?}", page.text);
    assert!(lines.contains(&"Item\tCost"), "text was: {:?}", page.text);
    assert!(lines.contains(&"Paper\t12"), "text was: {:?}", page.text);
    assert!(
        lines.contains(&"Ada\tEngineer"),
        "text was: {:?}",
        page.text
    );
    let budget_at = lines.iter().position(|l| *l == "# Budget").unwrap();
    let people_at = lines.iter().position(|l| *l == "# People").unwrap();
    assert!(budget_at < people_at);
}

#[tokio::test]
async fn text_from_a_pdf_contains_its_sentence() {
    let (dir, guard) = setup();
    std::fs::write(
        dir.path().join("note.pdf"),
        pdf_with("The quick brown fox jumps over the lazy dog."),
    )
    .unwrap();
    let page = read_document(&guard, &path_str(dir.path(), "note.pdf"), 0)
        .await
        .unwrap();
    assert!(collapse(&page.text).contains("The quick brown fox jumps over the lazy dog."));
}

#[tokio::test]
async fn the_extension_is_matched_without_regard_to_case() {
    let (dir, guard) = setup();
    std::fs::write(
        dir.path().join("MEMO.DOCX"),
        docx_with(&["Shouting extension."]),
    )
    .unwrap();
    let page = read_document(&guard, &path_str(dir.path(), "MEMO.DOCX"), 0)
        .await
        .unwrap();
    assert!(page.text.contains("Shouting extension."));
}

#[tokio::test]
async fn a_docx_saved_from_markdown_reads_back_its_heading_and_list_text() {
    let (dir, guard) = setup();
    let markdown = "# Title\n\n## Sub\n\nSome **bold** and *italic* words.\n\n- apple\n- pear\n\n1. first\n2. second\n\nSee [the link](https://example.com) now.\n";
    let target = path_str(dir.path(), "out.docx");
    let written = save_document(&guard, &target, DocumentFormat::Docx, markdown, false)
        .await
        .unwrap();
    assert!(written.is_file());
    let page = read_document(&guard, &target, 0).await.unwrap();
    for needle in [
        "Title", "Sub", "bold", "italic", "apple", "pear", "first", "second", "the link",
    ] {
        assert!(
            page.text.contains(needle),
            "missing `{needle}` in {:?}",
            page.text
        );
    }
}

#[tokio::test]
async fn a_saved_pdf_starts_with_pdf_magic_and_reads_back_its_text() {
    let (dir, guard) = setup();
    let markdown = "# Report\n\nThe harvest was good this year.\n\n- apples\n- pears\n";
    let target = path_str(dir.path(), "out.pdf");
    let written = save_document(&guard, &target, DocumentFormat::Pdf, markdown, false)
        .await
        .unwrap();
    let bytes = std::fs::read(&written).unwrap();
    assert!(bytes.starts_with(b"%PDF"));
    let page = read_document(&guard, &target, 0).await.unwrap();
    let text = collapse(&page.text);
    assert!(text.contains("Report"), "text was: {text}");
    assert!(
        text.contains("The harvest was good this year."),
        "text was: {text}"
    );
    assert!(text.contains("apples"), "text was: {text}");
}

#[tokio::test]
async fn an_encrypted_pdf_is_unsupported_with_a_plain_sentence() {
    let (dir, guard) = setup();
    let mut doc = pdf_document("Secret words.");
    doc.trailer.set(
        "Encrypt",
        dictionary! {
            "Filter" => "Standard",
            "V" => 1,
            "R" => 2,
            "O" => Object::string_literal(vec![0u8; 32]),
            "U" => Object::string_literal(vec![0u8; 32]),
            "P" => -4,
        },
    );
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    std::fs::write(dir.path().join("locked.pdf"), bytes).unwrap();
    let result = read_document(&guard, &path_str(dir.path(), "locked.pdf"), 0).await;
    assert_plain_unsupported(result, "encrypted pdf");
}

#[tokio::test]
async fn a_corrupt_docx_xlsx_or_pdf_is_unsupported() {
    let (dir, guard) = setup();
    for name in ["bad.docx", "bad.xlsx", "bad.pdf"] {
        std::fs::write(dir.path().join(name), b"this is not a real document at all").unwrap();
        let result = read_document(&guard, &path_str(dir.path(), name), 0).await;
        assert_plain_unsupported(result, name);
    }
}

#[tokio::test]
async fn an_unknown_extension_is_unsupported() {
    let (dir, guard) = setup();
    for name in ["notes.odt", "a.txt"] {
        std::fs::write(dir.path().join(name), b"hello").unwrap();
        let result = read_document(&guard, &path_str(dir.path(), name), 0).await;
        assert_plain_unsupported(result, name);
    }
}

#[tokio::test]
async fn saving_with_a_mismatched_extension_is_unsupported() {
    let (dir, guard) = setup();
    let result = save_document(
        &guard,
        &path_str(dir.path(), "x.docx"),
        DocumentFormat::Pdf,
        "# Hi\n",
        false,
    )
    .await;
    assert!(matches!(result, Err(ToolsError::Unsupported(_))));
    let result = save_document(
        &guard,
        &path_str(dir.path(), "y.pdf"),
        DocumentFormat::Docx,
        "# Hi\n",
        false,
    )
    .await;
    assert!(matches!(result, Err(ToolsError::Unsupported(_))));
    assert!(!dir.path().join("x.docx").exists());
    assert!(!dir.path().join("y.pdf").exists());
}

#[tokio::test]
async fn saving_over_an_existing_file_needs_overwrite() {
    let (dir, guard) = setup();
    let target = path_str(dir.path(), "again.docx");
    save_document(&guard, &target, DocumentFormat::Docx, "# One\n", false)
        .await
        .unwrap();
    let second = save_document(&guard, &target, DocumentFormat::Docx, "# Two\n", false).await;
    assert!(matches!(second, Err(ToolsError::AlreadyExists)));
    let still = read_document(&guard, &target, 0).await.unwrap();
    assert!(still.text.contains("One"));
    save_document(&guard, &target, DocumentFormat::Docx, "# Two\n", true)
        .await
        .unwrap();
    let now = read_document(&guard, &target, 0).await.unwrap();
    assert!(now.text.contains("Two"));
    assert!(!now.text.contains("One"));
}

#[tokio::test]
async fn a_long_document_pages_with_offset() {
    let (dir, guard) = setup();
    let owned: Vec<String> = (0..400)
        .map(|n| format!("Paragraph number {n} has a handful of ordinary words in it."))
        .collect();
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    std::fs::write(dir.path().join("long.docx"), docx_with(&refs)).unwrap();
    let target = path_str(dir.path(), "long.docx");

    let first = read_document(&guard, &target, 0).await.unwrap();
    assert!(first.total_chars > PAGE_CHARS);
    let next = first.next_offset.expect("a long document has a next page");
    assert!(next > 0);
    assert_eq!(first.text.chars().count(), next);

    let second = read_document(&guard, &target, next).await.unwrap();
    assert_ne!(second.text, "");
    assert_eq!(second.total_chars, first.total_chars);
    assert_ne!(first.text, second.text);

    let mut joined = first.text.clone();
    let mut offset = next;
    let mut page = second;
    loop {
        joined.push_str(&page.text);
        match page.next_offset {
            Some(following) => {
                assert!(following > offset, "next_offset must advance");
                offset = following;
                page = read_document(&guard, &target, offset).await.unwrap();
            }
            None => break,
        }
    }
    assert_eq!(joined.chars().count(), first.total_chars);
    assert!(joined.contains("Paragraph number 0 "));
    assert!(joined.contains("Paragraph number 399 "));
}

#[tokio::test]
async fn saving_outside_the_grant_is_refused() {
    let (_granted, guard) = setup();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = path_str(elsewhere.path(), "out.docx");
    let result = save_document(&guard, &target, DocumentFormat::Docx, "# Hi\n", false).await;
    assert!(matches!(result, Err(ToolsError::OutsideGrantedFolders)));
    assert!(!elsewhere.path().join("out.docx").exists());
}
