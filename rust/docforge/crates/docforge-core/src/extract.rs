//! High-level PDF text extraction into the shared document model.
//!
//! PDFium provides text segments and their geometry. This module orders the
//! segments visually, groups them into lines and paragraphs, then normalizes
//! measured page coordinates to the shared `0..1` bounding-box system.

use std::path::Path;

use crate::ingest::{page_texts, IngestError, PageText, TextItem};
use crate::model::{BBox, Block, BlockKind, DocumentSpec, Meta, PageSpec};

const PARAGRAPH_GAP_FACTOR: f32 = 0.8;
const INDENT_CHANGE_FACTOR: f32 = 0.9;
const LINE_CENTER_TOLERANCE_FACTOR: f32 = 0.42;
const COLUMN_SPLIT_GAP_FACTOR: f32 = 2.5;
const TABLE_CELL_GAP_FACTOR: f32 = 2.5;

#[derive(Debug, Clone)]
struct TextLine {
    text: String,
    x0_pt: f32,
    y0_pt: f32,
    x1_pt: f32,
    y1_pt: f32,
    font_size_pt: f32,
}

#[derive(Debug)]
struct ExtractedBlock {
    kind: BlockKind,
    text: String,
    x0_pt: f32,
    y0_pt: f32,
    x1_pt: f32,
    y1_pt: f32,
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

/// Builds a document from already-extracted page text and measured PDFium items.
///
/// When PDFium geometry is available, text segments are ordered into lines and
/// paragraphs using their coordinates and font sizes. If a page has text but
/// no usable segments, blank-line splitting is retained as a fallback; its
/// bounding boxes are estimates rather than measured geometry.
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
    document.meta = Meta::new(
        source_path.to_string_lossy().into_owned(),
        source_pages.len(),
    );

    for source_page in source_pages {
        let mut page = PageSpec::new(
            source_page.index,
            source_page.width_pt,
            source_page.height_pt,
        );
        let blocks = if source_page.items.is_empty() {
            estimated_blocks(source_page)
        } else {
            let lines = build_lines(&source_page.items);
            if lines.is_empty() {
                estimated_blocks(source_page)
            } else {
                blocks_from_lines(&lines, source_page.index, source_page.width_pt)
            }
        };

        for (ordinal, block) in blocks.into_iter().enumerate() {
            page.blocks.push(Block::new(
                source_page.index,
                ordinal,
                block.kind,
                block.text,
                normalized_bbox(
                    block.x0_pt,
                    block.y0_pt,
                    block.x1_pt,
                    block.y1_pt,
                    source_page.width_pt,
                    source_page.height_pt,
                ),
            ));
        }

        document.pages.push(page);
    }

    if let Some(title) = document
        .pages
        .iter()
        .find(|page| page.index == 0)
        .and_then(|page| {
            page.blocks
                .iter()
                .find(|block| block.kind == BlockKind::Title)
        })
        .map(|block| block.text.trim())
        .filter(|title| !title.is_empty())
    {
        document.title = title.to_string();
    }

    document
}

fn build_lines(items: &[TextItem]) -> Vec<TextLine> {
    let mut items = items
        .iter()
        .filter(|item| {
            !item.text.trim().is_empty()
                && item.x0_pt.is_finite()
                && item.y0_pt.is_finite()
                && item.x1_pt.is_finite()
                && item.y1_pt.is_finite()
        })
        .cloned()
        .collect::<Vec<_>>();
    items.sort_by(|left, right| {
        center_y_item(left)
            .total_cmp(&center_y_item(right))
            .then_with(|| left.x0_pt.total_cmp(&right.x0_pt))
    });

    // First cluster segments into horizontal bands by baseline, independent of
    // their x position. Some PDF producers emit fragments out of reading order
    // (superscripts, italic spans, punctuation), so horizontal grouping must be
    // performed after the whole band is known.
    let mut bands: Vec<LineBand> = Vec::new();
    for item in items {
        let text = normalize_text(&item.text);
        if text.is_empty() {
            continue;
        }
        let mut best: Option<(usize, f32)> = None;
        for (index, band) in bands.iter().enumerate() {
            if band.matches(&item) {
                let distance = (band.reference_center - center_y_item(&item)).abs();
                if best.is_none_or(|(_, best_distance)| distance < best_distance) {
                    best = Some((index, distance));
                }
            }
        }
        if let Some((index, _)) = best {
            bands[index].insert(item, text);
        } else {
            bands.push(LineBand::new(item, text));
        }
    }

    let mut lines = Vec::new();
    for band in bands {
        lines.extend(band.into_lines());
    }
    lines.sort_by(|left, right| {
        center_y(left)
            .total_cmp(&center_y(right))
            .then_with(|| left.x0_pt.total_cmp(&right.x0_pt))
    });
    lines
}

#[derive(Debug, Clone)]
struct LineBand {
    segments: Vec<(TextItem, String)>,
    y0_pt: f32,
    y1_pt: f32,
    font_size_pt: f32,
    reference_center: f32,
}

impl LineBand {
    fn new(item: TextItem, text: String) -> Self {
        Self {
            y0_pt: item.y0_pt,
            y1_pt: item.y1_pt,
            font_size_pt: positive_font_size(&item),
            reference_center: center_y_item(&item),
            segments: vec![(item, text)],
        }
    }

    fn matches(&self, item: &TextItem) -> bool {
        let font_size = self.font_size_pt.max(positive_font_size(item));
        let vertical_tolerance = (font_size * LINE_CENTER_TOLERANCE_FACTOR).max(1.0);
        (self.reference_center - center_y_item(item)).abs() <= vertical_tolerance
    }

    fn insert(&mut self, item: TextItem, text: String) {
        let font_size = positive_font_size(&item);
        if font_size > self.font_size_pt {
            self.font_size_pt = font_size;
            self.reference_center = center_y_item(&item);
        }
        self.y0_pt = self.y0_pt.min(item.y0_pt);
        self.y1_pt = self.y1_pt.max(item.y1_pt);
        self.segments.push((item, text));
    }

    fn into_lines(mut self) -> Vec<TextLine> {
        self.segments.sort_by(|left, right| {
            left.0
                .x0_pt
                .total_cmp(&right.0.x0_pt)
                .then_with(|| left.0.x1_pt.total_cmp(&right.0.x1_pt))
        });
        let mut lines = Vec::new();
        let mut run: Vec<(TextItem, String)> = Vec::new();
        for (item, text) in self.segments {
            if let Some((previous, _)) = run.last() {
                let gap = item.x0_pt - previous.x1_pt;
                let font_size = positive_font_size(&item).max(positive_font_size(previous));
                if gap > font_size * COLUMN_SPLIT_GAP_FACTOR {
                    if let Some(line) = finish_line(std::mem::take(&mut run)) {
                        lines.push(line);
                    }
                }
            }
            run.push((item, text));
        }
        if let Some(line) = finish_line(run) {
            lines.push(line);
        }
        lines
    }
}

fn finish_line(segments: Vec<(TextItem, String)>) -> Option<TextLine> {
    let first = segments.first()?;
    let mut line = TextLine {
        text: String::new(),
        x0_pt: first.0.x0_pt,
        y0_pt: first.0.y0_pt,
        x1_pt: first.0.x1_pt,
        y1_pt: first.0.y1_pt,
        font_size_pt: positive_font_size(&first.0),
    };
    let mut previous_x1 = first.0.x1_pt;
    let mut previous_font = positive_font_size(&first.0);
    for (index, (item, segment)) in segments.into_iter().enumerate() {
        let font_size = positive_font_size(&item);
        if index > 0 {
            let gap = item.x0_pt - previous_x1;
            let threshold = font_size.max(previous_font) * 0.18;
            let previous_character = line.text.chars().next_back();
            let next_character = segment.chars().next();
            let needs_space = gap > threshold
                && !previous_character
                    .is_some_and(|character| character.is_whitespace() || is_hyphen(character))
                && !next_character.is_some_and(char::is_whitespace);
            if needs_space {
                line.text.push(' ');
            }
            line.x0_pt = line.x0_pt.min(item.x0_pt);
            line.y0_pt = line.y0_pt.min(item.y0_pt);
            line.x1_pt = line.x1_pt.max(item.x1_pt);
            line.y1_pt = line.y1_pt.max(item.y1_pt);
            line.font_size_pt = line.font_size_pt.max(font_size);
        }
        line.text.push_str(&segment);
        previous_x1 = item.x1_pt.max(previous_x1);
        previous_font = font_size;
    }
    Some(line)
}

fn center_y(line: &TextLine) -> f32 {
    (line.y0_pt + line.y1_pt) / 2.0
}

fn center_y_item(item: &TextItem) -> f32 {
    (item.y0_pt + item.y1_pt) / 2.0
}

fn is_hyphen(character: char) -> bool {
    matches!(character, '-' | '\u{2010}' | '\u{2011}')
}

fn positive_font_size(item: &TextItem) -> f32 {
    if item.font_size_pt.is_finite() && item.font_size_pt > 0.0 {
        item.font_size_pt
    } else {
        (item.y1_pt - item.y0_pt).max(1.0)
    }
}

fn blocks_from_lines(
    lines: &[TextLine],
    page_index: usize,
    page_width_pt: f32,
) -> Vec<ExtractedBlock> {
    let body_size = median(
        &lines
            .iter()
            .map(|line| line.font_size_pt)
            .collect::<Vec<_>>(),
    );
    if let Some(table) = table_block(lines, body_size) {
        return vec![table];
    }

    let lines = reading_order(lines, page_width_pt);
    let mut blocks = Vec::new();
    let mut paragraph: Option<TextLine> = None;

    for (index, line) in lines.into_iter().enumerate() {
        let is_title = page_index == 0 && index == 0 && line.font_size_pt >= body_size * 1.5;
        let is_heading = line.font_size_pt >= body_size * 1.25;
        let list_text = list_item_text(&line.text);

        if is_title || is_heading || list_text.is_some() {
            flush_paragraph(&mut paragraph, &mut blocks);
            let text = list_text.unwrap_or_else(|| line.text.clone());
            blocks.push(ExtractedBlock {
                kind: if is_title {
                    BlockKind::Title
                } else if is_heading {
                    BlockKind::Heading
                } else {
                    BlockKind::List
                },
                text,
                x0_pt: line.x0_pt,
                y0_pt: line.y0_pt,
                x1_pt: line.x1_pt,
                y1_pt: line.y1_pt,
            });
            continue;
        }

        let starts_new_paragraph = paragraph.as_ref().is_some_and(|current| {
            let vertical_gap = line.y0_pt - current.y1_pt;
            let indent = line.x0_pt - current.x0_pt;
            vertical_gap > current.font_size_pt * PARAGRAPH_GAP_FACTOR
                || indent > current.font_size_pt * INDENT_CHANGE_FACTOR
        });
        if starts_new_paragraph {
            flush_paragraph(&mut paragraph, &mut blocks);
            paragraph = Some(line);
        } else if let Some(current) = paragraph.as_mut() {
            append_paragraph_line(current, &line);
        } else {
            paragraph = Some(line);
        }
    }

    flush_paragraph(&mut paragraph, &mut blocks);
    blocks
}

fn reading_order(lines: &[TextLine], page_width_pt: f32) -> Vec<TextLine> {
    let boundary = match column_boundary(lines, page_width_pt) {
        Some(boundary) => boundary,
        None => {
            let mut lines = lines.to_vec();
            lines.sort_by(|left, right| {
                center_y(left)
                    .total_cmp(&center_y(right))
                    .then_with(|| left.x0_pt.total_cmp(&right.x0_pt))
            });
            return lines;
        }
    };

    let mut chronological = lines.to_vec();
    chronological.sort_by(|left, right| {
        center_y(left)
            .total_cmp(&center_y(right))
            .then_with(|| left.x0_pt.total_cmp(&right.x0_pt))
    });
    let mut ordered = Vec::with_capacity(lines.len());
    let mut left_column = Vec::new();
    let mut right_column = Vec::new();

    for line in chronological {
        if line.x0_pt < boundary && line.x1_pt > boundary {
            flush_column_band(&mut left_column, &mut right_column, &mut ordered);
            ordered.push(line);
        } else if line.x1_pt <= boundary {
            left_column.push(line);
        } else {
            right_column.push(line);
        }
    }
    flush_column_band(&mut left_column, &mut right_column, &mut ordered);
    ordered
}

fn flush_column_band(
    left_column: &mut Vec<TextLine>,
    right_column: &mut Vec<TextLine>,
    ordered: &mut Vec<TextLine>,
) {
    let by_vertical_position = |left: &TextLine, right: &TextLine| {
        center_y(left)
            .total_cmp(&center_y(right))
            .then_with(|| left.x0_pt.total_cmp(&right.x0_pt))
    };
    left_column.sort_by(by_vertical_position);
    right_column.sort_by(by_vertical_position);
    ordered.append(left_column);
    ordered.append(right_column);
}

fn column_boundary(lines: &[TextLine], page_width_pt: f32) -> Option<f32> {
    if lines.len() < 4 || !page_width_pt.is_finite() || page_width_pt <= 0.0 {
        return None;
    }
    let minimum = page_width_pt * 0.35;
    let maximum = page_width_pt * 0.65;
    let mut edges = lines
        .iter()
        .flat_map(|line| [line.x0_pt, line.x1_pt])
        .filter(|edge| edge.is_finite() && *edge >= minimum && *edge <= maximum)
        .collect::<Vec<_>>();
    edges.sort_by(f32::total_cmp);
    edges.dedup_by(|left, right| (*left - *right).abs() < 0.5);

    let mut candidates = vec![(minimum + maximum) / 2.0];
    candidates.extend(
        edges
            .windows(2)
            .filter_map(|pair| (pair[1] - pair[0] > 1.0).then_some((pair[0] + pair[1]) / 2.0)),
    );

    let mut best: Option<(i32, f32)> = None;
    for boundary in candidates {
        let (mut left, mut right, mut spanning) = (0_i32, 0_i32, 0_i32);
        for line in lines {
            if line.x1_pt <= boundary {
                left += 1;
            } else if line.x0_pt >= boundary {
                right += 1;
            } else {
                spanning += 1;
            }
        }
        let side_count = left + right;
        if left < 2 || right < 2 || side_count * 100 < lines.len() as i32 * 60 {
            continue;
        }
        let score = left.min(right) * 100 + side_count * 10 - spanning * 20;
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, boundary));
        }
    }
    best.map(|(_, boundary)| boundary)
}

fn table_block(lines: &[TextLine], body_size: f32) -> Option<ExtractedBlock> {
    if lines.len() < 6 || !body_size.is_finite() || body_size <= 0.0 {
        return None;
    }
    let mut rows: Vec<Vec<&TextLine>> = Vec::new();
    let tolerance = (body_size * LINE_CENTER_TOLERANCE_FACTOR).max(1.0);
    for line in lines {
        if let Some(row) = rows.last_mut() {
            if (center_y(row[0]) - center_y(line)).abs() <= tolerance {
                row.push(line);
                continue;
            }
        }
        rows.push(vec![line]);
    }
    if rows.len() < 3 {
        return None;
    }
    let column_count = rows[0].len();
    if column_count < 2 || rows.iter().any(|row| row.len() != column_count) {
        return None;
    }
    if rows.iter().flatten().any(|cell| {
        let text = cell.text.trim();
        text.is_empty() || text.chars().count() > 28 || text.split_whitespace().count() > 6
    }) {
        return None;
    }

    let reference_starts = rows[0].iter().map(|cell| cell.x0_pt).collect::<Vec<_>>();
    for row in &rows {
        for (column, cell) in row.iter().enumerate() {
            if (cell.x0_pt - reference_starts[column]).abs() > body_size * 2.0 {
                return None;
            }
        }
        for pair in row.windows(2) {
            if pair[1].x0_pt - pair[0].x1_pt < body_size * TABLE_CELL_GAP_FACTOR {
                return None;
            }
        }
    }

    let text = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| cell.text.trim())
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let x0_pt = lines
        .iter()
        .map(|line| line.x0_pt)
        .fold(f32::INFINITY, f32::min);
    let y0_pt = lines
        .iter()
        .map(|line| line.y0_pt)
        .fold(f32::INFINITY, f32::min);
    let x1_pt = lines
        .iter()
        .map(|line| line.x1_pt)
        .fold(f32::NEG_INFINITY, f32::max);
    let y1_pt = lines
        .iter()
        .map(|line| line.y1_pt)
        .fold(f32::NEG_INFINITY, f32::max);
    Some(ExtractedBlock {
        kind: BlockKind::Table,
        text,
        x0_pt,
        y0_pt,
        x1_pt,
        y1_pt,
    })
}

fn flush_paragraph(paragraph: &mut Option<TextLine>, blocks: &mut Vec<ExtractedBlock>) {
    if let Some(line) = paragraph.take() {
        let text = line.text.trim().to_string();
        if !text.is_empty() {
            blocks.push(ExtractedBlock {
                kind: BlockKind::Paragraph,
                text,
                x0_pt: line.x0_pt,
                y0_pt: line.y0_pt,
                x1_pt: line.x1_pt,
                y1_pt: line.y1_pt,
            });
        }
    }
}

fn append_paragraph_line(paragraph: &mut TextLine, line: &TextLine) {
    let next = line.text.trim();
    if next.is_empty() {
        return;
    }
    let is_dehyphenated = paragraph
        .text
        .chars()
        .next_back()
        .is_some_and(|character| matches!(character, '-' | '\u{2010}' | '\u{2011}'))
        && next.chars().next().is_some_and(char::is_lowercase);
    if is_dehyphenated {
        paragraph.text.pop();
    } else {
        paragraph.text.push(' ');
    }
    paragraph.text.push_str(next);
    paragraph.x0_pt = paragraph.x0_pt.min(line.x0_pt);
    paragraph.y0_pt = paragraph.y0_pt.min(line.y0_pt);
    paragraph.x1_pt = paragraph.x1_pt.max(line.x1_pt);
    paragraph.y1_pt = paragraph.y1_pt.max(line.y1_pt);
    paragraph.font_size_pt = paragraph.font_size_pt.max(line.font_size_pt);
}

fn list_item_text(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    for marker in ['•', '◦', '▪', '‣', '●', '○', '-', '–', '—'] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            if rest.chars().next().is_some_and(char::is_whitespace) {
                return Some(rest.trim().to_string());
            }
        }
    }

    None
}

fn normalized_bbox(x0: f32, y0: f32, x1: f32, y1: f32, width: f32, height: f32) -> BBox {
    let normalize = |value: f32, dimension: f32| {
        if value.is_finite() && dimension.is_finite() && dimension > 0.0 {
            (value / dimension).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    BBox::new(
        normalize(x0, width),
        normalize(y0, height),
        normalize(x1, width),
        normalize(y1, height),
    )
}

fn estimated_blocks(page: &PageText) -> Vec<ExtractedBlock> {
    let paragraphs = split_paragraphs(&page.text);
    let total_weight = paragraphs
        .iter()
        .map(|paragraph| paragraph.1 as f32 + 0.6)
        .sum::<f32>()
        .max(1.0);
    let mut consumed_weight = 0.0_f32;
    let mut blocks = Vec::with_capacity(paragraphs.len());

    for (text, line_count) in paragraphs {
        let y0 = 0.05 + 0.90 * consumed_weight / total_weight;
        let y1 = (y0 + 0.90 * line_count as f32 / total_weight).min(0.95);
        blocks.push(ExtractedBlock {
            kind: BlockKind::Paragraph,
            text,
            x0_pt: 0.06 * page.width_pt,
            y0_pt: y0 * page.height_pt,
            x1_pt: 0.94 * page.width_pt,
            y1_pt: y1 * page.height_pt,
        });
        consumed_weight += line_count as f32 + 0.6;
    }
    blocks
}

fn split_paragraphs(text: &str) -> Vec<(String, usize)> {
    let normalized_text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut paragraphs = Vec::new();
    let mut lines = Vec::new();

    let flush = |lines: &mut Vec<String>, paragraphs: &mut Vec<(String, usize)>| {
        if lines.is_empty() {
            return;
        }
        let line_count = lines.len();
        let text = join_lines(lines);
        if !text.is_empty() {
            paragraphs.push((text, line_count));
        }
        lines.clear();
    };

    for line in normalized_text.lines() {
        let line = normalize_text(line);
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
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if text.is_empty() {
            text.push_str(line);
            continue;
        }
        let dehyphenate = text
            .chars()
            .next_back()
            .is_some_and(|character| matches!(character, '-' | '\u{2010}' | '\u{2011}'))
            && line.chars().next().is_some_and(char::is_lowercase);
        if dehyphenate {
            text.pop();
        } else {
            text.push(' ');
        }
        text.push_str(line);
    }
    text
}

fn normalize_text(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    for character in text.chars() {
        if character == '\u{2}' {
            normalized.push('-');
            continue;
        }
        if character.is_control() && !character.is_whitespace() {
            continue;
        }
        normalized.push(repair_pdf_character(character));
    }
    normalized.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Repairs a common broken ToUnicode mapping in XeTeX/PDFium text layers.
///
/// Some subset fonts map a single ASCII byte to a two-byte Unicode code point
/// whose low byte is zero and whose high byte is the original ASCII character
/// (for example U+5400 for `T`). Restrict the repair to the CJK Unified
/// Ideographs block so ordinary CJK text is unaffected.
fn repair_pdf_character(character: char) -> char {
    let code = character as u32;
    if (0x3400..=0x9FFF).contains(&code) && code & 0xFF == 0 {
        let high = (code >> 8) as u8;
        if (0x20..=0x7E).contains(&high) {
            return char::from(high);
        }
    }
    character
}

fn median(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 11.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let middle = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    }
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
            items: Vec::new(),
        }
    }

    fn item(text: &str, x0: f32, y0: f32, x1: f32, y1: f32, size: f32) -> TextItem {
        TextItem {
            text: text.to_string(),
            x0_pt: x0,
            y0_pt: y0,
            x1_pt: x1,
            y1_pt: y1,
            font_size_pt: size,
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

    #[test]
    fn combines_segments_into_lines_and_classifies_headings_and_lists() {
        let mut page = page(0, "");
        page.width_pt = 100.0;
        page.height_pt = 200.0;
        page.items = vec![
            item("Chapter", 10.0, 20.0, 60.0, 36.0, 18.0),
            item("First", 10.0, 60.0, 32.0, 70.0, 10.0),
            item("line", 36.0, 61.0, 52.0, 70.0, 10.0),
            item("continues.", 10.0, 74.0, 52.0, 84.0, 10.0),
            item("• item", 12.0, 100.0, 40.0, 110.0, 10.0),
        ];

        let document = document_from_page_texts(Path::new("book.pdf"), &[page], "en");
        let blocks = &document.pages[0].blocks;

        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].kind, BlockKind::Title);
        assert_eq!(document.title, "Chapter");
        assert_eq!(blocks[1].kind, BlockKind::Paragraph);
        assert_eq!(blocks[1].text, "First line continues.");
        assert_eq!(blocks[2].kind, BlockKind::List);
        assert_eq!(blocks[2].text, "item");
        assert!((blocks[0].bbox.x0 - 0.1).abs() < 1e-6);
        assert!((blocks[0].bbox.y0 - 20.0 / 200.0).abs() < 1e-6);
        assert!((blocks[0].bbox.x1 - 0.6).abs() < 1e-6);
        assert!((blocks[0].bbox.y1 - 36.0 / 200.0).abs() < 1e-6);
    }

    #[test]
    fn classifies_large_non_initial_lines_as_headings() {
        let mut first_page = page(0, "");
        first_page.items = vec![
            item("Book title", 20.0, 20.0, 100.0, 40.0, 20.0),
            item("Body line one", 20.0, 60.0, 100.0, 70.0, 10.0),
            item("Body line two", 20.0, 74.0, 100.0, 84.0, 10.0),
            item("Body line three", 20.0, 88.0, 100.0, 98.0, 10.0),
        ];
        let mut second_page = page(1, "");
        second_page.items = vec![
            item("Section heading", 20.0, 20.0, 110.0, 35.0, 15.0),
            item("Section body line one", 20.0, 55.0, 100.0, 65.0, 10.0),
            item("Section body line two", 20.0, 69.0, 100.0, 79.0, 10.0),
        ];

        let document =
            document_from_page_texts(Path::new("book.pdf"), &[first_page, second_page], "en");

        assert_eq!(document.pages[0].blocks[0].kind, BlockKind::Title);
        assert_eq!(document.pages[0].blocks[0].text, "Book title");
        assert_eq!(document.pages[1].blocks[0].kind, BlockKind::Heading);
        assert_eq!(document.pages[1].blocks[0].text, "Section heading");
    }

    #[test]
    fn orders_two_column_pages_by_column_and_keeps_full_width_title_first() {
        let mut page = page(0, "");
        page.width_pt = 600.0;
        page.height_pt = 800.0;
        page.items = vec![
            item("Two columns", 40.0, 20.0, 560.0, 40.0, 20.0),
            item("Left column starts", 40.0, 80.0, 240.0, 88.0, 10.0),
            item("Right column starts", 360.0, 80.0, 560.0, 88.0, 10.0),
            item("Left column ends", 40.0, 92.0, 240.0, 100.0, 10.0),
            item("Right column ends", 360.0, 92.0, 560.0, 100.0, 10.0),
        ];

        let document = document_from_page_texts(Path::new("columns.pdf"), &[page], "en");
        let blocks = &document.pages[0].blocks;
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].kind, BlockKind::Title);
        assert_eq!(blocks[1].text, "Left column starts Left column ends");
        assert_eq!(blocks[2].text, "Right column starts Right column ends");
    }

    #[test]
    fn repairs_xetex_unicode_mapping_control_hyphens_and_reorders_segments() {
        let mut page = page(0, "");
        page.width_pt = 405.35;
        page.height_pt = 575.43;
        page.items = vec![
            item(
                "необходимо изучить и преж\u{2}",
                118.2,
                62.1,
                367.1,
                72.4,
                10.9,
            ),
            item("1 ", 111.8, 62.3, 114.1, 65.9, 8.0),
            item(". Теперь", 73.6, 62.6, 111.3, 72.4, 10.9),
            item("1", 68.6, 64.9, 72.7, 69.9, 10.9),
            item("де всего — 吀栀e ti\u{2}", 54.1, 76.5, 365.3, 86.0, 10.9),
            item("tle on昀椀nd", 54.1, 89.1, 365.3, 99.5, 10.9),
        ];
        let document = document_from_page_texts(Path::new("book.pdf"), &[page], "ru");
        let text = &document.pages[0].blocks[0].text;
        assert_eq!(
            text,
            "1. Теперь1 необходимо изучить и прежде всего — The title onfind"
        );
    }

    #[test]
    fn groups_repeated_aligned_short_cells_as_a_table() {
        let mut page = page(0, "");
        page.width_pt = 600.0;
        page.height_pt = 800.0;
        page.items = vec![
            item("Name", 40.0, 100.0, 100.0, 108.0, 10.0),
            item("Qty", 360.0, 100.0, 400.0, 108.0, 10.0),
            item("Item A", 40.0, 120.0, 100.0, 128.0, 10.0),
            item("10", 360.0, 120.0, 380.0, 128.0, 10.0),
            item("Item B", 40.0, 140.0, 100.0, 148.0, 10.0),
            item("5", 360.0, 140.0, 370.0, 148.0, 10.0),
        ];

        let document = document_from_page_texts(Path::new("table.pdf"), &[page], "en");
        let blocks = &document.pages[0].blocks;
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].kind, BlockKind::Table);
        assert_eq!(blocks[0].text, "Name\tQty\nItem A\t10\nItem B\t5");
    }
}
