use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::ExitCode;

use docforge_server::AppState;

pub(crate) async fn run_edit(
    path: &Path,
    port: u16,
    requested_data_dir: Option<PathBuf>,
) -> ExitCode {
    if !path.is_file() {
        eprintln!(
            "Ошибка: файл не найден или не является обычным файлом: {}",
            path.display()
        );
        return ExitCode::from(3);
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(
        extension.as_str(),
        "pdf" | "docx" | "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp"
    ) {
        eprintln!(
            "Ошибка: неподдерживаемый формат редактора: {}",
            path.display()
        );
        return ExitCode::from(3);
    }

    let data_dir = resolve_data_dir(requested_data_dir);
    let state = match AppState::new(&data_dir) {
        Ok(state) => state,
        Err(error) => {
            eprintln!("Ошибка инициализации локального хранилища: {error}");
            return ExitCode::FAILURE;
        }
    };
    let document_id = match docforge_server::import_local_file(&state, path).await {
        Ok(id) => id,
        Err(error) => {
            eprintln!("Ошибка чтения документа для редактора: {error}");
            return ExitCode::FAILURE;
        }
    };
    let route = format!("editor/{document_id}");
    match docforge_server::run_with_state(port, state, Some(&route), open_browser).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Ошибка запуска сервера: {error}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn resolve_data_dir(requested: Option<PathBuf>) -> PathBuf {
    requested
        .or_else(|| std::env::var_os("DOCFORGE_DATA_DIR").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("./docforge-data"))
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let result = Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn()
        .map(|_| ());

    #[cfg(target_os = "macos")]
    let result = Command::new("open").arg(url).spawn().map(|_| ());

    #[cfg(all(unix, not(target_os = "macos")))]
    let result = Command::new("xdg-open").arg(url).spawn().map(|_| ());

    #[cfg(not(any(unix, target_os = "windows")))]
    let result = Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "automatic browser opening is not implemented for this operating system",
    ));

    if let Err(error) = result {
        eprintln!(
            "Could not open a browser automatically ({error}); open the local URL printed above."
        );
    }
}
