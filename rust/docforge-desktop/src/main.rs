#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use docforge_server::AppState;
use tauri::{WebviewUrl, WebviewWindowBuilder};

const SERVER_START_TIMEOUT: Duration = Duration::from_secs(30);

fn main() {
    configure_webview2_runtime();

    let data_dir = docforge_server::data_directory(None);
    let server = start_server(data_dir.clone());
    let result = tauri::Builder::default()
        .setup(move |app| {
            let url = match server.recv_timeout(SERVER_START_TIMEOUT) {
                Ok(Ok(url)) => url,
                Ok(Err(message)) => {
                    show_error(&message);
                    return Err(std::io::Error::other(message).into());
                }
                Err(error) => {
                    let message = format!(
                        "Локальный сервер DocForge не запустился за {} секунд: {error}",
                        SERVER_START_TIMEOUT.as_secs()
                    );
                    show_error(&message);
                    return Err(std::io::Error::other(message).into());
                }
            };
            let url = url.parse::<tauri::Url>().map_err(|error| {
                let message = format!("Некорректный адрес локального интерфейса: {error}");
                show_error(&message);
                std::io::Error::other(message)
            })?;

            let webview_data_dir = data_dir.join("webview");
            if let Err(error) = std::fs::create_dir_all(&webview_data_dir) {
                let message = format!(
                    "Не удалось создать каталог данных WebView2 «{}»: {error}",
                    webview_data_dir.display()
                );
                show_error(&message);
                return Err(std::io::Error::other(message).into());
            }

            let window = WebviewWindowBuilder::new(
                app,
                "main",
                WebviewUrl::External(url.clone()),
            )
            .title("DocForge")
            .inner_size(1280.0, 820.0)
            .min_inner_size(960.0, 640.0)
            .center()
            .data_directory(webview_data_dir.clone())
            .build();

            match window {
                Ok(_) => Ok(()),
                Err(error) => {
                    #[cfg(windows)]
                    if std::env::var_os("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER").is_some() {
                        // A fixed runtime can fail on older Windows builds without
                        // the required package ACLs. Fall back to the installed
                        // Evergreen runtime rather than leaving the app unusable.
                        std::env::remove_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER");
                        return WebviewWindowBuilder::new(
                            app,
                            "main",
                            WebviewUrl::External(url),
                        )
                        .title("DocForge")
                        .inner_size(1280.0, 820.0)
                        .min_inner_size(960.0, 640.0)
                        .center()
                        .data_directory(webview_data_dir)
                        .build()
                        .map(|_| ())
                        .map_err(|fallback| {
                            let message = format!(
                                "Не удалось открыть окно DocForge.\n\nВстроенный WebView2: {error}\nСистемный WebView2: {fallback}"
                            );
                            show_error(&message);
                            fallback.into()
                        });
                    }

                    let message = format!("Не удалось открыть окно DocForge: {error}");
                    show_error(&message);
                    Err(error.into())
                }
            }
        })
        .run(tauri::generate_context!());

    if let Err(error) = result {
        show_error(&format!("Ошибка запуска DocForge: {error}"));
        std::process::exit(1);
    }
}

fn start_server(data_dir: PathBuf) -> Receiver<Result<String, String>> {
    let (sender, receiver) = mpsc::channel();

    tauri::async_runtime::spawn(async move {
        let state = match AppState::new(&data_dir) {
            Ok(state) => state,
            Err(error) => {
                let _ = sender.send(Err(format!(
                    "Не удалось открыть каталог данных «{}»: {error}",
                    data_dir.display()
                )));
                return;
            }
        };
        let ready_sender = sender.clone();
        if let Err(error) = docforge_server::run_with_state(0, state, None, move |url| {
            let _ = ready_sender.send(Ok(url.to_string()));
        })
        .await
        {
            let _ = sender.send(Err(format!(
                "Не удалось запустить локальный сервер DocForge: {error}"
            )));
        }
    });

    receiver
}

#[cfg(windows)]
fn configure_webview2_runtime() {
    if let Some(runtime) = docforge_core::tools::webview2_runtime_dir() {
        std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", runtime);
    }
}

#[cfg(not(windows))]
fn configure_webview2_runtime() {}

#[cfg(windows)]
fn show_error(message: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    let title: Vec<u16> = std::ffi::OsStr::new("DocForge")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let text: Vec<u16> = std::ffi::OsStr::new(message)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: both strings are valid, null-terminated UTF-16 buffers that live
    // until MessageBoxW returns. The window handle is intentionally null.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn show_error(message: &str) {
    use std::io::Write;

    let _ = writeln!(std::io::stderr(), "DocForge: {message}");
}
