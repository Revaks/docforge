//! Minimal EPUB 3 writer backed by a small ZIP32 STORE writer.
//!
//! Keeping the archive uncompressed avoids another runtime dependency and is
//! valid EPUB: the required `mimetype` entry is first and stored without
//! compression. The generated package contains XHTML, navigation, metadata and
//! a stylesheet and optional signature images.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use thiserror::Error;

use crate::model::{Block, BlockKind, DocumentSpec};

const MIMETYPE: &str = "application/epub+zip";
const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
const EPUB_NS: &str = "http://www.idpf.org/2007/ops";
const OPF_NS: &str = "http://www.idpf.org/2007/opf";
const DC_NS: &str = "http://purl.org/dc/elements/1.1/";

/// An error while constructing an EPUB package.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EpubError {
    /// A ZIP32 field cannot represent the generated archive's size.
    #[error("EPUB package is too large for a ZIP32 archive")]
    ArchiveTooLarge,
    /// An archive entry name exceeds ZIP's 16-bit name-length limit.
    #[error("EPUB archive entry name is too long")]
    EntryNameTooLong,
    /// The package contains more entries than the ZIP32 directory supports.
    #[error("EPUB package contains too many files")]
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
    crc32: u32,
    size: u32,
    local_header_offset: u32,
}

#[derive(Debug)]
struct Chapter {
    id: String,
    file_name: String,
    title: String,
    content: String,
    signature: Option<Vec<u8>>,
    figures: Vec<(String, Vec<u8>)>,
}

/// Builds an EPUB 3 archive from a [`DocumentSpec`].
///
/// Each page becomes one XHTML spine item. Text and metadata are XML-escaped;
/// the archive is deterministic apart from `dcterms:modified`.
pub fn write_epub(document: &DocumentSpec) -> Result<Vec<u8>, EpubError> {
    let title = if document.title.trim().is_empty() {
        "Документ DocForge"
    } else {
        document.title.trim()
    };
    let language = if document.language.trim().is_empty() {
        "und"
    } else {
        document.language.trim()
    };
    let chapters = build_chapters(document, title)?;
    let identifier = content_identifier(document);

    let mut entries = Vec::with_capacity(chapters.len() + 5);
    entries.push(ZipEntry {
        name: "mimetype".to_string(),
        content: MIMETYPE.as_bytes().to_vec(),
    });
    entries.push(ZipEntry {
        name: "META-INF/container.xml".to_string(),
        content: container_xml().into_bytes(),
    });
    entries.push(ZipEntry {
        name: "OEBPS/content.opf".to_string(),
        content: package_xml(document, title, language, &identifier, &chapters).into_bytes(),
    });
    entries.push(ZipEntry {
        name: "OEBPS/nav.xhtml".to_string(),
        content: navigation_xhtml(title, language, &chapters).into_bytes(),
    });
    entries.push(ZipEntry {
        name: "OEBPS/style.css".to_string(),
        content: STYLESHEET.as_bytes().to_vec(),
    });

    for chapter in &chapters {
        for (filename, png) in &chapter.figures {
            entries.push(ZipEntry {
                name: format!("OEBPS/{filename}"),
                content: png.clone(),
            });
        }
        if let Some(signature) = &chapter.signature {
            entries.push(ZipEntry {
                name: format!("OEBPS/{}-ink.png", chapter.id),
                content: signature.clone(),
            });
        }
        entries.push(ZipEntry {
            name: format!("OEBPS/{}", chapter.file_name),
            content: chapter_xhtml(chapter, language).into_bytes(),
        });
    }

    write_store_archive(&entries)
}

fn build_chapters(
    document: &DocumentSpec,
    fallback_title: &str,
) -> Result<Vec<Chapter>, EpubError> {
    if document.pages.is_empty() {
        return Ok(vec![Chapter {
            id: "chapter-001".to_string(),
            file_name: "chapter-001.xhtml".to_string(),
            title: fallback_title.to_string(),
            content: "<p>Документ не содержит страниц.</p>".to_string(),
            signature: None,
            figures: vec![],
        }]);
    }

    document
        .pages
        .iter()
        .enumerate()
        .map(|(ordinal, page)| {
            let title = page
                .blocks
                .iter()
                .find(|block| matches!(block.kind, BlockKind::Title | BlockKind::Heading))
                .map(|block| block.text.trim())
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Страница {}", page.index + 1));
            let number = ordinal + 1;
            let mut figures = Vec::new();
            let content = blocks_xhtml(&page.blocks, number, &mut figures)?;
            let mut content = if content.trim().is_empty() {
                "<p>Страница не содержит текста.</p>".to_string()
            } else {
                content
            };
            let signature = crate::signature::png(page).map(|(bbox, png)| {
                write!(content, r#"<p><img src="chapter-{number:03}-ink.png" alt="Signature" style="width:{:.2}%; margin-left:{:.2}%;"/></p>"#, bbox.width()*100.0,bbox.x0*100.0).unwrap();
                png
            });

            Ok(Chapter {
                id: format!("chapter-{number:03}"),
                file_name: format!("chapter-{number:03}.xhtml"),
                title,
                content,
                signature,
                figures,
            })
        })
        .collect()
}

fn blocks_xhtml(
    blocks: &[Block],
    chapter: usize,
    figures: &mut Vec<(String, Vec<u8>)>,
) -> Result<String, EpubError> {
    let mut result = String::new();
    let mut in_list = false;

    for block in blocks {
        if block.kind == BlockKind::List {
            if !in_list {
                result.push_str("<ul>\n");
                in_list = true;
            }
            result.push_str("<li>");
            result.push_str(&formatted_text(block));
            result.push_str("</li>\n");
            continue;
        }

        if in_list {
            result.push_str("</ul>\n");
            in_list = false;
        }

        let text = formatted_text(block);
        match block.kind {
            BlockKind::Title => {
                result.push_str("<h1>");
                result.push_str(&text);
                result.push_str("</h1>\n");
            }
            BlockKind::Heading => {
                result.push_str("<h2>");
                result.push_str(&text);
                result.push_str("</h2>\n");
            }
            BlockKind::Quote => {
                result.push_str("<blockquote>");
                result.push_str(&text);
                result.push_str("</blockquote>\n");
            }
            BlockKind::Table => {
                if let Some(table) = &block.table {
                    result.push_str(&grid_xhtml(table));
                } else {
                    result.push_str(&table_xhtml(&block.text));
                }
            }
            BlockKind::Figure if block.image.is_some() => {
                let filename = format!("chapter-{chapter:03}-figure-{}.png", figures.len() + 1);
                let png = crate::editor::figure_png(block)
                    .map_err(|error| EpubError::Figure(error.to_string()))?;
                write!(result, r#"<figure><img src="{filename}" alt="Figure" style="width:{:.2}%;"/></figure>"#, block.bbox.width() * 100.0).unwrap();
                figures.push((filename, png));
            }
            BlockKind::Figure | BlockKind::Caption => {
                result.push_str("<p class=\"caption\">");
                result.push_str(&text);
                result.push_str("</p>\n");
            }
            BlockKind::Footnote => {
                result.push_str("<aside epub:type=\"footnote\" class=\"footnote\">");
                result.push_str(&text);
                result.push_str("</aside>\n");
            }
            BlockKind::Paragraph | BlockKind::List => {
                result.push_str("<p>");
                result.push_str(&text);
                result.push_str("</p>\n");
            }
        }
    }

    if in_list {
        result.push_str("</ul>\n");
    }

    Ok(result)
}

fn formatted_text(block: &Block) -> String {
    let mut css = String::new();
    if let Some(style) = block.style.as_ref().filter(|style| style.is_valid()) {
        if let Some(family) = style.font_family {
            let _ = write!(css, "font-family:'{}';", family.name());
        }
        if let Some(size) = style.size_pt {
            let _ = write!(css, "font-size:{size}pt;");
        }
        if let Some(color) = &style.color_rgb {
            let _ = write!(css, "color:#{color};");
        }
    }
    let content = formatted_spans(block);
    if css.is_empty() {
        content
    } else {
        format!("<span style=\"{}\">{content}</span>", escape_xml(&css))
    }
}

fn formatted_spans(block: &Block) -> String {
    if block.spans.is_empty()
        || block
            .spans
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>()
            != block.text
    {
        return escaped_inline_text(&block.text);
    }
    let mut result = String::new();
    for span in &block.spans {
        if span.bold {
            result.push_str("<strong>");
        }
        if span.italic {
            result.push_str("<em>");
        }
        result.push_str(&escaped_inline_text(&span.text));
        if span.italic {
            result.push_str("</em>");
        }
        if span.bold {
            result.push_str("</strong>");
        }
    }
    result
}

fn grid_xhtml(table: &crate::model::Table) -> String {
    let mut result = String::from(if table.borderless {
        "<table class=\"borderless\"><tbody>\n"
    } else {
        "<table><tbody>\n"
    });
    for row in 0..table.rows.len() - 1 {
        result.push_str("<tr>");
        for cell in table.cells.iter().filter(|cell| cell.row == row) {
            write!(
                result,
                r#"<td rowspan="{}" colspan="{}">{}</td>"#,
                cell.row_span,
                cell.column_span,
                escaped_inline_text(&cell.text)
            )
            .unwrap();
        }
        result.push_str("</tr>\n");
    }
    result.push_str("</tbody></table>\n");
    result
}

fn table_xhtml(text: &str) -> String {
    let mut result = String::from("<table><tbody>\n");
    for row in text.lines().filter(|row| !row.trim().is_empty()) {
        result.push_str("<tr>");
        for cell in row.split('\t') {
            result.push_str("<td>");
            result.push_str(&escaped_inline_text(cell.trim()));
            result.push_str("</td>");
        }
        result.push_str("</tr>\n");
    }
    result.push_str("</tbody></table>\n");
    result
}

fn container_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
     <container xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\" version=\"1.0\">\n\
     <rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n\
     </container>"
        .to_string()
}

fn package_xml(
    document: &DocumentSpec,
    title: &str,
    language: &str,
    identifier: &str,
    chapters: &[Chapter],
) -> String {
    let mut result = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <package xmlns=\"{OPF_NS}\" version=\"3.0\" unique-identifier=\"book-id\">\n\
         <metadata xmlns:dc=\"{DC_NS}\">\n\
         <dc:identifier id=\"book-id\">{}</dc:identifier>\n\
         <dc:title>{}</dc:title>\n\
         <dc:language>{}</dc:language>\n",
        escape_xml(identifier),
        escape_xml(title),
        escape_xml(language),
    );
    if !document.author.trim().is_empty() {
        writeln!(
            &mut result,
            "<dc:creator>{}</dc:creator>",
            escape_xml(document.author.trim())
        )
        .expect("writing into a String cannot fail");
    }
    write!(
        &mut result,
        "<meta property=\"dcterms:modified\">{}</meta>\n</metadata>\n<manifest>\n\
         <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n\
         <item id=\"style\" href=\"style.css\" media-type=\"text/css\"/>\n",
        modified_timestamp()
    )
    .expect("writing into a String cannot fail");
    for chapter in chapters {
        for (index, (filename, _)) in chapter.figures.iter().enumerate() {
            writeln!(
                result,
                r#"<item id="{}-figure-{}" href="{filename}" media-type="image/png"/>"#,
                chapter.id,
                index + 1
            )
            .unwrap();
        }
        if chapter.signature.is_some() {
            writeln!(
                result,
                r#"<item id="{}-ink" href="{}-ink.png" media-type="image/png"/>"#,
                chapter.id, chapter.id
            )
            .unwrap();
        }
        writeln!(
            &mut result,
            "<item id=\"{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>",
            chapter.id, chapter.file_name
        )
        .expect("writing into a String cannot fail");
    }
    result.push_str("</manifest>\n<spine>\n");
    for chapter in chapters {
        writeln!(&mut result, "<itemref idref=\"{}\"/>", chapter.id)
            .expect("writing into a String cannot fail");
    }
    result.push_str("</spine>\n</package>");
    result
}

fn navigation_xhtml(title: &str, language: &str, chapters: &[Chapter]) -> String {
    let mut result = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <html xmlns=\"{XHTML_NS}\" xmlns:epub=\"{EPUB_NS}\" lang=\"{}\" xml:lang=\"{}\">\n\
         <head><title>{}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head>\n\
         <body><nav epub:type=\"toc\" id=\"toc\"><h1>Содержание</h1><ol>\n",
        escape_xml(language),
        escape_xml(language),
        escape_xml(title),
    );
    for chapter in chapters {
        writeln!(
            &mut result,
            "<li><a href=\"{}\">{}</a></li>",
            chapter.file_name,
            escape_xml(&chapter.title)
        )
        .expect("writing into a String cannot fail");
    }
    result.push_str("</ol></nav></body></html>");
    result
}

fn chapter_xhtml(chapter: &Chapter, language: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <html xmlns=\"{XHTML_NS}\" xmlns:epub=\"{EPUB_NS}\" lang=\"{}\" xml:lang=\"{}\">\n\
         <head><title>{}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head>\n\
         <body><section epub:type=\"chapter\">{}</section></body></html>",
        escape_xml(language),
        escape_xml(language),
        escape_xml(&chapter.title),
        chapter.content,
    )
}

/// Escapes XML markup characters and replaces code points forbidden by XML 1.0.
fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\u{0009}' | '\u{000A}' | '\u{000D}' => escaped.push(character),
            '\u{0020}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}' => {
                escaped.push(character);
            }
            _ => escaped.push('\u{FFFD}'),
        }
    }
    escaped
}

fn escaped_inline_text(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .split('\n')
        .map(escape_xml)
        .collect::<Vec<_>>()
        .join("<br />")
}

fn content_identifier(document: &DocumentSpec) -> String {
    const FNV_OFFSET_A: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_OFFSET_B: u64 = 0x8422_2325_cbf2_9ce4;

    let mut a = FNV_OFFSET_A;
    let mut b = FNV_OFFSET_B;

    update_identifier_hash(&mut a, &mut b, &document.title);
    update_identifier_hash(&mut a, &mut b, &document.author);
    update_identifier_hash(&mut a, &mut b, &document.language);
    for page in &document.pages {
        for block in &page.blocks {
            update_identifier_hash(&mut a, &mut b, &block.text);
        }
    }

    format!("urn:docforge:{a:016x}{b:016x}")
}

fn update_identifier_hash(a: &mut u64, b: &mut u64, text: &str) {
    const FNV_PRIME_A: u64 = 0x0000_0100_0000_01b3;
    const FNV_PRIME_B: u64 = 0x0000_0100_0000_01d5;

    for byte in text.bytes().chain(std::iter::once(0xff)) {
        *a = (*a ^ u64::from(byte)).wrapping_mul(FNV_PRIME_A);
        *b = (*b ^ u64::from(byte)).wrapping_mul(FNV_PRIME_B);
    }
}

fn modified_timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (seconds / 86_400) as i64;
    let seconds_in_day = seconds % 86_400;
    let hour = seconds_in_day / 3_600;
    let minute = (seconds_in_day % 3_600) / 60;
    let second = seconds_in_day % 60;
    let (year, month, day) = civil_date_from_days(days);

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

// Gregorian civil date conversion, with 1970-01-01 as day zero.
fn civil_date_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let shifted_days = days_since_epoch + 719_468;
    let era = (if shifted_days >= 0 {
        shifted_days
    } else {
        shifted_days - 146_096
    }) / 146_097;
    let day_of_era = shifted_days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

fn write_store_archive(entries: &[ZipEntry]) -> Result<Vec<u8>, EpubError> {
    let entry_count = u16::try_from(entries.len()).map_err(|_| EpubError::TooManyEntries)?;
    let mut archive = Vec::new();
    let mut central_entries = Vec::with_capacity(entries.len());

    for entry in entries {
        let name = entry.name.as_bytes();
        let name_len = u16::try_from(name.len()).map_err(|_| EpubError::EntryNameTooLong)?;
        let size = u32::try_from(entry.content.len()).map_err(|_| EpubError::ArchiveTooLarge)?;
        let local_header_offset =
            u32::try_from(archive.len()).map_err(|_| EpubError::ArchiveTooLarge)?;
        let checksum = crc32(&entry.content);

        push_u32(&mut archive, 0x0403_4b50);
        push_u16(&mut archive, 20); // version needed: ZIP 2.0
        push_u16(&mut archive, 0x0800); // UTF-8 file name
        push_u16(&mut archive, 0); // STORE, required for the first mimetype entry
        push_u16(&mut archive, 0); // deterministic DOS time
        push_u16(&mut archive, 0x0021); // deterministic DOS date: 1980-01-01
        push_u32(&mut archive, checksum);
        push_u32(&mut archive, size);
        push_u32(&mut archive, size);
        push_u16(&mut archive, name_len);
        push_u16(&mut archive, 0); // no local extra field
        archive.extend_from_slice(name);
        archive.extend_from_slice(&entry.content);

        central_entries.push(CentralEntry {
            name: name.to_vec(),
            crc32: checksum,
            size,
            local_header_offset,
        });
    }

    let central_directory_offset =
        u32::try_from(archive.len()).map_err(|_| EpubError::ArchiveTooLarge)?;
    for entry in &central_entries {
        let name_len = u16::try_from(entry.name.len()).map_err(|_| EpubError::EntryNameTooLong)?;
        push_u32(&mut archive, 0x0201_4b50);
        push_u16(&mut archive, 20); // version made by
        push_u16(&mut archive, 20); // version needed
        push_u16(&mut archive, 0x0800); // UTF-8 file name
        push_u16(&mut archive, 0); // STORE
        push_u16(&mut archive, 0); // deterministic DOS time
        push_u16(&mut archive, 0x0021); // deterministic DOS date: 1980-01-01
        push_u32(&mut archive, entry.crc32);
        push_u32(&mut archive, entry.size);
        push_u32(&mut archive, entry.size);
        push_u16(&mut archive, name_len);
        push_u16(&mut archive, 0); // no extra field
        push_u16(&mut archive, 0); // no comment
        push_u16(&mut archive, 0); // disk number
        push_u16(&mut archive, 0); // internal attributes
        push_u32(&mut archive, 0); // external attributes
        push_u32(&mut archive, entry.local_header_offset);
        archive.extend_from_slice(&entry.name);
    }

    let central_directory_size = archive
        .len()
        .checked_sub(central_directory_offset as usize)
        .and_then(|size| u32::try_from(size).ok())
        .ok_or(EpubError::ArchiveTooLarge)?;
    push_u32(&mut archive, 0x0605_4b50);
    push_u16(&mut archive, 0); // disk number
    push_u16(&mut archive, 0); // central directory disk
    push_u16(&mut archive, entry_count);
    push_u16(&mut archive, entry_count);
    push_u32(&mut archive, central_directory_size);
    push_u32(&mut archive, central_directory_offset);
    push_u16(&mut archive, 0); // no archive comment

    Ok(archive)
}

fn push_u16(buffer: &mut Vec<u8>, value: u16) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

const STYLESHEET: &str = "@charset \"UTF-8\";\n\
body { font-family: serif; line-height: 1.5; margin: 0 5%; }\n\
 h1 { font-size: 1.6em; margin: 1em 0 .5em; }\n\
 h2 { font-size: 1.3em; margin: 1em 0 .4em; }\n\
 p { margin: 0 0 .8em; text-align: justify; }\n\
 blockquote { margin: 1em 1.5em; font-style: italic; }\n\
 .caption, .footnote { font-size: .85em; color: #444; }\n\
 table { border-collapse: collapse; width: 100%; margin: 1em 0; }\n\
 td { border: 1px solid #999; padding: .3em .5em; }\n\
 table.borderless td { border: none; }\n\
 ul { margin: 0 0 .8em 1.2em; }\n";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BBox, PageSpec};

    fn sample_document() -> DocumentSpec {
        let mut document = DocumentSpec::new("A & B <book>", "en");
        document.author = "DocForge".to_string();
        let mut page = PageSpec::new(0, 595.0, 842.0);
        page.blocks.push(Block::new(
            0,
            0,
            BlockKind::Title,
            "A <title>",
            BBox::new(0.1, 0.1, 0.9, 0.2),
        ));
        page.blocks.push(Block::new(
            0,
            1,
            BlockKind::Paragraph,
            "Text & more",
            BBox::new(0.1, 0.2, 0.9, 0.3),
        ));
        page.blocks.push(Block::new(
            0,
            2,
            BlockKind::List,
            "One",
            BBox::new(0.1, 0.3, 0.9, 0.4),
        ));
        page.blocks.push(Block::new(
            0,
            3,
            BlockKind::List,
            "Two",
            BBox::new(0.1, 0.4, 0.9, 0.5),
        ));
        document.pages.push(page);
        document
    }

    fn read_u16(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
    }

    fn read_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    }

    fn first_local_entry(bytes: &[u8]) -> (&str, &[u8], u16) {
        assert_eq!(&bytes[..4], &b"PK\x03\x04"[..]);
        let method = read_u16(bytes, 8);
        let name_len = usize::from(read_u16(bytes, 26));
        let extra_len = usize::from(read_u16(bytes, 28));
        let size = usize::try_from(read_u32(bytes, 18)).unwrap();
        let name_start = 30;
        let content_start = name_start + name_len + extra_len;
        let name = std::str::from_utf8(&bytes[name_start..name_start + name_len]).unwrap();
        (name, &bytes[content_start..content_start + size], method)
    }

    fn assert_store_archive_is_consistent(bytes: &[u8]) {
        let end_record_offset = bytes.len() - 22;
        assert_eq!(
            &bytes[end_record_offset..end_record_offset + 4],
            &b"PK\x05\x06"[..]
        );

        let mut local_offset = 0;
        let mut local_count = 0_u16;
        while bytes[local_offset..local_offset + 4] == b"PK\x03\x04"[..] {
            assert_eq!(read_u16(bytes, local_offset + 8), 0, "entry must use STORE");
            let expected_crc = read_u32(bytes, local_offset + 14);
            let compressed_size = usize::try_from(read_u32(bytes, local_offset + 18)).unwrap();
            let uncompressed_size = read_u32(bytes, local_offset + 22);
            let name_len = usize::from(read_u16(bytes, local_offset + 26));
            let extra_len = usize::from(read_u16(bytes, local_offset + 28));
            let content_start = local_offset + 30 + name_len + extra_len;
            let content_end = content_start + compressed_size;
            let content = &bytes[content_start..content_end];

            assert_eq!(compressed_size, usize::try_from(uncompressed_size).unwrap());
            assert_eq!(crc32(content), expected_crc);
            local_offset = content_end;
            local_count += 1;
        }

        assert_eq!(
            local_offset,
            usize::try_from(read_u32(bytes, end_record_offset + 16)).unwrap()
        );
        assert_eq!(local_count, read_u16(bytes, end_record_offset + 10));
        assert_eq!(
            local_offset + usize::try_from(read_u32(bytes, end_record_offset + 12)).unwrap(),
            end_record_offset
        );
    }

    #[test]
    fn creates_epub_with_stored_mimetype_first() {
        let archive = write_epub(&sample_document()).unwrap();
        let (name, content, method) = first_local_entry(&archive);

        assert_eq!(name, "mimetype");
        assert_eq!(content, MIMETYPE.as_bytes());
        assert_eq!(method, 0);
        assert!(archive
            .windows(4)
            .any(|window| window == &b"PK\x01\x02"[..]));
        assert!(archive
            .windows(4)
            .any(|window| window == &b"PK\x05\x06"[..]));
    }

    #[test]
    fn zip_local_headers_match_crc_sizes_and_central_directory() {
        assert_store_archive_is_consistent(&write_epub(&sample_document()).unwrap());
    }

    #[test]
    fn writes_opf_navigation_and_escaped_xhtml() {
        let archive = write_epub(&sample_document()).unwrap();
        let text = String::from_utf8_lossy(&archive);

        assert!(text.contains("version=\"3.0\""));
        assert!(text.contains("META-INF/container.xml"));
        assert!(text.contains("OEBPS/content.opf"));
        assert!(text.contains("epub:type=\"toc\""));
        assert!(text.contains("A &amp; B &lt;book&gt;"));
        assert!(text.contains("A &lt;title&gt;"));
        assert!(text.contains("Text &amp; more"));
        assert!(text.contains("<ul>\n<li>One</li>\n<li>Two</li>\n</ul>"));
    }

    #[test]
    fn handles_empty_documents_with_a_spine_item() {
        let document = DocumentSpec::new("Empty", "und");
        let archive = write_epub(&document).unwrap();
        let text = String::from_utf8_lossy(&archive);

        assert!(text.contains("<spine>\n<itemref idref=\"chapter-001\"/>"));
        assert!(text.contains("Документ не содержит страниц."));
    }

    #[test]
    fn escapes_xml_and_replaces_invalid_control_characters() {
        assert_eq!(
            escape_xml("A & <B> \"C\"\u{0001}"),
            "A &amp; &lt;B&gt; &quot;C&quot;�"
        );
    }

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn formats_epoch_as_a_valid_modified_timestamp() {
        assert_eq!(civil_date_from_days(0), (1970, 1, 1));
        assert_eq!(civil_date_from_days(20_000), (2024, 10, 4));
    }
}
