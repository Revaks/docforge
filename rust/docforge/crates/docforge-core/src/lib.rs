#![forbid(unsafe_code)]
//! DocForge: общая модель, PDF-ingest и базовые конвертеры документов.
pub mod docx;
pub mod epub;
pub mod extract;
pub mod ingest;
pub mod model;
pub use docx::{read_docx, write_docx, DocxError};
pub use epub::{write_epub, EpubError};
pub use extract::{document_from_page_texts, extract_pdf};
pub use ingest::{page_count, page_texts, render_page, IngestError, PageText, TextItem};
pub use model::{
    BBox, Block, BlockKind, DocumentSpec, ImageRef, Meta, PageSpec, Span, FORMAT_VERSION,
};
