//! Чтение текстового слоя и рендер PDF. Документ не переживает Pdfium.
use image::DynamicImage;
use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};
use thiserror::Error;
#[derive(Debug, Error)]
pub enum IngestError {
    #[error("файл не найден: {0}")]
    FileNotFound(PathBuf),
    #[error("PDFium недоступен: {0}")]
    Bind(#[from] pdfium_bundled::Error),
    #[error("не удалось открыть PDF «{path}»: {source}")]
    Open { path: PathBuf, source: PdfiumError },
    #[error("страница {index} вне диапазона (в документе {page_count} стр.)")]
    PageOutOfRange { index: usize, page_count: usize },
    #[error("не удалось извлечь текст на странице {index}: {source}")]
    Text { index: usize, source: PdfiumError },
    #[error("не удалось отрендерить страницу {index}: {source}")]
    Render { index: usize, source: PdfiumError },
}
#[derive(Debug, Clone, PartialEq)]
pub struct TextItem {
    /// Text in this PDFium text segment.
    pub text: String,
    /// Left edge in points, measured from the page's left edge.
    pub x0_pt: f32,
    /// Top edge in points, measured from the page's top edge.
    pub y0_pt: f32,
    /// Right edge in points, measured from the page's left edge.
    pub x1_pt: f32,
    /// Bottom edge in points, measured from the page's top edge.
    pub y1_pt: f32,
    /// Effective PDF font size, or the segment height if it is unavailable.
    pub font_size_pt: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageText {
    pub index: usize,
    pub width_pt: f32,
    pub height_pt: f32,
    pub text: String,
    /// PDFium text segments with measured bounds in points and top-left origin.
    pub items: Vec<TextItem>,
}
/// PDFium допускает только одну привязку на процесс. Ошибку первой загрузки не кешируем.
fn with_pdfium<T>(operation: impl FnOnce(&Pdfium) -> T) -> Result<T, IngestError> {
    static ENGINE: std::sync::Mutex<Option<Pdfium>> = std::sync::Mutex::new(None);
    let mut guard = ENGINE.lock().unwrap_or_else(|err| err.into_inner());
    let engine = match guard.as_ref() {
        Some(engine) => engine,
        None => guard.insert(match crate::tools::pdfium_library_path() {
            Some(path) => pdfium_bundled::bind_pdfium_from_path(&path)?,
            None => pdfium_bundled::bind_pdfium_silent()?,
        }),
    };
    Ok(operation(engine))
}
fn with_document<T>(
    path: &Path,
    operation: impl FnOnce(&PdfDocument<'_>) -> Result<T, IngestError>,
) -> Result<T, IngestError> {
    if matches!(path.try_exists(), Ok(false)) {
        return Err(IngestError::FileNotFound(path.into()));
    }
    with_pdfium(|pdfium| {
        let document =
            pdfium
                .load_pdf_from_file(path, None)
                .map_err(|source| IngestError::Open {
                    path: path.into(),
                    source,
                })?;
        operation(&document)
    })?
}
pub fn page_count(path: &Path) -> Result<usize, IngestError> {
    with_document(path, |doc| Ok(doc.pages().len() as usize))
}
pub fn page_texts(path: &Path) -> Result<Vec<PageText>, IngestError> {
    with_document(path, |doc| {
        let mut out = Vec::with_capacity(doc.pages().len() as usize);
        for index in 0..doc.pages().len() {
            let page = doc.pages().get(index).map_err(|source| IngestError::Text {
                index: index as usize,
                source,
            })?;
            let index = index as usize;
            let width_pt = page.width().value;
            let height_pt = page.height().value;
            let text = page
                .text()
                .map_err(|source| IngestError::Text { index, source })?;
            let full_text = text.all();
            let segments = text.segments();
            let mut items = Vec::with_capacity(segments.len());

            for segment in segments.iter() {
                let segment_text = segment.text();
                if segment_text.trim().is_empty() {
                    continue;
                }
                let bounds = segment.bounds();
                let font_size_pt = segment
                    .chars()
                    .ok()
                    .and_then(|chars| chars.first().ok())
                    .map(|character| character.scaled_font_size().value)
                    .filter(|size| size.is_finite() && *size > 0.0)
                    .unwrap_or(bounds.height().value);
                items.push(TextItem {
                    text: segment_text,
                    x0_pt: bounds.left().value.clamp(0.0, width_pt),
                    y0_pt: (height_pt - bounds.top().value).clamp(0.0, height_pt),
                    x1_pt: bounds.right().value.clamp(0.0, width_pt),
                    y1_pt: (height_pt - bounds.bottom().value).clamp(0.0, height_pt),
                    font_size_pt,
                });
            }

            out.push(PageText {
                index,
                width_pt,
                height_pt,
                text: full_text,
                items,
            });
        }
        Ok(out)
    })
}
pub fn render_page(
    path: &Path,
    index: usize,
    target_width_px: u16,
) -> Result<DynamicImage, IngestError> {
    with_document(path, |doc| {
        let page_count = doc.pages().len() as usize;
        if index >= page_count {
            return Err(IngestError::PageOutOfRange { index, page_count });
        }
        let error = |source| IngestError::Render { index, source };
        let page = doc.pages().get(index as i32).map_err(error)?;
        let config = PdfRenderConfig::new().set_target_width(target_width_px.into());
        let bitmap = page.render_with_config(&config).map_err(error)?;
        bitmap.as_image().map_err(error)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn synthetic_pdf(dir: &Path) -> PathBuf {
        with_pdfium(|engine| {
            let mut doc = engine.create_new_pdf().unwrap();
            let font = doc.fonts_mut().helvetica_bold();
            let mut page = doc
                .pages_mut()
                .create_page_at_start(PdfPagePaperSize::a4())
                .unwrap();
            let mut object =
                PdfPageTextObject::new(&doc, "Hello DocForge", font, PdfPoints::new(18.)).unwrap();
            object
                .translate(PdfPoints::new(40.), PdfPoints::new(40.))
                .unwrap();
            page.objects_mut().add_text_object(object).unwrap();
            drop(page);
            let path = dir.join("synthetic.pdf");
            doc.save_to_file(&path).unwrap();
            path
        })
        .unwrap()
    }
    #[test]
    fn creates_pdf_and_counts_pages() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(page_count(&synthetic_pdf(d.path())).unwrap(), 1);
    }
    #[test]
    fn extracts_text_and_dimensions() {
        let d = tempfile::tempdir().unwrap();
        let pages = page_texts(&synthetic_pdf(d.path())).unwrap();
        assert_eq!(pages.len(), 1);
        assert!(pages[0].text.contains("Hello DocForge"));
        assert!(pages[0].width_pt > 0. && pages[0].height_pt > 0.);
        assert!(!pages[0].items.is_empty());
        let item = &pages[0].items[0];
        assert!(item.x0_pt < item.x1_pt);
        assert!(item.y0_pt < item.y1_pt);
        assert!(item.font_size_pt > 0.0);
    }
    #[test]
    fn renders_page_to_image() {
        let d = tempfile::tempdir().unwrap();
        let im = render_page(&synthetic_pdf(d.path()), 0, 400).unwrap();
        assert_eq!(im.width(), 400);
        assert!(im.height() > 400);
    }
    #[test]
    fn render_page_out_of_range_errors() {
        let d = tempfile::tempdir().unwrap();
        assert!(matches!(
            render_page(&synthetic_pdf(d.path()), 5, 400),
            Err(IngestError::PageOutOfRange {
                index: 5,
                page_count: 1
            })
        ));
    }
    #[test]
    fn missing_file_errors() {
        let d = tempfile::tempdir().unwrap();
        assert!(matches!(
            page_count(&d.path().join("no.pdf")),
            Err(IngestError::FileNotFound(_))
        ));
    }

    #[test]
    fn extracts_text_pdf_and_writes_epub() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = synthetic_pdf(dir.path());
        let document = crate::extract::extract_pdf(&pdf, "en").unwrap();

        assert_eq!(document.page_count(), 1);
        assert!(document.pages[0]
            .blocks
            .iter()
            .any(|block| block.text.contains("Hello DocForge")));

        let epub = crate::epub::write_epub(&document).unwrap();
        assert!(epub.starts_with(b"PK\x03\x04"));
        assert!(epub
            .windows(b"Hello DocForge".len())
            .any(|window| window == &b"Hello DocForge"[..]));

        let docx = crate::docx::write_docx(&document).unwrap();
        assert!(docx.starts_with(b"PK\x03\x04"));
        let docx_path = dir.path().join("synthetic.docx");
        std::fs::write(&docx_path, docx).unwrap();
        let roundtrip = crate::docx::read_docx(&docx_path, "en").unwrap();
        assert_eq!(roundtrip.page_count(), 1);
        assert!(roundtrip.pages[0]
            .blocks
            .iter()
            .any(|block| block.text.contains("Hello DocForge")));
    }
}
