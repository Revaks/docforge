//! Модель документа. Координаты относительно страницы, начало слева сверху.
use serde::{Deserialize, Serialize};
pub const FORMAT_VERSION: u32 = 1;
fn default_format_version() -> u32 {
    FORMAT_VERSION
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}
impl BBox {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self {
            x0: x0.min(x1),
            y0: y0.min(y1),
            x1: x0.max(x1),
            y1: y0.max(y1),
        }
    }
    pub fn width(&self) -> f32 {
        (self.x1 - self.x0).max(0.)
    }
    pub fn height(&self) -> f32 {
        (self.y1 - self.y0).max(0.)
    }
    pub fn area(&self) -> f32 {
        self.width() * self.height()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockKind {
    Title,
    Heading,
    Paragraph,
    List,
    Quote,
    Table,
    Figure,
    Footnote,
    Caption,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub lang: Option<String>,
    pub note_ref: Option<String>,
}
impl Span {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bold: false,
            italic: false,
            lang: None,
            note_ref: None,
        }
    }
}
/// Original OCR evidence, independent of subsequent editing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecognizedWord {
    pub text: String,
    /// OCR engine confidence on a 0–100 scale.
    pub confidence: f32,
    pub bbox: BBox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    Arial,
    TimesNewRoman,
    Calibri,
    CourierNew,
    DejaVuSans,
}
impl FontFamily {
    pub fn name(self) -> &'static str {
        match self {
            Self::Arial => "Arial",
            Self::TimesNewRoman => "Times New Roman",
            Self::Calibri => "Calibri",
            Self::CourierNew => "Courier New",
            Self::DejaVuSans => "DejaVu Sans",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub font_family: Option<FontFamily>,
    pub size_pt: Option<f32>,
    /// Six RGB hexadecimal digits without a leading hash.
    pub color_rgb: Option<String>,
}
impl TextStyle {
    pub fn is_valid(&self) -> bool {
        self.size_pt
            .is_none_or(|size| (4.0..=144.0).contains(&size))
            && self.color_rgb.as_ref().is_none_or(|color| {
                color.len() == 6 && color.bytes().all(|b| b.is_ascii_hexdigit())
            })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: String,
    pub kind: BlockKind,
    pub text: String,
    pub spans: Vec<Span>,
    pub bbox: BBox,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<Table>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ocr_words: Vec<RecognizedWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<TextStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageRef>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub image_rotation_quarters: u8,
}

/// Grid edges are normalized page coordinates. Each cell covers a rectangular
/// range of grid slots, including merged cells and empty cells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub columns: Vec<f32>,
    pub rows: Vec<f32>,
    pub cells: Vec<TableCell>,
    /// A table inferred from text alignment without visible ruling.
    #[serde(default)]
    pub borderless: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableCell {
    pub row: usize,
    pub column: usize,
    pub row_span: usize,
    pub column_span: usize,
    pub text: String,
    /// Original text bounds within an inferred borderless cell. Kept when the
    /// cell is edited so exports preserve its position in the whitespace grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_bbox: Option<BBox>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ocr_words: Vec<RecognizedWord>,
}
impl Table {
    pub fn cell_bbox(&self, cell: &TableCell) -> BBox {
        BBox::new(
            self.columns[cell.column],
            self.rows[cell.row],
            self.columns[cell.column + cell.column_span],
            self.rows[cell.row + cell.row_span],
        )
    }
    pub fn text(&self) -> String {
        let mut rows = vec![vec![String::new(); self.columns.len() - 1]; self.rows.len() - 1];
        for cell in &self.cells {
            rows[cell.row][cell.column] = cell.text.replace(['\n', '\r', '\t'], " ");
        }
        rows.iter()
            .map(|row| row.join("\t"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Freehand ink on one page. Points use normalized page coordinates so zoom
/// and display resolution do not affect the saved drawing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InkPoint {
    pub x: f32,
    pub y: f32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    pub strokes: Vec<Vec<InkPoint>>,
}
impl Signature {
    pub fn is_valid(&self) -> bool {
        !self.strokes.is_empty()
            && self.strokes.len() <= 200
            && self.strokes.iter().map(Vec::len).sum::<usize>() <= 20_000
            && self.strokes.iter().all(|stroke| {
                !stroke.is_empty()
                    && stroke
                        .iter()
                        .all(|p| (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y))
            })
    }
}
impl Block {
    pub fn stable_id(page_index: usize, ordinal: usize) -> String {
        format!("p{page_index}-b{ordinal:03}")
    }
    pub fn new(
        page_index: usize,
        ordinal: usize,
        kind: BlockKind,
        text: impl Into<String>,
        bbox: BBox,
    ) -> Self {
        let text = text.into();
        Self {
            id: Self::stable_id(page_index, ordinal),
            kind,
            spans: vec![Span::plain(text.clone())],
            text,
            bbox,
            table: None,
            ocr_words: vec![],
            style: None,
            image: None,
            image_rotation_quarters: 0,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageRef {
    pub path: String,
    pub width: u32,
    pub height: u32,
}
impl ImageRef {
    pub fn new(path: impl Into<String>, width: u32, height: u32) -> Self {
        let p = path.into().replace('\\', "/");
        Self {
            path: p.strip_prefix("./").unwrap_or(&p).to_string(),
            width,
            height,
        }
    }
}
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub source_path: Option<String>,
    pub created_at: Option<String>,
    pub page_count: usize,
}
impl Meta {
    pub fn new(source_path: impl Into<String>, page_count: usize) -> Self {
        Self {
            source_path: Some(source_path.into()),
            created_at: None,
            page_count,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageSpec {
    pub index: usize,
    pub width_pt: f32,
    pub height_pt: f32,
    pub blocks: Vec<Block>,
    pub image: Option<ImageRef>,
    /// Index in the source PDF, even after editing page order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_page_index: Option<usize>,
    /// Number of clockwise quarter-turns applied by the editor.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation_quarters: u8,
    /// The editor has explicitly changed page geometry or block placement.
    #[serde(default, skip_serializing_if = "is_false")]
    pub layout_edited: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub perspective_corrected: bool,
    /// Clockwise rotation applied to align a scanned page, in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deskew_angle_deg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
}
fn is_zero(number: &u8) -> bool {
    *number == 0
}
fn is_false(value: &bool) -> bool {
    !*value
}

impl PageSpec {
    pub fn new(index: usize, width_pt: f32, height_pt: f32) -> Self {
        Self {
            index,
            width_pt,
            height_pt,
            blocks: vec![],
            image: None,
            source_page_index: None,
            rotation_quarters: 0,
            layout_edited: false,
            perspective_corrected: false,
            deskew_angle_deg: None,
            signature: None,
        }
    }
}
/// Единое промежуточное представление документа, JSON версии 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentSpec {
    #[serde(default = "default_format_version")]
    pub version: u32,
    pub title: String,
    pub author: String,
    pub language: String,
    pub pages: Vec<PageSpec>,
    pub meta: Meta,
}
impl DocumentSpec {
    pub fn new(title: impl Into<String>, language: impl Into<String>) -> Self {
        Self {
            version: FORMAT_VERSION,
            title: title.into(),
            language: language.into(),
            author: String::new(),
            pages: vec![],
            meta: Meta::default(),
        }
    }
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
    pub fn block_count(&self) -> usize {
        self.pages.iter().map(|p| p.blocks.len()).sum()
    }
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> DocumentSpec {
        let mut doc = DocumentSpec::new("Тестовый документ", "ru");
        doc.author = "DocForge".into();
        let mut page = PageSpec::new(0, 595., 842.);
        for (n, kind, text) in [
            (0, BlockKind::Title, "Заголовок"),
            (1, BlockKind::Paragraph, "Первый абзац"),
        ] {
            page.blocks
                .push(Block::new(0, n, kind, text, BBox::new(0.1, 0.1, 0.9, 0.3)));
        }
        page.image = Some(ImageRef::new("img/page0.png", 1240, 1754));
        doc.pages.push(page);
        doc.meta = Meta::new("test.pdf", 1);
        doc
    }
    #[test]
    fn stable_id_is_positional_and_stable() {
        assert_eq!(Block::stable_id(3, 7), "p3-b007");
        assert_ne!(Block::stable_id(0, 1), Block::stable_id(1, 0));
    }
    #[test]
    fn new_block_gets_stable_id_and_span() {
        let b = &sample().pages[0].blocks[0];
        assert_eq!(b.id, "p0-b000");
        assert_eq!(b.spans, vec![Span::plain("Заголовок")]);
    }
    #[test]
    fn bbox_normalizes_order_and_reports_geometry() {
        let b = BBox::new(0.9, 0.5, 0.1, 0.2);
        assert!((b.area() - 0.24).abs() < 1e-6);
        assert_eq!((b.x0, b.y0), (0.1, 0.2));
    }
    #[test]
    fn image_ref_normalizes_posix_path() {
        assert_eq!(
            ImageRef::new(".\\images\\page.png", 1, 1).path,
            "images/page.png"
        );
    }
    #[test]
    fn previous_table_and_page_json_remain_readable() {
        let table: Table = serde_json::from_value(serde_json::json!({
            "columns":[0.1,0.9], "rows":[0.2,0.8],
            "cells":[{"row":0,"column":0,"row_span":1,"column_span":1,"text":"Old"}]
        }))
        .unwrap();
        assert!(!table.borderless);
        assert!(table.cells[0].content_bbox.is_none());
        let page: PageSpec = serde_json::from_value(serde_json::json!({
            "index":0,"width_pt":595,"height_pt":842,"blocks":[],"image":null
        }))
        .unwrap();
        assert!(page.deskew_angle_deg.is_none());
    }

    #[test]
    fn json_roundtrip_is_stable() {
        let d = sample();
        let json = d.to_json().unwrap();
        let p = DocumentSpec::from_json(&json).unwrap();
        assert_eq!(p, d);
        assert_eq!(p.to_json().unwrap(), json);
    }
    #[test]
    fn document_reports_block_and_page_counts() {
        assert_eq!((sample().page_count(), sample().block_count()), (1, 2));
    }
    #[test]
    fn from_json_rejects_garbage() {
        assert!(DocumentSpec::from_json("{{ bad").is_err());
        assert!(DocumentSpec::from_json("\"string\"").is_err());
    }
}
