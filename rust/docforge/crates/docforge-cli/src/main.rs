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
    digitize_path, extract_pdf, page_texts, write_docx, write_epub, write_searchable_pdf,
    DigitizeError, IngestError, OcrError, SearchablePdfError, TesseractCli,
};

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
    command.stdout(Stdio::inherit()).stderr(Stdio::inherit());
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

fn report_external_tool_error(tool: &str, error: ExternalToolError) -> ExitCode {
    if error == ExternalToolError::NotFound {
        eprintln!("Ошибка: программа «{tool}» не найдена в PATH.");
        ExitCode::from(2)
    } else {
        eprintln!("Ошибка запуска {tool}: {error}");
        ExitCode::FAILURE
    }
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
    },

    /// Запустить локальный веб-интерфейс.
    Ui {
        /// Порт локального HTTP-сервера.
        #[arg(long, default_value_t = 8765)]
        port: u16,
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

fn not_implemented(command: &str) -> ExitCode {
    eprintln!("Ошибка: команда «{command}» пока не реализована.");
    ExitCode::FAILURE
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

fn report_ingest_error(error: IngestError) -> ExitCode {
    let code = match &error {
        IngestError::FileNotFound(_) => 3,
        IngestError::Bind(_) => 2,
        _ => 1,
    };
    eprintln!("Ошибка чтения PDF: {error}");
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
    let mut command = Command::new(program);
    command
        .arg("--headless")
        .arg("--convert-to")
        .arg("pdf")
        .arg("--outdir")
        .arg(temporary.path())
        .arg(input);
    run_external_command(&mut command, timeout)?;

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

fn run_docx_to_pdf(input: &Path, output: Option<PathBuf>) -> ExitCode {
    if let Err(code) = validate_input_file(input, "docx") {
        return code;
    }
    let output = output.unwrap_or_else(|| default_output_path(input, "pdf"));
    if paths_refer_to_same_file(input, &output) {
        eprintln!("Ошибка: выходной файл не должен перезаписывать исходный DOCX.");
        return ExitCode::from(3);
    }

    match convert_docx_to_pdf_with_program(
        input,
        &output,
        OsStr::new("soffice"),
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
    let mut command = Command::new("epubcheck");
    command.arg(input);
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
        | DigitizeError::Ocr(OcrError::LanguageDataMissing { .. }) => 2,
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
    let engine = TesseractCli::new();
    let document = match digitize_path(input, &output, language, dpi, &engine) {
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

        Commands::Compare { .. } => not_implemented("compare"),

        Commands::Edit { .. } => not_implemented("edit"),

        Commands::EpubCheck { file } => run_epub_check(&file),

        Commands::Ui { port } => match docforge_server::run(port).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Ошибка запуска сервера: {error}");
                ExitCode::FAILURE
            }
        },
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
    fn ui_uses_default_port() {
        let cli = Cli::try_parse_from(["docforge", "ui"]).expect("parse ui command");
        assert!(matches!(cli.command, Commands::Ui { port: 8765 }));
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
