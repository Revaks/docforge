use std::path::Path;
use std::process::{Command, Output};

use docforge_core::{
    read_docx, write_docx, BBox, Block, BlockKind, ComparisonReport, DocumentSpec, PageSpec,
};
use image::{Rgb, RgbImage};

const CLI: &str = env!("CARGO_BIN_EXE_docforge");
static PDFIUM_COMPARE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn synthetic_pdf(streams: &[&str]) -> Vec<u8> {
    let page_count = streams.len();
    let font_id = 3 + page_count;
    let content_start = font_id + 1;
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string()];
    let kids = (0..page_count)
        .map(|index| format!("{} 0 R", index + 3))
        .collect::<Vec<_>>()
        .join(" ");
    objects.push(format!(
        "<< /Type /Pages /Kids [{kids}] /Count {page_count} >>"
    ));
    for index in 0..page_count {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 {font_id} 0 R >> >> /Contents {} 0 R >>",
            content_start + index
        ));
    }
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string());
    for stream in streams {
        objects.push(format!(
            "<< /Length {} >>\nstream\n{}endstream",
            stream.len(),
            stream
        ));
    }

    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let xref_offset = pdf.len();
    pdf.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        objects.len() + 1
    ));
    for offset in offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Root 1 0 R /Size {} >>\nstartxref\n{xref_offset}\n%%EOF\n",
        objects.len() + 1
    ));
    pdf.into_bytes()
}

fn run_compare(a: &Path, b: &Path, args: &[&str]) -> Output {
    Command::new(CLI)
        .arg("compare")
        .arg(a)
        .arg(b)
        .args(args)
        .output()
        .expect("DocForge CLI process should start")
}

#[test]
fn cli_compare_json_report_and_pages_work_for_synthetic_pdfs() {
    let _guard = PDFIUM_COMPARE_LOCK.lock().unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let a = temporary.path().join("before's.pdf");
    let b = temporary.path().join("after's.pdf");
    let report = temporary.path().join("nested/reports/compare.html");
    std::fs::write(
        &a,
        synthetic_pdf(&["BT /F1 18 Tf 72 720 Td (Before <script> & \"quoted\" 'x') Tj ET\n"]),
    )
    .unwrap();
    std::fs::write(
        &b,
        synthetic_pdf(&[
            "BT /F1 18 Tf 72 720 Td (After <script> & \"quoted\" 'x') Tj ET\n",
            "0 0 0 rg 0 0 612 792 re f\n",
        ]),
    )
    .unwrap();

    let output = Command::new(CLI)
        .arg("compare")
        .arg(&a)
        .arg(&b)
        .arg("--json")
        .arg("--pages")
        .arg("--report")
        .arg(&report)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "compare failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("JSON stdout is UTF-8");
    let result = ComparisonReport::from_json(&stdout).expect("stdout contains only valid JSON");
    assert_eq!(result.diff.summary.changed, 1);
    assert_eq!(result.diff.summary.similarity_percent, Some(75.0));
    assert_eq!(result.page_counts.unwrap().a, 1);
    assert_eq!(result.page_counts.unwrap().b, 2);
    let page = &result.pages.as_ref().unwrap()[0];
    assert_eq!(page.page, 1);
    assert!(page.similarity < 100.0);
    assert!(page.similarity > 80.0);
    assert!(report.is_file());
    let html = std::fs::read_to_string(report).unwrap();
    assert!(html.contains("<meta charset=\"utf-8\">"));
    assert!(html.contains("<strong>Сходство текста:</strong> 75.0%"));
    assert!(html.contains("Страниц: A — 1, B — 2"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("&amp;"));
    assert!(html.contains("&quot;"));
    assert!(html.contains("&#39;"));
    assert!(!html.contains("<script>"));
}

#[test]
fn cli_compare_returns_success_for_differences_and_rejects_bad_inputs() {
    let _guard = PDFIUM_COMPARE_LOCK.lock().unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let a = temporary.path().join("a.pdf");
    let b = temporary.path().join("b.pdf");
    let unsupported = temporary.path().join("input.txt");
    std::fs::write(&a, synthetic_pdf(&["BT /F1 18 Tf 72 720 Td (One) Tj ET\n"])).unwrap();
    std::fs::write(&b, synthetic_pdf(&["BT /F1 18 Tf 72 720 Td (Two) Tj ET\n"])).unwrap();
    std::fs::write(&unsupported, "not a supported document").unwrap();

    let different = run_compare(&a, &b, &[]);
    assert_eq!(different.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&different.stdout).contains("Сходство текста:"));

    let missing = temporary.path().join("missing.pdf");
    let missing_output = run_compare(&missing, &b, &["--json"]);
    assert_eq!(missing_output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&missing_output.stderr).contains("не найден"));

    let unsupported_output = run_compare(&unsupported, &b, &[]);
    assert_eq!(unsupported_output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&unsupported_output.stderr).contains("неподдерживаемый формат"));

    let clobber_output = Command::new(CLI)
        .arg("compare")
        .arg(&a)
        .arg(&b)
        .arg("--report")
        .arg(&a)
        .output()
        .unwrap();
    assert_eq!(clobber_output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&clobber_output.stderr).contains("не должен перезаписывать"));
}

fn sample_document(text: &str) -> DocumentSpec {
    let mut document = DocumentSpec::new("compare DOCX", "en");
    let mut page = PageSpec::new(0, 612.0, 792.0);
    page.blocks.push(Block::new(
        0,
        0,
        BlockKind::Paragraph,
        text,
        BBox::new(0.1, 0.1, 0.9, 0.2),
    ));
    document.pages.push(page);
    document
}

#[test]
fn cli_compare_docx_pages_uses_libreoffice_when_available() {
    let _guard = PDFIUM_COMPARE_LOCK.lock().unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let a = temporary.path().join("first.docx");
    let b = temporary.path().join("second.docx");
    std::fs::write(&a, write_docx(&sample_document("First paragraph")).unwrap()).unwrap();
    std::fs::write(
        &b,
        write_docx(&sample_document("Second paragraph")).unwrap(),
    )
    .unwrap();
    assert!(read_docx(&a, "en").is_ok());
    assert!(read_docx(&b, "en").is_ok());

    let output = run_compare(&a, &b, &["--json", "--pages"]);
    let required = std::env::var("DOCFORGE_REQUIRE_LIBREOFFICE").is_ok_and(|value| value == "1");
    if required {
        assert!(
            output.status.success(),
            "DOCX page comparison requires LibreOffice in this CI job: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let report = ComparisonReport::from_json(&stdout).expect("valid JSON only on stdout");
        assert_eq!(report.diff.summary.changed, 1);
        assert_eq!(report.page_counts.unwrap().a, 1);
        assert_eq!(report.page_counts.unwrap().b, 1);
        assert_eq!(report.pages.unwrap().len(), 1);
    } else {
        assert!(
            output.status.success() || output.status.code() == Some(2),
            "DOCX page comparison failed unexpectedly: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if output.status.code() == Some(2) {
            assert!(String::from_utf8_lossy(&output.stderr).contains("soffice"));
        }
    }
}

#[test]
fn cli_compare_accepts_images_only_with_pages() {
    let temporary = tempfile::tempdir().unwrap();
    let image_a = temporary.path().join("a.png");
    let image_b = temporary.path().join("b.png");
    write_png(&image_a, [255, 255, 255]);
    write_png(&image_b, [255, 255, 255]);

    let text_only = run_compare(&image_a, &image_b, &["--json"]);
    assert_eq!(text_only.status.code(), Some(3));
    let page_output = run_compare(&image_a, &image_b, &["--json", "--pages"]);
    assert!(
        page_output.status.success(),
        "image page comparison failed: {}{}",
        String::from_utf8_lossy(&page_output.stdout),
        String::from_utf8_lossy(&page_output.stderr)
    );
    let report = ComparisonReport::from_json(&String::from_utf8(page_output.stdout).unwrap())
        .expect("valid JSON only on stdout");
    assert_eq!(report.page_counts.unwrap().a, 1);
    assert_eq!(report.diff.summary.similarity_percent, None);
    assert!(report
        .to_html()
        .contains("недоступно — отсутствует извлекаемый текст"));
    assert_eq!(report.pages.unwrap()[0].similarity, 100.0);

    let broken = temporary.path().join("broken.png");
    std::fs::write(&broken, b"not a PNG").unwrap();
    let broken_output = run_compare(&broken, &image_b, &["--pages"]);
    assert_eq!(broken_output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&broken_output.stderr).contains("could not decode raster image")
    );
}

fn write_png(path: &Path, color: [u8; 3]) {
    let image = RgbImage::from_pixel(24, 32, Rgb(color));
    image.save(path).unwrap();
}
