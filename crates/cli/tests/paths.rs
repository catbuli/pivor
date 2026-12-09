use std::{path::Path, process::Command};

#[test]
fn paths_reports_the_running_binary_and_resolved_data_dir_without_side_effects() {
    let directory = tempfile::tempdir().unwrap();
    let environment = directory.path().join("environment");
    let explicit = directory.path().join("explicit");
    for selected in [None, Some(&explicit)] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pivor"));
        command.env("PIVOR_DATA_DIR", &environment);
        if let Some(selected) = selected {
            command.arg("--data-dir").arg(selected);
        }
        let output = command.arg("paths").output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            Path::new(paths["data_dir"].as_str().unwrap()),
            selected.unwrap_or(&environment)
        );
        assert_eq!(
            Path::new(paths["cli_path"].as_str().unwrap())
                .canonicalize()
                .unwrap(),
            Path::new(env!("CARGO_BIN_EXE_pivor"))
                .canonicalize()
                .unwrap()
        );
        assert!(!environment.exists());
        assert!(!explicit.exists());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn paths_uses_the_rust_xdg_data_directory() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pivor"))
        .env_remove("PIVOR_DATA_DIR")
        .env("XDG_DATA_HOME", directory.path())
        .arg("paths")
        .output()
        .unwrap();
    assert!(output.status.success());
    let paths: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        Path::new(paths["data_dir"].as_str().unwrap()),
        directory.path().join("pivor")
    );
    assert!(!directory.path().join("pivor").exists());
}

#[test]
fn paths_resolves_a_relative_data_dir_without_creating_it() {
    let directory = tempfile::tempdir().unwrap();
    for selected in [None, Some("explicit-relative-data")] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pivor"));
        command
            .current_dir(directory.path())
            .env("PIVOR_DATA_DIR", "relative-data");
        if let Some(selected) = selected {
            command.arg("--data-dir").arg(selected);
        }
        let output = command.arg("paths").output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let data_dir = Path::new(paths["data_dir"].as_str().unwrap());
        assert!(data_dir.is_absolute());
        assert_eq!(
            data_dir.parent().unwrap().canonicalize().unwrap(),
            directory.path().canonicalize().unwrap()
        );
        assert_eq!(
            data_dir.file_name().unwrap(),
            selected.unwrap_or("relative-data")
        );
        assert!(!data_dir.exists());
        assert!(directory.path().read_dir().unwrap().next().is_none());
    }
}
