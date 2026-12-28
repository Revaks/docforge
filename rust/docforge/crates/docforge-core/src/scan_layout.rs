//! Recover ruled tables independently of Tesseract's paragraph segmentation.
use image::{DynamicImage, GrayImage, Luma};

use crate::model::{BBox, Block, BlockKind, RecognizedWord, Span, Table, TableCell};
use crate::ocr::{group_ocr_words, OcrParagraph, OcrWord};

#[derive(Clone, Copy, Debug)]
struct Rule {
    start: u32,
    end: u32,
    near: u32,
    far: u32,
}
impl Rule {
    fn center(self) -> u32 {
        (self.near + self.far) / 2
    }
}

pub(crate) struct ScanLayout {
    pub tables: Vec<Table>,
    horizontal: Vec<Rule>,
    vertical: Vec<Rule>,
    width: u32,
    height: u32,
}

impl ScanLayout {
    pub fn detect(image: &DynamicImage) -> Self {
        // Bound the analysis cost on high-DPI scans. Use the original pixels for OCR.
        let gray = if image.width().max(image.height()) > 1800 {
            image
                .resize(1800, 1800, image::imageops::FilterType::Triangle)
                .to_luma8()
        } else {
            image.to_luma8()
        };
        let (width, height) = gray.dimensions();
        let horizontal = find_rules(&gray, false);
        let vertical = find_rules(&gray, true);
        let mut layout = Self {
            tables: vec![],
            horizontal: vec![],
            vertical: vec![],
            width,
            height,
        };
        if horizontal.len() > 800 || vertical.len() > 800 {
            return layout;
        }
        // Intersecting rules form independent tables even when grids share an x/y coordinate.
        let mut links = vec![vec![]; horizontal.len() + vertical.len()];
        for (h, across) in horizontal.iter().enumerate() {
            for (v, down) in vertical.iter().enumerate() {
                if crosses(*across, *down) {
                    let v = horizontal.len() + v;
                    links[h].push(v);
                    links[v].push(h);
                }
            }
        }
        let mut visited = vec![false; links.len()];
        for start in 0..horizontal.len() {
            if visited[start] || links[start].is_empty() {
                continue;
            }
            let mut queue = vec![start];
            visited[start] = true;
            let mut hs = vec![];
            let mut vs = vec![];
            while let Some(node) = queue.pop() {
                if node < horizontal.len() {
                    hs.push(horizontal[node]);
                } else {
                    vs.push(vertical[node - horizontal.len()]);
                }
                for &next in &links[node] {
                    if !visited[next] {
                        visited[next] = true;
                        queue.push(next);
                    }
                }
            }
            if let Some(table) = grid(&hs, &vs, width, height) {
                layout.tables.push(table);
                layout.horizontal.extend(hs);
                layout.vertical.extend(vs);
            }
        }
        layout.tables.sort_by(|a, b| {
            a.rows[0]
                .total_cmp(&b.rows[0])
                .then(a.columns[0].total_cmp(&b.columns[0]))
        });
        layout
    }

    /// Remove only rules belonging to accepted grids for a second, sparse OCR pass.
    pub fn without_rules(&self, image: &DynamicImage) -> GrayImage {
        let mut gray = image.to_luma8();
        let (width, height) = gray.dimensions();
        for (rules, transpose) in [(&self.horizontal, false), (&self.vertical, true)] {
            let (length, breadth, original_length, original_breadth) = if transpose {
                (height, width, self.height, self.width)
            } else {
                (width, height, self.width, self.height)
            };
            let scale = |value: u32, target: u32, source: u32| {
                (value as f32 * target as f32 / source as f32).round() as u32
            };
            for rule in rules {
                let a = scale(rule.start.saturating_sub(1), length, original_length);
                let b = scale(rule.end + 1, length, original_length).min(length - 1);
                let c = scale(rule.near.saturating_sub(1), breadth, original_breadth);
                let d = scale(rule.far + 1, breadth, original_breadth).min(breadth - 1);
                for q in c..=d {
                    for p in a..=b {
                        let (x, y) = if transpose { (q, p) } else { (p, q) };
                        gray.put_pixel(x, y, Luma([255]));
                    }
                }
            }
        }
        gray
    }
}

fn find_rules(image: &GrayImage, transpose: bool) -> Vec<Rule> {
    let (length, breadth) = if transpose {
        (image.height(), image.width())
    } else {
        (image.width(), image.height())
    };
    let minimum = (length / 40).max(22);
    let mut rules: Vec<Rule> = vec![];
    for q in 0..breadth {
        let mut start = None;
        let mut last_dark = 0;
        for p in 0..=length {
            let dark = p < length
                && (if transpose {
                    image.get_pixel(q, p)
                } else {
                    image.get_pixel(p, q)
                })[0]
                    < 145;
            if dark {
                start.get_or_insert(p);
                last_dark = p;
            }
            if (p == length || p > last_dark + 2) && start.is_some() {
                let a = start.take().unwrap();
                if last_dark - a + 1 < minimum {
                    continue;
                }
                let b = last_dark;
                if let Some(rule) = rules.iter_mut().rev().find(|r| {
                    let overlap = r.end.min(b).saturating_sub(r.start.max(a));
                    overlap as f32 >= 0.75 * (r.end - r.start).min(b - a) as f32 && r.far + 2 >= q
                }) {
                    rule.start = rule.start.min(a);
                    rule.end = rule.end.max(b);
                    rule.far = q;
                } else {
                    rules.push(Rule {
                        start: a,
                        end: b,
                        near: q,
                        far: q,
                    });
                }
            }
        }
    }
    rules.retain(|rule| rule.far - rule.near <= 12);
    rules
}

fn crosses(h: Rule, v: Rule) -> bool {
    let (x, y) = (v.center(), h.center());
    x + 3 >= h.start && x <= h.end + 3 && y + 3 >= v.start && y <= v.end + 3
}

fn edges(rules: &[Rule]) -> Vec<u32> {
    let mut positions = rules.iter().map(|r| r.center()).collect::<Vec<_>>();
    positions.sort_unstable();
    positions.dedup_by(|a, b| a.abs_diff(*b) <= 5);
    positions
}

fn covered(rules: &[Rule], position: u32, start: u32, end: u32) -> bool {
    // Several collinear fragments may together cover a divider.
    let mut intervals = rules
        .iter()
        .filter(|r| r.center().abs_diff(position) <= 5)
        .map(|r| (r.start.max(start), r.end.min(end)))
        .filter(|(a, b)| b > a)
        .collect::<Vec<_>>();
    intervals.sort_unstable();
    let mut covered = 0;
    let mut last = start;
    for (a, b) in intervals {
        covered += b.saturating_sub(last.max(a));
        last = last.max(b);
    }
    covered as f32 >= 0.72 * (end - start) as f32
}

fn grid(hs: &[Rule], vs: &[Rule], width: u32, height: u32) -> Option<Table> {
    let xs = edges(vs);
    let ys = edges(hs);
    if xs.len() < 3 || ys.len() < 3 || xs.len() > 65 || ys.len() > 101 {
        return None;
    }
    let (cols, rows) = (xs.len() - 1, ys.len() - 1);
    // Require a rectangular perimeter and enough internal dividers to distinguish
    // a table from a page frame or a few decorative rules.
    if !covered(hs, ys[0], xs[0], xs[cols])
        || !covered(hs, ys[rows], xs[0], xs[cols])
        || !covered(vs, xs[0], ys[0], ys[rows])
        || !covered(vs, xs[cols], ys[0], ys[rows])
    {
        return None;
    }
    let mut visited = vec![false; rows * cols];
    let mut cells = vec![];
    for slot in 0..visited.len() {
        if visited[slot] {
            continue;
        }
        let mut queue = vec![slot];
        visited[slot] = true;
        let mut component = vec![];
        while let Some(index) = queue.pop() {
            component.push(index);
            let (r, c) = (index / cols, index % cols);
            let neighbors = [
                (c > 0).then(|| (index - 1, covered(vs, xs[c], ys[r], ys[r + 1]))),
                (c + 1 < cols).then(|| (index + 1, covered(vs, xs[c + 1], ys[r], ys[r + 1]))),
                (r > 0).then(|| (index - cols, covered(hs, ys[r], xs[c], xs[c + 1]))),
                (r + 1 < rows).then(|| (index + cols, covered(hs, ys[r + 1], xs[c], xs[c + 1]))),
            ];
            for (next, border) in neighbors.into_iter().flatten() {
                if !border && !visited[next] {
                    visited[next] = true;
                    queue.push(next);
                }
            }
        }
        let row = component.iter().map(|i| i / cols).min().unwrap();
        let column = component.iter().map(|i| i % cols).min().unwrap();
        let row_span = component.iter().map(|i| i / cols).max().unwrap() - row + 1;
        let column_span = component.iter().map(|i| i % cols).max().unwrap() - column + 1;
        if component.len() == row_span * column_span {
            cells.push(TableCell {
                row,
                column,
                row_span,
                column_span,
                text: String::new(),
                content_bbox: None,
                ocr_words: vec![],
            });
        } else {
            // Damaged borders may produce non-rectangular regions; keep those slots separate.
            cells.extend(component.into_iter().map(|i| TableCell {
                row: i / cols,
                column: i % cols,
                row_span: 1,
                column_span: 1,
                text: String::new(),
                content_bbox: None,
                ocr_words: vec![],
            }));
        }
    }
    if cells.len() < 3 {
        return None;
    }
    cells.sort_by_key(|c| (c.row, c.column));
    Some(Table {
        columns: xs.iter().map(|&x| x as f32 / width as f32).collect(),
        rows: ys.iter().map(|&y| y as f32 / height as f32).collect(),
        cells,
        borderless: false,
    })
}

fn contains(b: BBox, word: &OcrWord) -> bool {
    let x = (word.bbox.x0 + word.bbox.x1) / 2.0;
    let y = (word.bbox.y0 + word.bbox.y1) / 2.0;
    x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1
}

fn text_for_cell(words: &[OcrWord]) -> String {
    // Sparse mode sometimes puts every word in a separate block. Group by
    // geometric baselines, then order words from left to right.
    let mut words = words.iter().collect::<Vec<_>>();
    words.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0));
    let mut lines: Vec<Vec<&OcrWord>> = vec![];
    for word in words {
        if let Some(line) = lines.last_mut().filter(|line| {
            let first = line[0].bbox;
            first.y1.min(word.bbox.y1) - first.y0.max(word.bbox.y0)
                > 0.35 * first.height().min(word.bbox.height())
        }) {
            line.push(word);
        } else {
            lines.push(vec![word]);
        }
    }
    lines
        .iter_mut()
        .map(|line| {
            line.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
            line.iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn recognized_words<'a>(words: impl IntoIterator<Item = &'a OcrWord>) -> Vec<RecognizedWord> {
    words
        .into_iter()
        .filter(|word| (0.0..=100.0).contains(&word.confidence))
        .map(|word| RecognizedWord {
            text: word.text.clone(),
            confidence: word.confidence,
            bbox: word.bbox,
        })
        .collect()
}

/// A wide intra-line gap is often a column boundary rather than a space.
/// Preserve separate rectangles even when Tesseract groups them as one line.
fn push_paragraph(blocks: &mut Vec<Block>, page: usize, paragraph: OcrParagraph) {
    let segments: Vec<Vec<Vec<&OcrWord>>> = paragraph
        .lines
        .iter()
        .map(|line| {
            let mut words = line.words.iter().collect::<Vec<_>>();
            words.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
            let mut segments: Vec<Vec<&OcrWord>> = Vec::new();
            for word in words {
                if let Some(segment) = segments.last_mut().filter(|segment| {
                    let prev = segment.last().unwrap();
                    let char_width = prev.bbox.width() / prev.text.chars().count().max(1) as f32;
                    word.bbox.x0 - prev.bbox.x1 < 0.06_f32.max(char_width * 5.0)
                }) {
                    segment.push(word);
                } else {
                    segments.push(vec![word]);
                }
            }
            segments
        })
        .collect();
    if segments.iter().any(|line| line.len() > 1) {
        for segment in segments.into_iter().flatten() {
            let bbox = segment.iter().fold(segment[0].bbox, |b, w| {
                BBox::new(
                    b.x0.min(w.bbox.x0),
                    b.y0.min(w.bbox.y0),
                    b.x1.max(w.bbox.x1),
                    b.y1.max(w.bbox.y1),
                )
            });
            let text = segment
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let mut block = Block::new(page, 0, BlockKind::Paragraph, text, bbox);
            block.ocr_words = recognized_words(segment);
            blocks.push(block);
        }
    } else if !paragraph.text.trim().is_empty() {
        let mut block = Block::new(
            page,
            0,
            BlockKind::Paragraph,
            paragraph.text.trim(),
            paragraph.bbox,
        );
        block.ocr_words = recognized_words(paragraph.lines.iter().flat_map(|line| &line.words));
        blocks.push(block);
    }
}

pub(crate) fn build_blocks(
    page: usize,
    paragraphs: Vec<OcrParagraph>,
    mut tables: Vec<Table>,
    sparse: &[OcrParagraph],
) -> Vec<Block> {
    let words = |paragraphs: &[OcrParagraph]| {
        paragraphs
            .iter()
            .flat_map(|p| &p.lines)
            .flat_map(|l| &l.words)
            .cloned()
            .collect::<Vec<_>>()
    };
    let original = words(&paragraphs);
    let alternative = words(sparse);
    let mut table_blocks = vec![];
    for table in &mut tables {
        for index in 0..table.cells.len() {
            let bbox = table.cell_bbox(&table.cells[index]);
            let primary = original
                .iter()
                .filter(|w| contains(bbox, w))
                .cloned()
                .collect::<Vec<_>>();
            let secondary = alternative
                .iter()
                .filter(|w| contains(bbox, w))
                .cloned()
                .collect::<Vec<_>>();
            let score = |words: &[OcrWord]| {
                words
                    .iter()
                    .map(|w| w.confidence.max(0.0) * w.text.chars().count() as f32)
                    .sum::<f32>()
            };
            let best = if score(&secondary) > score(&primary) {
                &secondary
            } else {
                &primary
            };
            let cell = &mut table.cells[index];
            cell.text = text_for_cell(best);
            cell.ocr_words = recognized_words(best);
            if table.borderless {
                cell.content_bbox = best.iter().map(|word| word.bbox).reduce(|a, b| {
                    BBox::new(
                        a.x0.min(b.x0),
                        a.y0.min(b.y0),
                        a.x1.max(b.x1),
                        a.y1.max(b.y1),
                    )
                });
            }
        }
        let bbox = BBox::new(
            table.columns[0],
            table.rows[0],
            *table.columns.last().unwrap(),
            *table.rows.last().unwrap(),
        );
        let mut block = Block::new(page, 0, BlockKind::Table, table.text(), bbox);
        block.table = Some(table.clone());
        table_blocks.push(block);
    }
    let mut blocks = vec![];
    for paragraph in paragraphs {
        let words = paragraph
            .lines
            .iter()
            .flat_map(|l| &l.words)
            .collect::<Vec<_>>();
        let outside = words
            .iter()
            .filter(|w| !table_blocks.iter().any(|b| contains(b.bbox, w)))
            .map(|w| (*w).clone())
            .collect::<Vec<_>>();
        if words.is_empty() || outside.len() == words.len() {
            push_paragraph(&mut blocks, page, paragraph);
        } else {
            // Removing a table can leave text above and below it in the same
            // Tesseract paragraph. Keep those as independent page rectangles.
            let mut segment = Vec::new();
            let mut previous_line = None;
            for part in group_ocr_words(&outside) {
                for line in part.lines {
                    if previous_line.is_some_and(|number| line.line_num > number + 1) {
                        for paragraph in group_ocr_words(&segment) {
                            push_paragraph(&mut blocks, page, paragraph);
                        }
                        segment.clear();
                    }
                    previous_line = Some(line.line_num);
                    segment.extend(line.words);
                }
                for paragraph in group_ocr_words(&segment) {
                    push_paragraph(&mut blocks, page, paragraph);
                }
                segment.clear();
                previous_line = None;
            }
        }
    }
    for table in table_blocks {
        let position = blocks
            .iter()
            .position(|b| b.bbox.y0 > table.bbox.y0)
            .unwrap_or(blocks.len());
        blocks.insert(position, table);
    }
    for (ordinal, block) in blocks.iter_mut().enumerate() {
        block.id = Block::stable_id(page, ordinal);
        block.spans = vec![Span::plain(block.text.clone())];
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_separate_grids_and_merged_cells_without_losing_empty_slots() {
        let mut raster = GrayImage::from_pixel(800, 900, Luma([255]));
        let mut line = |x0, y0, x1, y1| {
            for x in x0..=x1 {
                for y in y0..=y1 {
                    raster.put_pixel(x, y, Luma([0]));
                }
            }
        };
        for y in [100, 200, 300, 400] {
            line(50, y, 750, y + 1);
        }
        for x in [50, 750] {
            line(x, 100, x + 1, 400);
        }
        line(250, 200, 251, 400);
        line(550, 100, 551, 300);
        // Second table has a row-spanning first cell.
        for y in [500, 700] {
            line(50, y, 750, y + 1);
        }
        for x in [50, 350, 750] {
            line(x, 500, x + 1, 700);
        }
        line(350, 600, 750, 601);
        let layout = ScanLayout::detect(&DynamicImage::ImageLuma8(raster));
        assert_eq!(layout.tables.len(), 2);
        let first = &layout.tables[0];
        assert_eq!((first.columns.len(), first.rows.len()), (4, 4));
        assert!(first
            .cells
            .iter()
            .any(|c| c.row == 0 && c.column == 0 && c.column_span == 2));
        assert!(first
            .cells
            .iter()
            .any(|c| c.row == 2 && c.column == 1 && c.column_span == 2));
        let second = &layout.tables[1];
        assert_eq!(second.cells.len(), 3);
        assert!(second
            .cells
            .iter()
            .any(|c| c.column == 0 && c.row_span == 2));
        let word = |text: &str, x, y| OcrWord {
            text: text.into(),
            confidence: 95.0,
            bbox: BBox::new(x, y, x + 0.07, y + 0.025),
            page_num: 1,
            block_num: 1,
            paragraph_num: 1,
            line_num: 1,
            word_num: 1,
        };
        let groups = group_ocr_words(&[
            word("Header", 0.1, 0.15),
            word("Outside", 0.1, 0.02),
            word("Merged", 0.1, 0.6),
        ]);
        let blocks = build_blocks(0, groups, layout.tables, &[]);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].text, "Outside");
        assert_eq!(blocks[0].ocr_words[0].text, "Outside");
        assert_eq!(blocks[0].ocr_words[0].confidence, 95.0);
        assert_eq!(blocks[1].table.as_ref().unwrap().cells[0].text, "Header");
        assert_eq!(
            blocks[1].table.as_ref().unwrap().cells[0].ocr_words[0].text,
            "Header"
        );
        assert_eq!(blocks[2].table.as_ref().unwrap().cells[0].text, "Merged");
        assert!(blocks[1]
            .table
            .as_ref()
            .unwrap()
            .cells
            .iter()
            .any(|c| c.text.is_empty()));
    }

    #[test]
    fn page_frame_and_plain_scan_are_not_tables() {
        let mut raster = GrayImage::from_pixel(500, 500, Luma([255]));
        assert!(
            ScanLayout::detect(&DynamicImage::ImageLuma8(raster.clone()))
                .tables
                .is_empty()
        );
        for p in 20..480 {
            for edge in [20, 479] {
                raster.put_pixel(p, edge, Luma([0]));
                raster.put_pixel(edge, p, Luma([0]));
            }
        }
        assert!(ScanLayout::detect(&DynamicImage::ImageLuma8(raster))
            .tables
            .is_empty());
    }
}
