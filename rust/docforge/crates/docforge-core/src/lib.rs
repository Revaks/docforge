#![forbid(unsafe_code)]
//! DocForge: общая модель и низкоуровневый доступ к PDF.
pub mod ingest;
pub mod model;
pub use ingest::{page_count, page_texts, render_page, IngestError, PageText};
pub use model::{
    BBox, Block, BlockKind, DocumentSpec, ImageRef, Meta, PageSpec, Span, FORMAT_VERSION,
};
