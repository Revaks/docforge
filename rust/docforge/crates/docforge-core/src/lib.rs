#![forbid(unsafe_code)]
//! DocForge: общая модель, PDF-ingest и базовые конвертеры документов.
mod borderless;
pub mod compare;
mod deskew;
pub mod digitize;
pub mod docx;
pub mod editor;
pub mod epub;
pub mod extract;
pub mod ingest;
pub mod model;
pub mod ocr;
pub mod perspective;
mod scan_layout;
pub mod searchable_pdf;
mod signature;
pub mod tools;
pub use compare::{
    compare_documents, compare_page_images, compare_pdf_pages, image_similarity, load_raster_page,
    paragraph_similarity, render_html_report, CompareError, ComparisonReport, DiffEntry, DiffOp,
    DiffResult, DiffSummary, PageComparison, PageCounts, PageSimilarity, COMPARE_PAGE_RENDER_WIDTH,
};
pub use digitize::{digitize_path, digitize_path_with_progress, DigitizeError, DEFAULT_DPI};
pub use docx::{read_docx, write_docx, DocxError};
pub use epub::{write_epub, EpubError};
pub use extract::{document_from_page_texts, extract_pdf};
pub use ingest::{page_count, page_texts, render_page, IngestError, PageText, TextItem};
pub use model::{
    BBox, Block, BlockKind, DocumentSpec, ImageRef, InkPoint, Meta, PageSpec, RecognizedWord,
    Signature, Span, Table, TableCell, FORMAT_VERSION,
};
pub use ocr::{
    group_ocr_words, map_tesseract_languages, parse_tesseract_tsv, OcrEngine, OcrError, OcrLine,
    OcrParagraph, OcrWord, TesseractCli,
};
pub use searchable_pdf::{
    find_cyrillic_font, write_searchable_pdf, write_searchable_pdf_with_font, SearchablePdfError,
};
