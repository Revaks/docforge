use std::process::{Command, Output};

use docforge_core::{page_count, page_texts, read_docx, TesseractCli};

const CLI: &str = env!("CARGO_BIN_EXE_docforge");
static PDFIUM_E2E_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

const PYTHON_VALIDATOR: &str = r#"
import posixpath
import sys
import zipfile
import xml.etree.ElementTree as ET

epub_path, docx_path, compressed_docx_path = sys.argv[1:]

def parse_xml(data):
    return ET.fromstring(data)

with zipfile.ZipFile(epub_path) as archive:
    assert archive.testzip() is None
    names = archive.namelist()
    assert names[0] == 'mimetype'
    assert archive.getinfo('mimetype').compress_type == zipfile.ZIP_STORED
    assert archive.read('mimetype') == b'application/epub+zip'
    for name in names:
        if name.endswith(('.xml', '.xhtml', '.rels')):
            parse_xml(archive.read(name))

    container = parse_xml(archive.read('META-INF/container.xml'))
    rootfile = next(node for node in container.iter() if node.tag.endswith('}rootfile'))
    opf_path = rootfile.attrib['full-path']
    assert opf_path in names
    package = parse_xml(archive.read(opf_path))
    ns = {'opf': 'http://www.idpf.org/2007/opf'}
    manifest = package.find('opf:manifest', ns)
    spine = package.find('opf:spine', ns)
    items = {item.attrib['id']: item for item in manifest}
    assert items
    for item in items.values():
        target = posixpath.normpath(posixpath.join(posixpath.dirname(opf_path), item.attrib['href']))
        assert target in names, target
    for itemref in spine:
        assert itemref.attrib['idref'] in items
    nav_item = next(item for item in items.values() if item.attrib.get('properties') == 'nav')
    nav_path = posixpath.normpath(posixpath.join(posixpath.dirname(opf_path), nav_item.attrib['href']))
    nav = parse_xml(archive.read(nav_path))
    for node in nav.iter():
        if node.tag.endswith('}a'):
            target = posixpath.normpath(posixpath.join(posixpath.dirname(nav_path), node.attrib['href']))
            assert target in names, target
    chapter_text = ''.join(''.join(parse_xml(archive.read(name)).itertext())
                           for name in names if name.endswith('.xhtml') and name != nav_path)
    assert 'DocForge CLI smoke' in chapter_text

with zipfile.ZipFile(docx_path) as archive:
    assert archive.testzip() is None
    names = set(archive.namelist())
    assert {'[Content_Types].xml', '_rels/.rels', 'word/document.xml',
            'word/styles.xml', 'word/numbering.xml'} <= names
    for name in names:
        if name.endswith(('.xml', '.rels')):
            parse_xml(archive.read(name))
    for name in names:
        if name == '_rels/.rels':
            base = ''
        elif '/_rels/' in name:
            base = name.rpartition('/_rels/')[0]
        else:
            continue
        relationships = parse_xml(archive.read(name))
        for relationship in relationships:
            if relationship.attrib.get('TargetMode') == 'External':
                continue
            target = posixpath.normpath(posixpath.join(base, relationship.attrib['Target']))
            assert target in names, (name, target)
    text = ''.join(parse_xml(archive.read('word/document.xml')).itertext())
    assert 'DocForge CLI smoke' in text

compressed_xml = '''<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>DEFLATE &amp; fixture</w:t></w:r></w:p></w:body>
</w:document>'''
with zipfile.ZipFile(compressed_docx_path, 'w', compression=zipfile.ZIP_DEFLATED) as archive:
    archive.writestr('word/document.xml', compressed_xml)
"#;

fn synthetic_pdf() -> Vec<u8> {
    let stream = "BT /F1 18 Tf 72 720 Td (DocForge CLI smoke) Tj ET\n";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream),
    ];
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

fn synthetic_ocr_pdf() -> Vec<u8> {
    let stream = "BT /F1 40 Tf 1 0 0 1 45 690 Tm (DOCFORGE OCR TEST 123) Tj ET\n";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream),
    ];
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

fn run_cli(args: &[&str]) -> Output {
    Command::new(CLI)
        .args(args)
        .output()
        .expect("DocForge CLI process should start")
}

#[test]
fn cli_converts_pdf_to_valid_epub_and_docx_and_reads_deflated_docx() {
    let _guard = PDFIUM_E2E_LOCK.lock().unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let pdf_path = temporary.path().join("smoke.pdf");
    let epub_path = temporary.path().join("smoke.epub");
    let docx_path = temporary.path().join("smoke.docx");
    let compressed_docx_path = temporary.path().join("external-deflate.docx");
    std::fs::write(&pdf_path, synthetic_pdf()).unwrap();
    assert_eq!(
        page_count(&pdf_path).unwrap(),
        1,
        "synthetic PDF must be valid"
    );

    let epub_output = Command::new(CLI)
        .arg("convert")
        .arg(&pdf_path)
        .args(["--to", "epub", "--lang", "en", "--out"])
        .arg(&epub_path)
        .output()
        .unwrap();
    assert!(
        epub_output.status.success(),
        "PDF → EPUB failed: {}{}",
        String::from_utf8_lossy(&epub_output.stdout),
        String::from_utf8_lossy(&epub_output.stderr)
    );

    let docx_output = Command::new(CLI)
        .arg("convert")
        .arg(&pdf_path)
        .args(["--to", "docx", "--lang", "en", "--out"])
        .arg(&docx_path)
        .output()
        .unwrap();
    assert!(
        docx_output.status.success(),
        "PDF → DOCX failed: {}{}",
        String::from_utf8_lossy(&docx_output.stdout),
        String::from_utf8_lossy(&docx_output.stderr)
    );
    let roundtrip = read_docx(&docx_path, "en").unwrap();
    assert!(roundtrip.pages[0]
        .blocks
        .iter()
        .any(|block| block.text.contains("DocForge CLI smoke")));

    let python = if cfg!(windows) { "python" } else { "python3" };
    let validation = Command::new(python)
        .arg("-c")
        .arg(PYTHON_VALIDATOR)
        .arg(&epub_path)
        .arg(&docx_path)
        .arg(&compressed_docx_path)
        .output()
        .expect("Python 3 is required for independent ZIP/XML smoke validation");
    assert!(
        validation.status.success(),
        "independent ZIP/XML validation failed: {}{}",
        String::from_utf8_lossy(&validation.stdout),
        String::from_utf8_lossy(&validation.stderr)
    );
    let compressed = read_docx(&compressed_docx_path, "en").unwrap();
    assert!(compressed.pages[0].blocks[0]
        .text
        .contains("DEFLATE & fixture"));

    let epubcheck = run_cli(&["epub-check", epub_path.to_str().unwrap()]);
    assert!(
        epubcheck.status.success() || epubcheck.status.code() == Some(2),
        "EPUBCheck failed: {}{}",
        String::from_utf8_lossy(&epubcheck.stdout),
        String::from_utf8_lossy(&epubcheck.stderr)
    );

    let pdf_output_path = temporary.path().join("roundtrip.pdf");
    let pdf_output = Command::new(CLI)
        .arg("convert")
        .arg(&docx_path)
        .args(["--to", "pdf", "--out"])
        .arg(&pdf_output_path)
        .output()
        .unwrap();
    let requires_libreoffice =
        std::env::var("DOCFORGE_REQUIRE_LIBREOFFICE").is_ok_and(|value| value == "1");
    if requires_libreoffice {
        assert!(
            pdf_output.status.success(),
            "DOCX → PDF via required LibreOffice failed: {}{}",
            String::from_utf8_lossy(&pdf_output.stdout),
            String::from_utf8_lossy(&pdf_output.stderr)
        );
    } else {
        assert!(
            pdf_output.status.success() || pdf_output.status.code() == Some(2),
            "DOCX → PDF failed unexpectedly: {}{}",
            String::from_utf8_lossy(&pdf_output.stdout),
            String::from_utf8_lossy(&pdf_output.stderr)
        );
    }
    if pdf_output.status.success() {
        assert!(pdf_output_path.is_file());
        assert_eq!(page_count(&pdf_output_path).unwrap(), 1);
    }
}

#[test]
fn cli_digitize_creates_searchable_pdf_and_docx_when_tesseract_is_available() {
    let _guard = PDFIUM_E2E_LOCK.lock().unwrap();
    let required = std::env::var("DOCFORGE_REQUIRE_TESSERACT").is_ok_and(|value| value == "1");
    let languages_installed = Command::new("tesseract")
        .args(["--list-langs"])
        .output()
        .is_ok_and(|output| {
            output.status.success()
                && ["eng", "rus"].iter().all(|language| {
                    String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .any(|line| line.trim() == *language)
                })
        });
    if !TesseractCli::new().is_available() || !languages_installed {
        if required {
            panic!("Tesseract with eng and rus trained data is required for this CI test");
        }
        eprintln!("Skipping OCR e2e: Tesseract or its eng/rus data is not installed");
        return;
    }

    let temporary = tempfile::tempdir().unwrap();
    let input = temporary.path().join("synthetic-scan.pdf");
    let searchable_pdf = temporary.path().join("synthetic-searchable.pdf");
    let docx = temporary.path().join("synthetic-ocr.docx");
    std::fs::write(&input, synthetic_ocr_pdf()).unwrap();

    let pdf_output = Command::new(CLI)
        .arg("digitize")
        .arg(&input)
        .args(["--to", "pdf", "--lang", "ru,en", "--dpi", "200", "--out"])
        .arg(&searchable_pdf)
        .output()
        .unwrap();
    assert!(
        pdf_output.status.success(),
        "PDF → OCR → searchable PDF failed: {}{}",
        String::from_utf8_lossy(&pdf_output.stdout),
        String::from_utf8_lossy(&pdf_output.stderr)
    );
    assert_eq!(page_count(&searchable_pdf).unwrap(), 1);
    let extracted = page_texts(&searchable_pdf).unwrap();
    assert!(
        extracted[0].text.to_ascii_uppercase().contains("OCR"),
        "searchable PDF has no extractable OCR text: {:?}",
        extracted[0].text
    );

    let docx_output = Command::new(CLI)
        .arg("digitize")
        .arg(&input)
        .args(["--to", "docx", "--lang", "ru,en", "--dpi", "200", "--out"])
        .arg(&docx)
        .output()
        .unwrap();
    assert!(
        docx_output.status.success(),
        "PDF → OCR → DOCX failed: {}{}",
        String::from_utf8_lossy(&docx_output.stdout),
        String::from_utf8_lossy(&docx_output.stderr)
    );
    let readback = read_docx(&docx, "en").unwrap();
    let docx_text = readback.pages[0]
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        docx_text.to_ascii_uppercase().contains("OCR"),
        "DOCX has no extracted OCR text: {docx_text:?}"
    );
}
