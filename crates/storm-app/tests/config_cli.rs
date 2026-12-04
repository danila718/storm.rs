use std::{fs, process::Command};

#[cfg(unix)]
#[test]
fn finder_environment_discovers_cargo_tools_and_respects_explicit_paths() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("cargo/bin");
    fs::create_dir_all(&bin).unwrap();
    for (name, version) in [
        ("rust-analyzer", "mock analyzer"),
        ("rustc", "mock rust"),
        ("cargo", "mock cargo"),
        ("custom-php", "mock php"),
    ] {
        let path = bin.join(name);
        fs::write(&path, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let data = temp.path().join("data");
    fs::create_dir(&data).unwrap();
    fs::write(
        data.join("settings.json"),
        serde_json::json!({"php_executable":bin.join("custom-php")}).to_string(),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_storm"))
        .env("STORM_DATA_DIR", &data)
        .env("CARGO_HOME", temp.path().join("cargo"))
        .env("PATH", "/usr/bin:/bin")
        .env_remove("STORM_RUST_ANALYZER")
        .arg("--check-tools")
        .output()
        .unwrap();
    assert!(output.status.success());
    let output = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "rust-analyzer: mock analyzer",
        "Rust: mock rust",
        "Cargo: mock cargo",
        "PHP: mock php",
    ] {
        assert!(output.contains(expected), "{output}");
    }
}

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
