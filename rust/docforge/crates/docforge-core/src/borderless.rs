//! Infer borderless tables from repeated text alignment and whitespace gutters.
//!
//! Tesseract's block IDs describe reading order, not table cells. Reconstruct
//! physical text rows across those blocks first, then require consistent column
//! separators and alignment over several rows before promoting a region.
use crate::model::{BBox, Table, TableCell};
use crate::ocr::{OcrParagraph, OcrWord};

const MAX_COLUMNS: usize = 16;
const MAX_ROWS: usize = 120;

#[derive(Clone, Copy)]
struct Chunk {
    bbox: BBox,
    words: usize,
    characters: usize,
}

impl Chunk {
    fn add(&mut self, other: Self) {
        self.bbox = union(self.bbox, other.bbox);
        self.words += other.words;
        self.characters += other.characters + 1;
    }
}

struct TextRow {
    bbox: BBox,
    chunks: Vec<Chunk>,
}

#[derive(Clone, Copy)]
struct Gap {
    left: f32,
    right: f32,
}

impl Gap {
    fn width(self) -> f32 {
        self.right - self.left
    }
    fn intersect(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            right: self.right.min(other.right),
        }
    }
}

impl TextRow {
    fn center(&self) -> f32 {
        (self.bbox.y0 + self.bbox.y1) / 2.0
    }
    fn gaps(&self) -> impl Iterator<Item = Gap> + '_ {
        self.chunks.windows(2).map(|pair| Gap {
            left: pair[0].bbox.x1,
            right: pair[1].bbox.x0,
        })
    }

    fn empty_intervals(&self) -> impl Iterator<Item = Gap> + '_ {
        std::iter::once(Gap {
            left: 0.0,
            right: self.chunks[0].bbox.x0,
        })
        .chain(self.gaps())
        .chain(std::iter::once(Gap {
            left: self.chunks.last().unwrap().bbox.x1,
            right: 1.0,
        }))
    }
}

struct Candidate {
    table: Table,
    score: usize,
}

pub(crate) fn infer_tables(paragraphs: &[OcrParagraph], ruled: &[Table]) -> Vec<Table> {
    let ruled_boxes = ruled.iter().map(table_bbox).collect::<Vec<_>>();
    let words = paragraphs
        .iter()
        .flat_map(|p| &p.lines)
        .flat_map(|l| &l.words)
        .filter(|w| {
            !w.text.trim().is_empty()
                && w.bbox.width() > 0.0
                && w.bbox.height() > 0.0
                && !ruled_boxes.iter().any(|b| contains_center(*b, w.bbox))
        })
        .collect::<Vec<_>>();
    if words.len() < 6 {
        return vec![];
    }
    let height = median(words.iter().map(|w| w.bbox.height()).collect());
    let character_width = median(
        words
            .iter()
            .map(|w| w.bbox.width() / w.text.chars().count().max(1) as f32)
            .collect(),
    );
    if height <= 0.0 || character_width <= 0.0 {
        return vec![];
    }
    let mut accepted = Vec::<Table>::new();
    // Start with wide gutters, then use a more conservative alignment test for
    // narrow gutters in the remaining regions. The second pass cannot split an
    // already accepted cell into several columns merely because of word gaps.
    for (gap, strict) in [
        ((character_width * 2.5).max(0.008), false),
        ((character_width * 1.5).max(0.005), true),
    ] {
        let excluded = ruled_boxes
            .iter()
            .copied()
            .chain(accepted.iter().map(table_bbox))
            .collect::<Vec<_>>();
        let remaining = words
            .iter()
            .copied()
            .filter(|w| !excluded.iter().any(|b| contains_center(*b, w.bbox)))
            .collect();
        let rows = physical_rows(remaining, height, gap);
        let mut candidates = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            if !(2..=MAX_COLUMNS).contains(&row.chunks.len()) {
                continue;
            }
            if let Some(candidate) =
                candidate_at(&rows, index, height, character_width, gap, strict)
            {
                candidates.push(candidate);
            }
        }
        // A row missing one cell can seed a smaller grid. Prefer the richer
        // grid covering the same region; never assign words to two tables.
        candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.score));
        for candidate in candidates {
            let bbox = table_bbox(&candidate.table);
            if excluded
                .iter()
                .copied()
                .chain(accepted.iter().map(table_bbox))
                .any(|other| overlaps(bbox, other))
            {
                continue;
            }
            accepted.push(candidate.table);
        }
    }
    accepted.sort_by(|a, b| {
        a.rows[0]
            .total_cmp(&b.rows[0])
            .then(a.columns[0].total_cmp(&b.columns[0]))
    });
    accepted
}

fn union(a: BBox, b: BBox) -> BBox {
    BBox::new(
        a.x0.min(b.x0),
        a.y0.min(b.y0),
        a.x1.max(b.x1),
        a.y1.max(b.y1),
    )
}

fn table_bbox(table: &Table) -> BBox {
    BBox::new(
        table.columns[0],
        table.rows[0],
        *table.columns.last().unwrap(),
        *table.rows.last().unwrap(),
    )
}

fn contains_center(outer: BBox, inner: BBox) -> bool {
    let (x, y) = ((inner.x0 + inner.x1) / 2.0, (inner.y0 + inner.y1) / 2.0);
    x >= outer.x0 && x < outer.x1 && y >= outer.y0 && y < outer.y1
}

fn overlaps(a: BBox, b: BBox) -> bool {
    a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

fn physical_rows(mut words: Vec<&OcrWord>, height: f32, gap: f32) -> Vec<TextRow> {
    words.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0));
    let mut bands: Vec<Vec<&OcrWord>> = Vec::new();
    for word in words {
        // Compare with the first glyph of a band to avoid chaining adjacent
        // lines together through tall ascenders or a single noisy glyph.
        if let Some(band) = bands.last_mut().filter(|band| {
            let first = band[0].bbox;
            let overlap = first.y1.min(word.bbox.y1) - first.y0.max(word.bbox.y0);
            let center_delta = ((first.y0 + first.y1) - (word.bbox.y0 + word.bbox.y1)).abs() / 2.0;
            overlap > first.height().min(word.bbox.height()) * 0.35 && center_delta <= height * 0.8
        }) {
            band.push(word);
        } else {
            bands.push(vec![word]);
        }
    }
    bands
        .into_iter()
        .map(|mut band| {
            band.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
            let mut chunks: Vec<Chunk> = Vec::new();
            let bbox = band
                .iter()
                .fold(band[0].bbox, |bbox, word| union(bbox, word.bbox));
            for word in band {
                let chunk = Chunk {
                    bbox: word.bbox,
                    words: 1,
                    characters: word.text.chars().count(),
                };
                if let Some(previous) = chunks
                    .last_mut()
                    .filter(|c| chunk.bbox.x0 - c.bbox.x1 < gap)
                {
                    previous.add(chunk);
                } else {
                    chunks.push(chunk);
                }
            }
            TextRow { bbox, chunks }
        })
        .collect()
}

/// Intersect the seed's whitespace gutters with the current row. A missing
/// cell may leave several adjacent gutters inside one wide empty interval.
fn fit_gutters(row: &TextRow, gutters: &[Gap], minimum: f32) -> Option<Vec<Gap>> {
    gutters
        .iter()
        .map(|gutter| {
            row.empty_intervals()
                .map(|empty| gutter.intersect(empty))
                .filter(|intersection| intersection.width() >= minimum)
                .max_by(|a, b| a.width().total_cmp(&b.width()))
        })
        .collect()
}

fn candidate_at(
    rows: &[TextRow],
    seed: usize,
    height: f32,
    character_width: f32,
    gap: f32,
    strict: bool,
) -> Option<Candidate> {
    let mut gutters = rows[seed].gaps().collect::<Vec<_>>();
    let max_pitch = (height * 5.8).clamp(0.025, 0.10);
    let min_gutter = gap * 0.45;
    let mut start = seed;
    let mut end = seed + 1;
    for direction in [-1, 1] {
        let mut single_run = 0;
        let mut index = seed;
        while end - start < MAX_ROWS {
            let Some(next) = index
                .checked_add_signed(direction)
                .filter(|&n| n < rows.len())
            else {
                break;
            };
            let row = &rows[next];
            if (row.center() - rows[index].center()).abs() > max_pitch {
                break;
            }
            single_run = if row.chunks.len() == 1 {
                single_run + 1
            } else {
                0
            };
            if single_run > 2 {
                break;
            }
            let Some(fitted) = fit_gutters(row, &gutters, min_gutter) else {
                break;
            };
            gutters = fitted;
            index = next;
            start = start.min(index);
            end = end.max(index + 1);
        }
    }
    // Single-cell lines at either edge can be captions or surrounding prose.
    // Allow them only between rows that actually establish the table grid.
    while rows[start].chunks.len() < 2 {
        start += 1;
    }
    while rows[end - 1].chunks.len() < 2 {
        end -= 1;
    }
    let physical = &rows[start..end];
    let minimum_rows = if !strict && gutters.len() >= 2 { 2 } else { 3 };
    if physical.len() < minimum_rows {
        return None;
    }
    let separators = gutters
        .iter()
        .map(|g| g.right - (character_width * 0.8).min(g.width() / 2.0))
        .collect::<Vec<_>>();
    let columns = separators.len() + 1;
    let mut slots = Vec::with_capacity(physical.len());
    for row in physical {
        let mut cells = vec![None::<Chunk>; columns];
        for chunk in &row.chunks {
            let center = (chunk.bbox.x0 + chunk.bbox.x1) / 2.0;
            let column = separators.partition_point(|&boundary| center >= boundary);
            if let Some(value) = &mut cells[column] {
                value.add(*chunk);
            } else {
                cells[column] = Some(*chunk);
            }
        }
        slots.push(cells);
    }
    let populated_rows = slots
        .iter()
        .filter(|cells| cells.iter().flatten().count() >= 2)
        .count();
    if populated_rows < minimum_rows || populated_rows * 2 < slots.len() {
        return None;
    }

    // Structure requires repeatable left, center OR right alignment, allowing
    // numeric columns to be right-aligned even when digit counts vary.
    let alignment_tolerance = if strict {
        (character_width * 1.1).max(0.006)
    } else {
        (character_width * 2.0).max(0.012)
    };
    let mut compact_columns = 0;
    let mut short_columns = 0;
    let mut occupied = 0;
    for column in 0..columns {
        let cells = slots
            .iter()
            .filter_map(|row| row[column])
            .collect::<Vec<_>>();
        occupied += cells.len();
        if cells.len() < 2 || cells.len() * 3 < populated_rows {
            return None;
        }
        let alignment = [0, 1, 2]
            .into_iter()
            .map(|anchor| {
                aligned_count(
                    cells
                        .iter()
                        .map(|cell| match anchor {
                            0 => cell.bbox.x0,
                            1 => cell.bbox.x1,
                            _ => (cell.bbox.x0 + cell.bbox.x1) / 2.0,
                        })
                        .collect(),
                    alignment_tolerance,
                )
            })
            .max()
            .unwrap();
        if alignment * 3 < cells.len() * 2 {
            return None;
        }
        let compact = cells
            .iter()
            .filter(|cell| cell.words <= 5 && cell.characters <= 35)
            .count();
        if compact * 2 >= cells.len() {
            compact_columns += 1;
        }
        let short = cells
            .iter()
            .filter(|cell| cell.words <= 3 && cell.characters <= 24)
            .count();
        if short * 2 > cells.len() {
            short_columns += 1;
        }
    }
    // For ordinary newspaper-style text columns, few cells are compact. A
    // table may have one long description column alongside compact values.
    if compact_columns + 1 < columns {
        return None;
    }
    if strict && short_columns + 1 < columns {
        return None;
    }
    if populated_rows == 2 && short_columns != columns {
        return None;
    }
    // Two aligned blocks of prose often have lines of four or five words.
    // Require a compact value/label column or distinctly spaced row bands.
    let pitch = row_pitch(physical, &slots);
    if columns == 2 && short_columns == 0 && pitch < height * 2.7 {
        return None;
    }
    for separator in 1..columns {
        let support = slots
            .iter()
            .filter(|row| {
                row[..separator].iter().any(Option::is_some)
                    && row[separator..].iter().any(Option::is_some)
            })
            .count();
        if support < minimum_rows || (strict && support * 4 < populated_rows * 3) {
            return None;
        }
    }

    let logical = logical_rows(physical, &slots, height, pitch);
    let x0 = physical.iter().map(|r| r.bbox.x0).fold(1.0, f32::min);
    let x1 = physical.iter().map(|r| r.bbox.x1).fold(0.0, f32::max);
    let mut x_edges = vec![(x0 - character_width * 0.7).max(0.0)];
    x_edges.extend(separators);
    x_edges.push((x1 + character_width * 0.7).min(1.0));
    let mut y_edges = vec![(logical[0].y0 - height * 0.25).max(0.0)];
    for pair in logical.windows(2) {
        y_edges.push((pair[0].y1 + pair[1].y0) / 2.0);
    }
    y_edges.push((logical.last().unwrap().y1 + height * 0.25).min(1.0));
    if x_edges.windows(2).any(|p| p[0] >= p[1]) || y_edges.windows(2).any(|p| p[0] >= p[1]) {
        return None;
    }
    let cells = (0..logical.len())
        .flat_map(|row| {
            (0..columns).map(move |column| TableCell {
                row,
                column,
                row_span: 1,
                column_span: 1,
                text: String::new(),
                content_bbox: None,
                ocr_words: vec![],
            })
        })
        .collect();
    Some(Candidate {
        table: Table {
            columns: x_edges,
            rows: y_edges,
            cells,
            borderless: true,
        },
        score: occupied * 2 + logical.len() * columns,
    })
}

fn aligned_count(mut positions: Vec<f32>, tolerance: f32) -> usize {
    positions.sort_by(f32::total_cmp);
    let mut first = 0;
    let mut best = 0;
    for last in 0..positions.len() {
        while positions[last] - positions[first] > tolerance * 2.0 {
            first += 1;
        }
        best = best.max(last - first + 1);
    }
    best
}

fn row_pitch(rows: &[TextRow], slots: &[Vec<Option<Chunk>>]) -> f32 {
    let main = rows
        .iter()
        .zip(slots)
        .filter(|(_, cells)| cells.iter().flatten().count() >= 2)
        .map(|(row, _)| row.center())
        .collect::<Vec<_>>();
    median(main.windows(2).map(|p| p[1] - p[0]).collect())
}

/// A short line immediately after a row, in one of that row's populated
/// columns, may be a wrapped description. Use the regular multi-cell row pitch
/// to distinguish it from a row with an intentionally empty neighboring cell.
fn logical_rows(
    rows: &[TextRow],
    slots: &[Vec<Option<Chunk>>],
    height: f32,
    pitch: f32,
) -> Vec<BBox> {
    let mut logical: Vec<BBox> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let filled = slots[index].iter().filter(|slot| slot.is_some()).count();
        let continuation = index > 0
            && index + 1 < rows.len()
            && filled == 1
            && row.center() - rows[index - 1].center() < (pitch * 0.58).min(height * 1.9)
            && rows[index + 1].center() - row.center() > row.center() - rows[index - 1].center()
            && slots[index]
                .iter()
                .zip(&slots[index - 1])
                .any(|(a, b)| a.is_some() && b.is_some());
        if continuation {
            let last = logical.last_mut().unwrap();
            *last = union(*last, row.bbox);
        } else {
            logical.push(row.bbox);
        }
    }
    logical
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::group_ocr_words;

    fn words(rows: &[Vec<(f32, f32, &str)>]) -> Vec<OcrParagraph> {
        let mut words = Vec::new();
        for (row, cells) in rows.iter().enumerate() {
            for (col, &(x, y, text)) in cells.iter().enumerate() {
                let mut left = x;
                for (n, token) in text.split_whitespace().enumerate() {
                    let width = token.chars().count() as f32 * 0.008;
                    words.push(OcrWord {
                        text: token.into(),
                        confidence: 95.0,
                        bbox: BBox::new(left, y, left + width, y + 0.016),
                        page_num: 1,
                        block_num: col as u32 + 1,
                        paragraph_num: 1,
                        line_num: row as u32 + 1,
                        word_num: n as u32 + 1,
                    });
                    left += width + 0.006;
                }
            }
        }
        group_ocr_words(&words)
    }

    #[test]
    fn restores_columns_missing_cells_and_right_aligned_values_across_ocr_blocks() {
        let groups = words(&[
            vec![(0.10, 0.05, "INVOICE SUMMARY")],
            vec![
                (0.10, 0.20, "Item"),
                (0.50, 0.20, "Quantity"),
                (0.77, 0.20, "Amount"),
            ],
            vec![
                (0.10, 0.26, "Paper"),
                (0.51, 0.26, "12"),
                (0.78, 0.26, "123.45"),
            ],
            vec![(0.10, 0.32, "Ink cartridge"), (0.80, 0.32, "9.99")],
            vec![
                (0.10, 0.38, "Notebooks"),
                (0.52, 0.38, "3"),
                (0.78, 0.38, "125.00"),
            ],
            vec![(0.10, 0.52, "Thank you for your order")],
        ]);
        let tables = infer_tables(&groups, &[]);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].columns.len(), 4);
        assert_eq!(tables[0].rows.len(), 5);
        let blocks = crate::scan_layout::build_blocks(0, groups, tables, &[]);
        let table = blocks
            .iter()
            .find_map(|block| block.table.as_ref())
            .unwrap();
        assert_eq!(table.cells[0].text, "Item");
        assert_eq!(table.cells[7].text, "");
        assert_eq!(table.cells[8].text, "9.99");
        assert!(blocks.iter().any(|b| b.text == "INVOICE SUMMARY"));
        assert!(blocks.iter().any(|b| b.text == "Thank you for your order"));
    }

    #[test]
    fn ordinary_two_column_prose_and_short_labels_do_not_become_tables() {
        let groups = words(&[
            vec![
                (0.06, 0.10, "This paragraph has several words about a topic"),
                (0.52, 0.10, "The second column also contains ordinary prose"),
            ],
            vec![
                (0.06, 0.125, "and continues onto another long line here"),
                (0.52, 0.125, "with sentences wrapping at similar positions"),
            ],
            vec![
                (0.06, 0.15, "with a final line of ordinary text"),
                (0.52, 0.15, "and no tabular relation to the left side"),
            ],
            vec![(0.06, 0.16, "Next article heading")],
        ]);
        assert!(infer_tables(&groups, &[]).is_empty());
        let only_two_rows = words(&[
            vec![(0.10, 0.20, "A"), (0.60, 0.20, "B")],
            vec![(0.10, 0.25, "C"), (0.60, 0.25, "D")],
        ]);
        assert!(infer_tables(&only_two_rows, &[]).is_empty());
    }

    #[test]
    fn does_not_convert_compact_multi_column_article_lines_into_a_table() {
        let groups = words(&[
            vec![
                (0.06, 0.10, "This paragraph introduces a topic"),
                (0.52, 0.10, "A second column describes another"),
            ],
            vec![
                (0.06, 0.125, "and wraps naturally across lines"),
                (0.52, 0.125, "topic. It has several sentences and"),
            ],
            vec![
                (0.06, 0.15, "without a relationship to the text"),
                (0.52, 0.15, "continues independently from the"),
            ],
            vec![
                (0.06, 0.175, "in the other separate column."),
                (0.52, 0.175, "paragraph on the left side."),
            ],
            vec![
                (0.06, 0.20, "Additional details appear below"),
                (0.52, 0.20, "Its formatting is used in reports"),
            ],
            vec![
                (0.06, 0.225, "as ordinary prose on the page."),
                (0.52, 0.225, "and printed articles in magazines."),
            ],
        ]);
        assert!(infer_tables(&groups, &[]).is_empty());
    }

    #[test]
    fn detects_tight_gutters_and_short_three_column_tables() {
        let groups = words(&[
            vec![
                (0.10, 0.20, "CODE1"),
                (0.155, 0.20, "GROUP"),
                (0.210, 0.20, "VALUE"),
            ],
            vec![
                (0.10, 0.24, "A1234"),
                (0.155, 0.24, "B1234"),
                (0.210, 0.24, "12345"),
            ],
            vec![
                (0.10, 0.28, "A5678"),
                (0.155, 0.28, "B5678"),
                (0.210, 0.28, "56789"),
            ],
        ]);
        let tables = infer_tables(&groups, &[]);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].cells.len(), 9);
        let groups = words(&[
            vec![
                (0.10, 0.20, "Item"),
                (0.40, 0.20, "Qty"),
                (0.70, 0.20, "Price"),
            ],
            vec![
                (0.10, 0.25, "Paper"),
                (0.40, 0.25, "3"),
                (0.70, 0.25, "12.50"),
            ],
        ]);
        let tables = infer_tables(&groups, &[]);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].cells.len(), 6);
    }

    #[test]
    fn wrapped_cell_and_separate_table_bands_are_recovered() {
        let groups = words(&[
            vec![(0.10, 0.12, "Product"), (0.65, 0.12, "Total")],
            vec![(0.10, 0.18, "Description"), (0.65, 0.18, "20")],
            vec![(0.10, 0.20, "second line")],
            vec![(0.10, 0.24, "Item B"), (0.65, 0.24, "35")],
            vec![(0.10, 0.32, "Item C"), (0.65, 0.32, "50")],
            vec![(0.10, 0.55, "Name"), (0.50, 0.55, "Status")],
            vec![(0.10, 0.60, "Ann"), (0.50, 0.60, "Paid")],
            vec![(0.10, 0.65, "Tom"), (0.50, 0.65, "Open")],
        ]);
        let tables = infer_tables(&groups, &[]);
        assert_eq!(tables.len(), 2);
        assert_eq!(tables[0].rows.len(), 5);
        let blocks = crate::scan_layout::build_blocks(0, groups, tables, &[]);
        let table = blocks.iter().find_map(|b| b.table.as_ref()).unwrap();
        assert_eq!(table.cells[2].text, "Description\nsecond line");
    }
}
