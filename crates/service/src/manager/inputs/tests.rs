use super::*;
use serde_json::json;

#[test]
fn input_limit_counts_utf8_and_all_prefixes() {
    let mut request: StartTaskRequest = serde_json::from_value(json!({
        "agent_id":"agt_review","cwd":"/repo","prompt":"评审","files":["src/lib.rs"]
    }))
    .unwrap();
    let data = crate::manager::handoff::legacy_reference(&json!({"source_prompt":"来源"}));
    let instructions = "保留 ${HOME} 与 {{prompt}}";
    let mut combined = request.clone();
    attach_references(&mut combined, Some(instructions), Some(&data)).unwrap();
    let text = combined.prompt;
    assert!(text.starts_with(&format!(
        "Agent instructions:\n{instructions}\n\nReference files"
    )));
    assert!(text.find("src/lib.rs").unwrap() < text.find("Pivor handoff").unwrap());
    assert!(text.ends_with("Task instructions:\n评审"));
    request
        .prompt
        .push_str(&"a".repeat(MAX_INPUT_BYTES - text.len()));
    let mut exact = request.clone();
    attach_references(&mut exact, Some(instructions), Some(&data)).unwrap();
    assert_eq!(exact.prompt.len(), MAX_INPUT_BYTES);
    request.prompt.push('x');
    assert_eq!(
        attach_references(&mut request, Some(instructions), Some(&data))
            .unwrap_err()
            .code,
        "invalid_request"
    );
    request.prompt = "a".repeat(MAX_INPUT_BYTES);
    assert!(attach_references(&mut request, None, None).is_err());
    request.files = None;
    assert!(attach_references(&mut request, Some(instructions), None).is_err());
    attach_references(&mut request, None, None).unwrap();
}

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
