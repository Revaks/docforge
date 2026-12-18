#![forbid(unsafe_code)]

//! Интерфейс командной строки DocForge.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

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
        /// Исходный файл.
        file: PathBuf,

        /// Выходной формат.
        #[arg(long, value_enum)]
        to: ConvertFormat,

        /// Путь выходного файла.
        #[arg(long)]
        out: Option<PathBuf>,

        /// Разрешение рендера.
        #[arg(long, default_value_t = 200)]
        dpi: u16,

        /// Языки распознавания.
        #[arg(long, default_value = "ru,en")]
        lang: String,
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
#[derive(Debug, Clone, Copy, ValueEnum)]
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

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Commands::Convert { .. } => not_implemented("convert"),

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
        let cli = Cli::try_parse_from(["docforge", "convert", "book.pdf", "--to", "docx"])
            .expect("parse convert command");

        assert!(matches!(
            cli.command,
            Commands::Convert {
                to: ConvertFormat::Docx,
                ..
            }
        ));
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
