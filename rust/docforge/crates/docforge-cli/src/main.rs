#![forbid(unsafe_code)]

//! Интерфейс командной строки DocForge.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand, ValueEnum};
use docforge_core::{
    compare_documents, digitize_path, extract_pdf, image_similarity, load_raster_page, page_count,
    page_texts, read_docx, render_page, write_docx, write_epub, write_searchable_pdf, CompareError,
    ComparisonReport, DiffSummary, DigitizeError, DocumentSpec, IngestError, OcrError,
    PageComparison, PageCounts, PageSimilarity, SearchablePdfError, COMPARE_PAGE_RENDER_WIDTH,
};

mod web;

const EXTERNAL_TOOL_TIMEOUT: Duration = Duration::from_secs(120);
const COMMAND_POLL_INTERVAL: Duration = Duration::from_millis(50);
static TEMP_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, PartialEq, Eq)]
enum ExternalToolError {
    NotFound,
    Failed(Option<i32>),
    TimedOut,
    Io(String),
    OutputMissing(PathBuf),
}

impl fmt::Display for ExternalToolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("программа не найдена в PATH"),
            Self::Failed(Some(code)) => write!(formatter, "процесс завершился с кодом {code}"),
            Self::Failed(None) => formatter.write_str("процесс завершился без кода успеха"),
            Self::TimedOut => formatter.write_str("истекло время ожидания"),
            Self::Io(message) => formatter.write_str(message),
            Self::OutputMissing(path) => {
                write!(
                    formatter,
                    "ожидаемый выходной файл не создан: {}",
                    path.display()
                )
            }
        }
    }
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn create(prefix: &str) -> std::io::Result<Self> {
        for _ in 0..100 {
            let sequence = TEMP_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("{prefix}-{}-{sequence}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "unable to allocate a unique temporary directory",
        ))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_external_command(command: &mut Command, timeout: Duration) -> Result<(), ExternalToolError> {
    run_external_command_with_stdio(command, timeout, Stdio::inherit(), Stdio::inherit())
}

fn run_external_command_with_stdio(
    command: &mut Command,
    timeout: Duration,
    stdout: Stdio,
    stderr: Stdio,
) -> Result<(), ExternalToolError> {
    command.stdout(stdout).stderr(stderr);
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ExternalToolError::NotFound
        } else {
            ExternalToolError::Io(error.to_string())
        }
    })?;
    let started = Instant::now();

    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(ExternalToolError::Failed(status.code())),
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ExternalToolError::TimedOut);
            }
            Ok(None) => thread::sleep(COMMAND_POLL_INTERVAL),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ExternalToolError::Io(error.to_string()));
            }
        }
    }
}

fn external_tool_error_exit_code(error: &ExternalToolError) -> u8 {
    match error {
        ExternalToolError::NotFound => 2,
        _ => 1,
    }
}

fn report_external_tool_error(tool: &str, error: ExternalToolError) -> ExitCode {
    let code = external_tool_error_exit_code(&error);
    match &error {
        ExternalToolError::NotFound => {
            eprintln!("Ошибка: программа «{tool}» не найдена в PATH.");
        }
        _ => eprintln!("Ошибка запуска {tool}: {error}"),
    }
    ExitCode::from(code)
}

/// DocForge — локальная работа с документами.
#[derive(Debug, Parser)]
#[command(
    name = "docforge",
    version,
    about = "Оцифровка, конвертация, редактирование и сравнение документов",
    arg_required_else_help = true
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Конвертировать документ.
    Convert {
        /// PDF для EPUB/DOCX или DOCX для PDF.
        file: PathBuf,

        /// Выходной формат.
        #[arg(long, value_enum)]
        to: ConvertFormat,

        /// Путь выходного файла (по умолчанию — рядом с исходником).
        #[arg(long)]
        out: Option<PathBuf>,

        /// Разрешение для будущих растровых конвертеров (сейчас не используется).
        #[arg(long, default_value_t = 200)]
        dpi: u16,

        /// Язык содержимого документа (BCP-47, например ru или en).
        #[arg(long, default_value = "und")]
        lang: String,
    },

    /// Показать сводку или текстовый слой PDF.
    Inspect {
        /// Исходный PDF-файл.
        file: PathBuf,

        /// Вывести извлечённый текст постранично.
        #[arg(long)]
        text: bool,
    },

    /// Распознать PDF, изображение или каталог изображений.
    Digitize {
        /// Исходный PDF, изображение или каталог изображений.
        file: PathBuf,

        /// Выходной формат.
        #[arg(long, value_enum)]
        to: DigitizeFormat,

        /// Путь выходного файла.
        #[arg(long)]
        out: Option<PathBuf>,

        /// Языки распознавания.
        #[arg(long, default_value = "ru,en")]
        lang: String,

        /// Разрешение рендера.
        #[arg(long, default_value_t = docforge_core::DEFAULT_DPI)]
        dpi: u16,
    },

    /// Сравнить два документа.
    Compare {
        /// Первый документ.
        a: PathBuf,

        /// Второй документ.
        b: PathBuf,

        /// Вывести результат в JSON.
        #[arg(long)]
        json: bool,

        /// Сохранить HTML-отчёт.
        #[arg(long)]
        report: Option<PathBuf>,

        /// Сравнить изображения страниц.
        #[arg(long)]
        pages: bool,
    },

    /// Открыть документ в веб-редакторе.
    Edit {
        /// Исходный документ.
        file: PathBuf,

        /// Порт локального HTTP-сервера.
        #[arg(long, default_value_t = 8765)]
        port: u16,

        /// Каталог локальных данных (по умолчанию DOCFORGE_DATA_DIR или каталог данных пользователя).
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },

    /// Запустить локальный веб-интерфейс.
    Ui {
        /// Порт локального HTTP-сервера.
        #[arg(long, default_value_t = 8765)]
        port: u16,

        /// Каталог локальных данных (по умолчанию DOCFORGE_DATA_DIR или каталог данных пользователя).
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },

    /// Проверить EPUB через EPUBCheck.
    EpubCheck {
        /// Файл EPUB.
        file: PathBuf,
    },
}

/// Поддерживаемые целевые форматы конвертации.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ConvertFormat {
    Epub,
    Docx,
    Pdf,
}

/// Поддерживаемые выходные форматы оцифровки.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum DigitizeFormat {
    Pdf,
    Docx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompareInputKind {
    Pdf,
    Docx,
    Raster,
}

#[derive(Debug)]
enum PageSource {
    Pdf(PathBuf),
    Raster(PathBuf),
}

#[derive(Debug)]
struct ResolvedPageSource {
    source: PageSource,
    page_count: usize,
}

fn validate_input_file(path: &Path, extension: &str) -> Result<(), ExitCode> {
    match path.try_exists() {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("Ошибка: файл не найден: {}", path.display());
            return Err(ExitCode::from(3));
        }
        Err(error) => {
            eprintln!("Ошибка проверки файла «{}»: {error}", path.display());
            return Err(ExitCode::FAILURE);
        }
    }

    if !path.is_file() {
        eprintln!(
            "Ошибка: ожидается файл .{extension}, получен не файл: {}",
            path.display()
        );
        return Err(ExitCode::from(3));
    }
    if !path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
    {
        eprintln!(
            "Ошибка: ожидается входной файл .{extension}: {}",
            path.display()
        );
        return Err(ExitCode::from(3));
    }

    Ok(())
}

fn validate_pdf_input(path: &Path) -> Result<(), ExitCode> {
    validate_input_file(path, "pdf")
}

fn validate_compare_input(path: &Path, pages: bool) -> Result<CompareInputKind, ExitCode> {
    match path.try_exists() {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("Ошибка: файл для сравнения не найден: {}", path.display());
            return Err(ExitCode::from(3));
        }
        Err(error) => {
            eprintln!("Ошибка проверки файла «{}»: {error}", path.display());
            return Err(ExitCode::FAILURE);
        }
    }
    if !path.is_file() {
        eprintln!("Ошибка: для сравнения требуется файл: {}", path.display());
        return Err(ExitCode::from(3));
    }

    let extension = path
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match extension.as_str() {
        "pdf" => Ok(CompareInputKind::Pdf),
        "docx" => Ok(CompareInputKind::Docx),
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" if pages => {
            Ok(CompareInputKind::Raster)
        }
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" => {
            eprintln!(
                "Ошибка: растровые изображения поддерживаются только с флагом --pages: {}",
                path.display()
            );
            Err(ExitCode::from(3))
        }
        _ => {
            eprintln!(
                "Ошибка: неподдерживаемый формат сравнения для «{}» (ожидается PDF или DOCX{}).",
                path.display(),
                if pages {
                    ", либо изображение с --pages"
                } else {
                    ""
                }
            );
            Err(ExitCode::from(3))
        }
    }
}

fn load_compare_document(input: &Path, kind: CompareInputKind) -> Result<DocumentSpec, ExitCode> {
    match kind {
        CompareInputKind::Pdf => extract_pdf(input, "und").map_err(report_ingest_error),
        CompareInputKind::Docx => read_docx(input, "und").map_err(|error| {
            eprintln!("Ошибка чтения DOCX «{}»: {error}", input.display());
            ExitCode::FAILURE
        }),
        CompareInputKind::Raster => {
            let title = input
                .file_stem()
                .or_else(|| input.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "Raster image".to_string());
            Ok(DocumentSpec::new(title, "und"))
        }
    }
}

fn report_ingest_error(error: IngestError) -> ExitCode {
    let code = match &error {
        IngestError::FileNotFound(_) => 3,
        IngestError::Bind(_) => 2,
        _ => 1,
    };
    eprintln!("Ошибка чтения PDF: {error}");
    ExitCode::from(code)
}

fn compare_error_exit_code(error: &CompareError) -> u8 {
    match error {
        CompareError::Ingest(IngestError::FileNotFound(_)) => 3,
        CompareError::Ingest(IngestError::Bind(_)) => 2,
        _ => 1,
    }
}

fn report_compare_error(error: CompareError) -> ExitCode {
    let code = compare_error_exit_code(&error);
    eprintln!("Ошибка сравнения страниц: {error}");
    ExitCode::from(code)
}

fn convert_docx_to_pdf_with_program(
    input: &Path,
    output: &Path,
    program: &OsStr,
    timeout: Duration,
) -> Result<(), ExternalToolError> {
    let temporary = TempDirectory::create("docforge-soffice")
        .map_err(|error| ExternalToolError::Io(error.to_string()))?;
    let profile = temporary.path().join("profile");
    fs::create_dir_all(&profile).map_err(|error| ExternalToolError::Io(error.to_string()))?;
    let mut command = Command::new(program);
    command
        .arg(format!("-env:UserInstallation={}", file_url(&profile)))
        .arg("--headless")
        .arg("--convert-to")
        .arg("pdf")
        .arg("--outdir")
        .arg(temporary.path())
        .arg(input);
    // LibreOffice writes a success banner to stdout; keep it off the CLI stdout
    // so `compare --json` remains a single valid JSON document.
    run_external_command_with_stdio(&mut command, timeout, Stdio::null(), Stdio::inherit())?;

    let mut generated =
        temporary.path().join(input.file_name().ok_or_else(|| {
            ExternalToolError::Io("DOCX input path has no file name".to_string())
        })?);
    generated.set_extension("pdf");
    if !generated.is_file() {
        return Err(ExternalToolError::OutputMissing(generated));
    }
    fs::copy(&generated, output).map_err(|error| ExternalToolError::Io(error.to_string()))?;
    Ok(())
}

fn file_url(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let path = path
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F");
    if cfg!(windows) {
        format!("file:///{path}")
    } else {
        format!("file://{path}")
    }
}

fn resolve_page_source(
    input: &Path,
    kind: CompareInputKind,
    temporary: &TempDirectory,
    label: &str,
    soffice_program: &OsStr,
) -> Result<ResolvedPageSource, ExitCode> {
    match kind {
        CompareInputKind::Pdf => {
            let count = page_count(input).map_err(report_ingest_error)?;
            Ok(ResolvedPageSource {
                source: PageSource::Pdf(input.to_path_buf()),
                page_count: count,
            })
        }
        CompareInputKind::Docx => {
            let pdf_path = temporary.path().join(format!("{label}.pdf"));
            convert_docx_to_pdf_with_program(
                input,
                &pdf_path,
                soffice_program,
                EXTERNAL_TOOL_TIMEOUT,
            )
            .map_err(|error| report_external_tool_error("LibreOffice (soffice)", error))?;
            let count = page_count(&pdf_path).map_err(report_ingest_error)?;
            Ok(ResolvedPageSource {
                source: PageSource::Pdf(pdf_path),
                page_count: count,
            })
        }
        CompareInputKind::Raster => {
            let raster = load_raster_page(input).map_err(report_compare_error)?;
            image_similarity(&raster, &raster).map_err(report_compare_error)?;
            Ok(ResolvedPageSource {
                source: PageSource::Raster(input.to_path_buf()),
                page_count: 1,
            })
        }
    }
}

fn compare_resolved_pages(
    a: &ResolvedPageSource,
    b: &ResolvedPageSource,
) -> Result<PageComparison, ExitCode> {
    let page_counts = PageCounts {
        a: a.page_count,
        b: b.page_count,
    };
    let common_pages = page_counts.a.min(page_counts.b);
    let mut pages = Vec::with_capacity(common_pages);

    for index in 0..common_pages {
        let before = match &a.source {
            PageSource::Pdf(path) => {
                render_page(path, index, COMPARE_PAGE_RENDER_WIDTH).map_err(report_ingest_error)?
            }
            PageSource::Raster(path) => load_raster_page(path).map_err(report_compare_error)?,
        };
        let after = match &b.source {
            PageSource::Pdf(path) => {
                render_page(path, index, COMPARE_PAGE_RENDER_WIDTH).map_err(report_ingest_error)?
            }
            PageSource::Raster(path) => load_raster_page(path).map_err(report_compare_error)?,
        };
        let similarity = image_similarity(&before, &after).map_err(report_compare_error)?;
        pages.push(PageSimilarity::from_ratio(index + 1, similarity));
    }

    Ok(PageComparison { page_counts, pages })
}

fn run_docx_to_pdf(input: &Path, output: Option<PathBuf>) -> ExitCode {
    if let Err(code) = validate_input_file(input, "docx") {
        return code;
    }
    let output = output.unwrap_or_else(|| default_output_path(input, "pdf"));
    if paths_refer_to_same_file(input, &output) {
        eprintln!("Ошибка: выходной файл не должен перезаписывать исходный DOCX.");
        return ExitCode::from(3);
    }

    let soffice = docforge_core::tools::libreoffice_program();
    match convert_docx_to_pdf_with_program(
        input,
        &output,
        soffice.as_os_str(),
        EXTERNAL_TOOL_TIMEOUT,
    ) {
        Ok(()) => {
            println!("PDF создан: {}", output.display());
            ExitCode::SUCCESS
        }
        Err(error) => report_external_tool_error("LibreOffice (soffice)", error),
    }
}

fn run_epub_check(input: &Path) -> ExitCode {
    if let Err(code) = validate_input_file(input, "epub") {
        return code;
    }
    let (program, arguments) = docforge_core::tools::epubcheck_invocation(input);
    let mut command = Command::new(program);
    command.args(arguments);
    match run_external_command(&mut command, EXTERNAL_TOOL_TIMEOUT) {
        Ok(()) => {
            println!("EPUBCheck: ошибок не найдено.");
            ExitCode::SUCCESS
        }
        Err(error) => report_external_tool_error("EPUBCheck (epubcheck)", error),
    }
}

fn run_convert(
    input: &Path,
    target: ConvertFormat,
    output: Option<PathBuf>,
    language: &str,
) -> ExitCode {
    if matches!(target, ConvertFormat::Pdf) {
        return run_docx_to_pdf(input, output);
    }

    if let Err(code) = validate_pdf_input(input) {
        return code;
    }

    let extension = match target {
        ConvertFormat::Epub => "epub",
        ConvertFormat::Docx => "docx",
        ConvertFormat::Pdf => unreachable!("PDF output returned above"),
    };
    let output = output.unwrap_or_else(|| default_output_path(input, extension));
    if paths_refer_to_same_file(input, &output) {
        eprintln!("Ошибка: выходной файл не должен перезаписывать исходный PDF.");
        return ExitCode::from(3);
    }

    let document = match extract_pdf(input, language) {
        Ok(document) => document,
        Err(error) => return report_ingest_error(error),
    };
    let (format_name, bytes) = match target {
        ConvertFormat::Epub => match write_epub(&document) {
            Ok(bytes) => ("EPUB", bytes),
            Err(error) => {
                eprintln!("Ошибка сборки EPUB: {error}");
                return ExitCode::FAILURE;
            }
        },
        ConvertFormat::Docx => match write_docx(&document) {
            Ok(bytes) => ("DOCX", bytes),
            Err(error) => {
                eprintln!("Ошибка сборки DOCX: {error}");
                return ExitCode::FAILURE;
            }
        },
        ConvertFormat::Pdf => unreachable!("PDF output returned above"),
    };
    if let Err(error) = std::fs::write(&output, bytes) {
        eprintln!("Ошибка записи «{}»: {error}", output.display());
        return ExitCode::FAILURE;
    }

    println!("{format_name} создан: {}", output.display());
    ExitCode::SUCCESS
}

fn digitize_error_exit_code(error: &DigitizeError) -> u8 {
    match error {
        DigitizeError::InputNotFound(_)
        | DigitizeError::InvalidInput(_)
        | DigitizeError::UnsupportedFormat(_)
        | DigitizeError::InvalidDpi(_)
        | DigitizeError::Ocr(OcrError::UnsupportedLanguage(_)) => 3,
        DigitizeError::Ingest(IngestError::Bind(_))
        | DigitizeError::Ocr(OcrError::ToolNotFound { .. })
        | DigitizeError::Ocr(OcrError::LanguageDataMissing { .. })
        | DigitizeError::Ocr(OcrError::EngineConfiguration(_)) => 2,
        _ => 1,
    }
}

fn report_digitize_error(error: DigitizeError) -> ExitCode {
    let code = digitize_error_exit_code(&error);
    eprintln!("Ошибка оцифровки: {error}");
    ExitCode::from(code)
}

fn searchable_pdf_error_exit_code(error: &SearchablePdfError) -> u8 {
    match error {
        SearchablePdfError::FontNotFound | SearchablePdfError::UnsupportedFont(_) => 2,
        SearchablePdfError::FontIo { source, .. }
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            2
        }
        _ => 1,
    }
}

fn report_searchable_pdf_error(error: SearchablePdfError) -> ExitCode {
    if searchable_pdf_error_exit_code(&error) == 2 {
        eprintln!("Ошибка searchable PDF: {error}. Установите TTF-шрифт с кириллицей или задайте DOCFORGE_FONT_PATH.");
        ExitCode::from(2)
    } else {
        eprintln!("Ошибка сборки searchable PDF: {error}");
        ExitCode::FAILURE
    }
}

fn default_digitize_output(input: &Path, target: DigitizeFormat) -> PathBuf {
    let extension = match target {
        DigitizeFormat::Pdf => "pdf",
        DigitizeFormat::Docx => "docx",
    };
    if input.is_dir() {
        let name = input
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "digitized".into());
        let parent = input
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        return parent.join(format!("{name}.{extension}"));
    }
    if matches!(target, DigitizeFormat::Pdf)
        && input
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("pdf"))
    {
        let stem = input
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "document".into());
        let parent = input
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        return parent.join(format!("{stem}-searchable.pdf"));
    }
    default_output_path(input, extension)
}

fn run_digitize(
    input: &Path,
    target: DigitizeFormat,
    output: Option<PathBuf>,
    language: &str,
    dpi: u16,
) -> ExitCode {
    let output = output.unwrap_or_else(|| default_digitize_output(input, target));
    let engine = match docforge_core::ocr::configured_ocr_engine(None) {
        Ok(engine) => engine,
        Err(error) => return report_digitize_error(error.into()),
    };
    let document = match digitize_path(input, &output, language, dpi, engine.as_ref()) {
        Ok(document) => document,
        Err(error) => return report_digitize_error(error),
    };
    let page_count = document.page_count();

    let (format_name, bytes) = match target {
        DigitizeFormat::Pdf => match write_searchable_pdf(&document) {
            Ok(bytes) => ("searchable PDF", bytes),
            Err(error) => return report_searchable_pdf_error(error),
        },
        DigitizeFormat::Docx => match write_docx(&document) {
            Ok(bytes) => ("DOCX", bytes),
            Err(error) => {
                eprintln!("Ошибка сборки DOCX из OCR: {error}");
                return ExitCode::FAILURE;
            }
        },
    };
    if let Err(error) = fs::write(&output, bytes) {
        eprintln!("Ошибка записи «{}»: {error}", output.display());
        return ExitCode::FAILURE;
    }

    println!(
        "{format_name} создан: {} (страниц: {page_count})",
        output.display()
    );
    ExitCode::SUCCESS
}

fn run_inspect(input: &Path, show_text: bool) -> ExitCode {
    if let Err(code) = validate_pdf_input(input) {
        return code;
    }

    let pages = match page_texts(input) {
        Ok(pages) => pages,
        Err(error) => return report_ingest_error(error),
    };

    if show_text {
        for page in &pages {
            println!(
                "--- Страница {} ({:.1} × {:.1} pt) ---",
                page.index + 1,
                page.width_pt,
                page.height_pt
            );
            println!("{}", page.text.trim());
        }
    } else {
        let pages_with_text = pages
            .iter()
            .filter(|page| !page.text.trim().is_empty())
            .count();
        let character_count = pages
            .iter()
            .map(|page| page.text.chars().count())
            .sum::<usize>();
        println!("Файл: {}", input.display());
        println!("Страниц: {}", pages.len());
        println!("Страниц с текстом: {pages_with_text}");
        println!("Символов текстового слоя: {character_count}");
    }

    ExitCode::SUCCESS
}

fn validate_compare_report_path(path: &Path, a: &Path, b: &Path) -> Result<(), ExitCode> {
    if path.as_os_str().is_empty() || path.file_name().is_none() {
        eprintln!("Ошибка: требуется корректный путь HTML-отчёта.");
        return Err(ExitCode::from(3));
    }
    if paths_refer_to_same_file(path, a) || paths_refer_to_same_file(path, b) {
        eprintln!("Ошибка: HTML-отчёт не должен перезаписывать входной документ.");
        return Err(ExitCode::from(3));
    }
    if path.is_dir() {
        eprintln!(
            "Ошибка: путь HTML-отчёта указывает на каталог: {}",
            path.display()
        );
        return Err(ExitCode::FAILURE);
    }
    Ok(())
}

fn run_compare(
    a: &Path,
    b: &Path,
    json: bool,
    report_path: Option<PathBuf>,
    pages: bool,
) -> ExitCode {
    if let Some(path) = &report_path {
        if let Err(code) = validate_compare_report_path(path, a, b) {
            return code;
        }
    }

    let kind_a = match validate_compare_input(a, pages) {
        Ok(kind) => kind,
        Err(code) => return code,
    };
    let kind_b = match validate_compare_input(b, pages) {
        Ok(kind) => kind,
        Err(code) => return code,
    };
    let document_a = match load_compare_document(a, kind_a) {
        Ok(document) => document,
        Err(code) => return code,
    };
    let document_b = match load_compare_document(b, kind_b) {
        Ok(document) => document,
        Err(code) => return code,
    };

    if kind_a == CompareInputKind::Pdf && !has_text(&document_a) {
        eprintln!("Предупреждение: у PDF A нет извлекаемого текстового слоя; оценка сходства текста недоступна до OCR.");
    }
    if kind_b == CompareInputKind::Pdf && !has_text(&document_b) {
        eprintln!("Предупреждение: у PDF B нет извлекаемого текстового слоя; оценка сходства текста недоступна до OCR.");
    }

    let diff = compare_documents(&document_a, &document_b);
    let page_comparison = if pages {
        let temporary = match TempDirectory::create("docforge-compare") {
            Ok(directory) => directory,
            Err(error) => {
                eprintln!("Ошибка создания временного каталога для сравнения страниц: {error}");
                return ExitCode::FAILURE;
            }
        };
        let soffice = docforge_core::tools::libreoffice_program();
        let source_a = match resolve_page_source(a, kind_a, &temporary, "a", soffice.as_os_str()) {
            Ok(source) => source,
            Err(code) => return code,
        };
        let source_b = match resolve_page_source(b, kind_b, &temporary, "b", soffice.as_os_str()) {
            Ok(source) => source,
            Err(code) => return code,
        };
        match compare_resolved_pages(&source_a, &source_b) {
            Ok(comparison) => Some(comparison),
            Err(code) => return code,
        }
    } else {
        None
    };

    let result = ComparisonReport {
        a: a.to_string_lossy().into_owned(),
        b: b.to_string_lossy().into_owned(),
        diff,
        pages: page_comparison
            .as_ref()
            .map(|comparison| comparison.pages.clone()),
        page_counts: page_comparison
            .as_ref()
            .map(|comparison| comparison.page_counts),
    };

    if let Some(path) = &report_path {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if let Err(error) = fs::create_dir_all(parent) {
            eprintln!(
                "Ошибка создания каталога HTML-отчёта «{}»: {error}",
                parent.display()
            );
            return ExitCode::FAILURE;
        }
        if let Err(error) = fs::write(path, result.to_html()) {
            eprintln!("Ошибка записи HTML-отчёта «{}»: {error}", path.display());
            return ExitCode::FAILURE;
        }
    }

    if json {
        match result.to_json() {
            Ok(serialized) => println!("{serialized}"),
            Err(error) => {
                eprintln!("Ошибка сериализации результата сравнения: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        print_compare_summary(
            a,
            b,
            &result.diff.summary,
            page_comparison.as_ref(),
            report_path.as_deref(),
        );
    }
    ExitCode::SUCCESS
}

fn has_text(document: &DocumentSpec) -> bool {
    document
        .pages
        .iter()
        .flat_map(|page| page.blocks.iter())
        .any(|block| !block.text.trim().is_empty())
}

fn print_compare_summary(
    a: &Path,
    b: &Path,
    summary: &DiffSummary,
    pages: Option<&PageComparison>,
    report_path: Option<&Path>,
) {
    println!("Сравнение: {} ↔ {}", a.display(), b.display());
    let similarity = summary.similarity_percent.map_or_else(
        || "недоступно — отсутствует извлекаемый текст; выполните OCR".to_string(),
        |score| format!("{score:.1}%"),
    );
    println!(
        "Сходство текста: {} (равных: {}, добавлено: {}, удалено: {}, изменено: {})",
        similarity, summary.equal, summary.added, summary.removed, summary.changed
    );
    if let Some(comparison) = pages {
        let counts = comparison.page_counts;
        let common = counts.a.min(counts.b);
        println!(
            "Страниц: A — {}, B — {}; попарно сравнено — {}; только в A — {}, только в B — {}.",
            counts.a,
            counts.b,
            common,
            counts.a.saturating_sub(common),
            counts.b.saturating_sub(common)
        );
        for page in comparison.pages.iter().take(20) {
            println!("  Страница {}: {:.1}%", page.page, page.similarity);
        }
        if comparison.pages.len() > 20 {
            println!("  … ещё {} страниц", comparison.pages.len() - 20);
        }
    }
    if let Some(path) = report_path {
        println!("HTML-отчёт: {}", path.display());
    }
}

fn default_output_path(input: &Path, extension: &str) -> PathBuf {
    let mut output = input.to_path_buf();
    output.set_extension(extension);
    output
}

fn paths_refer_to_same_file(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }

    fn identity(path: &Path) -> Option<PathBuf> {
        if let Ok(path) = path.canonicalize() {
            return Some(path);
        }
        let file_name = path.file_name()?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        Some(parent.canonicalize().ok()?.join(file_name))
    }

    match (identity(left), identity(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Commands::Convert {
            file,
            to,
            out,
            lang,
            ..
        } => run_convert(&file, to, out, &lang),

        Commands::Inspect { file, text } => run_inspect(&file, text),

        Commands::Digitize {
            file,
            to,
            out,
            lang,
            dpi,
        } => run_digitize(&file, to, out, &lang, dpi),

        Commands::Compare {
            a,
            b,
            json,
            report,
            pages,
        } => run_compare(&a, &b, json, report, pages),

        Commands::Edit {
            file,
            port,
            data_dir,
        } => web::run_edit(&file, port, data_dir).await,

        Commands::EpubCheck { file } => run_epub_check(&file),

        Commands::Ui { port, data_dir } => {
            match docforge_server::run_with_options(port, data_dir).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Ошибка запуска сервера: {error}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_convert_command() {
        for (format, expected) in [
            ("epub", ConvertFormat::Epub),
            ("docx", ConvertFormat::Docx),
            ("pdf", ConvertFormat::Pdf),
        ] {
            let cli = Cli::try_parse_from(["docforge", "convert", "book.pdf", "--to", format])
                .expect("parse convert command");
            assert!(matches!(cli.command, Commands::Convert { to, .. } if to == expected));
        }
    }

    #[test]
    fn parses_digitize_command_options() {
        let cli = Cli::try_parse_from([
            "docforge",
            "digitize",
            "scan.pdf",
            "--to",
            "pdf",
            "--out",
            "searchable.pdf",
            "--lang",
            "ru,en",
            "--dpi",
            "300",
        ])
        .expect("parse digitize command");
        assert!(matches!(
            cli.command,
            Commands::Digitize {
                to: DigitizeFormat::Pdf,
                dpi: 300,
                lang,
                out: Some(_),
                ..
            } if lang == "ru,en"
        ));
    }

    #[test]
    fn parses_compare_with_json_report_and_page_flags() {
        let cli = Cli::try_parse_from([
            "docforge",
            "compare",
            "a.pdf",
            "b.pdf",
            "--json",
            "--report",
            "comparison.html",
            "--pages",
        ])
        .expect("parse compare command");
        assert!(matches!(
            cli.command,
            Commands::Compare {
                json: true,
                pages: true,
                report: Some(path),
                ..
            } if path == Path::new("comparison.html")
        ));
    }

    #[test]
    fn compare_missing_libreoffice_is_exit_code_two() {
        let temporary = TempDirectory::create("docforge-compare-missing-soffice").unwrap();
        let input = temporary.path().join("source.docx");
        fs::write(&input, b"placeholder").unwrap();
        let program = temporary.path().join("missing soffice executable");
        let result = resolve_page_source(
            &input,
            CompareInputKind::Docx,
            &temporary,
            "a",
            program.as_os_str(),
        );
        assert!(result.is_err(), "missing LibreOffice should be reported");
        assert_eq!(
            external_tool_error_exit_code(&ExternalToolError::NotFound),
            2
        );
    }

    #[test]
    fn compare_maps_input_and_image_errors_to_documented_codes() {
        assert_eq!(
            compare_error_exit_code(&CompareError::Ingest(IngestError::FileNotFound(
                PathBuf::from("missing.pdf"),
            ))),
            3
        );
        assert_eq!(
            compare_error_exit_code(&CompareError::InvalidImageDimensions),
            1
        );
    }

    #[test]
    fn parses_inspect_with_text_flag() {
        let cli = Cli::try_parse_from(["docforge", "inspect", "book.pdf", "--text"])
            .expect("parse inspect command");
        assert!(matches!(cli.command, Commands::Inspect { text: true, .. }));
    }

    #[test]
    fn chooses_epub_and_docx_extensions_for_default_output() {
        let input = Path::new("/tmp/book.pdf");
        assert_eq!(
            default_output_path(input, "epub"),
            PathBuf::from("/tmp/book.epub")
        );
        assert_eq!(
            default_output_path(input, "docx"),
            PathBuf::from("/tmp/book.docx")
        );
        assert_eq!(
            default_output_path(Path::new("/tmp/book.docx"), "pdf"),
            PathBuf::from("/tmp/book.pdf")
        );
    }

    #[test]
    fn digitize_default_output_does_not_overwrite_a_pdf_or_input_directory() {
        assert_eq!(
            default_digitize_output(Path::new("/tmp/book.pdf"), DigitizeFormat::Pdf),
            PathBuf::from("/tmp/book-searchable.pdf")
        );
        assert_eq!(
            default_digitize_output(Path::new("/tmp/scan.jpg"), DigitizeFormat::Pdf),
            PathBuf::from("/tmp/scan.pdf")
        );

        let temporary = TempDirectory::create("docforge-digitize-output-test").unwrap();
        let input_dir = temporary.path().join("scans");
        fs::create_dir(&input_dir).unwrap();
        assert_eq!(
            default_digitize_output(&input_dir, DigitizeFormat::Docx),
            temporary.path().join("scans.docx")
        );
    }

    #[test]
    fn digitize_exit_codes_match_input_tool_and_conversion_failures() {
        assert_eq!(
            digitize_error_exit_code(&DigitizeError::InputNotFound(PathBuf::from("missing.png"))),
            3
        );
        assert_eq!(
            digitize_error_exit_code(&DigitizeError::Ocr(OcrError::UnsupportedLanguage(
                "xx".into()
            ))),
            3
        );
        assert_eq!(
            digitize_error_exit_code(&DigitizeError::Ocr(OcrError::ToolNotFound {
                program: "tesseract".into(),
                source: std::io::Error::new(std::io::ErrorKind::NotFound, "missing"),
            })),
            2
        );
        assert_eq!(
            searchable_pdf_error_exit_code(&SearchablePdfError::FontNotFound),
            2
        );
    }

    #[test]
    fn rejects_unsupported_format() {
        let result = Cli::try_parse_from(["docforge", "convert", "book.pdf", "--to", "unknown"]);
        assert!(result.is_err());
    }

    #[test]
    fn ui_uses_default_port_and_accepts_data_directory() {
        let cli = Cli::try_parse_from(["docforge", "ui"]).expect("parse ui command");
        assert!(matches!(
            cli.command,
            Commands::Ui {
                port: 8765,
                data_dir: None
            }
        ));
        let cli = Cli::try_parse_from([
            "docforge",
            "ui",
            "--port",
            "9001",
            "--data-dir",
            "local-data",
        ])
        .expect("parse ui options");
        assert!(matches!(
            cli.command,
            Commands::Ui {
                port: 9001,
                data_dir: Some(path)
            } if path == Path::new("local-data")
        ));
    }

    #[test]
    fn edit_accepts_file_and_server_options() {
        let cli = Cli::try_parse_from([
            "docforge",
            "edit",
            "book.pdf",
            "--port",
            "9002",
            "--data-dir",
            "local-data",
        ])
        .expect("parse edit command");
        assert!(matches!(
            cli.command,
            Commands::Edit {
                file,
                port: 9002,
                data_dir: Some(data_dir)
            } if file == Path::new("book.pdf") && data_dir == Path::new("local-data")
        ));
    }

    #[test]
    fn missing_external_program_is_reported_explicitly() {
        let path = std::env::temp_dir().join(format!(
            "docforge-missing-tool-{}-{}",
            std::process::id(),
            TEMP_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut command = Command::new(path);
        assert_eq!(
            run_external_command(&mut command, Duration::from_secs(1)),
            Err(ExternalToolError::NotFound)
        );
    }

    #[cfg(unix)]
    #[test]
    fn libreoffice_receives_path_arguments_without_shell_interpolation() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = TempDirectory::create("docforge-soffice-test").unwrap();
        let input = temporary.path().join("document.v2 with spaces.docx");
        let output = temporary.path().join("output with spaces.pdf");
        let program = temporary.path().join("fake soffice");
        fs::write(&input, b"test DOCX").unwrap();
        fs::write(
            &program,
            "#!/bin/sh\noutdir=\ninput=\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"--outdir\" ]; then shift; outdir=\"$1\"; else input=\"$1\"; fi\n  shift\ndone\nfilename=${input##*/}\nfilename=${filename%.docx}\nprintf 'fake PDF bytes' > \"$outdir/$filename.pdf\"\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();

        convert_docx_to_pdf_with_program(
            &input,
            &output,
            program.as_os_str(),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(fs::read(output).unwrap(), b"fake PDF bytes");
    }
}
