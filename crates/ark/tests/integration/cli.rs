//! The command line flags that answer without starting a kernel.

use std::process::Command;

use crate::kernel::EXPECTED_FEATURES;

fn run_ark(arg: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ark"))
        .arg(arg)
        .output()
        .unwrap_or_else(|err| panic!("Can't run `ark {arg}`: {err}"))
}

#[test]
fn test_cli_supported_features() {
    let output = run_ark("--supported-features");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        output.status.success(),
        "`ark --supported-features` failed: {stderr}"
    );

    // One name per line, nothing else
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines, EXPECTED_FEATURES);
    assert!(stdout.ends_with('\n'));
}

#[test]
fn test_cli_version_unchanged() {
    let output = run_ark("--version");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success());
    assert_eq!(stdout, format!("Ark {}\n", ark::BUILD_VERSION));
}

#[test]
fn test_cli_help_lists_supported_features() {
    let output = run_ark("--help");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success());
    assert!(stdout.contains("--supported-features"));
}
