//! OCR abstraction and the Tesseract TSV adapter.
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::model::BBox;

const DEFAULT_TESSERACT_TIMEOUT: Duration = Duration::from_secs(120);
const COMMAND_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// A word returned by Tesseract. Its bbox is normalized to the image dimensions.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub confidence: f32,
    pub bbox: BBox,
    pub page_num: u32,
    pub block_num: u32,
    pub paragraph_num: u32,
    pub line_num: u32,
    pub word_num: u32,
}

/// Words from one Tesseract line, with a union bbox.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub page_num: u32,
    pub block_num: u32,
    pub paragraph_num: u32,
    pub line_num: u32,
    pub text: String,
    pub bbox: BBox,
    pub words: Vec<OcrWord>,
}

/// Lines from one Tesseract paragraph, with a union bbox.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrParagraph {
    pub page_num: u32,
    pub block_num: u32,
    pub paragraph_num: u32,
    pub text: String,
    pub bbox: BBox,
    pub lines: Vec<OcrLine>,
}

/// Errors produced by an OCR engine or by parsing its TSV output.
#[derive(Debug, Error)]
pub enum OcrError {
    #[error("OCR executable is not installed or could not be started ({program}): {source}")]
    ToolNotFound { program: String, source: io::Error },
    #[error("OCR process timed out after {timeout_secs} seconds")]
    TimedOut { timeout_secs: u64 },
    #[error("OCR process failed (exit code {code:?}): {stderr}")]
    ProcessFailed { code: Option<i32>, stderr: String },
    #[error("Tesseract language data is missing for {languages}: {stderr}")]
    LanguageDataMissing { languages: String, stderr: String },
    #[error(
        "unsupported OCR language tag «{0}»; try a supported BCP-47 tag such as ru, en, pl or de"
    )]
    UnsupportedLanguage(String),
    #[error("invalid Tesseract TSV at line {line}: {message}")]
    InvalidTsv { line: usize, message: String },
    #[error("OCR image dimensions must be greater than zero")]
    InvalidDimensions,
    #[error("could not read Tesseract output: {0}")]
    Io(#[from] io::Error),
    #[error("Tesseract returned non-UTF-8 TSV output")]
    InvalidUtf8,
    #[error("OCR was cancelled")]
    Cancelled,
    #[error("OCR engine configuration: {0}")]
    EngineConfiguration(String),
    #[error("invalid OCR engine output: {0}")]
    InvalidEngineOutput(String),
}

/// Pluggable OCR engine. Implementations return already-grouped paragraphs.
pub trait OcrEngine: Send + Sync {
    fn recognize(
        &self,
        image_path: &Path,
        image_width: u32,
        image_height: u32,
        language: &str,
    ) -> Result<Vec<OcrParagraph>, OcrError>;

    fn recognize_sparse(
        &self,
        image_path: &Path,
        width: u32,
        height: u32,
        language: &str,
    ) -> Result<Vec<OcrParagraph>, OcrError> {
        self.recognize(image_path, width, height, language)
    }
}

/// Map common BCP-47 language tags to Tesseract trained-data identifiers.
///
/// Multiple languages can be separated with a comma or plus sign. For example,
/// `ru,en` and `ru-RU,en-US` both become `rus+eng`.
pub fn map_tesseract_languages(language: &str) -> Result<String, OcrError> {
    let mut mapped = Vec::new();
    for input_tag in language.split([',', '+']) {
        let tag = input_tag.trim();
        if tag.is_empty() {
            return Err(OcrError::UnsupportedLanguage(language.to_string()));
        }
        let normalized = tag.replace('_', "-");
        let subtags: Vec<&str> = normalized.split('-').collect();
        let primary = subtags[0].to_ascii_lowercase();
        if primary.len() < 2
            || primary.len() > 8
            || !primary
                .chars()
                .all(|character| character.is_ascii_alphabetic())
            || subtags.iter().any(|subtag| {
                subtag.is_empty()
                    || subtag.len() > 8
                    || !subtag
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric())
            })
        {
            return Err(OcrError::UnsupportedLanguage(tag.to_string()));
        }

        let script = subtags
            .iter()
            .skip(1)
            .find(|subtag| subtag.len() == 4 && subtag.chars().all(|ch| ch.is_ascii_alphabetic()))
            .map(|subtag| subtag.to_ascii_lowercase());
        let region = subtags
            .iter()
            .skip(1)
            .find(|subtag| {
                (subtag.len() == 2 && subtag.chars().all(|ch| ch.is_ascii_alphabetic()))
                    || (subtag.len() == 3 && subtag.chars().all(|ch| ch.is_ascii_digit()))
            })
            .map(|subtag| subtag.to_ascii_uppercase());

        let tessdata = match primary.as_str() {
            "ar" | "ara" => "ara",
            "bg" | "bul" => "bul",
            "ca" | "cat" => "cat",
            "cs" | "ces" | "cze" => "ces",
            "da" | "dan" => "dan",
            "de" | "deu" | "ger" => "deu",
            "el" | "ell" | "gre" => "ell",
            "en" | "eng" => "eng",
            "es" | "spa" => "spa",
            "et" | "est" => "est",
            "eu" | "eus" | "baq" => "eus",
            "fa" | "fas" | "per" => "fas",
            "fi" | "fin" => "fin",
            "fr" | "fra" | "fre" => "fra",
            "ga" | "gle" => "gle",
            "gl" | "glg" => "glg",
            "he" | "heb" => "heb",
            "hi" | "hin" => "hin",
            "hr" | "hrv" => "hrv",
            "hu" | "hun" => "hun",
            "id" | "ind" => "ind",
            "is" | "isl" | "ice" => "isl",
            "it" | "ita" => "ita",
            "ja" | "jpn" => "jpn",
            "ko" | "kor" => "kor",
            "lt" | "lit" => "lit",
            "lv" | "lav" => "lav",
            "mk" | "mkd" | "mac" => "mkd",
            "ms" | "msa" | "may" => "msa",
            "nl" | "nld" | "dut" => "nld",
            "no" | "nor" => "nor",
            "pl" | "pol" => "pol",
            "pt" | "por" => "por",
            "ro" | "ron" | "rum" => "ron",
            "ru" | "rus" => "rus",
            "sk" | "slk" | "slo" => "slk",
            "sl" | "slv" => "slv",
            "sq" | "sqi" | "alb" => "sqi",
            "sr" | "srp" => {
                if script.as_deref() == Some("latn") {
                    "srp_latn"
                } else {
                    "srp"
                }
            }
            "sv" | "swe" => "swe",
            "th" | "tha" => "tha",
            "tr" | "tur" => "tur",
            "uk" | "ukr" => "ukr",
            "vi" | "vie" => "vie",
            "zh" | "chi" | "zho" => {
                if script.as_deref() == Some("hant")
                    || matches!(region.as_deref(), Some("TW" | "HK" | "MO"))
                {
                    "chi_tra"
                } else {
                    "chi_sim"
                }
            }
            _ => return Err(OcrError::UnsupportedLanguage(tag.to_string())),
        };
        if !mapped.contains(&tessdata) {
            mapped.push(tessdata);
        }
    }
    Ok(mapped.join("+"))
}

/// Parse word-level rows from the TSV emitted by `tesseract ... tsv`.
pub fn parse_tesseract_tsv(
    tsv: &str,
    image_width: u32,
    image_height: u32,
) -> Result<Vec<OcrWord>, OcrError> {
    if image_width == 0 || image_height == 0 {
        return Err(OcrError::InvalidDimensions);
    }

    let mut words = Vec::new();
    for (line_index, raw_line) in tsv.lines().enumerate() {
        let line_number = line_index + 1;
        let line = raw_line
            .trim_end_matches('\r')
            .trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if line.starts_with("level\t") {
            continue;
        }
        let fields: Vec<&str> = line.splitn(12, '\t').collect();
        if fields.len() != 12 {
            return Err(OcrError::InvalidTsv {
                line: line_number,
                message: format!("expected 12 tab-separated fields, got {}", fields.len()),
            });
        }
        let level = parse_tsv_number::<u32>(fields[0], line_number, "level")?;
        if level != 5 {
            continue;
        }
        let text = fields[11].trim();
        if text.is_empty() {
            continue;
        }

        let page_num = parse_tsv_number(fields[1], line_number, "page_num")?;
        let block_num = parse_tsv_number(fields[2], line_number, "block_num")?;
        let paragraph_num = parse_tsv_number(fields[3], line_number, "par_num")?;
        let line_num = parse_tsv_number(fields[4], line_number, "line_num")?;
        let word_num = parse_tsv_number(fields[5], line_number, "word_num")?;
        let left = parse_tsv_number::<i64>(fields[6], line_number, "left")?;
        let top = parse_tsv_number::<i64>(fields[7], line_number, "top")?;
        let width = parse_tsv_number::<i64>(fields[8], line_number, "width")?;
        let height = parse_tsv_number::<i64>(fields[9], line_number, "height")?;
        let confidence = parse_tsv_number::<f32>(fields[10], line_number, "conf")?;
        if !confidence.is_finite() {
            return Err(OcrError::InvalidTsv {
                line: line_number,
                message: "conf is not finite".into(),
            });
        }
        if width <= 0 || height <= 0 {
            continue;
        }

        let image_width = f64::from(image_width);
        let image_height = f64::from(image_height);
        let x0 = (left as f64 / image_width).clamp(0.0, 1.0) as f32;
        let y0 = (top as f64 / image_height).clamp(0.0, 1.0) as f32;
        let x1 = (left.saturating_add(width) as f64 / image_width).clamp(0.0, 1.0) as f32;
        let y1 = (top.saturating_add(height) as f64 / image_height).clamp(0.0, 1.0) as f32;
        if x1 <= x0 || y1 <= y0 {
            continue;
        }

        words.push(OcrWord {
            text: text.to_string(),
            confidence,
            bbox: BBox::new(x0, y0, x1, y1),
            page_num,
            block_num,
            paragraph_num,
            line_num,
            word_num,
        });
    }
    Ok(words)
}

fn parse_tsv_number<T>(value: &str, line: usize, column: &str) -> Result<T, OcrError>
where
    T: std::str::FromStr,
{
    value.parse().map_err(|_| OcrError::InvalidTsv {
        line,
        message: format!("invalid {column} value «{value}»"),
    })
}

/// Group word rows into lines and paragraphs using Tesseract's block/paragraph IDs.
pub fn group_ocr_words(words: &[OcrWord]) -> Vec<OcrParagraph> {
    let mut ordered = words.to_vec();
    ordered.sort_by_key(|word| {
        (
            word.page_num,
            word.block_num,
            word.paragraph_num,
            word.line_num,
            word.word_num,
        )
    });

    let mut lines: Vec<OcrLine> = Vec::new();
    for word in ordered {
        let same_line = lines.last().is_some_and(|line| {
            (
                line.page_num,
                line.block_num,
                line.paragraph_num,
                line.line_num,
            ) == (
                word.page_num,
                word.block_num,
                word.paragraph_num,
                word.line_num,
            )
        });
        if same_line {
            let line = lines.last_mut().expect("line was just checked");
            line.text.push(' ');
            line.text.push_str(&word.text);
            line.bbox = union_bbox(line.bbox, word.bbox);
            line.words.push(word);
        } else {
            lines.push(OcrLine {
                page_num: word.page_num,
                block_num: word.block_num,
                paragraph_num: word.paragraph_num,
                line_num: word.line_num,
                text: word.text.clone(),
                bbox: word.bbox,
                words: vec![word],
            });
        }
    }

    let mut paragraphs: Vec<OcrParagraph> = Vec::new();
    for line in lines {
        let same_paragraph = paragraphs.last().is_some_and(|paragraph| {
            (
                paragraph.page_num,
                paragraph.block_num,
                paragraph.paragraph_num,
            ) == (line.page_num, line.block_num, line.paragraph_num)
        });
        if same_paragraph {
            let paragraph = paragraphs.last_mut().expect("paragraph was just checked");
            paragraph.text.push('\n');
            paragraph.text.push_str(&line.text);
            paragraph.bbox = union_bbox(paragraph.bbox, line.bbox);
            paragraph.lines.push(line);
        } else {
            paragraphs.push(OcrParagraph {
                page_num: line.page_num,
                block_num: line.block_num,
                paragraph_num: line.paragraph_num,
                text: line.text.clone(),
                bbox: line.bbox,
                lines: vec![line],
            });
        }
    }
    paragraphs
}

fn union_bbox(left: BBox, right: BBox) -> BBox {
    BBox::new(
        left.x0.min(right.x0),
        left.y0.min(right.y0),
        left.x1.max(right.x1),
        left.y1.max(right.y1),
    )
}

/// Tesseract command-line implementation of [`OcrEngine`].
#[derive(Debug, Clone)]
pub struct TesseractCli {
    program: OsString,
    tessdata_dir: Option<PathBuf>,
    timeout: Duration,
    cancel: Option<Arc<AtomicBool>>,
}

impl Default for TesseractCli {
    fn default() -> Self {
        Self::new()
    }
}

impl TesseractCli {
    pub fn new() -> Self {
        Self {
            program: crate::tools::tesseract_program().into_os_string(),
            tessdata_dir: crate::tools::tesseract_tessdata_dir(),
            timeout: DEFAULT_TESSERACT_TIMEOUT,
            cancel: None,
        }
    }

    /// Use a custom executable path (also useful for integration tests).
    pub fn with_program(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            tessdata_dir: None,
            timeout: DEFAULT_TESSERACT_TIMEOUT,
            cancel: None,
        }
    }

    /// Use a specific Tesseract `tessdata` directory.
    pub fn with_tessdata_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.tessdata_dir = Some(directory.into());
        self
    }

    /// Override the process timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Attach a cooperative cancellation flag polled while Tesseract runs.
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// Return whether the configured executable can be started successfully.
    pub fn is_available(&self) -> bool {
        let mut command = Command::new(&self.program);
        command
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => return false,
        };
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) if started.elapsed() >= self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                Ok(None) => thread::sleep(COMMAND_POLL_INTERVAL),
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
    }

    fn run_tesseract(
        &self,
        image_path: &Path,
        language: &str,
        psm: &str,
    ) -> Result<String, OcrError> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Err(OcrError::Cancelled);
        }
        let mapped_language = map_tesseract_languages(language)?;
        let mut command = Command::new(&self.program);
        command
            .arg(image_path)
            .arg("stdout")
            .arg("--psm")
            .arg(psm)
            .arg("-l")
            .arg(&mapped_language);
        if let Some(directory) = &self.tessdata_dir {
            command.arg("--tessdata-dir").arg(directory);
        }
        command
            .arg("tsv")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let (status, output, stderr) =
            run_ocr_process(command, &self.program, self.timeout, self.cancel.as_ref())?;
        if !status.success() {
            if looks_like_missing_language_data(&stderr) {
                return Err(OcrError::LanguageDataMissing {
                    languages: mapped_language,
                    stderr,
                });
            }
            return Err(OcrError::ProcessFailed {
                code: status.code(),
                stderr,
            });
        }
        String::from_utf8(output).map_err(|_| OcrError::InvalidUtf8)
    }
}

fn run_ocr_process(
    mut command: Command,
    program: &OsStr,
    timeout: Duration,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<(ExitStatus, Vec<u8>, String), OcrError> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(OcrError::Cancelled);
    }
    let mut child = command.spawn().map_err(|source| {
        if source.kind() == io::ErrorKind::NotFound {
            OcrError::ToolNotFound {
                program: program.to_string_lossy().into_owned(),
                source,
            }
        } else {
            OcrError::Io(source)
        }
    })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| OcrError::Io(io::Error::other("OCR stdout was not piped")))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| OcrError::Io(io::Error::other("OCR stderr was not piped")))?;
    let stdout_reader = read_pipe(stdout);
    let stderr_reader = read_pipe(stderr);
    let started = Instant::now();

    let status: ExitStatus = loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = join_pipe(stdout_reader);
            let _ = join_pipe(stderr_reader);
            return Err(OcrError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = join_pipe(stdout_reader);
                let _ = join_pipe(stderr_reader);
                return Err(OcrError::TimedOut {
                    timeout_secs: timeout.as_secs(),
                });
            }
            Ok(None) => thread::sleep(COMMAND_POLL_INTERVAL),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = join_pipe(stdout_reader);
                let _ = join_pipe(stderr_reader);
                return Err(OcrError::Io(error));
            }
        }
    };

    let output = join_pipe(stdout_reader)?;
    let error_output = join_pipe(stderr_reader)?;
    let stderr = String::from_utf8_lossy(&error_output).trim().to_string();
    Ok((status, output, stderr))
}

impl OcrEngine for TesseractCli {
    fn recognize(
        &self,
        image_path: &Path,
        image_width: u32,
        image_height: u32,
        language: &str,
    ) -> Result<Vec<OcrParagraph>, OcrError> {
        if image_width == 0 || image_height == 0 {
            return Err(OcrError::InvalidDimensions);
        }
        let output = self.run_tesseract(image_path, language, "3")?;
        let words = parse_tesseract_tsv(&output, image_width, image_height)?;
        Ok(group_ocr_words(&words))
    }

    fn recognize_sparse(
        &self,
        image_path: &Path,
        width: u32,
        height: u32,
        language: &str,
    ) -> Result<Vec<OcrParagraph>, OcrError> {
        let output = self.run_tesseract(image_path, language, "11")?;
        Ok(group_ocr_words(&parse_tesseract_tsv(
            &output, width, height,
        )?))
    }
}

// PaddleOCR 3.x can expose line-level recognition scores and rectangular boxes.
// Local model directories are mandatory; optional preprocessing models are disabled.
const PADDLE_SCRIPT: &str = r#"
import contextlib, json, os, sys
os.environ['PADDLE_PDX_DISABLE_MODEL_SOURCE_CHECK'] = 'True'
os.environ['HF_HUB_OFFLINE'] = '1'
os.environ['TRANSFORMERS_OFFLINE'] = '1'
with contextlib.redirect_stdout(sys.stderr):
    from paddleocr import PaddleOCR
    detector, recognizer, det_name, rec_name, path = sys.argv[1:]
    ocr = PaddleOCR(text_detection_model_dir=detector, text_recognition_model_dir=recognizer,
                    text_detection_model_name=det_name, text_recognition_model_name=rec_name,
                    use_doc_orientation_classify=False, use_doc_unwarping=False,
                    use_textline_orientation=False, device='cpu')
    lines = []
    for result in ocr.predict(input=path):
        data = result.json
        if isinstance(data, str):
            data = json.loads(data)
        data = data.get('res', data)
        for text, score, box in zip(data['rec_texts'], data['rec_scores'], data['rec_boxes'], strict=True):
            lines.append({'text': str(text), 'confidence': float(score), 'bbox': [float(v) for v in box]})
print(json.dumps(lines, ensure_ascii=True))
"#;

#[derive(Debug, Clone)]
pub struct PaddleOcr {
    python: OsString,
    detector: std::path::PathBuf,
    recognizer: std::path::PathBuf,
    detector_name: OsString,
    recognizer_name: OsString,
    cancel: Option<Arc<AtomicBool>>,
}

impl PaddleOcr {
    pub fn from_environment(cancel: Option<Arc<AtomicBool>>) -> Result<Self, OcrError> {
        let required = |key| {
            std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    OcrError::EngineConfiguration(format!("set {key} for local PaddleOCR models"))
                })
        };
        let directory = |key| -> Result<std::path::PathBuf, OcrError> {
            let path = std::fs::canonicalize(required(key)?)
                .map_err(|error| OcrError::EngineConfiguration(format!("{key}: {error}")))?;
            if !path.is_dir() {
                return Err(OcrError::EngineConfiguration(format!(
                    "{key} must be a local model directory"
                )));
            }
            Ok(path)
        };
        Ok(Self {
            python: std::env::var_os("DOCFORGE_PADDLE_PYTHON").unwrap_or_else(|| {
                OsString::from(if cfg!(windows) { "python" } else { "python3" })
            }),
            detector: directory("DOCFORGE_PADDLE_DETECT_DIR")?,
            recognizer: directory("DOCFORGE_PADDLE_RECOGNIZE_DIR")?,
            detector_name: required("DOCFORGE_PADDLE_DETECT_MODEL")?,
            recognizer_name: required("DOCFORGE_PADDLE_RECOGNIZE_MODEL")?,
            cancel,
        })
    }
}

#[derive(serde::Deserialize)]
struct PaddleLine {
    text: String,
    confidence: f32,
    bbox: [f32; 4],
}

fn parse_paddle_lines(
    output: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<OcrParagraph>, OcrError> {
    if width == 0 || height == 0 {
        return Err(OcrError::InvalidDimensions);
    }
    let lines: Vec<PaddleLine> = serde_json::from_slice(output)
        .map_err(|error| OcrError::InvalidEngineOutput(error.to_string()))?;
    let mut words = Vec::new();
    for (index, line) in lines.into_iter().enumerate() {
        if line.text.trim().is_empty() {
            continue;
        }
        if !(0.0..=1.0).contains(&line.confidence)
            || !line.bbox.iter().all(|coordinate| coordinate.is_finite())
        {
            return Err(OcrError::InvalidEngineOutput(
                "invalid PaddleOCR box or score".into(),
            ));
        }
        let [x0, y0, x1, y1] = line.bbox;
        let bbox = BBox::new(
            (x0 / width as f32).clamp(0.0, 1.0),
            (y0 / height as f32).clamp(0.0, 1.0),
            (x1 / width as f32).clamp(0.0, 1.0),
            (y1 / height as f32).clamp(0.0, 1.0),
        );
        if bbox.area() <= 0.0 {
            continue;
        }
        words.push(OcrWord {
            text: line.text,
            confidence: line.confidence * 100.0,
            bbox,
            page_num: 1,
            block_num: index as u32 + 1,
            paragraph_num: 1,
            line_num: 1,
            word_num: 1,
        });
    }
    Ok(group_ocr_words(&words))
}

impl OcrEngine for PaddleOcr {
    fn recognize(
        &self,
        image_path: &Path,
        width: u32,
        height: u32,
        _language: &str,
    ) -> Result<Vec<OcrParagraph>, OcrError> {
        let mut command = Command::new(&self.python);
        command
            .args(["-c", PADDLE_SCRIPT])
            .arg(&self.detector)
            .arg(&self.recognizer)
            .arg(&self.detector_name)
            .arg(&self.recognizer_name)
            .arg(image_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (status, output, stderr) = run_ocr_process(
            command,
            &self.python,
            Duration::from_secs(300),
            self.cancel.as_ref(),
        )?;
        if !status.success() {
            return Err(OcrError::ProcessFailed {
                code: status.code(),
                stderr,
            });
        }
        parse_paddle_lines(&output, width, height)
    }
}

pub fn selected_ocr_engine() -> String {
    std::env::var("DOCFORGE_OCR_ENGINE")
        .unwrap_or_else(|_| "tesseract".to_string())
        .to_ascii_lowercase()
}

pub fn configured_ocr_engine(
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Box<dyn OcrEngine>, OcrError> {
    match selected_ocr_engine().as_str() {
        "tesseract" => Ok(Box::new(match cancel {
            Some(flag) => TesseractCli::new().with_cancel(flag),
            None => TesseractCli::new(),
        })),
        "paddleocr" => Ok(Box::new(PaddleOcr::from_environment(cancel)?)),
        name => Err(OcrError::EngineConfiguration(format!(
            "unsupported OCR engine {name}; use tesseract or paddleocr"
        ))),
    }
}

fn read_pipe<R>(mut pipe: R) -> JoinHandle<io::Result<Vec<u8>>>
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes)?;
        Ok(bytes)
    })
}

fn join_pipe(reader: JoinHandle<io::Result<Vec<u8>>>) -> Result<Vec<u8>, OcrError> {
    reader
        .join()
        .map_err(|_| OcrError::Io(io::Error::other("Tesseract output reader panicked")))?
        .map_err(OcrError::Io)
}

fn looks_like_missing_language_data(stderr: &str) -> bool {
    let stderr = stderr.to_ascii_lowercase();
    stderr.contains("error opening data file")
        || stderr.contains("failed loading language")
        || stderr.contains("couldn't load any languages")
        || stderr.contains("could not initialize tesseract")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
5\t1\t1\t1\t1\t1\t10\t20\t30\t10\t92.5\tHello\n\
5\t1\t1\t1\t1\t2\t45\t20\t25\t10\t88.0\tworld\n\
5\t1\t1\t1\t2\t1\t10\t40\t24\t10\t90.0\tsecond\n\
5\t1\t1\t1\t2\t2\t40\t40\t20\t10\t87.0\tline\n\
5\t1\t2\t1\t1\t1\t90\t90\t40\t20\t95.0\tBlock\n\
4\t1\t1\t1\t1\t0\t0\t0\t100\t100\t-1\t\n";

    #[test]
    fn maps_bcp47_tags_and_deduplicates_languages() {
        assert_eq!(map_tesseract_languages("ru,en").unwrap(), "rus+eng");
        assert_eq!(
            map_tesseract_languages("ru-RU,en-US,ru").unwrap(),
            "rus+eng"
        );
        assert_eq!(map_tesseract_languages("zh-Hant").unwrap(), "chi_tra");
        assert_eq!(map_tesseract_languages("zh-CN").unwrap(), "chi_sim");
        assert!(matches!(
            map_tesseract_languages("xx-ZZ"),
            Err(OcrError::UnsupportedLanguage(_))
        ));
    }

    #[test]
    fn parses_word_tsv_and_normalizes_clipped_bboxes() {
        let words = parse_tesseract_tsv(TSV, 100, 100).unwrap();
        assert_eq!(words.len(), 5);
        assert_eq!(words[0].text, "Hello");
        assert!((words[0].bbox.x0 - 0.1).abs() < 1e-6);
        assert!((words[0].bbox.y0 - 0.2).abs() < 1e-6);
        assert!((words[0].bbox.x1 - 0.4).abs() < 1e-6);
        assert!((words[0].bbox.y1 - 0.3).abs() < 1e-6);
        assert_eq!(words[4].bbox.x1, 1.0);
        assert_eq!(words[4].bbox.y1, 1.0);
    }

    #[test]
    fn groups_words_into_lines_and_paragraphs() {
        let words = parse_tesseract_tsv(TSV, 100, 100).unwrap();
        let paragraphs = group_ocr_words(&words);
        assert_eq!(paragraphs.len(), 2);
        assert_eq!(paragraphs[0].text, "Hello world\nsecond line");
        assert_eq!(paragraphs[0].lines.len(), 2);
        assert_eq!(paragraphs[0].lines[0].words.len(), 2);
        assert_eq!(paragraphs[0].bbox, BBox::new(0.1, 0.2, 0.7, 0.5));
        assert_eq!(paragraphs[1].text, "Block");
    }

    #[test]
    fn paddle_line_results_preserve_exact_text_confidence_and_boxes() {
        let output = br#"[{"text":"Local OCR line","confidence":0.72,"bbox":[10,20,90,40]}]"#;
        let paragraphs = parse_paddle_lines(output, 100, 100).unwrap();
        let word = &paragraphs[0].lines[0].words[0];
        assert_eq!(word.text, "Local OCR line");
        assert!((word.confidence - 72.0).abs() < 0.001);
        assert_eq!(word.bbox, BBox::new(0.1, 0.2, 0.9, 0.4));
        assert!(parse_paddle_lines(
            br#"[{"text":"bad","confidence":2,"bbox":[0,0,1,1]}]"#,
            100,
            100
        )
        .is_err());
    }

    #[test]
    fn cancelled_tesseract_run_returns_cancelled_without_spawning() {
        let flag = Arc::new(AtomicBool::new(true));
        let engine = TesseractCli::new().with_cancel(flag);
        let result = engine.recognize(Path::new("missing.png"), 10, 10, "eng");
        assert!(matches!(result, Err(OcrError::Cancelled)));
    }

    #[test]
    fn malformed_tsv_is_reported_without_panicking() {
        assert!(matches!(
            parse_tesseract_tsv("level\tpage_num\n5\t1\n", 100, 100),
            Err(OcrError::InvalidTsv { line: 2, .. })
        ));
        assert!(matches!(
            parse_tesseract_tsv("", 0, 100),
            Err(OcrError::InvalidDimensions)
        ));
    }

    #[test]
    fn missing_tesseract_executable_is_reported() {
        let missing =
            std::env::temp_dir().join(format!("docforge-missing-tesseract-{}", std::process::id()));
        let engine = TesseractCli::with_program(missing.into_os_string());
        assert!(matches!(
            engine.recognize(Path::new("missing.png"), 10, 10, "en"),
            Err(OcrError::ToolNotFound { .. })
        ));
    }

    #[test]
    fn missing_language_data_diagnostic_is_recognized() {
        assert!(looks_like_missing_language_data(
            "Error opening data file. Failed loading language 'rus'."
        ));
    }
}
