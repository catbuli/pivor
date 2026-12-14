use super::*;
use serde_json::json;

#[test]
fn normalizes_file_spelling_and_enforces_limits_before_deduplication() {
    let mut files = Some(vec!["z".into(), "./a".into(), "a".into()]);
    normalize_files(&mut files).unwrap();
    assert_eq!(files, Some(vec!["a".into(), "z".into()]));

    let mut files = Some(Vec::new());
    normalize_files(&mut files).unwrap();
    assert_eq!(files, None);
    for paths in [
        vec!["duplicate".to_owned(); MAX_FILES + 1],
        vec![String::new()],
        vec!["bad\0path".to_owned()],
        vec!["x".repeat(MAX_PATH_BYTES + 1)],
    ] {
        assert_eq!(
            normalize_files(&mut Some(paths)).unwrap_err().code,
            "invalid_request"
        );
    }
}

#[test]
fn accepts_schema_at_the_serialized_byte_limit() {
    let overhead = json!({"description":""}).to_string().len();
    let mut schema = json!({"description":"x".repeat(MAX_SCHEMA_BYTES - overhead)});
    validate_schema_size(Some(&schema)).unwrap();
    schema["description"] = json!("x".repeat(MAX_SCHEMA_BYTES + 1 - overhead));
    assert_eq!(
        validate_schema_size(Some(&schema)).unwrap_err().code,
        "invalid_request"
    );
}

#[test]
fn maps_workspace_paths_into_the_worktree_and_rejects_outside_files() {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    let original = base.join("original");
    let root = base.join("worktree");
    let cwd = root.join("nested");
    std::fs::create_dir_all(&original).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::write(root.join("shared.txt"), "checkout").unwrap();
    std::fs::write(base.join("outside.txt"), "outside").unwrap();
    let absolute = original.join("shared.txt").to_str().unwrap().to_owned();
    let relative = Path::new("..")
        .join("shared.txt")
        .to_str()
        .unwrap()
        .to_owned();
    let files = resolve_files(
        Some(&[absolute, relative.clone()]),
        &cwd,
        &root,
        Some(&original),
    )
    .unwrap();
    assert_eq!(files, Some(vec![relative]));
    let outside = base.join("outside.txt").to_str().unwrap().to_owned();
    assert_eq!(
        resolve_files(Some(&[outside]), &cwd, &root, Some(&original))
            .unwrap_err()
            .code,
        "invalid_request"
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(base.join("outside.txt"), cwd.join("escape")).unwrap();
        assert_eq!(
            resolve_files(Some(&["escape".into()]), &cwd, &root, None)
                .unwrap_err()
                .code,
            "invalid_request"
        );
    }
}
