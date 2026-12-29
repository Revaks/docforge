//! Resolution of external tools and resources bundled with the packaged app.
//!
//! The installed Windows application ships Tesseract, PDFium, fonts, LibreOffice,
//! Java and EPUBCheck under a `resources` directory next to the executable.  The
//! command-line binary lives in `bin/`, so its resources are one directory up.
//! When a resource is not present (development builds, the portable CLI archive
//! or tests), resolution falls back to the historical behaviour of looking for
//! the tool in `PATH`.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Locate the directory that contains bundled resources.
///
/// `DOCFORGE_RESOURCES` takes precedence, which is useful for development and
/// integration tests.  Otherwise the resolver checks `resources` beside the
/// executable and one directory above it (the installed CLI binary lives in
/// `bin/`).
pub fn resource_dir() -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("DOCFORGE_RESOURCES") {
        let path = PathBuf::from(explicit);
        if path.is_dir() {
            return Some(path);
        }
    }

    let executable = env::current_exe().ok()?;
    let executable_dir = executable.parent()?;
    let direct = executable_dir.join("resources");
    if direct.is_dir() {
        return Some(direct);
    }
    executable_dir
        .parent()
        .map(|parent| parent.join("resources"))
        .filter(|path| path.is_dir())
}

fn bundled_file(relative: &str) -> Option<PathBuf> {
    resource_dir()
        .map(|root| root.join(relative))
        .filter(|path| path.is_file())
}

fn bundled_dir(relative: &str) -> Option<PathBuf> {
    resource_dir()
        .map(|root| root.join(relative))
        .filter(|path| path.is_dir())
}

fn executable_name<'a>(unix_name: &'a str, windows_name: &'a str) -> &'a str {
    if cfg!(windows) {
        windows_name
    } else {
        unix_name
    }
}

/// Path to the Tesseract executable.
///
/// `DOCFORGE_TESSERACT` overrides the bundled binary.  Without a bundled copy
/// the historical bare `tesseract` command is used, preserving `PATH`-based
/// installations and CI behaviour.
pub fn tesseract_program() -> PathBuf {
    if let Some(explicit) = env::var_os("DOCFORGE_TESSERACT") {
        return PathBuf::from(explicit);
    }
    let executable = executable_name("tesseract", "tesseract.exe");
    bundled_file(&format!("tesseract/{executable}")).unwrap_or_else(|| PathBuf::from("tesseract"))
}

/// Directory containing bundled Tesseract language data.
pub fn tesseract_tessdata_dir() -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("DOCFORGE_TESSDATA_DIR") {
        let path = PathBuf::from(explicit);
        if path.is_dir() {
            return Some(path);
        }
    }
    bundled_dir("tesseract/tessdata")
}

/// Path to a PDFium shared library bundled with the application.
///
/// `PDFIUM_LIB_PATH` is honoured first; the `pdfium-bundled` crate verifies its
/// digest when loading it.
pub fn pdfium_library_path() -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("PDFIUM_LIB_PATH") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    let library = if cfg!(windows) {
        "pdfium.dll"
    } else if cfg!(target_os = "macos") {
        "libpdfium.dylib"
    } else {
        "libpdfium.so"
    };
    bundled_file(&format!("pdfium/{library}"))
}

/// Path to a TrueType font with Cyrillic coverage bundled with the application.
pub fn bundled_font_path() -> Option<PathBuf> {
    bundled_file("fonts/DejaVuSans.ttf")
}

/// Path to the LibreOffice executable.
///
/// `DOCFORGE_SOFFICE` overrides the bundled copy; otherwise a bare `soffice`
/// command is used so system installations keep working.
pub fn libreoffice_program() -> PathBuf {
    if let Some(explicit) = env::var_os("DOCFORGE_SOFFICE") {
        return PathBuf::from(explicit);
    }
    #[cfg(windows)]
    {
        // The console launcher waits for the conversion and forwards status
        // output, unlike the GUI executable. Prefer it when bundled.
        if let Some(path) = bundled_file("libreoffice/program/soffice.com") {
            return path;
        }
    }
    let executable = executable_name("soffice", "soffice.exe");
    bundled_file(&format!("libreoffice/program/{executable}"))
        .unwrap_or_else(|| PathBuf::from("soffice"))
}

/// Path to the Java executable used for EPUBCheck.
///
/// `DOCFORGE_JAVA` overrides the bundled runtime.
pub fn java_program() -> PathBuf {
    if let Some(explicit) = env::var_os("DOCFORGE_JAVA") {
        return PathBuf::from(explicit);
    }
    let executable = executable_name("java", "java.exe");
    bundled_file(&format!("jre/bin/{executable}")).unwrap_or_else(|| PathBuf::from("java"))
}

/// Path to the bundled `epubcheck.jar`, if present.
pub fn epubcheck_jar_path() -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("DOCFORGE_EPUBCHECK_JAR") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    bundled_file("epubcheck/epubcheck.jar")
}

fn epubcheck_base() -> (PathBuf, Vec<OsString>) {
    if let Some(jar) = epubcheck_jar_path() {
        let java = java_program();
        if program_available(&java) {
            return (java, vec![OsString::from("-jar"), jar.into_os_string()]);
        }
    }
    (PathBuf::from("epubcheck"), Vec::new())
}

/// Command and leading arguments for running EPUBCheck against `input`.
///
/// The bundled distribution is invoked as `java -jar epubcheck.jar <input>`.
/// If it is absent, the historical `epubcheck <input>` command is used.
pub fn epubcheck_invocation(input: &Path) -> (PathBuf, Vec<OsString>) {
    let (program, mut arguments) = epubcheck_base();
    arguments.push(input.as_os_str().to_os_string());
    (program, arguments)
}

/// Whether an EPUBCheck entry point can be started.
pub fn epubcheck_available() -> bool {
    let (program, _) = epubcheck_base();
    program_available(&program)
}

/// Whether a Java runtime can be started.
pub fn java_available() -> bool {
    program_available(&java_program())
}

/// Whether `program` points to an existing file or resolves through `PATH`.
///
/// On Windows, `PATHEXT` is honoured when searching `PATH`, matching the
/// behaviour of the previous server-side check.
pub fn program_available(program: &Path) -> bool {
    if program.is_absolute() || program.components().count() > 1 {
        return program.is_file();
    }
    let Some(program) = program.to_str() else {
        return false;
    };
    let Some(path) = env::var_os("PATH") else {
        return false;
    };

    #[cfg(windows)]
    let extensions = env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
        .split(';')
        .map(str::to_string)
        .collect::<Vec<_>>();
    #[cfg(not(windows))]
    let extensions = [String::new()];

    env::split_paths(&path).any(|directory| {
        extensions.iter().any(|extension| {
            let candidate = directory.join(format!("{program}{extension}"));
            candidate.is_file()
        })
    })
}

/// Directory with a bundled fixed-version WebView2 runtime, if present.
pub fn webview2_runtime_dir() -> Option<PathBuf> {
    let executable = executables_in_runtime();
    let root = bundled_dir("webview2")?;
    if root.join(executable).is_file() {
        return Some(root);
    }
    // A fixed-version package extracted without flattening keeps a single
    // versioned subdirectory.
    let entries = std::fs::read_dir(&root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join(executable).is_file() {
            return Some(path);
        }
    }
    None
}

fn executables_in_runtime() -> &'static str {
    if cfg!(windows) {
        "msedgewebview2.exe"
    } else {
        "msedgewebview2"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_available_checks_explicit_files() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let executable = temporary.path().join("example-tool");
        assert!(!program_available(&executable));
        std::fs::write(&executable, b"placeholder").expect("write file");
        assert!(program_available(&executable));
    }
}
