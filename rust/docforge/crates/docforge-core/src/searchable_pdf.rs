//! Minimal searchable-PDF writer: raster page backgrounds plus invisible Unicode text.
use std::collections::BTreeSet;
use std::env;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::{self, Write as IoWrite};
use std::path::{Path, PathBuf};

use flate2::write::ZlibEncoder;
use flate2::Compression;
use image::DynamicImage;
use thiserror::Error;

use crate::model::DocumentSpec;

/// Errors from writing a raster-backed, searchable PDF.
#[derive(Debug, Error)]
pub enum SearchablePdfError {
    #[error("a searchable PDF must contain at least one page")]
    EmptyDocument,
    #[error("page {0} has no raster image")]
    MissingImage(usize),
    #[error("page {page} has invalid point dimensions")]
    InvalidPageDimensions { page: usize },
    #[error("could not read page image «{path}»: {source}")]
    Image {
        path: PathBuf,
        source: image::ImageError,
    },
    #[error("could not read embeddable TrueType font «{path}»: {source}")]
    FontIo { path: PathBuf, source: io::Error },
    #[error("no embeddable TrueType font with Cyrillic support was found; install DejaVu Sans or set DOCFORGE_FONT_PATH")]
    FontNotFound,
    #[error("font «{0}» is not a TrueType font supported for PDF embedding")]
    UnsupportedFont(PathBuf),
    #[error("could not compress PDF image/font stream: {0}")]
    Io(#[from] io::Error),
    #[error("PDF is too large for a classic cross-reference table")]
    PdfTooLarge,
    #[error("PDF object table is too large")]
    TooManyObjects,
}

/// Write a searchable PDF using an installed TrueType font with Cyrillic glyphs.
pub fn write_searchable_pdf(document: &DocumentSpec) -> Result<Vec<u8>, SearchablePdfError> {
    let font_path = find_cyrillic_font().ok_or(SearchablePdfError::FontNotFound)?;
    write_searchable_pdf_with_font(document, &font_path)
}

/// Write a searchable PDF with a caller-selected embeddable TrueType font.
pub fn write_searchable_pdf_with_font(
    document: &DocumentSpec,
    font_path: &Path,
) -> Result<Vec<u8>, SearchablePdfError> {
    if document.pages.is_empty() {
        return Err(SearchablePdfError::EmptyDocument);
    }
    let font_bytes = fs::read(font_path).map_err(|source| SearchablePdfError::FontIo {
        path: font_path.to_path_buf(),
        source,
    })?;
    if !is_true_type_font(&font_bytes) {
        return Err(SearchablePdfError::UnsupportedFont(font_path.to_path_buf()));
    }

    let mut character_codes = BTreeSet::new();
    for page in &document.pages {
        for block in &page.blocks {
            character_codes.extend(block.text.encode_utf16());
        }
    }
    let unicode_cmap = make_unicode_cmap(&character_codes);
    let mut pdf = PdfBuilder::default();

    let font_file_id = pdf.add_stream(&format!("/Length1 {}", font_bytes.len()), &font_bytes)?;
    let font_descriptor_id = pdf.add_object(
        format!(
            "<< /Type /FontDescriptor /FontName /DocForgeSans /Flags 32 \
         /FontBBox [-1021 -463 1793 1232] /ItalicAngle 0 /Ascent 928 \
         /Descent -236 /CapHeight 729 /StemV 80 /FontFile2 {font_file_id} 0 R >>"
        )
        .into_bytes(),
    )?;
    let cid_font_id = pdf.add_object(
        format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /DocForgeSans \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
         /FontDescriptor {font_descriptor_id} 0 R /DW 1000 /CIDToGIDMap /Identity >>"
        )
        .into_bytes(),
    )?;
    let to_unicode_id = pdf.add_stream("", &unicode_cmap)?;
    let type0_font_id = pdf.add_object(
        format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /DocForgeSans /Encoding /Identity-H \
         /DescendantFonts [{cid_font_id} 0 R] /ToUnicode {to_unicode_id} 0 R >>"
        )
        .into_bytes(),
    )?;
    let pages_id = pdf.reserve_object()?;
    let mut page_ids = Vec::with_capacity(document.pages.len());

    for (index, page) in document.pages.iter().enumerate() {
        if !page.width_pt.is_finite()
            || !page.height_pt.is_finite()
            || page.width_pt <= 0.0
            || page.height_pt <= 0.0
        {
            return Err(SearchablePdfError::InvalidPageDimensions { page: index });
        }
        let image_ref = page
            .image
            .as_ref()
            .ok_or(SearchablePdfError::MissingImage(index))?;
        let image_path = Path::new(&image_ref.path);
        let raster = image::open(image_path).map_err(|source| SearchablePdfError::Image {
            path: image_path.to_path_buf(),
            source,
        })?;
        let raster = crate::editor::rotate_source_image(raster, page.rotation_quarters);
        let raster = if page.blocks.iter().any(|block| block.image.is_some()) {
            let mut raster = raster.to_rgba8();
            for block in page.blocks.iter().filter(|block| block.image.is_some()) {
                let figure = crate::editor::load_figure(block).map_err(|source| {
                    SearchablePdfError::Image {
                        path: PathBuf::from(&block.image.as_ref().unwrap().path),
                        source,
                    }
                })?;
                let x = (block.bbox.x0.clamp(0.0, 1.0) * raster.width() as f32).round() as i64;
                let y = (block.bbox.y0.clamp(0.0, 1.0) * raster.height() as f32).round() as i64;
                let width = (block.bbox.width().clamp(0.0, 1.0) * raster.width() as f32)
                    .round()
                    .max(1.0) as u32;
                let height = (block.bbox.height().clamp(0.0, 1.0) * raster.height() as f32)
                    .round()
                    .max(1.0) as u32;
                let figure = figure
                    .resize_exact(width, height, image::imageops::FilterType::Lanczos3)
                    .to_rgba8();
                image::imageops::overlay(&mut raster, &figure, x, y);
            }
            DynamicImage::ImageRgba8(raster)
        } else {
            raster
        };
        let (pixel_width, pixel_height, compressed_image) = compress_rgb_image(raster)?;
        let image_id = pdf.add_stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {pixel_width} \
                 /Height {pixel_height} /ColorSpace /DeviceRGB /BitsPerComponent 8 \
                 /Filter /FlateDecode"
            ),
            &compressed_image,
        )?;
        let content = make_page_content(page);
        let content_id = pdf.add_stream("", content.as_bytes())?;
        let page_id = pdf.reserve_object()?;
        page_ids.push(page_id);
        pdf.set_object(
            page_id,
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R \
                 /MediaBox [0 0 {:.3} {:.3}] \
                 /Resources << /XObject << /Im0 {image_id} 0 R >> \
                 /Font << /F0 {type0_font_id} 0 R >> >> \
                 /Contents {content_id} 0 R >>",
                page.width_pt, page.height_pt
            )
            .into_bytes(),
        )?;
    }

    let kids = page_ids
        .iter()
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    pdf.set_object(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>",
            page_ids.len()
        )
        .into_bytes(),
    )?;
    let catalog_id =
        pdf.add_object(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").into_bytes())?;
    pdf.finish(catalog_id)
}

/// Locate a common system TrueType font known to include Cyrillic characters.
pub fn find_cyrillic_font() -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("DOCFORGE_FONT_PATH") {
        let path = PathBuf::from(explicit);
        return is_font_candidate(&path).then_some(path);
    }

    if let Some(bundled) = crate::tools::bundled_font_path() {
        if is_font_candidate(&bundled) {
            return Some(bundled);
        }
    }

    let mut candidates = vec![
        PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSansCondensed.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/noto/NotoSans-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/TTF/DejaVuSans.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansCyrillic-Regular.ttf"),
        PathBuf::from("/usr/local/share/fonts/DejaVuSans.ttf"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
        PathBuf::from("/Library/Fonts/Arial.ttf"),
    ];
    if let Some(home) = env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join(".local/share/fonts/DejaVuSans.ttf"));
        candidates.push(home.join(".fonts/DejaVuSans.ttf"));
    }
    if let Some(windir) = env::var_os("WINDIR") {
        let fonts = PathBuf::from(windir).join("Fonts");
        candidates.extend([
            fonts.join("arial.ttf"),
            fonts.join("segoeui.ttf"),
            fonts.join("tahoma.ttf"),
        ]);
    }
    candidates.into_iter().find(|path| is_font_candidate(path))
}

fn is_font_candidate(path: &Path) -> bool {
    fs::read(path).is_ok_and(|bytes| is_true_type_font(&bytes))
}

fn is_true_type_font(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x00, 0x01, 0x00, 0x00]) || bytes.starts_with(b"true")
}

fn compress_rgb_image(image: DynamicImage) -> Result<(u32, u32, Vec<u8>), SearchablePdfError> {
    let rgb = image.to_rgb8();
    let width = rgb.width();
    let height = rgb.height();
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&rgb.into_raw())?;
    Ok((width, height, encoder.finish()?))
}

fn make_unicode_cmap(codes: &BTreeSet<u16>) -> Vec<u8> {
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /DocForge-Identity-UCS def\n\
         /CMapType 2 def\n\
         1 begincodespacerange\n\
         <0000> <FFFF>\n\
         endcodespacerange\n",
    );
    let codes: Vec<u16> = codes.iter().copied().collect();
    for group in codes.chunks(100) {
        let _ = writeln!(cmap, "{} beginbfchar", group.len());
        for code in group {
            let _ = writeln!(cmap, "<{code:04X}> <{code:04X}>");
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str(
        "endcmap\n\
         CMapName currentdict /CMap defineresource pop\n\
         end\n\
         end",
    );
    cmap.into_bytes()
}

fn make_page_content(page: &crate::model::PageSpec) -> String {
    let mut content = format!(
        "q\n{:.3} 0 0 {:.3} 0 0 cm\n/Im0 Do\nQ\n",
        page.width_pt, page.height_pt
    );
    let mut write_text = |text: &str, bbox: crate::model::BBox| {
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        if lines.is_empty() {
            return;
        }
        let x = bbox.x0.clamp(0.0, 1.0) * page.width_pt;
        let normalized_top = bbox.y0.clamp(0.0, 1.0);
        let normalized_bottom = bbox.y1.clamp(normalized_top, 1.0);
        let block_height = (normalized_bottom - normalized_top) * page.height_pt;
        let line_height = (block_height / lines.len() as f32).max(1.0);
        let font_size = (line_height * 0.78).clamp(1.0, 72.0);
        for (line_index, line) in lines.iter().enumerate() {
            let top = normalized_top * page.height_pt + line_height * line_index as f32;
            let baseline = (page.height_pt - top - line_height * 0.86).clamp(0.0, page.height_pt);
            let encoded_text = encode_utf16_hex(line);
            content.push_str(&format!(
                "BT\n/F0 {font_size:.2} Tf\n3 Tr\n1 0 0 1 {x:.3} {baseline:.3} Tm\n\
                 <{encoded_text}> Tj\nET\n"
            ));
        }
    };
    for block in &page.blocks {
        if let Some(table) = &block.table {
            for cell in &table.cells {
                write_text(
                    &cell.text,
                    cell.content_bbox.unwrap_or_else(|| table.cell_bbox(cell)),
                );
            }
        } else {
            write_text(&block.text, block.bbox);
        }
    }
    if let Some(signature) = page.signature.as_ref().filter(|s| s.is_valid()) {
        content.push_str("q\n0.07 0.15 0.30 RG\n1.5 w\n1 J\n1 j\n");
        for stroke in &signature.strokes {
            let first = stroke[0];
            let point =
                |p: crate::model::InkPoint| (p.x * page.width_pt, (1.0 - p.y) * page.height_pt);
            let (x, y) = point(first);
            writeln!(content, "{x:.3} {y:.3} m").unwrap();
            for p in stroke
                .iter()
                .skip(1)
                .chain((stroke.len() == 1).then_some(&first))
            {
                let (x, y) = point(*p);
                writeln!(content, "{x:.3} {y:.3} l").unwrap();
            }
            content.push_str("S\n");
        }
        content.push_str("Q\n");
    }
    content
}

fn encode_utf16_hex(text: &str) -> String {
    let mut hex = String::with_capacity(text.len() * 4);
    for code in text.encode_utf16() {
        let _ = write!(hex, "{code:04X}");
    }
    hex
}

#[derive(Default)]
struct PdfBuilder {
    objects: Vec<Option<Vec<u8>>>,
}

impl PdfBuilder {
    fn reserve_object(&mut self) -> Result<u32, SearchablePdfError> {
        let id = u32::try_from(self.objects.len() + 1)
            .map_err(|_| SearchablePdfError::TooManyObjects)?;
        self.objects.push(None);
        Ok(id)
    }

    fn add_object(&mut self, body: Vec<u8>) -> Result<u32, SearchablePdfError> {
        let id = self.reserve_object()?;
        self.set_object(id, body)?;
        Ok(id)
    }

    fn set_object(&mut self, id: u32, body: Vec<u8>) -> Result<(), SearchablePdfError> {
        let slot = id
            .checked_sub(1)
            .and_then(|index| self.objects.get_mut(index as usize))
            .ok_or(SearchablePdfError::TooManyObjects)?;
        *slot = Some(body);
        Ok(())
    }

    fn add_stream(
        &mut self,
        dictionary_entries: &str,
        data: &[u8],
    ) -> Result<u32, SearchablePdfError> {
        let mut body = format!(
            "<< {dictionary_entries} /Length {} >>\nstream\n",
            data.len()
        )
        .into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.add_object(body)
    }

    fn finish(self, root_id: u32) -> Result<Vec<u8>, SearchablePdfError> {
        let object_count = self.objects.len();
        let object_count_u32 =
            u32::try_from(object_count).map_err(|_| SearchablePdfError::TooManyObjects)?;
        let mut output = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = Vec::with_capacity(object_count);
        for (index, body) in self.objects.into_iter().enumerate() {
            let body = body.ok_or(SearchablePdfError::TooManyObjects)?;
            let offset =
                u64::try_from(output.len()).map_err(|_| SearchablePdfError::PdfTooLarge)?;
            if offset > 9_999_999_999 {
                return Err(SearchablePdfError::PdfTooLarge);
            }
            offsets.push(offset);
            output.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
            output.extend_from_slice(&body);
            output.extend_from_slice(b"\nendobj\n");
        }
        let xref_offset =
            u64::try_from(output.len()).map_err(|_| SearchablePdfError::PdfTooLarge)?;
        if xref_offset > 9_999_999_999 {
            return Err(SearchablePdfError::PdfTooLarge);
        }
        output.extend_from_slice(format!("xref\n0 {}\n", object_count + 1).as_bytes());
        output.extend_from_slice(b"0000000000 65535 f \n");
        for offset in offsets {
            output.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        output.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root {root_id} 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
                object_count_u32 + 1
            )
            .as_bytes(),
        );
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BBox, Block, BlockKind, ImageRef, PageSpec};

    #[test]
    fn unicode_text_is_encoded_as_utf16be_hex() {
        assert_eq!(encode_utf16_hex("Hi Ж"), "0048006900200416");
        assert_eq!(encode_utf16_hex("😀"), "D83DDE00");
    }

    #[test]
    fn unicode_cmap_maps_all_utf16_code_units() {
        let codes: BTreeSet<u16> = "AЖ".encode_utf16().collect();
        let cmap = String::from_utf8(make_unicode_cmap(&codes)).unwrap();
        assert!(cmap.contains("<0041> <0041>"));
        assert!(cmap.contains("<0416> <0416>"));
        assert!(cmap.contains("beginbfchar"));
    }

    #[test]
    fn embedded_cyrillic_text_is_extractable_through_pdfium() {
        let Some(_font) = find_cyrillic_font() else {
            eprintln!("Skipping Cyrillic searchable-PDF test: no system TTF font found");
            return;
        };
        let temporary = tempfile::tempdir().unwrap();
        let image_path = temporary.path().join("raster.png");
        let raster = image::RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255]));
        DynamicImage::ImageRgb8(raster)
            .save_with_format(&image_path, image::ImageFormat::Png)
            .unwrap();

        let mut document = DocumentSpec::new("Cyrillic OCR", "ru");
        let mut page = PageSpec::new(0, 300.0, 100.0);
        page.image = Some(ImageRef::new(
            image_path.to_string_lossy().into_owned(),
            64,
            64,
        ));
        page.blocks.push(Block::new(
            0,
            0,
            BlockKind::Paragraph,
            "Привет, мир!",
            BBox::new(0.1, 0.2, 0.9, 0.5),
        ));
        document.pages.push(page);

        let pdf = write_searchable_pdf(&document).unwrap();
        let pdf_path = temporary.path().join("searchable.pdf");
        fs::write(&pdf_path, pdf).unwrap();
        let extracted = crate::ingest::page_texts(&pdf_path).unwrap();
        assert_eq!(extracted.len(), 1);
        assert!(
            extracted[0].text.contains("Привет"),
            "Cyrillic text not extractable: {:?}",
            extracted[0].text
        );
    }

    #[test]
    fn only_truetype_sfnt_fonts_are_accepted() {
        assert!(is_true_type_font(&[0x00, 0x01, 0x00, 0x00]));
        assert!(is_true_type_font(b"true"));
        assert!(!is_true_type_font(b"OTTO"));
        assert!(!is_true_type_font(b"not a font"));
    }
}
