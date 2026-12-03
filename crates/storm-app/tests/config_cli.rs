use std::{fs, process::Command};

#[test]
fn invalid_configuration_is_preserved_and_logged() {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("settings.json");
    fs::write(&path, "{broken").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_storm"))
        .env("STORM_DATA_DIR", data.path())
        .env("RUST_LOG", "info")
        .arg("--check-config")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Invalid settings"));
    assert_eq!(fs::read_to_string(path).unwrap(), "{broken");
    let log = fs::read_dir(data.path().join("logs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(fs::read_to_string(log).unwrap().contains("Startup failed"));
}

#[test]
fn config_check_rejects_an_invalid_shortcut_without_opening_a_window() {
    let data = tempfile::tempdir().unwrap();
    fs::write(
        data.path().join("settings.json"),
        r#"{"keybindings":{"open_project":"unknownmodifier-a"}}"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_storm"))
        .env("STORM_DATA_DIR", data.path())
        .arg("--check-config")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Invalid shortcut for OpenProject"));
}
