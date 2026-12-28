//! Rasterize supported inputs, run OCR, and build an image-backed `DocumentSpec`.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;

use image::{DynamicImage, ImageFormat};
use thiserror::Error;

use crate::borderless::infer_tables;
use crate::deskew::deskew;
use crate::ingest::{page_texts, render_page, IngestError};
use crate::model::{BBox, Block, DocumentSpec, ImageRef, Meta, PageSpec};
use crate::ocr::{map_tesseract_languages, OcrEngine, OcrError};
use crate::scan_layout::{build_blocks, ScanLayout};

pub const DEFAULT_DPI: u16 = 200;
const MAX_DPI: u16 = 1200;

/// Input, rendering, or OCR errors from a digitization run.
#[derive(Debug, Error)]
pub enum DigitizeError {
    #[error("input does not exist: {0}")]
    InputNotFound(PathBuf),
    #[error("invalid digitize input: {0}")]
    InvalidInput(String),
    #[error("unsupported input format: {0}")]
    UnsupportedFormat(PathBuf),
    #[error("DPI must be in the range 1..=1200, got {0}")]
    InvalidDpi(u16),
    #[error("could not read input «{path}»: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("could not decode raster «{path}»: {source}")]
    Image {
        path: PathBuf,
        source: image::ImageError,
    },
    #[error(transparent)]
    Ingest(#[from] IngestError),
    #[error(transparent)]
    Ocr(#[from] OcrError),
    #[error("OCR was cancelled")]
    Cancelled,
}

/// Rasterize an input file or a directory of images, run OCR and return a document.
///
/// For a directory, supported image files are processed in lexicographic filename
/// order. Generated page rasters are stored in a newly-created sibling assets
/// directory and referenced by absolute paths in `PageSpec::image`; existing files
/// and source images are never truncated or replaced.
pub fn digitize_path(
    input: &Path,
    output: &Path,
    language: &str,
    dpi: u16,
    engine: &dyn OcrEngine,
) -> Result<DocumentSpec, DigitizeError> {
    digitize_path_with_progress(input, output, language, dpi, engine, |_, _| {}, || false)
}

/// Digitize an input with a page-progress callback and cooperative cancellation.
///
/// `on_progress(done, total)` is called after each OCR page (and once with `0`
/// before OCR starts). `cancelled` is polled between pages and passed to the
/// engine for cooperative cancellation of an active OCR process. PDF pages are
/// rasterized sequentially (PDFium is process-global), then OCR runs with a
/// small bounded worker pool so multi-page scans finish faster.
pub fn digitize_path_with_progress<F, C>(
    input: &Path,
    output: &Path,
    language: &str,
    dpi: u16,
    engine: &dyn OcrEngine,
    mut on_progress: F,
    cancelled: C,
) -> Result<DocumentSpec, DigitizeError>
where
    F: FnMut(usize, usize) + Send,
    C: Fn() -> bool + Sync,
{
    if !(1..=MAX_DPI).contains(&dpi) {
        return Err(DigitizeError::InvalidDpi(dpi));
    }
    map_tesseract_languages(language)?;

    let metadata = match fs::metadata(input) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(DigitizeError::InputNotFound(input.to_path_buf()));
        }
        Err(source) => {
            return Err(DigitizeError::Io {
                path: input.to_path_buf(),
                source,
            });
        }
    };
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(DigitizeError::InvalidInput(format!(
            "expected a regular file or directory: {}",
            input.display()
        )));
    }
    if output.is_dir() {
        return Err(DigitizeError::InvalidInput(format!(
            "output path is a directory: {}",
            output.display()
        )));
    }
    ensure_output_is_safe(input, output, metadata.is_dir())?;

    let pages = collect_input_pages(input, metadata.is_dir())?;
    if pages.is_empty() {
        return Err(DigitizeError::InvalidInput(format!(
            "no supported image files found in {}",
            input.display()
        )));
    }

    let mut assets = AssetsDirectory::create(output)?;
    let page_count = pages.len();
    let title = input
        .file_stem()
        .or_else(|| input.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Digitized document".into());

    on_progress(0, page_count);
    let mut rendered = Vec::with_capacity(page_count);
    for (index, source) in pages.into_iter().enumerate() {
        if cancelled() {
            return Err(DigitizeError::Cancelled);
        }
        let image = match source {
            InputPage::Raster(path) => {
                image::open(&path).map_err(|source| DigitizeError::Image { path, source })?
            }
            InputPage::Pdf {
                path,
                index: page_index,
                width_pt,
            } => {
                let target_width = (width_pt * f32::from(dpi) / 72.0).round().max(1.0);
                if !target_width.is_finite() || target_width > f32::from(u16::MAX) {
                    return Err(DigitizeError::InvalidInput(format!(
                        "page {} would exceed PDFium's maximum render width at {dpi} DPI",
                        page_index + 1
                    )));
                }
                render_page(&path, page_index, target_width as u16)?
            }
        };
        let (image, deskew_angle_deg) =
            deskew(image, &cancelled).ok_or(DigitizeError::Cancelled)?;
        let image_width = image.width();
        let image_height = image.height();
        if image_width == 0 || image_height == 0 {
            return Err(DigitizeError::InvalidInput(format!(
                "page {} has empty image dimensions",
                index + 1
            )));
        }

        let raster_path = assets.path().join(format!("page-{:04}.png", index + 1));
        save_png_exclusive(&image, &raster_path)?;
        let raster_path =
            normalized_absolute_path(&raster_path).map_err(|source| DigitizeError::Io {
                path: raster_path.clone(),
                source,
            })?;
        rendered.push(RenderedPage {
            index,
            image_width,
            image_height,
            raster_path,
            deskew_angle_deg,
        });
    }

    let recognized =
        recognize_rendered_pages(&rendered, language, engine, on_progress, &cancelled)?;
    let mut document = DocumentSpec::new(title, language);
    let scale = 72.0 / f32::from(dpi);
    for (page, paragraphs) in rendered.into_iter().zip(recognized) {
        let mut spec_page = PageSpec::new(
            page.index,
            page.image_width as f32 * scale,
            page.image_height as f32 * scale,
        );
        spec_page.image = Some(ImageRef::new(
            page.raster_path.to_string_lossy().into_owned(),
            page.image_width,
            page.image_height,
        ));
        spec_page.blocks = paragraphs;
        spec_page.deskew_angle_deg = page.deskew_angle_deg;
        document.pages.push(spec_page);
    }

    document.meta = Meta::new(input.to_string_lossy().into_owned(), page_count);
    assets.keep();
    Ok(document)
}

struct RenderedPage {
    index: usize,
    image_width: u32,
    image_height: u32,
    raster_path: PathBuf,
    deskew_angle_deg: Option<f32>,
}

fn map_ocr_error(error: OcrError) -> DigitizeError {
    match error {
        OcrError::Cancelled => DigitizeError::Cancelled,
        other => DigitizeError::Ocr(other),
    }
}

fn recognize_layout(
    page: &RenderedPage,
    language: &str,
    engine: &dyn OcrEngine,
) -> Result<Vec<Block>, DigitizeError> {
    let paragraphs = engine
        .recognize(
            &page.raster_path,
            page.image_width,
            page.image_height,
            language,
        )
        .map_err(map_ocr_error)?;
    let image = image::open(&page.raster_path).map_err(|source| DigitizeError::Image {
        path: page.raster_path.clone(),
        source,
    })?;
    let layout = ScanLayout::detect(&image);
    let borderless = infer_tables(&paragraphs, &layout.tables);
    let sparse = if layout.tables.is_empty() && borderless.is_empty() {
        vec![]
    } else {
        let result = if layout.tables.is_empty() {
            engine.recognize_sparse(
                &page.raster_path,
                page.image_width,
                page.image_height,
                language,
            )
        } else {
            let path = page.raster_path.with_extension("ocr.png");
            save_png_exclusive(
                &DynamicImage::ImageLuma8(layout.without_rules(&image)),
                &path,
            )?;
            let result =
                engine.recognize_sparse(&path, page.image_width, page.image_height, language);
            let _ = fs::remove_file(path);
            result
        };
        match result {
            Ok(paragraphs) => paragraphs,
            Err(OcrError::Cancelled) => return Err(DigitizeError::Cancelled),
            // Keep the original result if the optional second pass fails.
            Err(_) => vec![],
        }
    };
    let mut tables = layout.tables;
    tables.extend(borderless);
    Ok(build_blocks(page.index, paragraphs, tables, &sparse))
}

/// Re-run OCR on an existing, correctly oriented source raster. The returned
/// rectangles and word evidence are expressed in the full page's coordinates.
pub fn recognize_region(
    image: DynamicImage,
    region: BBox,
    page_index: usize,
    language: &str,
    engine: &dyn OcrEngine,
    scratch: &Path,
    enhance: bool,
) -> Result<Vec<Block>, DigitizeError> {
    if ![region.x0, region.x1, region.y0, region.y1]
        .into_iter()
        .all(|coordinate| (0.0..=1.0).contains(&coordinate))
        || region.width() <= 0.0
        || region.height() <= 0.0
        || image.width() == 0
        || image.height() == 0
    {
        return Err(DigitizeError::InvalidInput(
            "OCR region must be a non-empty rectangle inside the page".into(),
        ));
    }
    let width = image.width();
    let height = image.height();
    let left = (region.x0 * width as f32).floor() as u32;
    let top = (region.y0 * height as f32).floor() as u32;
    let right = (region.x1 * width as f32).ceil().min(width as f32) as u32;
    let bottom = (region.y1 * height as f32).ceil().min(height as f32) as u32;
    if left >= right || top >= bottom {
        return Err(DigitizeError::InvalidInput(
            "OCR region has no pixels".into(),
        ));
    }
    let mut crop = image.crop_imm(left, top, right - left, bottom - top);
    if enhance {
        crop = crop
            .grayscale()
            .blur(0.35)
            .adjust_contrast(35.0)
            .unsharpen(1.0, 3);
    }
    save_png_exclusive(&crop, scratch)?;
    let rendered = RenderedPage {
        index: page_index,
        image_width: crop.width(),
        image_height: crop.height(),
        raster_path: scratch.to_path_buf(),
        deskew_angle_deg: None,
    };
    let mut blocks = recognize_layout(&rendered, language, engine)?;
    if blocks.iter().all(|block| block.text.trim().is_empty()) {
        let sparse = engine
            .recognize_sparse(scratch, crop.width(), crop.height(), language)
            .map_err(map_ocr_error)?;
        blocks = build_blocks(page_index, sparse, vec![], &[]);
    }
    let x = |v| (left as f32 + v * (right - left) as f32) / width as f32;
    let y = |v| (top as f32 + v * (bottom - top) as f32) / height as f32;
    let transform = |bbox: BBox| BBox::new(x(bbox.x0), y(bbox.y0), x(bbox.x1), y(bbox.y1));
    for block in &mut blocks {
        block.bbox = transform(block.bbox);
        for word in &mut block.ocr_words {
            word.bbox = transform(word.bbox);
        }
        if let Some(table) = &mut block.table {
            for edge in &mut table.columns {
                *edge = x(*edge);
            }
            for edge in &mut table.rows {
                *edge = y(*edge);
            }
            for cell in &mut table.cells {
                cell.content_bbox = cell.content_bbox.map(transform);
                for word in &mut cell.ocr_words {
                    word.bbox = transform(word.bbox);
                }
            }
        }
    }
    Ok(blocks)
}

fn recognize_rendered_pages<F, C>(
    rendered: &[RenderedPage],
    language: &str,
    engine: &dyn OcrEngine,
    mut on_progress: F,
    cancelled: &C,
) -> Result<Vec<Vec<Block>>, DigitizeError>
where
    F: FnMut(usize, usize) + Send,
    C: Fn() -> bool + Sync,
{
    let total = rendered.len();
    let workers = if total < 3 {
        1
    } else {
        thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .clamp(1, 6)
            .min(total)
    };
    if workers <= 1 {
        let mut recognized = Vec::with_capacity(total);
        for (index, page) in rendered.iter().enumerate() {
            if cancelled() {
                return Err(DigitizeError::Cancelled);
            }
            let paragraphs = recognize_layout(page, language, engine)?;
            recognized.push(paragraphs);
            on_progress(index + 1, total);
        }
        return Ok(recognized);
    }

    let progress = Mutex::new(on_progress);
    let results = (0..total)
        .map(|_| Mutex::new(None))
        .collect::<Vec<Mutex<Option<Result<Vec<Block>, DigitizeError>>>>>();
    let next = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if stop.load(Ordering::Acquire) || cancelled() {
                    stop.store(true, Ordering::Release);
                    break;
                }
                let index = next.fetch_add(1, Ordering::AcqRel);
                if index >= total {
                    break;
                }
                let page = &rendered[index];
                let result = recognize_layout(page, language, engine);
                let failed = result.is_err();
                if let Ok(mut slot) = results[index].lock() {
                    *slot = Some(result);
                }
                if failed {
                    stop.store(true, Ordering::Release);
                }
                let done = completed.fetch_add(1, Ordering::AcqRel) + 1;
                if let Ok(mut callback) = progress.lock() {
                    (*callback)(done, total);
                }
            });
        }
    });

    let mut recognized = Vec::with_capacity(total);
    let mut first_error: Option<DigitizeError> = None;
    for slot in results {
        match slot.into_inner().unwrap_or(None) {
            Some(Ok(paragraphs)) => recognized.push(paragraphs),
            Some(Err(error)) => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
            None => {
                if first_error.is_none() {
                    first_error = Some(if cancelled() {
                        DigitizeError::Cancelled
                    } else {
                        DigitizeError::InvalidInput(
                            "OCR worker stopped before processing all pages".into(),
                        )
                    });
                }
            }
        }
    }
    if let Some(error) = first_error {
        return Err(error);
    }
    Ok(recognized)
}

#[derive(Debug)]
enum InputPage {
    Raster(PathBuf),
    Pdf {
        path: PathBuf,
        index: usize,
        width_pt: f32,
    },
}

fn collect_input_pages(input: &Path, is_directory: bool) -> Result<Vec<InputPage>, DigitizeError> {
    if is_directory {
        let entries = fs::read_dir(input).map_err(|source| DigitizeError::Io {
            path: input.to_path_buf(),
            source,
        })?;
        let mut images = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| DigitizeError::Io {
                path: input.to_path_buf(),
                source,
            })?;
            let file_type = entry.file_type().map_err(|source| DigitizeError::Io {
                path: entry.path(),
                source,
            })?;
            let path = entry.path();
            if file_type.is_file() && is_supported_image(&path) {
                images.push(path);
            }
        }
        images.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
        return Ok(images.into_iter().map(InputPage::Raster).collect());
    }

    if has_extension(input, "pdf") {
        let page_texts = page_texts(input)?;
        if page_texts.is_empty() {
            return Err(DigitizeError::InvalidInput(format!(
                "PDF contains no pages: {}",
                input.display()
            )));
        }
        return Ok(page_texts
            .into_iter()
            .map(|page| InputPage::Pdf {
                path: input.to_path_buf(),
                index: page.index,
                width_pt: page.width_pt,
            })
            .collect());
    }
    if is_supported_image(input) {
        return Ok(vec![InputPage::Raster(input.to_path_buf())]);
    }
    Err(DigitizeError::UnsupportedFormat(input.to_path_buf()))
}

fn is_supported_image(path: &Path) -> bool {
    ["png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp"]
        .iter()
        .any(|extension| has_extension(path, extension))
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

fn ensure_output_is_safe(
    input: &Path,
    output: &Path,
    input_is_directory: bool,
) -> Result<(), DigitizeError> {
    let input_path = normalized_absolute_path(input).map_err(|source| DigitizeError::Io {
        path: input.to_path_buf(),
        source,
    })?;
    let output_path = normalized_absolute_path(output).map_err(|source| DigitizeError::Io {
        path: output.to_path_buf(),
        source,
    })?;
    let input_canonical = fs::canonicalize(input).ok();
    let output_canonical = if output.exists() {
        fs::canonicalize(output).ok()
    } else {
        None
    };
    let same_path = output_path == input_path
        || matches!((&input_canonical, &output_canonical), (Some(input), Some(output)) if input == output);
    let output_is_inside_input = input_is_directory
        && (output_path.starts_with(&input_path)
            || matches!((&input_canonical, &output_canonical), (Some(input), Some(output)) if output.starts_with(input)));

    if same_path || output_is_inside_input {
        return Err(DigitizeError::InvalidInput(format!(
            "output must not overwrite the input or be placed inside the input directory: {}",
            output.display()
        )));
    }
    Ok(())
}

fn normalized_absolute_path(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    Ok(normalized)
}

struct AssetsDirectory {
    path: PathBuf,
    keep: bool,
}

impl AssetsDirectory {
    fn create(output: &Path) -> Result<Self, DigitizeError> {
        let parent = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|source| DigitizeError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
        let stem = output
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "digitized".into());

        for suffix in 0..1000 {
            let directory_name = if suffix == 0 {
                format!("{stem}.assets")
            } else {
                format!("{stem}.assets-{suffix}")
            };
            let candidate = parent.join(directory_name);
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    let path = normalized_absolute_path(&candidate).map_err(|source| {
                        DigitizeError::Io {
                            path: candidate.clone(),
                            source,
                        }
                    })?;
                    return Ok(Self { path, keep: false });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(source) => {
                    return Err(DigitizeError::Io {
                        path: candidate,
                        source,
                    });
                }
            }
        }
        Err(DigitizeError::Io {
            path: parent.to_path_buf(),
            source: io::Error::new(
                io::ErrorKind::AlreadyExists,
                "could not allocate a unique raster-assets directory",
            ),
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn keep(&mut self) {
        self.keep = true;
    }
}

impl Drop for AssetsDirectory {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn save_png_exclusive(image: &DynamicImage, path: &Path) -> Result<(), DigitizeError> {
    let mut cursor = Cursor::new(Vec::new());
    image
        .write_to(&mut cursor, ImageFormat::Png)
        .map_err(|source| DigitizeError::Image {
            path: path.to_path_buf(),
            source,
        })?;
    let mut file: File = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|source| DigitizeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    file.write_all(cursor.get_ref())
        .map_err(|source| DigitizeError::Io {
            path: path.to_path_buf(),
            source,
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::model::BBox;
    use crate::ocr::{OcrLine, OcrParagraph};

    #[derive(Default)]
    struct FakeOcr {
        dimensions: Mutex<Vec<(u32, u32)>>,
    }

    impl OcrEngine for FakeOcr {
        fn recognize(
            &self,
            _image_path: &Path,
            image_width: u32,
            image_height: u32,
            _language: &str,
        ) -> Result<Vec<OcrParagraph>, OcrError> {
            self.dimensions
                .lock()
                .unwrap()
                .push((image_width, image_height));
            Ok(vec![OcrParagraph {
                page_num: 1,
                block_num: 1,
                paragraph_num: 1,
                text: "recognized text".into(),
                bbox: BBox::new(0.1, 0.2, 0.8, 0.4),
                lines: vec![OcrLine {
                    page_num: 1,
                    block_num: 1,
                    paragraph_num: 1,
                    line_num: 1,
                    text: "recognized text".into(),
                    bbox: BBox::new(0.1, 0.2, 0.8, 0.4),
                    words: Vec::new(),
                }],
            }])
        }
    }

    #[test]
    fn region_recognition_maps_back_to_full_page_geometry() {
        let temp = tempfile::tempdir().unwrap();
        let image =
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(1000, 800, image::Rgb([255; 3])));
        let engine = FakeOcr::default();
        let blocks = recognize_region(
            image,
            BBox::new(0.25, 0.25, 0.75, 0.75),
            0,
            "en",
            &engine,
            &temp.path().join("crop.png"),
            true,
        )
        .unwrap();
        assert_eq!(blocks[0].text, "recognized text");
        assert!((blocks[0].bbox.x0 - 0.3).abs() < 0.0001);
        assert!((blocks[0].bbox.y0 - 0.35).abs() < 0.0001);
        assert!((blocks[0].bbox.x1 - 0.65).abs() < 0.0001);
        assert_eq!(engine.dimensions.lock().unwrap()[0], (500, 400));
    }

    fn write_test_png(path: &Path, width: u32, height: u32, color: [u8; 3]) {
        let image = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            width,
            height,
            image::Rgb(color),
        ));
        image.save_with_format(path, ImageFormat::Png).unwrap();
    }

    #[test]
    fn directory_images_are_sorted_and_saved_without_overwriting_sources() {
        let temporary = tempfile::tempdir().unwrap();
        let input = temporary.path().join("scans");
        fs::create_dir(&input).unwrap();
        let first = input.join("a.PNG");
        let second = input.join("b.png");
        write_test_png(&second, 3, 2, [0, 0, 0]);
        write_test_png(&first, 2, 2, [255, 255, 255]);
        fs::write(input.join("notes.txt"), b"not an image").unwrap();
        let first_bytes = fs::read(&first).unwrap();
        let second_bytes = fs::read(&second).unwrap();
        let output = temporary.path().join("result.docx");
        let engine = FakeOcr::default();

        let document = digitize_path(&input, &output, "en", 200, &engine).unwrap();
        assert_eq!(document.pages.len(), 2);
        assert_eq!(document.pages[0].index, 0);
        assert_eq!(document.pages[1].index, 1);
        assert!(document.pages.iter().all(|page| {
            page.blocks[0].text == "recognized text"
                && page
                    .image
                    .as_ref()
                    .is_some_and(|image| Path::new(&image.path).is_file())
        }));
        assert_eq!(*engine.dimensions.lock().unwrap(), vec![(2, 2), (3, 2)]);
        assert_eq!(fs::read(first).unwrap(), first_bytes);
        assert_eq!(fs::read(second).unwrap(), second_bytes);
        assert_eq!(document.meta.page_count, 2);
    }

    #[test]
    fn single_raster_input_produces_one_page_and_a_separate_asset() {
        let temporary = tempfile::tempdir().unwrap();
        let input = temporary.path().join("single.png");
        let output = temporary.path().join("single.docx");
        write_test_png(&input, 4, 2, [12, 34, 56]);
        let engine = FakeOcr::default();

        let document = digitize_path(&input, &output, "en", DEFAULT_DPI, &engine).unwrap();

        assert_eq!(document.page_count(), 1);
        assert_eq!(document.pages[0].blocks[0].text, "recognized text");
        assert!(document.pages[0]
            .image
            .as_ref()
            .is_some_and(|image| Path::new(&image.path).is_file()));
        assert_eq!(*engine.dimensions.lock().unwrap(), vec![(4, 2)]);
        assert!(input.is_file());
    }

    #[test]
    fn asset_directory_names_are_unique_and_existing_files_are_preserved() {
        let temporary = tempfile::tempdir().unwrap();
        let output = temporary.path().join("scan.pdf");
        let existing = temporary.path().join("scan.assets");
        fs::create_dir(&existing).unwrap();
        let sentinel = existing.join("page-0001.png");
        fs::write(&sentinel, b"do not replace").unwrap();

        let assets = AssetsDirectory::create(&output).unwrap();
        assert_ne!(assets.path(), existing);
        assert!(assets.path().ends_with("scan.assets-1"));
        drop(assets);
        assert_eq!(fs::read(sentinel).unwrap(), b"do not replace");
    }

    #[test]
    fn reports_progress_and_honours_cancellation() {
        let temporary = tempfile::tempdir().unwrap();
        let input = temporary.path().join("pages");
        fs::create_dir(&input).unwrap();
        write_test_png(&input.join("01.png"), 2, 2, [255, 255, 255]);
        write_test_png(&input.join("02.png"), 3, 2, [0, 0, 0]);
        let output = temporary.path().join("result.pdf");
        let engine = FakeOcr::default();
        let mut progress = Vec::new();

        let document = digitize_path_with_progress(
            &input,
            &output,
            "en",
            200,
            &engine,
            |done, total| progress.push((done, total)),
            || false,
        )
        .unwrap();
        assert_eq!(document.pages.len(), 2);
        assert_eq!(progress, vec![(0, 2), (1, 2), (2, 2)]);

        let cancelled = digitize_path_with_progress(
            &input,
            &temporary.path().join("cancelled.pdf"),
            "en",
            200,
            &engine,
            |_, _| {},
            || true,
        );
        assert!(matches!(cancelled, Err(DigitizeError::Cancelled)));
    }

    #[test]
    fn rejects_input_output_collisions_and_unsupported_files() {
        let temporary = tempfile::tempdir().unwrap();
        let image_path = temporary.path().join("scan.png");
        write_test_png(&image_path, 1, 1, [0, 0, 0]);
        let engine = FakeOcr::default();
        assert!(matches!(
            digitize_path(&image_path, &image_path, "en", DEFAULT_DPI, &engine),
            Err(DigitizeError::InvalidInput(_))
        ));
        assert!(matches!(
            digitize_path(
                &image_path,
                &temporary.path().join("out.pdf"),
                "en",
                0,
                &engine
            ),
            Err(DigitizeError::InvalidDpi(0))
        ));

        let unsupported = temporary.path().join("input.txt");
        fs::write(&unsupported, b"text").unwrap();
        assert!(matches!(
            digitize_path(
                &unsupported,
                &temporary.path().join("out.pdf"),
                "en",
                DEFAULT_DPI,
                &engine
            ),
            Err(DigitizeError::UnsupportedFormat(_))
        ));

        let directory = temporary.path().join("scans");
        fs::create_dir(&directory).unwrap();
        write_test_png(&directory.join("page.png"), 1, 1, [0, 0, 0]);
        assert!(matches!(
            digitize_path(
                &directory,
                &directory.join("result.pdf"),
                "en",
                DEFAULT_DPI,
                &engine
            ),
            Err(DigitizeError::InvalidInput(_))
        ));
    }

    #[test]
    fn recognizes_supported_image_extensions_case_insensitively() {
        for extension in ["png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp"] {
            assert!(is_supported_image(Path::new(&format!("scan.{extension}"))));
            assert!(is_supported_image(Path::new(&format!(
                "scan.{}",
                extension.to_uppercase()
            ))));
        }
        assert!(!is_supported_image(Path::new("scan.gif")));
    }
}
