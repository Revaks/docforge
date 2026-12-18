//! Извлечение PDF: страницы, текст, растр (`pdfium-render` + `pdfium-bundled`).
//!
//! Модули не строят `DocumentSpec` (это задача этапа 2) — здесь только
//! низкоуровневый доступ к PDF: сколько страниц, какой там текст, какой растр.
//! Для генерации фикстур в тестах те же функции используются на PDF, созданных
//! pdfium в памяти/на диске.
use std::path::{Path, PathBuf};
use image::DynamicImage;
use pdfium_render::prelude::*;
use thiserror::Error;
/// Ошибки извлечения PDF.
#[derive(Debug, Error)]
pub enum IngestError {
    #[error("файл не найден: {0}")]
    FileNotFound(PathBuf),
    #[error("PDFium недоступен: {0}")]
    Bind(#[from] pdfium_bundled::Error),
    #[error("не удалось открыть PDF «{path}»: {source}")]
    Open {
        path: PathBuf,
        source: PdfiumError,
    },
    #[error("страница {index} вне диапазона (в документе {page_count} стр.)")]
    PageOutOfRange { index: usize, page_count: usize },
    #[error("не удалось извлечь текст на странице {index}: {source}")]
    Text { index: usize, source: PdfiumError },
    #[error("не удалось отрендерить страницу {index}: {source}")]
    Render { index: usize, source: PdfiumError },
}
/// Текст одной страницы + её физические размеры.
#[derive(Debug, Clone, PartialEq)]
pub struct PageText {
    pub index: usize,
    /// Ширина страницы в пунктах (pt).
    pub width_pt: f32,
    /// Высота страницы в пунктах (pt).
    pub height_pt: f32,
    /// Нефильтрованный текст извлечённого слоя (может быть пустым).
    pub text: String,
}
/// Связывание с локальной библиотекой pdfium (скачивается при первом запуске).
fn pdfium() -> Result<Pdfium, IngestError> {
    Ok(pdfium_bundled::bind_pdfium_silent()?)
}
/// Открывает PDF и выполняет операцию, пока экземпляр `Pdfium`
/// и загруженный документ находятся в области видимости.
///
/// Владение `Pdfium` живёт внутри функции, поэтому документу не нужно
/// искусственно продлевать время жизни до `'static`.
fn with_document<T>(
    path: &Path,
    operation: impl FnOnce(&PdfDocument<'_>) -> Result<T, IngestError>,
) -> Result<T, IngestError> {
    if !path.exists() {
        return Err(IngestError::FileNotFound(path.to_path_buf()));
    }

    let pdfium = pdfium()?;

    let document = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|source| IngestError::Open {
            path: path.to_path_buf(),
            source,
        })?;

    operation(&document)
}
/// Количество страниц в PDF.
pub fn page_count(path: &Path) -> Result<usize, IngestError> {
    with_document(path, |document| Ok(document.pages().len() as usize))
}
/// Текст и размеры всех страниц PDF.
pub fn page_texts(path: &Path) -> Result<Vec<PageText>, IngestError> {
    with_document(path, |document| {
        let mut out = Vec::with_capacity(document.pages().len() as usize);

        for (index, page) in document.pages().iter().enumerate() {
            let text = page
                .text()
                .map_err(|source| IngestError::Text { index, source })?;

            out.push(PageText {
                index,
                width_pt: page.width().value,
                height_pt: page.height().value,
                text: text.all(),
            });
        }

        Ok(out)
    })
}
/// Рендер страницы в растр.
/// Ширина задаётся в пикселях, высота рассчитывается автоматически.
pub fn render_page(
    path: &Path,
    index: usize,
    target_width_px: u16,
) -> Result<DynamicImage, IngestError> {
    with_document(path, |document| {
        let count = document.pages().len() as usize;

        if index >= count {
            return Err(IngestError::PageOutOfRange {
                index,
                page_count: count,
            });
        }

        let page = document
            .pages()
            .get(index as i32)
            .map_err(|source| IngestError::Render {
                index,
                source,
            })?;

        let config = PdfRenderConfig::new().set_target_width(target_width_px.into());

        let bitmap = page
            .render_with_config(&config)
            .map_err(|source| IngestError::Render {
                index,
                source,
            })?;

        let image = bitmap
            .as_image()
            .map_err(|source| IngestError::Render {
                index,
                source,
            })?;

        Ok(image)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let unique = format!(
                "docforge-test-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst)
            );
            let path = std::env::temp_dir().join(unique);
            std::fs::create_dir_all(&path).expect("create temp dir");
            let _ = tag; // тег нужен для читаемости при отладке
            Self(path)
        }
        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// Генерирует синтетический PDF с одним текстовым объектом «Hello DocForge».
    fn synthetic_pdf(dir: &Path) -> PathBuf {
        let pdfium = pdfium().expect("bind pdfium");
        let mut document = pdfium.create_new_pdf().expect("create new pdf");
        let mut page = document
            .pages_mut()
            .create_page_at_start(PdfPagePaperSize::a4())
            .expect("create page");
        let font = document.fonts_mut().helvetica_bold();
        let mut object = PdfPageTextObject::new(
            &document,
            "Hello DocForge",
            font,
            PdfPoints::new(18.0),
        )
        .expect("create text object");
        object
            .translate(PdfPoints::new(40.0), PdfPoints::new(40.0))
            .expect("translate text object");
        page.objects_mut()
            .add_text_object(object)
            .expect("add text object");
        let path = dir.join("synthetic.pdf");
        document.save_to_file(&path).expect("save pdf");
        path
    }
    #[test]
    fn creates_pdf_and_counts_pages() {
        let dir = TempDir::new("page-count");
        let path = synthetic_pdf(dir.0.as_path());
        assert_eq!(page_count(&path).expect("page_count"), 1);
    }
    #[test]
    fn extracts_text_and_dimensions() {
        let dir = TempDir::new("text");
        let path = synthetic_pdf(dir.0.as_path());
        let pages = page_texts(&path).expect("page_texts");
        assert_eq!(pages.len(), 1);
        assert!(pages[0].text.contains("Hello DocForge"), "got: {:?}", pages[0].text);
        assert!(pages[0].width_pt > 0.0);
        assert!(pages[0].height_pt > 0.0);
    }
    #[test]
    fn renders_page_to_image() {
        let dir = TempDir::new("render");
        let path = synthetic_pdf(dir.0.as_path());
        let image = render_page(&path, 0, 400).expect("render");
        assert!(image.width() >= 400);
        assert!(image.height() > 400);
    }
    #[test]
    fn render_page_out_of_range_errors() {
        let dir = TempDir::new("range");
        let path = synthetic_pdf(dir.0.as_path());
        let err = render_page(&path, 5, 400).expect_err("must fail");
        match err {
            IngestError::PageOutOfRange { index, page_count } => {
                assert_eq!(index, 5);
                assert_eq!(page_count, 1);
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
    #[test]
    fn missing_file_errors() {
        let dir = TempDir::new("missing");
        let path = dir.join("does-not-exist.pdf");
        let err = page_count(&path).expect_err("must fail");
        assert!(matches!(err, IngestError::FileNotFound(_)));
    }
}
