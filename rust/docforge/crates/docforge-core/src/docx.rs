//! DOCX (Office Open XML) reader and writer.
//!
//! The writer emits an uncompressed ZIP32 package. The reader supports the
//! common STORE and DEFLATE ZIP methods and parses WordprocessingML paragraphs,
//! runs, basic paragraph styles, numbered lists, and tables into `DocumentSpec`.

use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;

use flate2::read::DeflateDecoder;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use thiserror::Error;

use crate::model::{BBox, Block, BlockKind, DocumentSpec, Meta, PageSpec, Span};

const CONTENT_TYPES: &str = "[Content_Types].xml";
const DOCUMENT_XML: &str = "word/document.xml";
const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const OFFICE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAX_DOCUMENT_XML_SIZE: usize = 128 * 1024 * 1024;

/// Errors returned while reading or writing a DOCX package.
#[derive(Debug, Error)]
pub enum DocxError {
    /// A file could not be read.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The input is not a supported ZIP32 archive or contains corrupt entries.
    #[error("invalid DOCX archive: {0}")]
    Archive(String),
    /// The package does not contain the required main document part.
    #[error("DOCX package is missing word/document.xml")]
    MissingDocumentXml,
    /// The WordprocessingML document could not be parsed.
    #[error("invalid WordprocessingML: {0}")]
    Xml(String),
    /// The generated package exceeds a ZIP32 size or count limit.
    #[error("DOCX package is too large for ZIP32")]
    ArchiveTooLarge,
    /// A ZIP entry name exceeds the format's 16-bit length limit.
    #[error("DOCX ZIP entry name is too long")]
    EntryNameTooLong,
    /// A ZIP package contains more entries than ZIP32 supports.
    #[error("DOCX package contains too many ZIP entries")]
    TooManyEntries,
}

#[derive(Debug)]
struct ZipEntry {
    name: &'static str,
    content: Vec<u8>,
}

#[derive(Debug)]
struct CentralEntry {
    name: Vec<u8>,
    crc: u32,
    size: u32,
    offset: u32,
}

#[derive(Debug, Default)]
struct RunBuilder {
    text: String,
    bold: bool,
    italic: bool,
}

#[derive(Debug)]
struct ParagraphBuilder {
    kind: BlockKind,
    text: String,
    spans: Vec<Span>,
}

impl Default for ParagraphBuilder {
    fn default() -> Self {
        Self {
            kind: BlockKind::Paragraph,
            text: String::new(),
            spans: Vec::new(),
        }
    }
}

#[derive(Debug, Default)]
struct TableBuilder {
    rows: Vec<Vec<String>>,
}

#[derive(Debug, Default)]
struct DocumentParser {
    in_body: bool,
    in_text: bool,
    paragraph: Option<ParagraphBuilder>,
    run: Option<RunBuilder>,
    table: Option<TableBuilder>,
    row: Option<Vec<String>>,
    cell: Option<String>,
    blocks: Vec<(BlockKind, String, Vec<Span>)>,
    width_pt: f32,
    height_pt: f32,
}

impl DocumentParser {
    fn new() -> Self {
        Self {
            width_pt: 612.0,
            height_pt: 792.0,
            ..Self::default()
        }
    }

    fn start(&mut self, name: &[u8], element: &BytesStart<'_>) -> Result<(), DocxError> {
        if name == b"body" {
            self.in_body = true;
            return Ok(());
        }
        if !self.in_body {
            return Ok(());
        }

        match name {
            b"p" => self.paragraph = Some(ParagraphBuilder::default()),
            b"tbl" => self.table = Some(TableBuilder::default()),
            b"tr" if self.table.is_some() => self.row = Some(Vec::new()),
            b"tc" if self.row.is_some() => self.cell = Some(String::new()),
            b"r" if self.paragraph.is_some() => self.run = Some(RunBuilder::default()),
            b"t" if self.run.is_some() => self.in_text = true,
            b"tab" if self.run.is_some() => self
                .run
                .as_mut()
                .expect("run was just checked")
                .text
                .push('\t'),
            b"br" | b"cr" if self.run.is_some() => self
                .run
                .as_mut()
                .expect("run was just checked")
                .text
                .push('\n'),
            b"b" if self.run.is_some() => {
                self.run.as_mut().expect("run was just checked").bold =
                    !attribute_is_false(element, b"val")?;
            }
            b"i" if self.run.is_some() => {
                self.run.as_mut().expect("run was just checked").italic =
                    !attribute_is_false(element, b"val")?;
            }
            b"pStyle" if self.paragraph.is_some() => {
                if let Some(style) = attribute_value(element, b"val")? {
                    let paragraph = self.paragraph.as_mut().expect("paragraph was checked");
                    if let Some(kind) = block_kind_for_style(&style) {
                        paragraph.kind = kind;
                    }
                }
            }
            b"numPr" if self.paragraph.is_some() => {
                self.paragraph.as_mut().expect("paragraph was checked").kind = BlockKind::List;
            }
            b"pgSz" => {
                if let Some(width) =
                    attribute_value(element, b"w")?.and_then(|value| value.parse::<u32>().ok())
                {
                    if width > 0 {
                        self.width_pt = width as f32 / 20.0;
                    }
                }
                if let Some(height) =
                    attribute_value(element, b"h")?.and_then(|value| value.parse::<u32>().ok())
                {
                    if height > 0 {
                        self.height_pt = height as f32 / 20.0;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, name: &[u8]) {
        if name == b"body" {
            self.in_body = false;
            return;
        }
        if !self.in_body {
            return;
        }

        match name {
            b"t" => self.in_text = false,
            b"r" => {
                if let (Some(run), Some(paragraph)) = (self.run.take(), self.paragraph.as_mut()) {
                    if !run.text.is_empty() {
                        paragraph.text.push_str(&run.text);
                        paragraph.spans.push(Span {
                            text: run.text,
                            bold: run.bold,
                            italic: run.italic,
                            lang: None,
                            note_ref: None,
                        });
                    }
                }
            }
            b"p" => {
                if let Some(paragraph) = self.paragraph.take() {
                    if !paragraph.text.trim().is_empty() {
                        if let Some(cell) = self.cell.as_mut() {
                            if !cell.is_empty() {
                                cell.push('\n');
                            }
                            cell.push_str(&paragraph.text);
                        } else {
                            self.blocks
                                .push((paragraph.kind, paragraph.text, paragraph.spans));
                        }
                    }
                }
            }
            b"tc" => {
                if let (Some(cell), Some(row)) = (self.cell.take(), self.row.as_mut()) {
                    row.push(cell);
                }
            }
            b"tr" => {
                if let (Some(row), Some(table)) = (self.row.take(), self.table.as_mut()) {
                    table.rows.push(row);
                }
            }
            b"tbl" => {
                if let Some(table) = self.table.take() {
                    let text = table
                        .rows
                        .iter()
                        .map(|row| row.join("\t"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.trim().is_empty() {
                        self.blocks.push((BlockKind::Table, text, Vec::new()));
                    }
                }
            }
            _ => {}
        }
    }

    fn finish(self, source_path: &Path, language: &str) -> DocumentSpec {
        let title = source_path
            .file_stem()
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Документ");
        let language = if language.trim().is_empty() {
            "und"
        } else {
            language.trim()
        };
        let mut document = DocumentSpec::new(title, language);
        let mut page = PageSpec::new(0, self.width_pt, self.height_pt);
        let block_count = self.blocks.len();
        for (ordinal, (kind, text, spans)) in self.blocks.into_iter().enumerate() {
            let step = 0.90 / block_count.max(1) as f32;
            let y0 = 0.05 + step * ordinal as f32;
            let y1 = if ordinal + 1 == block_count {
                0.95
            } else {
                y0 + step
            };
            let mut block = Block::new(0, ordinal, kind, text, BBox::new(0.05, y0, 0.95, y1));
            if !spans.is_empty() {
                block.spans = spans;
            }
            page.blocks.push(block);
        }
        if let Some(title) = page
            .blocks
            .iter()
            .find(|block| block.kind == BlockKind::Title)
            .map(|block| block.text.trim())
            .filter(|title| !title.is_empty())
        {
            document.title = title.to_string();
        }
        document.meta = Meta::new(source_path.to_string_lossy().into_owned(), 1);
        document.pages.push(page);
        document
    }
}

/// Reads a DOCX file into a one-page flow representation in `DocumentSpec`.
///
/// DOCX does not store fixed page-level text boxes; output blocks therefore use
/// sequential normalized estimates. Paragraph styles, list paragraphs, run
/// bold/italic formatting, and table cell text are retained.
pub fn read_docx(path: &Path, language: &str) -> Result<DocumentSpec, DocxError> {
    let bytes = std::fs::read(path)?;
    read_docx_bytes(path, &bytes, language)
}

fn read_docx_bytes(
    source_path: &Path,
    archive: &[u8],
    language: &str,
) -> Result<DocumentSpec, DocxError> {
    let xml = read_zip_entry(archive, DOCUMENT_XML)?.ok_or(DocxError::MissingDocumentXml)?;
    parse_document_xml(source_path, &xml, language)
}

fn parse_document_xml(
    source_path: &Path,
    xml: &[u8],
    language: &str,
) -> Result<DocumentSpec, DocxError> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut parser = DocumentParser::new();

    loop {
        match reader
            .read_event()
            .map_err(|error| DocxError::Xml(error.to_string()))?
        {
            Event::Start(element) => {
                let name = element.name();
                parser.start(local_name(name.as_ref()), &element)?;
            }
            Event::Empty(element) => {
                let name = element.name();
                let name = local_name(name.as_ref()).to_vec();
                parser.start(&name, &element)?;
                parser.end(&name);
            }
            Event::End(element) => {
                let name = element.name();
                parser.end(local_name(name.as_ref()));
            }
            Event::Text(text) if parser.in_text => {
                let text = text
                    .xml10_content()
                    .map_err(|error| DocxError::Xml(error.to_string()))?;
                if let Some(run) = parser.run.as_mut() {
                    run.text.push_str(&text);
                }
            }
            Event::GeneralRef(reference) if parser.in_text => {
                let value = if let Some(character) = reference
                    .resolve_char_ref()
                    .map_err(|error| DocxError::Xml(error.to_string()))?
                {
                    character.to_string()
                } else {
                    let entity = reference
                        .decode()
                        .map_err(|error| DocxError::Xml(error.to_string()))?;
                    quick_xml::escape::resolve_predefined_entity(&entity)
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            DocxError::Xml(format!("unknown XML entity reference &{entity};"))
                        })?
                };
                if let Some(run) = parser.run.as_mut() {
                    run.text.push_str(&value);
                }
            }
            Event::CData(text) if parser.in_text => {
                let text = text
                    .decode()
                    .map_err(|error| DocxError::Xml(error.to_string()))?;
                if let Some(run) = parser.run.as_mut() {
                    run.text.push_str(&text);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    Ok(parser.finish(source_path, language))
}

/// Creates a DOCX package from a [`DocumentSpec`].
///
/// The package is a valid OPC ZIP32 document with content types, package
/// relationships, document XML, styles, and a single-level bullet numbering
/// definition. Tables use tab-separated cells and newline-separated rows in the
/// shared model.
pub fn write_docx(document: &DocumentSpec) -> Result<Vec<u8>, DocxError> {
    let (width_pt, height_pt) = document
        .pages
        .first()
        .map(|page| (page.width_pt, page.height_pt))
        .unwrap_or((612.0, 792.0));
    let mut document_xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"\n\
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\n\
         <w:body>\n",
    );
    for block in document.pages.iter().flat_map(|page| &page.blocks) {
        if block.kind == BlockKind::Table {
            write_table(&mut document_xml, &block.text);
        } else {
            write_paragraph(&mut document_xml, block);
        }
    }
    let width_twips = to_twips(width_pt);
    let height_twips = to_twips(height_pt);
    writeln!(
        &mut document_xml,
        "<w:sectPr><w:pgSz w:w=\"{width_twips}\" w:h=\"{height_twips}\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr>"
    )
    .expect("writing into a String cannot fail");
    document_xml.push_str("</w:body></w:document>");

    let entries = [
        ZipEntry {
            name: CONTENT_TYPES,
            content: content_types_xml().into_bytes(),
        },
        ZipEntry {
            name: "_rels/.rels",
            content: root_relationships_xml().into_bytes(),
        },
        ZipEntry {
            name: DOCUMENT_XML,
            content: document_xml.into_bytes(),
        },
        ZipEntry {
            name: "word/styles.xml",
            content: styles_xml().into_bytes(),
        },
        ZipEntry {
            name: "word/numbering.xml",
            content: numbering_xml().into_bytes(),
        },
        ZipEntry {
            name: "word/_rels/document.xml.rels",
            content: document_relationships_xml().into_bytes(),
        },
    ];
    write_store_archive(&entries)
}

fn write_paragraph(output: &mut String, block: &Block) {
    output.push_str("<w:p>");
    let style = match block.kind {
        BlockKind::Title => Some("Title"),
        BlockKind::Heading => Some("Heading1"),
        BlockKind::Quote => Some("Quote"),
        BlockKind::Caption | BlockKind::Figure => Some("Caption"),
        BlockKind::Footnote => Some("FootnoteText"),
        _ => None,
    };
    if style.is_some() || block.kind == BlockKind::List {
        output.push_str("<w:pPr>");
        if let Some(style) = style {
            write!(output, "<w:pStyle w:val=\"{style}\"/>")
                .expect("writing into a String cannot fail");
        }
        if block.kind == BlockKind::List {
            output.push_str("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr>");
        }
        output.push_str("</w:pPr>");
    }

    let spans_match = block
        .spans
        .iter()
        .map(|span| span.text.as_str())
        .collect::<String>()
        == block.text;
    if spans_match && !block.spans.is_empty() {
        for span in &block.spans {
            write_run(output, &span.text, span.bold, span.italic);
        }
    } else {
        write_run(output, &block.text, false, false);
    }
    output.push_str("</w:p>\n");
}

fn write_run(output: &mut String, text: &str, bold: bool, italic: bool) {
    output.push_str("<w:r>");
    if bold || italic {
        output.push_str("<w:rPr>");
        if bold {
            output.push_str("<w:b/>");
        }
        if italic {
            output.push_str("<w:i/>");
        }
        output.push_str("</w:rPr>");
    }

    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut segment = String::new();
    for character in normalized.chars() {
        match character {
            '\n' | '\t' => {
                if !segment.is_empty() {
                    write_text_node(output, &segment);
                    segment.clear();
                }
                output.push_str(if character == '\n' {
                    "<w:br/>"
                } else {
                    "<w:tab/>"
                });
            }
            _ => segment.push(character),
        }
    }
    if !segment.is_empty() {
        write_text_node(output, &segment);
    }
    output.push_str("</w:r>");
}

fn write_text_node(output: &mut String, text: &str) {
    output.push_str("<w:t xml:space=\"preserve\">");
    output.push_str(&escape_xml(text));
    output.push_str("</w:t>");
}

fn write_table(output: &mut String, text: &str) {
    output.push_str("<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/></w:tblPr>");
    for row in text.lines() {
        output.push_str("<w:tr>");
        for cell in row.split('\t') {
            output.push_str("<w:tc><w:p>");
            write_run(output, cell, false, false);
            output.push_str("</w:p></w:tc>");
        }
        output.push_str("</w:tr>");
    }
    output.push_str("</w:tbl>\n");
}

fn content_types_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"{CT_NS}\">\n\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\n\
         <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\n\
         <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\n\
         <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\n\
         </Types>"
    )
}

fn root_relationships_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"{REL_NS}\">\n\
         <Relationship Id=\"rId1\" Type=\"{OFFICE_REL}/officeDocument\" Target=\"word/document.xml\"/>\n\
         </Relationships>"
    )
}

fn document_relationships_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"{REL_NS}\">\n\
         <Relationship Id=\"rIdStyles\" Type=\"{OFFICE_REL}/styles\" Target=\"styles.xml\"/>\n\
         <Relationship Id=\"rIdNumbering\" Type=\"{OFFICE_REL}/numbering\" Target=\"numbering.xml\"/>\n\
         </Relationships>"
    )
}

fn styles_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:styles xmlns:w=\"{W_NS}\">\n\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>\n\
         <w:style w:type=\"paragraph\" w:styleId=\"Title\"><w:name w:val=\"Title\"/></w:style>\n\
         <w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/><w:outlineLvl w:val=\"0\"/></w:style>\n\
         <w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/></w:style>\n\
         <w:style w:type=\"paragraph\" w:styleId=\"Caption\"><w:name w:val=\"Caption\"/></w:style>\n\
         <w:style w:type=\"paragraph\" w:styleId=\"FootnoteText\"><w:name w:val=\"footnote text\"/></w:style>\n\
         <w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/></w:style>\n\
         </w:styles>"
    )
}

fn numbering_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:numbering xmlns:w=\"{W_NS}\">\n\
         <w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"singleLevel\"/><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"•\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:tabs><w:tab w:val=\"num\" w:pos=\"720\"/></w:tabs><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr></w:lvl></w:abstractNum>\n\
         <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\n\
         </w:numbering>"
    )
}

fn block_kind_for_style(style: &str) -> Option<BlockKind> {
    let style = style.to_ascii_lowercase();
    if style == "title" {
        Some(BlockKind::Title)
    } else if style.starts_with("heading") || style.starts_with("subtitle") {
        Some(BlockKind::Heading)
    } else if style.contains("quote") {
        Some(BlockKind::Quote)
    } else if style.contains("caption") || style.contains("figure") {
        Some(BlockKind::Caption)
    } else if style.contains("footnote") {
        Some(BlockKind::Footnote)
    } else if style.contains("list") {
        Some(BlockKind::List)
    } else {
        None
    }
}

fn attribute_value(element: &BytesStart<'_>, key: &[u8]) -> Result<Option<String>, DocxError> {
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|error| DocxError::Xml(error.to_string()))?;
        if local_name(attribute.key.as_ref()) == key {
            return attribute
                .unescape_value()
                .map(|value| Some(value.into_owned()))
                .map_err(|error| DocxError::Xml(error.to_string()));
        }
    }
    Ok(None)
}

fn attribute_is_false(element: &BytesStart<'_>, key: &[u8]) -> Result<bool, DocxError> {
    Ok(attribute_value(element, key)?
        .is_some_and(|value| matches!(value.as_str(), "0" | "false" | "off" | "none")))
}

fn local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|byte| *byte == b':').next().unwrap_or(name)
}

fn to_twips(points: f32) -> u32 {
    if points.is_finite() && points > 0.0 {
        (points * 20.0).round().clamp(1.0, u32::MAX as f32) as u32
    } else {
        12_240
    }
}

fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}' => {
                escaped.push('\u{FFFD}')
            }
            _ => escaped.push(character),
        }
    }
    escaped
}

fn write_store_archive(entries: &[ZipEntry]) -> Result<Vec<u8>, DocxError> {
    if entries.len() > u16::MAX as usize {
        return Err(DocxError::TooManyEntries);
    }
    let mut archive = Vec::new();
    let mut central = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = entry.name.as_bytes();
        let name_len = u16::try_from(name.len()).map_err(|_| DocxError::EntryNameTooLong)?;
        let size = u32::try_from(entry.content.len()).map_err(|_| DocxError::ArchiveTooLarge)?;
        let offset = u32::try_from(archive.len()).map_err(|_| DocxError::ArchiveTooLarge)?;
        let crc = crc32fast::hash(&entry.content);

        put_u32(&mut archive, 0x0403_4b50);
        put_u16(&mut archive, 20);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0x0021);
        put_u32(&mut archive, crc);
        put_u32(&mut archive, size);
        put_u32(&mut archive, size);
        put_u16(&mut archive, name_len);
        put_u16(&mut archive, 0);
        archive.extend_from_slice(name);
        archive.extend_from_slice(&entry.content);
        central.push(CentralEntry {
            name: name.to_vec(),
            crc,
            size,
            offset,
        });
    }

    let directory_offset = u32::try_from(archive.len()).map_err(|_| DocxError::ArchiveTooLarge)?;
    for entry in &central {
        let name_len = u16::try_from(entry.name.len()).map_err(|_| DocxError::EntryNameTooLong)?;
        put_u32(&mut archive, 0x0201_4b50);
        put_u16(&mut archive, 20);
        put_u16(&mut archive, 20);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0x0021);
        put_u32(&mut archive, entry.crc);
        put_u32(&mut archive, entry.size);
        put_u32(&mut archive, entry.size);
        put_u16(&mut archive, name_len);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0);
        put_u16(&mut archive, 0);
        put_u32(&mut archive, 0);
        put_u32(&mut archive, entry.offset);
        archive.extend_from_slice(&entry.name);
    }

    let directory_size = archive
        .len()
        .checked_sub(directory_offset as usize)
        .and_then(|size| u32::try_from(size).ok())
        .ok_or(DocxError::ArchiveTooLarge)?;
    let entry_count = u16::try_from(central.len()).map_err(|_| DocxError::TooManyEntries)?;
    put_u32(&mut archive, 0x0605_4b50);
    put_u16(&mut archive, 0);
    put_u16(&mut archive, 0);
    put_u16(&mut archive, entry_count);
    put_u16(&mut archive, entry_count);
    put_u32(&mut archive, directory_size);
    put_u32(&mut archive, directory_offset);
    put_u16(&mut archive, 0);
    Ok(archive)
}

fn read_zip_entry(archive: &[u8], wanted: &str) -> Result<Option<Vec<u8>>, DocxError> {
    if archive.len() < 22 {
        return Err(DocxError::Archive("file is too short to be ZIP".into()));
    }
    let search_start = archive.len().saturating_sub(22 + u16::MAX as usize);
    let end_offset = archive[search_start..]
        .windows(4)
        .rposition(|window| window == b"PK\x05\x06")
        .map(|offset| search_start + offset)
        .ok_or_else(|| DocxError::Archive("end-of-central-directory record not found".into()))?;
    let count = usize::from(read_u16(archive, end_offset + 10)?);
    let mut cursor = usize::try_from(read_u32(archive, end_offset + 16)?)
        .map_err(|_| DocxError::Archive("central-directory offset overflow".into()))?;

    for _ in 0..count {
        ensure_signature(archive, cursor, b"PK\x01\x02")?;
        let flags = read_u16(archive, cursor + 8)?;
        let method = read_u16(archive, cursor + 10)?;
        let compressed_size = usize::try_from(read_u32(archive, cursor + 20)?)
            .map_err(|_| DocxError::Archive("compressed size overflow".into()))?;
        let uncompressed_size = usize::try_from(read_u32(archive, cursor + 24)?)
            .map_err(|_| DocxError::Archive("uncompressed size overflow".into()))?;
        let name_len = usize::from(read_u16(archive, cursor + 28)?);
        let extra_len = usize::from(read_u16(archive, cursor + 30)?);
        let comment_len = usize::from(read_u16(archive, cursor + 32)?);
        let local_offset = usize::try_from(read_u32(archive, cursor + 42)?)
            .map_err(|_| DocxError::Archive("local-header offset overflow".into()))?;
        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| DocxError::Archive("entry-name range overflow".into()))?;
        let name = checked_slice(archive, name_start, name_end)?;
        if name == wanted.as_bytes() {
            if uncompressed_size > MAX_DOCUMENT_XML_SIZE || compressed_size > MAX_DOCUMENT_XML_SIZE
            {
                return Err(DocxError::Archive(format!(
                    "{wanted} exceeds the supported uncompressed size"
                )));
            }
            if flags & 1 != 0 {
                return Err(DocxError::Archive(
                    "encrypted entries are unsupported".into(),
                ));
            }
            ensure_signature(archive, local_offset, b"PK\x03\x04")?;
            let local_flags = read_u16(archive, local_offset + 6)?;
            let local_method = read_u16(archive, local_offset + 8)?;
            if local_flags != flags || local_method != method {
                return Err(DocxError::Archive(
                    "local and central entry headers disagree".into(),
                ));
            }
            let local_name_len = usize::from(read_u16(archive, local_offset + 26)?);
            let local_extra_len = usize::from(read_u16(archive, local_offset + 28)?);
            let local_name_start = local_offset
                .checked_add(30)
                .ok_or_else(|| DocxError::Archive("local entry range overflow".into()))?;
            let local_name_end = local_name_start
                .checked_add(local_name_len)
                .ok_or_else(|| DocxError::Archive("local entry name range overflow".into()))?;
            let local_name = checked_slice(archive, local_name_start, local_name_end)?;
            if local_name != name {
                return Err(DocxError::Archive(
                    "local and central entry names disagree".into(),
                ));
            }
            let data_start = local_name_end
                .checked_add(local_extra_len)
                .ok_or_else(|| DocxError::Archive("local entry range overflow".into()))?;
            let data_end = data_start
                .checked_add(compressed_size)
                .ok_or_else(|| DocxError::Archive("compressed entry range overflow".into()))?;
            let data = checked_slice(archive, data_start, data_end)?;
            let result = match method {
                0 => data.to_vec(),
                8 => {
                    let mut decoder =
                        DeflateDecoder::new(data).take(MAX_DOCUMENT_XML_SIZE as u64 + 1);
                    let mut decoded = Vec::with_capacity(uncompressed_size);
                    decoder.read_to_end(&mut decoded)?;
                    if decoded.len() > MAX_DOCUMENT_XML_SIZE {
                        return Err(DocxError::Archive(
                            "decompressed document part exceeds the supported size".into(),
                        ));
                    }
                    decoded
                }
                _ => {
                    return Err(DocxError::Archive(format!(
                        "unsupported compression method {method}"
                    )))
                }
            };
            if result.len() != uncompressed_size {
                return Err(DocxError::Archive("uncompressed size mismatch".into()));
            }
            let expected_crc = read_u32(archive, cursor + 16)?;
            if crc32fast::hash(&result) != expected_crc {
                return Err(DocxError::Archive("entry CRC mismatch".into()));
            }
            return Ok(Some(result));
        }
        cursor = name_end
            .checked_add(extra_len + comment_len)
            .ok_or_else(|| DocxError::Archive("central-directory range overflow".into()))?;
    }
    Ok(None)
}

fn ensure_signature(bytes: &[u8], offset: usize, signature: &[u8; 4]) -> Result<(), DocxError> {
    if checked_slice(bytes, offset, offset.saturating_add(4))? == signature.as_slice() {
        Ok(())
    } else {
        Err(DocxError::Archive("invalid ZIP header signature".into()))
    }
}

fn checked_slice(bytes: &[u8], start: usize, end: usize) -> Result<&[u8], DocxError> {
    bytes
        .get(start..end)
        .ok_or_else(|| DocxError::Archive("truncated ZIP entry".into()))
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, DocxError> {
    let raw = checked_slice(bytes, offset, offset.saturating_add(2))?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, DocxError> {
    let raw = checked_slice(bytes, offset, offset.saturating_add(4))?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn put_u16(output: &mut Vec<u8>, value: u16) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PageSpec;

    fn sample_document() -> DocumentSpec {
        let mut document = DocumentSpec::new("DOCX roundtrip", "en");
        let mut page = PageSpec::new(0, 595.0, 842.0);
        let mut title = Block::new(
            0,
            0,
            BlockKind::Title,
            "A & B <book>",
            BBox::new(0.1, 0.1, 0.9, 0.2),
        );
        title.spans = vec![Span {
            text: "A & B <book>".into(),
            bold: true,
            italic: false,
            lang: None,
            note_ref: None,
        }];
        page.blocks.push(title);
        for (ordinal, kind, text) in [
            (1, BlockKind::Heading, "Chapter one"),
            (2, BlockKind::Paragraph, "Plain text"),
            (3, BlockKind::List, "List item"),
            (4, BlockKind::Quote, "A quotation"),
            (5, BlockKind::Table, "left\tright\nup\tdown"),
            (6, BlockKind::Caption, "Figure caption"),
            (7, BlockKind::Footnote, "Footnote text"),
            (8, BlockKind::Paragraph, "line one\nline two\tend"),
        ] {
            page.blocks.push(Block::new(
                0,
                ordinal,
                kind,
                text,
                BBox::new(0.1, 0.2, 0.9, 0.3),
            ));
        }
        document.pages.push(page);
        document
    }

    #[test]
    fn docx_roundtrip_preserves_text_kinds_and_run_formatting() {
        let expected = sample_document();
        let bytes = write_docx(&expected).unwrap();
        let actual = read_docx_bytes(Path::new("roundtrip.docx"), &bytes, "en").unwrap();

        assert_eq!(actual.title, "A & B <book>");
        assert_eq!(actual.pages[0].width_pt, 595.0);
        assert_eq!(actual.pages[0].height_pt, 842.0);
        assert_eq!(actual.pages[0].blocks.len(), expected.pages[0].blocks.len());
        for (actual, expected) in actual.pages[0].blocks.iter().zip(&expected.pages[0].blocks) {
            assert_eq!(actual.kind, expected.kind);
            assert_eq!(actual.text, expected.text);
        }
        assert!(actual.pages[0].blocks[0].spans[0].bold);
    }

    #[test]
    fn parser_is_namespace_prefix_independent_and_decodes_entities() {
        let xml = br#"<?xml version="1.0"?><d:document xmlns:d="urn:word"><d:body><d:p><d:pPr><d:pStyle d:val="Heading2"/></d:pPr><d:r><d:t>Fish &amp; Chips &#x1F41F; &lt;ok&gt; &quot;x&quot; &apos;y&apos;</d:t></d:r></d:p></d:body></d:document>"#;
        let document = parse_document_xml(Path::new("custom.docx"), xml, "en").unwrap();
        assert_eq!(document.pages[0].blocks[0].kind, BlockKind::Heading);
        assert_eq!(
            document.pages[0].blocks[0].text,
            "Fish & Chips 🐟 <ok> \"x\" 'y'"
        );
    }

    #[test]
    fn rejects_invalid_and_missing_document_parts() {
        assert!(read_docx_bytes(Path::new("bad.docx"), b"not a zip", "und").is_err());
        let archive = write_store_archive(&[ZipEntry {
            name: "word/styles.xml",
            content: b"<styles/>".to_vec(),
        }])
        .unwrap();
        assert!(matches!(
            read_docx_bytes(Path::new("missing.docx"), &archive, "und"),
            Err(DocxError::MissingDocumentXml)
        ));
    }
}
