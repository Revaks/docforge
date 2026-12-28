//! Validated, source-preserving document structure operations.
use crate::model::{
    BBox, Block, BlockKind, DocumentSpec, ImageRef, PageSpec, Span, Table, TableCell, TextStyle,
};
use image::DynamicImage;
use serde::Deserialize;

const MAX_TABLE_SLOTS: usize = 10_000;
const MAX_TABLE_AXIS: usize = 100;

#[derive(Debug, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StructureEdit {
    AddBlock {
        page: usize,
        kind: BlockKind,
        text: String,
        bbox: BBox,
    },
    DeleteBlock {
        block_id: String,
    },
    SetBounds {
        block_id: String,
        bbox: BBox,
    },
    SetStyle {
        block_id: String,
        style: Option<TextStyle>,
    },
    AddTable {
        page: usize,
        rows: usize,
        columns: usize,
        bbox: BBox,
    },
    ResizeTable {
        block_id: String,
        rows: usize,
        columns: usize,
    },
    MergeCells {
        block_id: String,
        row: usize,
        column: usize,
        row_span: usize,
        column_span: usize,
    },
    SplitCell {
        block_id: String,
        row: usize,
        column: usize,
    },
    MovePage {
        from: usize,
        to: usize,
    },
    DeletePage {
        page: usize,
    },
    RotatePage {
        page: usize,
    },
}

fn bounds_valid(bbox: BBox) -> bool {
    [bbox.x0, bbox.y0, bbox.x1, bbox.y1]
        .into_iter()
        .all(|n| (0.0..=1.0).contains(&n))
        && bbox.x0 < bbox.x1
        && bbox.y0 < bbox.y1
}

fn valid_text(text: &str) -> bool {
    text.len() <= 256 * 1024
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
}

fn page_mut(document: &mut DocumentSpec, page: usize) -> Result<&mut PageSpec, String> {
    document
        .pages
        .get_mut(page)
        .ok_or_else(|| "unknown page".into())
}

fn block_mut<'a>(
    document: &'a mut DocumentSpec,
    id: &str,
    layout: bool,
) -> Result<&'a mut Block, String> {
    let page = document
        .pages
        .iter_mut()
        .find(|page| page.blocks.iter().any(|block| block.id == id))
        .ok_or_else(|| "unknown block".to_string())?;
    if layout {
        page.layout_edited = true;
    }
    page.blocks
        .iter_mut()
        .find(|block| block.id == id)
        .ok_or_else(|| "unknown block".into())
}

fn table_mut(block: &mut Block) -> Result<&mut Table, String> {
    block
        .table
        .as_mut()
        .ok_or_else(|| "block is not a structured table".into())
}

fn validate_table_dimensions(rows: usize, columns: usize) -> Result<(), String> {
    if !(1..=MAX_TABLE_AXIS).contains(&rows)
        || !(1..=MAX_TABLE_AXIS).contains(&columns)
        || rows * columns > MAX_TABLE_SLOTS
    {
        return Err("table dimensions must be between 1 and 100".into());
    }
    Ok(())
}

fn empty_cell(row: usize, column: usize) -> TableCell {
    TableCell {
        row,
        column,
        row_span: 1,
        column_span: 1,
        text: String::new(),
        content_bbox: None,
        ocr_words: vec![],
    }
}

fn grid_edges(start: f32, end: f32, count: usize) -> Vec<f32> {
    (0..=count)
        .map(|i| start + (end - start) * i as f32 / count as f32)
        .collect()
}

fn complete_grid(table: &mut Table) {
    let rows = table.rows.len() - 1;
    let columns = table.columns.len() - 1;
    let mut occupied = vec![false; rows * columns];
    for cell in &table.cells {
        for row in cell.row..cell.row + cell.row_span {
            for column in cell.column..cell.column + cell.column_span {
                occupied[row * columns + column] = true;
            }
        }
    }
    for (slot, filled) in occupied.into_iter().enumerate() {
        if !filled {
            table.cells.push(empty_cell(slot / columns, slot % columns));
        }
    }
    table.cells.sort_by_key(|cell| (cell.row, cell.column));
}

fn refresh_table_text(block: &mut Block) {
    if let Some(table) = &block.table {
        block.text = table.text();
        block.spans = vec![Span::plain(block.text.clone())];
    }
}

fn translate_bounds(bbox: BBox, old: BBox, new: BBox) -> BBox {
    let x = |v| new.x0 + (v - old.x0) * new.width() / old.width();
    let y = |v| new.y0 + (v - old.y0) * new.height() / old.height();
    BBox::new(x(bbox.x0), y(bbox.y0), x(bbox.x1), y(bbox.y1))
}

fn set_bounds(block: &mut Block, bbox: BBox) -> Result<(), String> {
    if !bounds_valid(bbox) {
        return Err("block bounds must be a non-empty rectangle inside the page".into());
    }
    if let Some(table) = &mut block.table {
        let old = block.bbox;
        if !bounds_valid(old) {
            return Err("invalid original table bounds".into());
        }
        for edge in &mut table.columns {
            *edge = bbox.x0 + (*edge - old.x0) * bbox.width() / old.width();
        }
        for edge in &mut table.rows {
            *edge = bbox.y0 + (*edge - old.y0) * bbox.height() / old.height();
        }
        for cell in &mut table.cells {
            cell.content_bbox = cell.content_bbox.map(|b| translate_bounds(b, old, bbox));
        }
    }
    block.bbox = bbox;
    Ok(())
}

fn resize_table(block: &mut Block, rows: usize, columns: usize) -> Result<(), String> {
    validate_table_dimensions(rows, columns)?;
    let bbox = block.bbox;
    let table = table_mut(block)?;
    if (table.rows.len(), table.columns.len()) == (rows + 1, columns + 1) {
        return Ok(());
    }
    table
        .cells
        .retain(|cell| cell.row < rows && cell.column < columns);
    for cell in &mut table.cells {
        cell.row_span = cell.row_span.min(rows - cell.row);
        cell.column_span = cell.column_span.min(columns - cell.column);
        cell.content_bbox = None;
    }
    table.rows = grid_edges(bbox.y0, bbox.y1, rows);
    table.columns = grid_edges(bbox.x0, bbox.x1, columns);
    complete_grid(table);
    refresh_table_text(block);
    Ok(())
}

fn merge_cells(
    block: &mut Block,
    row: usize,
    column: usize,
    row_span: usize,
    column_span: usize,
) -> Result<(), String> {
    let table = table_mut(block)?;
    let bottom = row.checked_add(row_span).ok_or("invalid row range")?;
    let right = column
        .checked_add(column_span)
        .ok_or("invalid column range")?;
    if row_span == 0
        || column_span == 0
        || bottom >= table.rows.len()
        || right >= table.columns.len()
        || row_span * column_span <= 1
    {
        return Err("select a rectangle covering at least two table slots".into());
    }
    let intersects = |cell: &TableCell| {
        cell.row < bottom
            && cell.row + cell.row_span > row
            && cell.column < right
            && cell.column + cell.column_span > column
    };
    if table
        .cells
        .iter()
        .filter(|cell| intersects(cell))
        .any(|cell| {
            cell.row < row
                || cell.column < column
                || cell.row + cell.row_span > bottom
                || cell.column + cell.column_span > right
        })
    {
        return Err("selection cuts through an existing merged cell".into());
    }
    let mut selected = table
        .cells
        .iter()
        .filter(|cell| intersects(cell))
        .cloned()
        .collect::<Vec<_>>();
    selected.sort_by_key(|cell| (cell.row, cell.column));
    let text = selected
        .iter()
        .map(|cell| cell.text.as_str())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !valid_text(&text) {
        return Err("merged cell text is too large".into());
    }
    let words = selected
        .into_iter()
        .flat_map(|cell| cell.ocr_words)
        .collect();
    table.cells.retain(|cell| !intersects(cell));
    table.cells.push(TableCell {
        row,
        column,
        row_span,
        column_span,
        text,
        content_bbox: None,
        ocr_words: words,
    });
    complete_grid(table);
    refresh_table_text(block);
    Ok(())
}

fn split_cell(block: &mut Block, row: usize, column: usize) -> Result<(), String> {
    let table = table_mut(block)?;
    let cell = table
        .cells
        .iter_mut()
        .find(|cell| {
            (cell.row..cell.row + cell.row_span).contains(&row)
                && (cell.column..cell.column + cell.column_span).contains(&column)
        })
        .ok_or("unknown table cell")?;
    cell.row_span = 1;
    cell.column_span = 1;
    cell.content_bbox = None;
    complete_grid(table);
    refresh_table_text(block);
    Ok(())
}

fn rotate_bbox(bbox: BBox) -> BBox {
    BBox::new(1.0 - bbox.y1, bbox.x0, 1.0 - bbox.y0, bbox.x1)
}

fn rotate_page(page: &mut PageSpec) {
    page.layout_edited = true;
    std::mem::swap(&mut page.width_pt, &mut page.height_pt);
    page.rotation_quarters = (page.rotation_quarters % 4 + 1) % 4;
    for block in &mut page.blocks {
        block.bbox = rotate_bbox(block.bbox);
        if block.image.is_some() {
            block.image_rotation_quarters = (block.image_rotation_quarters % 4 + 1) % 4;
        }
        for word in &mut block.ocr_words {
            word.bbox = rotate_bbox(word.bbox);
        }
        if let Some(table) = &mut block.table {
            let old_rows = table.rows.len() - 1;
            let new_columns = table.rows.iter().rev().map(|y| 1.0 - y).collect();
            table.rows = std::mem::replace(&mut table.columns, new_columns);
            for cell in &mut table.cells {
                let new_column = old_rows - cell.row - cell.row_span;
                cell.row = cell.column;
                cell.column = new_column;
                std::mem::swap(&mut cell.row_span, &mut cell.column_span);
                cell.content_bbox = cell.content_bbox.map(rotate_bbox);
                for word in &mut cell.ocr_words {
                    word.bbox = rotate_bbox(word.bbox);
                }
            }
            table.cells.sort_by_key(|cell| (cell.row, cell.column));
            refresh_table_text(block);
        }
    }
    if let Some(signature) = &mut page.signature {
        for point in signature.strokes.iter_mut().flatten() {
            (point.x, point.y) = (1.0 - point.y, point.x);
        }
    }
}

pub fn rotate_source_image(image: DynamicImage, quarter_turns: u8) -> DynamicImage {
    match quarter_turns % 4 {
        1 => image.rotate90(),
        2 => image.rotate180(),
        3 => image.rotate270(),
        _ => image,
    }
}

pub fn insert_figure(
    document: &mut DocumentSpec,
    page: usize,
    image: ImageRef,
    id: &str,
) -> Result<(), String> {
    let page = page_mut(document, page)?;
    if image.width == 0 || image.height == 0 || page.width_pt <= 0.0 || page.height_pt <= 0.0 {
        return Err("invalid figure dimensions".into());
    }
    let ratio = image.width as f32 / image.height as f32;
    let height = (0.30 * page.width_pt / ratio / page.height_pt).clamp(0.005, 0.35);
    let width = (height * page.height_pt * ratio / page.width_pt).clamp(0.005, 0.30);
    let mut block = Block::new(
        page.index,
        page.blocks.len(),
        BlockKind::Figure,
        "",
        BBox::new(0.15, 0.15, 0.15 + width, 0.15 + height),
    );
    block.id = id.to_string();
    block.image = Some(image);
    page.blocks.push(block);
    page.layout_edited = true;
    Ok(())
}

pub fn load_figure(block: &Block) -> Result<DynamicImage, image::ImageError> {
    let path = &block
        .image
        .as_ref()
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "missing figure reference")
        })?
        .path;
    image::open(path).map(|raster| rotate_source_image(raster, block.image_rotation_quarters))
}

pub fn figure_png(block: &Block) -> Result<Vec<u8>, image::ImageError> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    load_figure(block)?.write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

fn remember_source_indices(document: &mut DocumentSpec) {
    for (index, page) in document.pages.iter_mut().enumerate() {
        page.source_page_index.get_or_insert(index);
        page.layout_edited = true;
    }
}

/// Apply one structure operation, with a caller-generated unique ID for any new block.
pub fn apply_structure(
    document: &mut DocumentSpec,
    edit: StructureEdit,
    new_block_id: &str,
) -> Result<(), String> {
    match edit {
        StructureEdit::AddBlock {
            page,
            kind,
            text,
            bbox,
        } => {
            if !bounds_valid(bbox)
                || !valid_text(&text)
                || matches!(kind, BlockKind::Table | BlockKind::Figure)
            {
                return Err("invalid text block".into());
            }
            let page = page_mut(document, page)?;
            let mut block = Block::new(page.index, page.blocks.len(), kind, text, bbox);
            block.id = new_block_id.to_string();
            page.blocks.push(block);
            page.layout_edited = true;
        }
        StructureEdit::DeleteBlock { block_id } => {
            let page = document
                .pages
                .iter_mut()
                .find(|page| page.blocks.iter().any(|block| block.id == block_id))
                .ok_or("unknown block")?;
            page.blocks.retain(|block| block.id != block_id);
            page.layout_edited = true;
        }
        StructureEdit::SetBounds { block_id, bbox } => {
            set_bounds(block_mut(document, &block_id, true)?, bbox)?
        }
        StructureEdit::SetStyle { block_id, style } => {
            let block = block_mut(document, &block_id, false)?;
            if block.kind == BlockKind::Table
                || style.as_ref().is_some_and(|style| !style.is_valid())
            {
                return Err("invalid text style".into());
            }
            block.style = style;
        }
        StructureEdit::AddTable {
            page,
            rows,
            columns,
            bbox,
        } => {
            validate_table_dimensions(rows, columns)?;
            if !bounds_valid(bbox) {
                return Err("invalid table bounds".into());
            }
            let page = page_mut(document, page)?;
            let mut table = Table {
                rows: grid_edges(bbox.y0, bbox.y1, rows),
                columns: grid_edges(bbox.x0, bbox.x1, columns),
                cells: vec![],
                borderless: false,
            };
            complete_grid(&mut table);
            let mut block = Block::new(
                page.index,
                page.blocks.len(),
                BlockKind::Table,
                table.text(),
                bbox,
            );
            block.id = new_block_id.to_string();
            block.table = Some(table);
            page.blocks.push(block);
            page.layout_edited = true;
        }
        StructureEdit::ResizeTable {
            block_id,
            rows,
            columns,
        } => resize_table(block_mut(document, &block_id, true)?, rows, columns)?,
        StructureEdit::MergeCells {
            block_id,
            row,
            column,
            row_span,
            column_span,
        } => merge_cells(
            block_mut(document, &block_id, true)?,
            row,
            column,
            row_span,
            column_span,
        )?,
        StructureEdit::SplitCell {
            block_id,
            row,
            column,
        } => split_cell(block_mut(document, &block_id, true)?, row, column)?,
        StructureEdit::MovePage { from, to } => {
            if from >= document.pages.len() || to >= document.pages.len() {
                return Err("unknown page".into());
            }
            remember_source_indices(document);
            let page = document.pages.remove(from);
            document.pages.insert(to, page);
        }
        StructureEdit::DeletePage { page } => {
            if document.pages.len() <= 1 || page >= document.pages.len() {
                return Err("a document must contain at least one page".into());
            }
            remember_source_indices(document);
            document.pages.remove(page);
        }
        StructureEdit::RotatePage { page } => rotate_page(page_mut(document, page)?),
    }
    for (index, page) in document.pages.iter_mut().enumerate() {
        page.index = index;
    }
    document.meta.page_count = document.pages.len();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DocumentSpec {
        let mut document = DocumentSpec::new("Test", "en");
        document.pages.push(PageSpec::new(0, 100.0, 200.0));
        document.pages.push(PageSpec::new(1, 200.0, 100.0));
        document
    }

    #[test]
    fn edits_table_geometry_and_preserves_cell_text_and_id() {
        let mut document = sample();
        let bbox = BBox::new(0.1, 0.2, 0.9, 0.8);
        apply_structure(
            &mut document,
            StructureEdit::AddTable {
                page: 0,
                rows: 2,
                columns: 2,
                bbox,
            },
            "new-table",
        )
        .unwrap();
        let block = &mut document.pages[0].blocks[0];
        block.table.as_mut().unwrap().cells[0].text = "First".into();
        block.table.as_mut().unwrap().cells[1].text = "Second".into();
        apply_structure(
            &mut document,
            StructureEdit::MergeCells {
                block_id: "new-table".into(),
                row: 0,
                column: 0,
                row_span: 1,
                column_span: 2,
            },
            "unused",
        )
        .unwrap();
        let table = document.pages[0].blocks[0].table.as_ref().unwrap();
        assert_eq!(table.cells.len(), 3);
        assert_eq!(table.cells[0].text, "First\nSecond");
        assert!(apply_structure(
            &mut document,
            StructureEdit::MergeCells {
                block_id: "new-table".into(),
                row: 0,
                column: 1,
                row_span: 2,
                column_span: 1
            },
            "unused"
        )
        .is_err());
        apply_structure(
            &mut document,
            StructureEdit::SplitCell {
                block_id: "new-table".into(),
                row: 0,
                column: 1,
            },
            "unused",
        )
        .unwrap();
        apply_structure(
            &mut document,
            StructureEdit::ResizeTable {
                block_id: "new-table".into(),
                rows: 3,
                columns: 3,
            },
            "unused",
        )
        .unwrap();
        apply_structure(
            &mut document,
            StructureEdit::SetBounds {
                block_id: "new-table".into(),
                bbox: BBox::new(0.2, 0.3, 0.8, 0.9),
            },
            "unused",
        )
        .unwrap();
        let block = &document.pages[0].blocks[0];
        let table = block.table.as_ref().unwrap();
        assert_eq!(block.id, "new-table");
        assert_eq!(table.cells.len(), 9);
        assert_eq!(table.cells[0].text, "First\nSecond");
        assert!((table.rows[0] - 0.3).abs() < 0.0001);
        assert!((table.columns[3] - 0.8).abs() < 0.0001);
    }

    #[test]
    fn inserted_figure_and_safe_text_style_are_exported() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stamp.png");
        image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 180]))
            .save(&path)
            .unwrap();
        let mut document = sample();
        insert_figure(
            &mut document,
            0,
            ImageRef::new(path.to_string_lossy(), 16, 16),
            "figure",
        )
        .unwrap();
        apply_structure(
            &mut document,
            StructureEdit::AddBlock {
                page: 0,
                kind: BlockKind::Paragraph,
                text: "Styled".into(),
                bbox: BBox::new(0.1, 0.1, 0.8, 0.2),
            },
            "text",
        )
        .unwrap();
        apply_structure(
            &mut document,
            StructureEdit::SetStyle {
                block_id: "text".into(),
                style: Some(TextStyle {
                    font_family: Some(crate::model::FontFamily::Arial),
                    size_pt: Some(15.0),
                    color_rgb: Some("235789".into()),
                }),
            },
            "unused",
        )
        .unwrap();
        let docx = crate::write_docx(&document).unwrap();
        let docx = String::from_utf8_lossy(&docx);
        assert!(docx.contains("word/media/figure"));
        assert!(docx.contains("w:ascii=\"Arial\""));
        assert!(docx.contains("w:color w:val=\"235789\""));
        let epub = crate::write_epub(&document).unwrap();
        let epub = String::from_utf8_lossy(&epub);
        assert!(epub.contains("chapter-001-figure-1.png"));
        assert!(epub.contains("font-size:15pt"));
        assert!(epub.contains("color:#235789"));
    }

    #[test]
    fn reordering_deleting_and_rotating_preserve_source_page_identity() {
        let mut document = sample();
        let bbox = BBox::new(0.1, 0.2, 0.3, 0.4);
        apply_structure(
            &mut document,
            StructureEdit::AddBlock {
                page: 0,
                kind: BlockKind::Paragraph,
                text: "Text".into(),
                bbox,
            },
            "new-text",
        )
        .unwrap();
        apply_structure(
            &mut document,
            StructureEdit::MovePage { from: 0, to: 1 },
            "unused",
        )
        .unwrap();
        assert_eq!(document.pages[1].source_page_index, Some(0));
        assert_eq!(document.pages[1].index, 1);
        assert_eq!(document.pages[1].blocks[0].id, "new-text");
        apply_structure(
            &mut document,
            StructureEdit::RotatePage { page: 1 },
            "unused",
        )
        .unwrap();
        let page = &document.pages[1];
        assert_eq!((page.width_pt, page.height_pt), (200.0, 100.0));
        assert_eq!(page.rotation_quarters, 1);
        assert!((page.blocks[0].bbox.x0 - 0.6).abs() < 0.00001);
        assert!((page.blocks[0].bbox.y0 - 0.1).abs() < 0.00001);
        apply_structure(
            &mut document,
            StructureEdit::DeletePage { page: 0 },
            "unused",
        )
        .unwrap();
        assert_eq!(document.pages[0].source_page_index, Some(0));
        assert_eq!(document.meta.page_count, 1);
        assert!(apply_structure(
            &mut document,
            StructureEdit::DeletePage { page: 0 },
            "unused"
        )
        .is_err());
    }
}
