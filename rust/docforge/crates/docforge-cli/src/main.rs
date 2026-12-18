#![forbid(unsafe_code)]

//! Интерфейс командной строки DocForge.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use docforge_core::{extract_pdf, page_texts, write_docx, write_epub, IngestError};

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
        /// Исходный PDF-файл.
        file: PathBuf,

        /// Выходной формат.
        #[arg(long, value_enum)]
        to: ConvertFormat,

        /// Путь выходного файла (по умолчанию — рядом с исходником).
        #[arg(long)]
        out: Option<PathBuf>,

        /// Разрешение для растровых конвертеров (для PDF → EPUB не используется).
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

    /// Оцифровать скан или изображение.
    Digitize {
        /// Исходный файл или каталог.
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
        #[arg(long, default_value_t = 200)]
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
#[derive(Debug, Clone, Copy, ValueEnum)]
enum DigitizeFormat {
    Pdf,
    Docx,
}

fn not_implemented(command: &str) -> ExitCode {
    eprintln!("Ошибка: команда «{command}» пока не реализована.");
    ExitCode::FAILURE
}

fn validate_pdf_input(path: &Path) -> Result<(), ExitCode> {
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
            "Ошибка: ожидается PDF-файл, получен не файл: {}",
            path.display()
        );
        return Err(ExitCode::from(3));
    }
    if !path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
    {
        eprintln!(
            "Ошибка: поддерживается только входной PDF-файл: {}",
            path.display()
        );
        return Err(ExitCode::from(3));
    }

    Ok(())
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

fn run_convert(
    input: &Path,
    target: ConvertFormat,
    output: Option<PathBuf>,
    language: &str,
) -> ExitCode {
    if matches!(target, ConvertFormat::Pdf) {
        return not_implemented("convert --to pdf");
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

        Commands::Digitize { .. } => not_implemented("digitize"),

        Commands::Compare { .. } => not_implemented("compare"),

        Commands::Edit { .. } => not_implemented("edit"),

        Commands::EpubCheck { .. } => not_implemented("epub-check"),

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
}
