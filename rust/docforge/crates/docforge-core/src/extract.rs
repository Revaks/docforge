//! High-level PDF text extraction into the shared document model.
//!
//! PDFium currently exposes page text and page dimensions through [`PageText`].
//! Since text geometry is not included in that API yet, paragraph boxes emitted
//! here are conservative estimates rather than measured glyph bounds.

use std::path::Path;

use crate::ingest::{page_texts, IngestError, PageText};
use crate::model::{BBox, Block, BlockKind, DocumentSpec, Meta, PageSpec};

const TOP_MARGIN: f32 = 0.05;
const HORIZONTAL_MARGIN: f32 = 0.06;
const CONTENT_HEIGHT: f32 = 0.90;
const PARAGRAPH_GAP_WEIGHT: f32 = 0.6;

#[derive(Debug, PartialEq, Eq)]
struct Paragraph {
    text: String,
    line_count: usize,
}

/// Extracts the text layer of a PDF and returns it as a [`DocumentSpec`].
///
/// Scanned pages without a text layer are retained as empty pages; OCR is
/// deliberately handled by the separate `digitize` pipeline. The requested
/// language is stored as document metadata and does not trigger OCR or network
/// access.
pub fn extract_pdf(path: &Path, language: &str) -> Result<DocumentSpec, IngestError> {
    let pages = page_texts(path)?;
    Ok(document_from_page_texts(path, &pages, language))
}

/// Builds a document from already-extracted page text.
///
/// Blank lines separate paragraphs. Non-empty line breaks within a paragraph
/// are joined with spaces, with a small dehyphenation heuristic for words split
/// at line endings. Bounding boxes are estimated from paragraph order and line
/// count because `PageText` does not yet expose per-glyph coordinates.
pub fn document_from_page_texts(
    source_path: &Path,
    source_pages: &[PageText],
    language: &str,
) -> DocumentSpec {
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
    document.meta = Meta::new(source_path.to_string_lossy().into_owned(), source_pages.len());

    for source_page in source_pages {
        let paragraphs = split_paragraphs(&source_page.text);
        let total_weight = paragraphs
            .iter()
            .map(|paragraph| paragraph.line_count as f32 + PARAGRAPH_GAP_WEIGHT)
            .sum::<f32>()
            .max(1.0);
        let mut page = PageSpec::new(
            source_page.index,
            source_page.width_pt,
            source_page.height_pt,
        );
        let mut consumed_weight = 0.0_f32;

        for (ordinal, paragraph) in paragraphs.iter().enumerate() {
            let y0 = TOP_MARGIN + CONTENT_HEIGHT * consumed_weight / total_weight;
            let height = CONTENT_HEIGHT * paragraph.line_count as f32 / total_weight;
            let y1 = (y0 + height).min(TOP_MARGIN + CONTENT_HEIGHT);
            page.blocks.push(Block::new(
                source_page.index,
                ordinal,
                BlockKind::Paragraph,
                paragraph.text.clone(),
                BBox::new(HORIZONTAL_MARGIN, y0, 1.0 - HORIZONTAL_MARGIN, y1),
            ));
            consumed_weight += paragraph.line_count as f32 + PARAGRAPH_GAP_WEIGHT;
        }

        document.pages.push(page);
    }

    document
}

fn split_paragraphs(text: &str) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    let mut lines = Vec::new();

    let normalized_text = text.replace("\r\n", "\n").replace('\r', "\n");
    let flush = |lines: &mut Vec<String>, paragraphs: &mut Vec<Paragraph>| {
        if lines.is_empty() {
            return;
        }
        let line_count = lines.len();
        let text = join_lines(lines);
        if !text.is_empty() {
            paragraphs.push(Paragraph { text, line_count });
        }
        lines.clear();
    };

    for line in normalized_text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            flush(&mut lines, &mut paragraphs);
        } else {
            lines.push(line);
        }
    }
    flush(&mut lines, &mut paragraphs);

    paragraphs
}

fn join_lines(lines: &[String]) -> String {
    let mut text = String::new();

    for line in lines {
        if text.is_empty() {
            text.push_str(line);
            continue;
        }

        let joins_hyphenated_word = text
            .chars()
            .next_back()
            .is_some_and(|character| matches!(character, '-' | '\u{2010}' | '\u{2011}'))
            && line.chars().next().is_some_and(char::is_lowercase);

        if joins_hyphenated_word {
            text.pop();
            text.push_str(line);
        } else {
            text.push(' ');
            text.push_str(line);
        }
    }

    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(index: usize, text: &str) -> PageText {
        PageText {
            index,
            width_pt: 595.0,
            height_pt: 842.0,
            text: text.to_string(),
        }
    }

    #[test]
    fn groups_lines_into_paragraphs_and_normalizes_whitespace() {
        let pages = [page(0, "First   line\r\nsecond line\r\n\r\nThird line\r")];
        let document = document_from_page_texts(Path::new("book.pdf"), &pages, "en");

        assert_eq!(document.title, "book");
        assert_eq!(document.language, "en");
        assert_eq!(document.meta.page_count, 1);
        assert_eq!(document.pages[0].blocks.len(), 2);
        assert_eq!(document.pages[0].blocks[0].text, "First line second line");
        assert_eq!(document.pages[0].blocks[1].text, "Third line");
    }

    #[test]
    fn dehyphenates_words_split_at_line_endings() {
        let pages = [page(0, "transfor-\nmation\n\nco-operate\n")];
        let document = document_from_page_texts(Path::new("book.pdf"), &pages, "und");

        assert_eq!(document.pages[0].blocks[0].text, "transformation");
        assert_eq!(document.pages[0].blocks[1].text, "co-operate");
    }

    #[test]
    fn retains_empty_pages_and_uses_normalized_estimated_boxes() {
        let pages = [page(0, ""), page(1, "Only paragraph")];
        let document = document_from_page_texts(Path::new("book.pdf"), &pages, " ");

        assert_eq!(document.pages.len(), 2);
        assert!(document.pages[0].blocks.is_empty());
        assert_eq!(document.language, "und");
        let bbox = document.pages[1].blocks[0].bbox;
        assert!((0.0..=1.0).contains(&bbox.x0));
        assert!((0.0..=1.0).contains(&bbox.y0));
        assert!((0.0..=1.0).contains(&bbox.x1));
        assert!((0.0..=1.0).contains(&bbox.y1));
        assert!(bbox.width() > 0.0);
        assert!(bbox.height() > 0.0);
    }
}
