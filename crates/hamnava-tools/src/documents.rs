//! Documents: text out of PDF, Word and Excel files, and Markdown saved as
//! a Word file or a PDF.
//!
//! Reading pages like [`crate::files::read_file`]. Saving understands
//! headings 1–3, paragraphs, bold, italic, bullet and numbered lists,
//! links and code; anything else is kept as plain text.

use std::fmt::Write as _;
use std::io::{Cursor, Read as _, Write as _};
use std::path::{Path, PathBuf};

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

use crate::error::ToolsError;
use crate::files::{self, Page};
use crate::paths::PathGuard;

/// The largest document read or saved, in bytes.
pub const MAX_DOCUMENT_BYTES: u64 = 20 * 1024 * 1024;
/// The most text kept from one document, in bytes; the rest is cut off.
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
/// The largest XML part read out of a Word file, so a zip bomb stops early.
const MAX_PART_BYTES: u64 = 64 * 1024 * 1024;

/// A format [`save_document`] can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentFormat {
    /// A Word file (`.docx`).
    Docx,
    /// A PDF (`.pdf`).
    Pdf,
}

impl DocumentFormat {
    const fn extension(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Pdf => "pdf",
        }
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Pdf,
    Docx,
    Xlsx,
}

fn extension_is(path: &Path, wanted: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case(wanted))
}

fn kind_of(path: &Path) -> Option<Kind> {
    [
        ("pdf", Kind::Pdf),
        ("docx", Kind::Docx),
        ("xlsx", Kind::Xlsx),
    ]
    .into_iter()
    .find(|(ext, _)| extension_is(path, ext))
    .map(|(_, kind)| kind)
}

fn refused(sentence: &str) -> ToolsError {
    ToolsError::Unsupported(sentence.to_owned())
}

fn unreadable() -> ToolsError {
    refused("That document is damaged or not the format its name says, so it cannot be read.")
}

/// The text of the PDF, Word (`.docx`) or Excel (`.xlsx`) file at `path`,
/// one page of it starting at character `offset`. Excel sheets come as a
/// `# SheetName` line and then tab-separated rows.
///
/// # Errors
/// The guard's refusals, [`ToolsError::NotFound`], [`ToolsError::NotAFile`],
/// [`ToolsError::TooLarge`] past [`MAX_DOCUMENT_BYTES`], and
/// [`ToolsError::Unsupported`] for another format, a protected PDF, a PDF
/// with no text, or a damaged file.
///
/// # Examples
/// ```no_run
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{documents::read_document, PathGuard};
/// let guard = PathGuard::new(vec!["C:/Users/me/Documents/Hamnava".into()], Vec::new());
/// let page = read_document(&guard, "report.pdf", 0).await.unwrap();
/// println!("{}", page.text);
/// # });
/// ```
pub async fn read_document(
    guard: &PathGuard,
    path: &str,
    offset: usize,
) -> Result<Page, ToolsError> {
    let resolved = guard.existing(path)?;
    let kind = kind_of(&resolved).ok_or_else(|| {
        refused("Only PDF, Word (.docx) and Excel (.xlsx) documents can be read this way.")
    })?;
    let text = files::blocking(move || {
        let meta = std::fs::metadata(&resolved)?;
        if meta.is_dir() {
            return Err(ToolsError::NotAFile);
        }
        if meta.len() > MAX_DOCUMENT_BYTES {
            return Err(ToolsError::TooLarge {
                limit: MAX_DOCUMENT_BYTES,
            });
        }
        let bytes = std::fs::read(&resolved)?;
        let mut text = match kind {
            Kind::Pdf => pdf_text(&bytes)?,
            Kind::Docx => docx_text(&bytes)?,
            Kind::Xlsx => xlsx_text(bytes)?,
        };
        clip_text(&mut text);
        Ok(text)
    })
    .await?;
    Ok(Page::of(&text, offset))
}

/// Cuts `text` to [`MAX_TEXT_BYTES`] on a character boundary.
fn clip_text(text: &mut String) {
    if text.len() <= MAX_TEXT_BYTES {
        return;
    }
    let mut end = MAX_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("\n[The rest of the document was cut off.]");
}

fn pdf_text(bytes: &[u8]) -> Result<String, ToolsError> {
    let encrypted = bytes.windows(8).any(|window| window == b"/Encrypt");
    // pdf-extract can panic on malformed files; a panic is an unreadable file.
    let extracted = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes)).ok();
    match extracted {
        Some(Ok(text)) if !text.trim().is_empty() => Ok(text),
        _ if encrypted => Err(refused(
            "That PDF is password-protected, so its text cannot be read.",
        )),
        Some(Ok(_)) => Err(refused(
            "That PDF has no text to read; it may be scanned pages.",
        )),
        _ => Err(unreadable()),
    }
}

/// One entry of a Word or Excel package, at most [`MAX_PART_BYTES`].
fn zip_part(bytes: &[u8], name: &str) -> Result<String, ToolsError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| unreadable())?;
    let entry = archive.by_name(name).map_err(|_| unreadable())?;
    let mut text = String::new();
    entry
        .take(MAX_PART_BYTES)
        .read_to_string(&mut text)
        .map_err(|_| unreadable())?;
    Ok(text)
}

fn docx_text(bytes: &[u8]) -> Result<String, ToolsError> {
    use quick_xml::events::Event as Xml;

    let xml = zip_part(bytes, "word/document.xml")?;
    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut text = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event().map_err(|_| unreadable())? {
            Xml::Start(tag) => in_text = tag.local_name().as_ref() == "t",
            Xml::Empty(tag) => match tag.local_name().as_ref() {
                "tab" => text.push('\t'),
                "br" | "cr" => text.push('\n'),
                _ => {}
            },
            Xml::End(tag) => match tag.local_name().as_ref() {
                "t" => in_text = false,
                "p" => text.push('\n'),
                _ => {}
            },
            Xml::Text(content) if in_text => text.push_str(&content.xml10_content()),
            Xml::GeneralRef(entity) if in_text => {
                if let Ok(Some(ch)) = entity.resolve_char_ref() {
                    text.push(ch);
                } else if let Some(resolved) =
                    quick_xml::escape::resolve_predefined_entity(&entity.xml10_content())
                {
                    text.push_str(resolved);
                }
            }
            Xml::Eof => break,
            _ => {}
        }
        if text.len() > MAX_TEXT_BYTES {
            break;
        }
    }
    Ok(text)
}

fn xlsx_text(bytes: Vec<u8>) -> Result<String, ToolsError> {
    use calamine::Reader as _;

    let mut workbook = calamine::Xlsx::new(Cursor::new(bytes)).map_err(|_| unreadable())?;
    let mut text = String::new();
    for name in workbook.sheet_names() {
        let range = workbook.worksheet_range(&name).map_err(|_| unreadable())?;
        let _ = writeln!(text, "# {name}");
        for row in range.rows() {
            let cells: Vec<String> = row.iter().map(ToString::to_string).collect();
            text.push_str(cells.join("\t").trim_end());
            text.push('\n');
            if text.len() > MAX_TEXT_BYTES {
                return Ok(text);
            }
        }
        text.push('\n');
    }
    Ok(text)
}

/// Saves `markdown` as a Word file or a PDF at `path`, whose extension
/// must match `format`, and returns where it was written. An existing
/// file is replaced only when `overwrite` is set.
///
/// # Errors
/// The guard's refusals, [`ToolsError::AlreadyExists`] without `overwrite`,
/// [`ToolsError::Unsupported`] for a name that does not match the format,
/// [`ToolsError::TooLarge`] past [`MAX_DOCUMENT_BYTES`], or
/// [`ToolsError::Io`].
///
/// # Examples
/// ```no_run
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{documents::{save_document, DocumentFormat}, PathGuard};
/// let guard = PathGuard::new(vec!["C:/Users/me/Documents/Hamnava".into()], Vec::new());
/// save_document(&guard, "notes.docx", DocumentFormat::Docx, "# Notes\n\n- one", false)
///     .await
///     .unwrap();
/// # });
/// ```
pub async fn save_document(
    guard: &PathGuard,
    path: &str,
    format: DocumentFormat,
    markdown: &str,
    overwrite: bool,
) -> Result<PathBuf, ToolsError> {
    let extension = format.extension();
    if !extension_is(Path::new(path), extension) {
        return Err(ToolsError::Unsupported(format!(
            "A {} document must be saved with a name ending in .{extension}.",
            extension.to_uppercase()
        )));
    }
    let markdown = markdown.to_owned();
    let bytes = files::blocking(move || match format {
        DocumentFormat::Docx => docx_bytes(&markdown),
        DocumentFormat::Pdf => pdf_bytes(&markdown),
    })
    .await?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_DOCUMENT_BYTES) {
        return Err(ToolsError::TooLarge {
            limit: MAX_DOCUMENT_BYTES,
        });
    }
    if overwrite {
        match guard.existing(path) {
            Ok(_) => return files::replace_bytes(guard, path, bytes).await,
            Err(ToolsError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    files::write_bytes_new(guard, path, bytes).await
}

// ---- Markdown as blocks ---------------------------------------------------

/// How a block is set.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Body,
    Heading(u8),
    Item { depth: usize, list: usize },
    Code,
}

/// A run of text and how it looks.
#[derive(Default, Clone)]
struct Run {
    text: String,
    bold: bool,
    italic: bool,
    code: bool,
    link: Option<String>,
}

struct Block {
    style: Style,
    runs: Vec<Run>,
}

/// One list: ordered (with its first number) or bulleted.
#[derive(Clone, Copy)]
struct List {
    start: Option<u64>,
    depth: usize,
}

/// `markdown` as blocks of runs, and the lists they refer to.
// One pass over pulldown-cmark's events with shared state; splitting it
// would only move that state into a struct.
#[allow(clippy::too_many_lines)]
fn blocks(markdown: &str) -> (Vec<Block>, Vec<List>) {
    let mut out: Vec<Block> = Vec::new();
    let mut lists: Vec<List> = Vec::new();
    let mut open_lists: Vec<usize> = Vec::new();
    let mut current: Option<Block> = None;
    let (mut bold, mut italic) = (0_u32, 0_u32);
    let mut link: Option<String> = None;
    let mut in_code = false;
    let flush = |current: &mut Option<Block>, out: &mut Vec<Block>| {
        if let Some(block) = current.take() {
            if !block.runs.is_empty() || matches!(block.style, Style::Item { .. }) {
                out.push(block);
            }
        }
    };
    for event in Parser::new(markdown) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut current, &mut out);
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    _ => 3,
                };
                current = Some(Block {
                    style: Style::Heading(level),
                    runs: Vec::new(),
                });
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut current, &mut out);
                lists.push(List {
                    start,
                    depth: open_lists.len(),
                });
                open_lists.push(lists.len() - 1);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut current, &mut out);
                open_lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut current, &mut out);
                if let Some(&list) = open_lists.last() {
                    let depth = open_lists.len() - 1;
                    current = Some(Block {
                        style: Style::Item { depth, list },
                        runs: Vec::new(),
                    });
                }
            }
            Event::Start(Tag::Paragraph) => {
                let item_waiting = current
                    .as_ref()
                    .is_some_and(|b| matches!(b.style, Style::Item { .. }) && b.runs.is_empty());
                if !item_waiting {
                    flush(&mut current, &mut out);
                    current = Some(Block {
                        style: Style::Body,
                        runs: Vec::new(),
                    });
                }
            }
            Event::Start(Tag::CodeBlock(_)) => {
                flush(&mut current, &mut out);
                in_code = true;
            }
            Event::End(TagEnd::CodeBlock) => in_code = false,
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::BlockQuote(_),
            ) => flush(&mut current, &mut out),
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold = bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic = italic.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => link = Some(dest_url.into_string()),
            Event::End(TagEnd::Link) => link = None,
            Event::Text(text) if in_code => {
                for line in text.lines() {
                    out.push(Block {
                        style: Style::Code,
                        runs: vec![Run {
                            text: line.to_owned(),
                            code: true,
                            ..Run::default()
                        }],
                    });
                }
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                current
                    .get_or_insert_with(|| Block {
                        style: Style::Body,
                        runs: Vec::new(),
                    })
                    .runs
                    .push(Run {
                        text: text.into_string(),
                        bold: bold > 0,
                        italic: italic > 0,
                        code: false,
                        link: link.clone(),
                    });
            }
            Event::Code(text) => {
                current
                    .get_or_insert_with(|| Block {
                        style: Style::Body,
                        runs: Vec::new(),
                    })
                    .runs
                    .push(Run {
                        text: text.into_string(),
                        code: true,
                        link: link.clone(),
                        ..Run::default()
                    });
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(block) = current.as_mut() {
                    block.runs.push(Run {
                        text: " ".to_owned(),
                        ..Run::default()
                    });
                }
            }
            _ => {}
        }
    }
    flush(&mut current, &mut out);
    (out, lists)
}

/// `url` when it is a web or mail address a document may link to.
fn linkable(url: Option<&str>) -> Option<&str> {
    url.filter(|url| {
        ["http://", "https://", "mailto:"]
            .iter()
            .any(|scheme| url.starts_with(scheme))
    })
}

fn zip_error(error: impl std::error::Error + Send + Sync + 'static) -> ToolsError {
    ToolsError::Io(std::io::Error::other(error))
}

// ---- Word -----------------------------------------------------------------

const WORD_MAIN: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn docx_bytes(markdown: &str) -> Result<Vec<u8>, ToolsError> {
    let (blocks, lists) = blocks(markdown);
    let mut body = String::new();
    let mut links: Vec<String> = Vec::new();
    for block in &blocks {
        body.push_str("<w:p>");
        match block.style {
            Style::Body => {}
            Style::Heading(level) => {
                let _ = write!(body, r#"<w:pPr><w:pStyle w:val="Heading{level}"/></w:pPr>"#);
            }
            Style::Item { depth, list } => {
                let _ = write!(
                    body,
                    r#"<w:pPr><w:pStyle w:val="ListParagraph"/><w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{}"/></w:numPr></w:pPr>"#,
                    depth.min(2),
                    list.saturating_add(1)
                );
            }
            Style::Code => body.push_str(r#"<w:pPr><w:pStyle w:val="Code"/></w:pPr>"#),
        }
        for run in &block.runs {
            let web = linkable(run.link.as_deref());
            if let Some(url) = web {
                links.push(url.to_owned());
                let _ = write!(body, r#"<w:hyperlink r:id="rIdLink{}">"#, links.len());
            }
            body.push_str("<w:r><w:rPr>");
            if web.is_some() {
                body.push_str(r#"<w:rStyle w:val="Hyperlink"/>"#);
            }
            if run.code {
                body.push_str(r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/>"#);
            }
            if run.bold {
                body.push_str("<w:b/>");
            }
            if run.italic {
                body.push_str("<w:i/>");
            }
            let _ = write!(
                body,
                r#"</w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
                quick_xml::escape::escape(run.text.as_str())
            );
            if web.is_some() {
                body.push_str("</w:hyperlink>");
            }
        }
        body.push_str("</w:p>");
    }
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{WORD_MAIN}" xmlns:r="{RELATIONSHIPS}"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let mut relationships = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="{RELATIONSHIPS}/styles" Target="styles.xml"/><Relationship Id="rIdNumbering" Type="{RELATIONSHIPS}/numbering" Target="numbering.xml"/>"#
    );
    for (index, url) in links.iter().enumerate() {
        let _ = write!(
            relationships,
            r#"<Relationship Id="rIdLink{}" Type="{RELATIONSHIPS}/hyperlink" Target="{}" TargetMode="External"/>"#,
            index.saturating_add(1),
            quick_xml::escape::escape(url.as_str())
        );
    }
    relationships.push_str("</Relationships>");
    let parts: [(&str, String); 6] = [
        ("[Content_Types].xml", CONTENT_TYPES.to_owned()),
        ("_rels/.rels", PACKAGE_RELS.to_owned()),
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", relationships),
        ("word/styles.xml", STYLES.to_owned()),
        ("word/numbering.xml", numbering(&lists)),
    ];
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, content) in parts {
        writer.start_file(name, options).map_err(zip_error)?;
        writer.write_all(content.as_bytes())?;
    }
    Ok(writer.finish().map_err(zip_error)?.into_inner())
}

/// Bullet (abstract 0) and numbered (abstract 1) list formats, three
/// levels deep, and one numbering instance per Markdown list so each
/// numbered list starts at its own number.
fn numbering(lists: &[List]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{WORD_MAIN}">"#
    );
    for (abstract_id, bullet) in [(0, true), (1, false)] {
        let _ = write!(xml, r#"<w:abstractNum w:abstractNumId="{abstract_id}">"#);
        for level in 0..3_u32 {
            let (format, text) = if bullet {
                (
                    "bullet",
                    ["\u{2022}", "\u{25e6}", "\u{25aa}"][level as usize].to_owned(),
                )
            } else {
                ("decimal", format!("%{}.", level + 1))
            };
            let _ = write!(
                xml,
                r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{}" w:hanging="360"/></w:pPr></w:lvl>"#,
                720 * (level + 1)
            );
        }
        xml.push_str("</w:abstractNum>");
    }
    for (index, list) in lists.iter().enumerate() {
        let abstract_id = u8::from(list.start.is_some());
        let _ = write!(
            xml,
            r#"<w:num w:numId="{}"><w:abstractNumId w:val="{abstract_id}"/>"#,
            index.saturating_add(1)
        );
        if let Some(start) = list.start {
            let _ = write!(
                xml,
                r#"<w:lvlOverride w:ilvl="{}"><w:startOverride w:val="{start}"/></w:lvlOverride>"#,
                list.depth.min(2)
            );
        }
        xml.push_str("</w:num>");
    }
    xml.push_str("</w:numbering>");
    xml
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#;

const PACKAGE_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="360" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="36"/><w:szCs w:val="36"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="30"/><w:szCs w:val="30"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="200" w:after="60"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:sz w:val="26"/><w:szCs w:val="26"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:after="40"/><w:ind w:left="720"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Code"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:after="0"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/><w:sz w:val="20"/></w:rPr></w:style><w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style></w:styles>"#;

// ---- PDF ------------------------------------------------------------------

const PAGE_WIDTH: f32 = 595.0;
const PAGE_HEIGHT: f32 = 842.0;
const MARGIN: f32 = 56.0;

/// Helvetica advance widths (per 1000 em) for ASCII 32..=126.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// The four Helvetica faces and Courier, as resource names F1..F5.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Face {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Mono,
}

impl Face {
    const fn of(run: &Run) -> Self {
        match (run.code, run.bold, run.italic) {
            (true, _, _) => Self::Mono,
            (false, true, true) => Self::BoldItalic,
            (false, true, false) => Self::Bold,
            (false, false, true) => Self::Italic,
            (false, false, false) => Self::Regular,
        }
    }

    const fn resource(self) -> &'static [u8] {
        match self {
            Self::Regular => b"F1",
            Self::Bold => b"F2",
            Self::Italic => b"F3",
            Self::BoldItalic => b"F4",
            Self::Mono => b"F5",
        }
    }

    /// The width of `ch` at `size` points.
    fn width(self, ch: char, size: f32) -> f32 {
        let units = if self == Self::Mono {
            600.0
        } else {
            let base = u32::from(ch)
                .checked_sub(32)
                .and_then(|i| HELVETICA.get(usize::try_from(i).ok()?))
                .map_or(556.0, |&w| f32::from(w));
            if matches!(self, Self::Bold | Self::BoldItalic) {
                base * 1.08
            } else {
                base
            }
        };
        units * size / 1000.0
    }
}

/// `ch` in `WinAnsiEncoding`, or `?` when it has no place there.
fn win_ansi(ch: char) -> u8 {
    match ch {
        ' '..='~' | '\u{a0}'..='\u{ff}' => u8::try_from(u32::from(ch)).unwrap_or(b'?'),
        '\u{20ac}' => 0x80,
        '\u{2026}' => 0x85,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201c}' => 0x93,
        '\u{201d}' => 0x94,
        _ => b'?',
    }
}

/// A word to set, and whether it follows the previous one without a space.
struct Piece {
    text: String,
    face: Face,
    glued: bool,
}

fn pieces(block: &Block) -> Vec<Piece> {
    let heading = matches!(block.style, Style::Heading(_));
    let mut out: Vec<Piece> = Vec::new();
    let mut after_space = true;
    for run in &block.runs {
        let mut run = run.clone();
        run.bold |= heading;
        if let Some(url) = linkable(run.link.as_deref()) {
            if url.trim_start_matches("mailto:") != run.text.trim() {
                run.text = format!("{} ({url})", run.text);
            }
        }
        let face = Face::of(&run);
        let starts_spaced = run.text.starts_with(char::is_whitespace);
        for (index, word) in run.text.split_whitespace().enumerate() {
            out.push(Piece {
                text: word.to_owned(),
                face,
                glued: index == 0 && !starts_spaced && !after_space,
            });
        }
        if !run.text.trim().is_empty() || run.text.is_empty() {
            after_space = run.text.ends_with(char::is_whitespace);
        } else {
            after_space = true;
        }
    }
    out
}

/// One page's text drawing operations.
struct Pages {
    done: Vec<Vec<lopdf::content::Operation>>,
    current: Vec<lopdf::content::Operation>,
    y: f32,
}

impl Pages {
    const fn new() -> Self {
        Self {
            done: Vec::new(),
            current: Vec::new(),
            y: PAGE_HEIGHT - MARGIN,
        }
    }

    /// Draws one line of `segments` at `x` with `size`, on a new page when
    /// this one is full.
    fn line(&mut self, x: f32, size: f32, segments: &[(String, Face)]) {
        use lopdf::content::Operation;
        use lopdf::{Object, StringFormat};

        if self.y - size < MARGIN {
            self.done.push(std::mem::take(&mut self.current));
            self.y = PAGE_HEIGHT - MARGIN;
        }
        self.y -= size;
        self.current.push(Operation::new("BT", Vec::new()));
        self.current
            .push(Operation::new("Td", vec![x.into(), self.y.into()]));
        for (text, face) in segments {
            self.current.push(Operation::new(
                "Tf",
                vec![Object::Name(face.resource().to_vec()), size.into()],
            ));
            let bytes: Vec<u8> = text.chars().map(win_ansi).collect();
            self.current.push(Operation::new(
                "Tj",
                vec![Object::String(bytes, StringFormat::Literal)],
            ));
        }
        self.current.push(Operation::new("ET", Vec::new()));
        self.y = size.mul_add(-0.35, self.y);
    }

    fn gap(&mut self, points: f32) {
        self.y -= points;
    }

    fn finish(mut self) -> Vec<Vec<lopdf::content::Operation>> {
        if !self.current.is_empty() || self.done.is_empty() {
            self.done.push(self.current);
        }
        self.done
    }
}

fn pdf_bytes(markdown: &str) -> Result<Vec<u8>, ToolsError> {
    let (blocks, lists) = blocks(markdown);
    let mut numbers: Vec<u64> = lists.iter().map(|list| list.start.unwrap_or(1)).collect();
    let mut pages = Pages::new();
    for block in &blocks {
        let (size, indent) = match block.style {
            Style::Heading(1) => (20.0, 0.0),
            Style::Heading(2) => (16.0, 0.0),
            Style::Heading(_) => (13.0, 0.0),
            Style::Body => (11.0, 0.0),
            Style::Code => (10.0, 0.0),
            Style::Item { depth, .. } => (
                11.0,
                18.0 * f32::from(u8::try_from(depth.min(4)).unwrap_or(4)),
            ),
        };
        if matches!(block.style, Style::Heading(_)) {
            pages.gap(size * 0.6);
        }
        let mut hang = 0.0;
        let mut first: Vec<(String, Face)> = Vec::new();
        if let Style::Item { list, .. } = block.style {
            let marker = match (lists.get(list).and_then(|l| l.start), numbers.get_mut(list)) {
                (Some(_), Some(next)) => {
                    let marker = format!("{next}. ");
                    *next = next.saturating_add(1);
                    marker
                }
                _ => "\u{2022} ".to_owned(),
            };
            hang = marker.chars().map(|c| Face::Regular.width(c, size)).sum();
            first.push((marker, Face::Regular));
        }
        let left = MARGIN + indent;
        let room = PAGE_WIDTH - MARGIN - left - hang;
        let mut line = first;
        let mut used = 0.0_f32;
        let mut first_line = true;
        for piece in pieces(block) {
            let space = if piece.glued || used == 0.0 { "" } else { " " };
            let text = format!("{space}{}", piece.text);
            let width: f32 = text.chars().map(|c| piece.face.width(c, size)).sum();
            if used > 0.0 && used + width > room {
                let x = if first_line { left } else { left + hang };
                pages.line(x, size, &line);
                first_line = false;
                // The word that did not fit starts the next line, without its space.
                used = piece.text.chars().map(|c| piece.face.width(c, size)).sum();
                line = vec![(piece.text, piece.face)];
                continue;
            }
            match line.last_mut() {
                Some((last, face)) if *face == piece.face && used > 0.0 => last.push_str(&text),
                _ => line.push((text, piece.face)),
            }
            used += width;
        }
        if !line.is_empty() {
            let x = if first_line { left } else { left + hang };
            pages.line(x, size, &line);
        }
        pages.gap(if matches!(block.style, Style::Item { .. } | Style::Code) {
            1.0
        } else {
            size * 0.5
        });
    }
    pdf_document(pages.finish())
}

fn pdf_document(pages: Vec<Vec<lopdf::content::Operation>>) -> Result<Vec<u8>, ToolsError> {
    use lopdf::{dictionary, Document, Object, Stream};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut fonts = lopdf::Dictionary::new();
    for (name, base) in [
        ("F1", "Helvetica"),
        ("F2", "Helvetica-Bold"),
        ("F3", "Helvetica-Oblique"),
        ("F4", "Helvetica-BoldOblique"),
        ("F5", "Courier"),
    ] {
        let id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => base,
            "Encoding" => "WinAnsiEncoding",
        });
        fonts.set(name, id);
    }
    let resources = doc.add_object(dictionary! { "Font" => fonts });
    let mut kids: Vec<Object> = Vec::new();
    for operations in pages {
        let content = lopdf::content::Content { operations };
        let encoded = content.encode().map_err(zip_error)?;
        let contents = doc.add_object(Stream::new(dictionary! {}, encoded));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => contents,
        });
        kids.push(page.into());
    }
    let count = i64::try_from(kids.len()).unwrap_or(i64::MAX);
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => count,
            "Resources" => resources,
            "MediaBox" => vec![0.into(), 0.into(), PAGE_WIDTH.into(), PAGE_HEIGHT.into()],
        }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests;
