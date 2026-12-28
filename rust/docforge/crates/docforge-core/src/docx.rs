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
    #[error("could not read figure image: {0}")]
    Figure(String),
}

#[derive(Debug)]
struct ZipEntry {
    name: String,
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
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
         xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\n\
         <w:body>\n",
    );
    let mut media = Vec::new();
    let mut relationships = String::new();
    let paginated = document.pages.iter().any(|page| {
        page.image.is_some()
            || page.layout_edited
            || page.signature.is_some()
            || page.blocks.iter().any(|block| block.image.is_some())
    });
    for (index, page) in document.pages.iter().enumerate() {
        if paginated && index > 0 {
            let previous = &document.pages[index - 1];
            document_xml.push_str("<w:p><w:pPr>");
            write_section(
                &mut document_xml,
                previous.width_pt,
                previous.height_pt,
                true,
            );
            document_xml.push_str("</w:pPr></w:p>");
        }
        if let Some((bbox, png)) = crate::signature::png(page) {
            let id = index + 1;
            write_picture(
                &mut document_xml,
                page,
                bbox,
                id,
                "Signature",
                &format!("rIdInk{id}"),
            );
            write!(relationships, "<Relationship Id=\"rIdInk{id}\" Type=\"{OFFICE_REL}/image\" Target=\"media/ink{id}.png\"/>").unwrap();
            media.push(ZipEntry {
                name: format!("word/media/ink{id}.png"),
                content: png,
            });
        }
        for block in &page.blocks {
            if block.image.is_some() {
                let id = document.pages.len() + media.len() + 1;
                let relationship = format!("rIdFigure{id}");
                let filename = format!("figure{id}.png");
                let png = crate::editor::figure_png(block)
                    .map_err(|error| DocxError::Figure(error.to_string()))?;
                write_picture(
                    &mut document_xml,
                    page,
                    block.bbox,
                    id,
                    "Figure",
                    &relationship,
                );
                write!(relationships, "<Relationship Id=\"{relationship}\" Type=\"{OFFICE_REL}/image\" Target=\"media/{filename}\"/>").unwrap();
                media.push(ZipEntry {
                    name: format!("word/media/{filename}"),
                    content: png,
                });
            } else if let Some(table) = &block.table {
                write_grid(&mut document_xml, table, page);
            } else if block.kind == BlockKind::Table {
                write_table(&mut document_xml, &block.text);
            } else {
                write_paragraph(
                    &mut document_xml,
                    block,
                    (page.image.is_some() || page.layout_edited).then_some(page),
                );
            }
        }
    }
    let (width_pt, height_pt) = if paginated {
        document
            .pages
            .last()
            .map(|p| (p.width_pt, p.height_pt))
            .unwrap_or((width_pt, height_pt))
    } else {
        (width_pt, height_pt)
    };
    write_section(&mut document_xml, width_pt, height_pt, false);
    document_xml.push_str("</w:body></w:document>");

    let mut entries = vec![
        ZipEntry {
            name: CONTENT_TYPES.into(),
            content: content_types_xml().into_bytes(),
        },
        ZipEntry {
            name: "_rels/.rels".into(),
            content: root_relationships_xml().into_bytes(),
        },
        ZipEntry {
            name: DOCUMENT_XML.into(),
            content: document_xml.into_bytes(),
        },
        ZipEntry {
            name: "word/styles.xml".into(),
            content: styles_xml().into_bytes(),
        },
        ZipEntry {
            name: "word/numbering.xml".into(),
            content: numbering_xml().into_bytes(),
        },
        ZipEntry {
            name: "word/_rels/document.xml.rels".into(),
            content: document_relationships_xml()
                .replace(
                    "</Relationships>",
                    &format!("{relationships}</Relationships>"),
                )
                .into_bytes(),
        },
    ];
    entries.extend(media);
    write_store_archive(&entries)
}

fn write_section(output: &mut String, width_pt: f32, height_pt: f32, next_page: bool) {
    let (width, height) = (to_twips(width_pt), to_twips(height_pt));
    output.push_str("<w:sectPr>");
    if next_page {
        output.push_str("<w:type w:val=\"nextPage\"/>");
    }
    write!(output, r#"<w:pgSz w:w="{width}" w:h="{height}"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#).unwrap();
}

fn write_paragraph(output: &mut String, block: &Block, positioned: Option<&PageSpec>) {
    output.push_str("<w:p>");
    let style = match block.kind {
        BlockKind::Title => Some("Title"),
        BlockKind::Heading => Some("Heading1"),
        BlockKind::Quote => Some("Quote"),
        BlockKind::Caption | BlockKind::Figure => Some("Caption"),
        BlockKind::Footnote => Some("FootnoteText"),
        _ => None,
    };
    if style.is_some() || block.kind == BlockKind::List || positioned.is_some() {
        output.push_str("<w:pPr>");
        if let Some(style) = style {
            write!(output, "<w:pStyle w:val=\"{style}\"/>")
                .expect("writing into a String cannot fail");
        }
        if let Some(page) = positioned {
            let x = offset_twips(block.bbox.x0 * page.width_pt);
            let y = offset_twips(block.bbox.y0 * page.height_pt);
            let w = to_twips((block.bbox.width() * page.width_pt + 4.0).max(10.0));
            write!(output, r#"<w:framePr w:w="{w}" w:x="{x}" w:y="{y}" w:hAnchor="page" w:vAnchor="page" w:wrap="none" w:hSpace="0" w:vSpace="0"/><w:spacing w:before="0" w:after="0"/>"#).unwrap();
        }
        if block.kind == BlockKind::List {
            output.push_str("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr>");
        }
        output.push_str("</w:pPr>");
    }

    let font_size = positioned.map(|page| {
        let lines = block.text.lines().count().max(1) as f32;
        let longest = block
            .text
            .lines()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let fit = (block.bbox.width() * page.width_pt + 4.0) / (longest * 0.54);
        (block.bbox.height() * page.height_pt / lines * 1.15)
            .min(fit)
            .clamp(7.0, 36.0)
    });
    let text_style = block.style.as_ref().filter(|style| style.is_valid());
    let font_size = text_style.and_then(|style| style.size_pt).or(font_size);
    let spans_match = block
        .spans
        .iter()
        .map(|span| span.text.as_str())
        .collect::<String>()
        == block.text;
    if spans_match && !block.spans.is_empty() {
        for span in &block.spans {
            write_run_sized(
                output,
                &span.text,
                span.bold,
                span.italic,
                font_size,
                text_style,
            );
        }
    } else {
        write_run_sized(output, &block.text, false, false, font_size, text_style);
    }
    output.push_str("</w:p>\n");
}

fn write_run(output: &mut String, text: &str, bold: bool, italic: bool) {
    write_run_sized(output, text, bold, italic, None, None);
}

fn write_run_sized(
    output: &mut String,
    text: &str,
    bold: bool,
    italic: bool,
    font_size: Option<f32>,
    text_style: Option<&crate::model::TextStyle>,
) {
    output.push_str("<w:r>");
    if bold || italic || font_size.is_some() || text_style.is_some() {
        output.push_str("<w:rPr>");
        if let Some(family) = text_style.and_then(|style| style.font_family) {
            let font = family.name();
            write!(
                output,
                r#"<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/>"#
            )
            .unwrap();
        }
        if bold {
            output.push_str("<w:b/>");
        }
        if italic {
            output.push_str("<w:i/>");
        }
        if let Some(color) = text_style.and_then(|style| style.color_rgb.as_ref()) {
            write!(output, r#"<w:color w:val="{color}"/>"#).unwrap();
        }
        if let Some(size) = font_size {
            write!(output, r#"<w:sz w:val="{}"/>"#, (size * 2.0).round() as u32).unwrap();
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

fn write_grid(output: &mut String, table: &crate::model::Table, page: &PageSpec) {
    let width_pt = page.width_pt;
    let positioned = page.image.is_some() || page.layout_edited;
    let available = (width_pt - 144.0).max(36.0);
    let table_width = table.columns.last().unwrap() - table.columns[0];
    let scale = if positioned {
        width_pt
    } else {
        available.min(width_pt * table_width) / table_width
    };
    output.push_str(r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/>"#);
    if positioned {
        let x = offset_twips(table.columns[0] * width_pt);
        let y = offset_twips(table.rows[0] * page.height_pt);
        write!(output, r#"<w:tblpPr w:horzAnchor="page" w:vertAnchor="page" w:tblpX="{x}" w:tblpY="{y}" w:leftFromText="0" w:rightFromText="0" w:topFromText="0" w:bottomFromText="0"/><w:tblW w:w="{}" w:type="dxa"/>"#, to_twips(table_width * scale)).unwrap();
    }
    output.push_str("<w:tblBorders>");
    let style = if table.borderless { "nil" } else { "single" };
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        write!(output, r#"<w:{side} w:val="{style}" w:sz="4"/>"#).unwrap();
    }
    output.push_str(r#"</w:tblBorders><w:tblLayout w:type="fixed"/>"#);
    if table.borderless {
        output.push_str(r#"<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#);
    }
    output.push_str("</w:tblPr><w:tblGrid>");
    for pair in table.columns.windows(2) {
        write!(
            output,
            r#"<w:gridCol w:w="{}"/>"#,
            to_twips((pair[1] - pair[0]) * scale)
        )
        .unwrap();
    }
    output.push_str("</w:tblGrid>");
    for row in 0..table.rows.len() - 1 {
        output.push_str("<w:tr>");
        if positioned {
            let height = to_twips((table.rows[row + 1] - table.rows[row]) * page.height_pt);
            write!(
                output,
                r#"<w:trPr><w:trHeight w:val="{height}" w:hRule="atLeast"/></w:trPr>"#
            )
            .unwrap();
        }
        let mut cells = table
            .cells
            .iter()
            .filter(|cell| row >= cell.row && row < cell.row + cell.row_span)
            .collect::<Vec<_>>();
        cells.sort_by_key(|cell| cell.column);
        for cell in cells {
            let width = to_twips(
                (table.columns[cell.column + cell.column_span] - table.columns[cell.column])
                    * scale,
            );
            write!(
                output,
                r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>"#
            )
            .unwrap();
            if cell.column_span > 1 {
                write!(output, r#"<w:gridSpan w:val="{}"/>"#, cell.column_span).unwrap();
            }
            if cell.row_span > 1 {
                output.push_str(if row == cell.row {
                    r#"<w:vMerge w:val="restart"/>"#
                } else {
                    "<w:vMerge/>"
                });
            }
            let font_size = if positioned && table.borderless {
                cell.content_bbox.map(|content| {
                    let bbox = table.cell_bbox(cell);
                    let left = ((content.x0 - bbox.x0) * scale).clamp(0.0, bbox.width() * scale * 0.9);
                    let top = ((content.y0 - bbox.y0) * page.height_pt).max(0.0);
                    let lines = cell.text.lines().count().max(1) as f32;
                    let height = content.height() * page.height_pt / lines;
                    let characters = cell.text.lines().map(|line| line.chars().count()).max().unwrap_or(1).max(1) as f32;
                    let fit = ((bbox.x1 - content.x0) * scale).max(1.0) / (characters * 0.54);
                    let font_size = (height*1.15).min(fit).clamp(7.0,36.0);
                    write!(output, r#"<w:tcMar><w:top w:w="{}" w:type="dxa"/><w:left w:w="{}" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tcMar>"#, offset_twips((top-font_size*0.12).max(0.0)),offset_twips(left)).unwrap();
                    font_size
                })
            } else {
                None
            };
            output.push_str("</w:tcPr><w:p>");
            if table.borderless {
                output.push_str(r#"<w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr>"#);
            }
            if row == cell.row {
                write_run_sized(output, &cell.text, false, false, font_size, None);
            }
            output.push_str("</w:p></w:tc>");
        }
        output.push_str("</w:tr>");
    }
    output.push_str("</w:tbl>\n");
}

fn write_picture(
    output: &mut String,
    page: &PageSpec,
    bbox: BBox,
    id: usize,
    label: &str,
    relationship: &str,
) {
    let emu = |pt: f32| (pt * 12700.0).round() as u64;
    let x = emu(bbox.x0 * page.width_pt);
    let y = emu(bbox.y0 * page.height_pt);
    let cx = emu(bbox.width() * page.width_pt);
    let cy = emu(bbox.height() * page.height_pt);
    write!(output, r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="1" w:lineRule="exact"/></w:pPr><w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="251658240" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>{y}</wp:posOffset></wp:positionV><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="{id}" name="{label} {id}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="{label} {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{relationship}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#).unwrap();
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
         <Default Extension=\"png\" ContentType=\"image/png\"/>\n\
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

/// Page coordinates and margins may be zero, unlike physical page sizes.
fn offset_twips(points: f32) -> u32 {
    (points.max(0.0) * 20.0).round() as u32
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
            name: "word/styles.xml".into(),
            content: b"<styles/>".to_vec(),
        }])
        .unwrap();
        assert!(matches!(
            read_docx_bytes(Path::new("missing.docx"), &archive, "und"),
            Err(DocxError::MissingDocumentXml)
        ));
    }
}
