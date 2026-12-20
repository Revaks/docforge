use std::process::Command;

const CLI: &str = env!("CARGO_BIN_EXE_docforge");

#[test]
fn ui_help_describes_local_port_and_data_directory() {
    let output = Command::new(CLI)
        .args(["ui", "--help"])
        .output()
        .expect("DocForge CLI process should start");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("CLI help is UTF-8");
    assert!(stdout.contains("--port"));
    assert!(stdout.contains("--data-dir"));
}

#[test]
fn edit_help_and_invalid_input_are_reported_without_starting_server() {
    let help = Command::new(CLI)
        .args(["edit", "--help"])
        .output()
        .expect("DocForge CLI process should start");
    assert!(help.status.success());
    let stdout = String::from_utf8(help.stdout).expect("CLI help is UTF-8");
    assert!(stdout.contains("--port"));
    assert!(stdout.contains("--data-dir"));

    let output = Command::new(CLI)
        .args(["edit", "missing-file.pdf"])
        .output()
        .expect("DocForge CLI process should start");
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("файл"));
}
