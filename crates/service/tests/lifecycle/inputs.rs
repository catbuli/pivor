use super::*;

fn fixture_reference_files(cwd: &std::path::Path) -> Vec<String> {
    let arguments = fixture_arguments(cwd);
    let (_, references) = arguments
        .last()
        .unwrap()
        .split_once("Read these files directly as needed:\n")
        .unwrap();
    let (references, _) = references.split_once("\n\nTask instructions:\n").unwrap();
    serde_json::from_str(references).unwrap()
}

#[tokio::test]
async fn file_references_reach_all_adapters_and_are_persisted_per_turn() {
    let harness = Harness::new().await;
    let reference = PathBuf::from("notes")
        .join("notes with spaces.txt")
        .to_string_lossy()
        .into_owned();
    std::fs::create_dir(harness.workspace.join("notes")).unwrap();
    let fixture = harness.workspace.join(&reference);
    std::fs::write(&fixture, "file contents").unwrap();
    for cli in CliId::ALL {
        let mut request = harness.request("Summarize the notes");
        request.cli_id = Some(cli);
        request.files = Some(vec![
            fixture.to_string_lossy().into_owned(),
            "./notes/notes with spaces.txt".into(),
        ]);
        request.idempotency_key = Some(format!("start-files-{cli:?}"));
        let started = harness.client.start(&request).await.unwrap();
        let task = harness.finished(&started.id).await;
        assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.error);
        assert_eq!(task.files, Some(vec![reference.clone()]));
        assert_eq!(task.prompt, request.prompt);
        let arguments = fixture_arguments(&harness.workspace);
        let sent = arguments.last().unwrap();
        assert_eq!(
            fixture_reference_files(&harness.workspace),
            std::slice::from_ref(&reference)
        );
        assert!(sent.contains("Read these files directly as needed"));
        assert!(sent.ends_with(&request.prompt));
        assert!(!sent.contains("file contents"));
        assert!(!sent.contains(&*harness.workspace.to_string_lossy()));

        request.files.as_mut().unwrap().reverse();
        request.files.as_mut().unwrap().push(reference.clone());
        assert_eq!(harness.client.start(&request).await.unwrap().id, task.id);
        request.files = None;
        assert_eq!(
            harness.client.start(&request).await.unwrap_err().code,
            "idempotency_conflict"
        );

        let mut resume = harness.continuation(&task.id, "Read the same file");
        resume.files = Some(vec![reference.clone()]);
        resume.idempotency_key = Some(format!("resume-files-{cli:?}"));
        let next = harness.client.resume(&resume).await.unwrap();
        let finished = harness.finished(&next.id).await;
        assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
        assert_eq!(finished.files, resume.files);
        assert_eq!(finished.prompt, resume.prompt);
        assert_eq!(
            fixture_reference_files(&harness.workspace),
            std::slice::from_ref(&reference)
        );
        assert_eq!(harness.client.resume(&resume).await.unwrap().id, next.id);
        resume.files = None;
        assert_eq!(
            harness.client.resume(&resume).await.unwrap_err().code,
            "idempotency_conflict"
        );
    }
    harness.close().await;
}

#[tokio::test]
async fn file_references_reject_missing_directories_traversal_and_symlink_escapes() {
    let harness = Harness::new().await;
    let outside = harness.dir.path().join("outside.txt");
    std::fs::write(&outside, "outside").unwrap();
    std::fs::create_dir(harness.workspace.join("directory")).unwrap();
    let mut invalid = vec![
        "missing.txt".to_owned(),
        "directory".into(),
        "../outside.txt".into(),
        outside.to_string_lossy().into_owned(),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, harness.workspace.join("link")).unwrap();
        invalid.push("link".into());
    }
    #[cfg(not(unix))]
    invalid.push("other-missing.txt".into());
    let mut request = harness.request("ready");
    for path in invalid {
        request.files = Some(vec![path]);
        assert_eq!(
            harness.client.start(&request).await.unwrap_err().code,
            "invalid_request"
        );
    }
    assert!(harness.client.tasks().await.unwrap().is_empty());
    harness.close().await;
}

#[tokio::test]
async fn file_references_use_the_managed_worktree_and_discard_rejected_worktrees() {
    let harness = Harness::new().await;
    let repository = &harness.workspace;
    initialize_git_repository(repository);
    let subdir = repository.join("nested");
    std::fs::create_dir(&subdir).unwrap();
    std::fs::write(subdir.join("local.txt"), "committed reference").unwrap();
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(repository)
            .args(["add", "nested/local.txt"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(repository)
            .args(["commit", "-qm", "fixture subdirectory"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(subdir.join("untracked.txt"), "original checkout only").unwrap();
    let mut request = harness.request("Read the committed reference");
    request.cwd = subdir.to_string_lossy().into_owned();
    request.worktree = Some(true);
    request.files = Some(vec!["untracked.txt".into()]);
    assert_eq!(
        harness.client.start(&request).await.unwrap_err().code,
        "invalid_request"
    );
    assert!(harness.client.tasks().await.unwrap().is_empty());
    let managed = harness.dir.path().join("data/worktrees");
    assert_eq!(std::fs::read_dir(&managed).unwrap().count(), 0);
    let branches = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["branch", "--list", "pivor/*"])
        .output()
        .unwrap();
    assert!(branches.status.success());
    assert!(branches.stdout.is_empty());

    request.files = Some(vec![
        "../README.md".into(),
        subdir.join("local.txt").to_string_lossy().into_owned(),
    ]);
    let task = harness.client.start(&request).await.unwrap();
    let task = harness.finished(&task.id).await;
    assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.error);
    let readme_reference = PathBuf::from("..")
        .join("README.md")
        .to_string_lossy()
        .into_owned();
    assert_eq!(task.files, Some(vec![readme_reference, "local.txt".into()]));
    let execution_cwd = PathBuf::from(task.worktree_path.as_ref().unwrap()).join("nested");
    assert_eq!(
        fixture_reference_files(&execution_cwd),
        task.files.as_ref().unwrap().as_slice()
    );
    assert!(!subdir.join("fixture-args.json").exists());

    let mut resume = harness.continuation(&task.id, "Read a file created in the worktree");
    let generated = execution_cwd.join("generated.txt");
    std::fs::write(&generated, "worktree only").unwrap();
    resume.files = Some(vec![generated.to_string_lossy().into_owned()]);
    let next = harness.client.resume(&resume).await.unwrap();
    let finished = harness.finished(&next.id).await;
    assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
    assert_eq!(finished.files, Some(vec!["generated.txt".into()]));
    assert_eq!(fixture_reference_files(&execution_cwd), ["generated.txt"]);
    assert_eq!(finished.worktree_path, task.worktree_path);
    harness.close().await;
}

#[tokio::test]
async fn codex_output_schema_is_passed_to_each_supported_command_and_cleaned_up() {
    let harness = Harness::new().await;
    let schema = json!({"type":"object", "properties":{"answer":{"type":"string"}}});
    let mut start = harness.request("ready");
    start.output_schema = Some(schema.clone());
    start.idempotency_key = Some("schema-start".into());
    let task = harness.client.start(&start).await.unwrap();
    assert_eq!(harness.finished(&task.id).await.state, TaskState::Succeeded);
    let data = std::fs::canonicalize(harness.dir.path().join("data")).unwrap();
    let assert_arguments = |resume: bool| {
        let args = fixture_arguments(&harness.workspace);
        let index = args
            .iter()
            .position(|arg| arg == "--output-schema")
            .unwrap();
        if resume {
            assert_eq!(args[index - 1], "resume");
        }
        assert_eq!(args[index + 2], "--");
        let path = PathBuf::from(&args[index + 1]);
        assert_eq!(path.parent(), Some(data.as_path()));
        assert!(!path.exists());
        let captured: Value = serde_json::from_slice(
            &std::fs::read(harness.workspace.join("fixture-schema.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(captured, schema);
    };
    assert_arguments(false);
    assert_eq!(harness.client.start(&start).await.unwrap().id, task.id);
    start.output_schema = Some(json!({"type":"string"}));
    assert_eq!(
        harness.client.start(&start).await.unwrap_err().code,
        "idempotency_conflict"
    );

    let mut resume = harness.continuation(&task.id, "ready");
    resume.output_schema = Some(schema.clone());
    resume.idempotency_key = Some("schema-resume".into());
    let next = harness.client.resume(&resume).await.unwrap();
    assert_eq!(harness.finished(&next.id).await.state, TaskState::Succeeded);
    assert_arguments(true);
    assert_eq!(harness.client.resume(&resume).await.unwrap().id, next.id);
    resume.output_schema = None;
    assert_eq!(
        harness.client.resume(&resume).await.unwrap_err().code,
        "idempotency_conflict"
    );

    let mut request = harness.request("nonzero");
    request.output_schema = Some(schema.clone());
    let failed = harness.client.start(&request).await.unwrap();
    let failed = harness.finished(&failed.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(failed.exit_code, Some(7));
    assert_eq!(
        failed.validation,
        Some(OutputValidation::Invalid {
            path: String::new(),
            reason: "not_json".into(),
        })
    );
    assert_arguments(false);

    std::fs::remove_file(harness.workspace.join("fixture-schema.json")).unwrap();
    request.prompt = "sleep".into();
    let running = harness.client.start(&request).await.unwrap();
    tokio::time::timeout(Duration::from_secs(4), async {
        while !harness.workspace.join("fixture-schema.json").is_file() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let args = fixture_arguments(&harness.workspace);
    let path = args
        .windows(2)
        .find(|pair| pair[0] == "--output-schema")
        .unwrap()[1]
        .clone();
    assert!(std::path::Path::new(&path).is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    harness.client.cancel(&running.id).await.unwrap();
    assert_eq!(
        harness.finished(&running.id).await.state,
        TaskState::Cancelled
    );
    assert!(!std::path::Path::new(&path).exists());
    harness.close().await;
}

#[tokio::test]
async fn claude_passes_inline_schema_overrides_and_resumes_without_temporary_files() {
    let harness = Harness::new().await;
    let status = harness
        .client
        .clis()
        .await
        .unwrap()
        .into_iter()
        .find(|cli| cli.config.id == CliId::Claude)
        .unwrap();
    assert!(status.available);
    assert!(status.capabilities.output_schema);
    assert!(status.capabilities.cancellation);
    assert!(status.capabilities.model_override);
    assert!(status.capabilities.reasoning_override);
    let catalog = harness
        .client
        .cli_models(&CliModelsRequest {
            cli_id: CliId::Claude,
            refresh: true,
            model: None,
        })
        .await
        .unwrap();
    assert!(!catalog.model_list_supported);
    assert_eq!(
        catalog.reasoning_efforts,
        ["low", "medium", "high", "xhigh", "max"]
    );
    let mut settings = harness.client.settings().await.unwrap();
    let config = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Claude)
        .unwrap();
    config.permission = PermissionMode::AllowEdits;
    config.model = Some("opus".into());
    config.reasoning_effort = Some("low".into());
    harness.client.save_settings(&settings).await.unwrap();
    let schema =
        json!({"type":"object","properties":{"answer":{"type":"string"}},"required":["answer"]});
    let mut request = harness.request("remember:Claude context");
    request.cli_id = Some(CliId::Claude);
    request.model = Some("sonnet".into());
    request.reasoning_effort = Some("high".into());
    request.permission = Some(PermissionMode::ReadOnly);
    request.output_schema = Some(schema.clone());
    request.idempotency_key = Some("claude-schema-start".into());
    let started = harness.client.start(&request).await.unwrap();
    let finished = harness.finished(&started.id).await;
    assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
    assert_eq!(
        serde_json::from_str::<Value>(&finished.output).unwrap(),
        json!({"answer":"fixture structured answer"})
    );
    assert_eq!(finished.model.as_deref(), Some("sonnet"));
    assert_eq!(finished.reasoning_effort.as_deref(), Some("high"));
    let args = fixture_arguments(&harness.workspace);
    for pair in [
        ["--permission-mode", "plan"],
        ["--model", "sonnet"],
        ["--effort", "high"],
    ] {
        assert!(args.windows(2).any(|args| args == pair));
    }
    let inline = &args
        .windows(2)
        .find(|pair| pair[0] == "--json-schema")
        .unwrap()[1];
    assert_eq!(serde_json::from_str::<Value>(inline).unwrap(), schema);
    assert!(
        !args
            .iter()
            .any(|arg| arg == "--output-schema" || arg == "--resume")
    );
    assert_eq!(harness.client.start(&request).await.unwrap().id, started.id);
    request.output_schema = None;
    assert_eq!(
        harness.client.start(&request).await.unwrap_err().code,
        "idempotency_conflict"
    );
    let mut resume = harness.continuation(&started.id, "recall");
    resume.output_schema = Some(schema.clone());
    resume.idempotency_key = Some("claude-schema-resume".into());
    let next = harness.client.resume(&resume).await.unwrap();
    let next = harness.finished(&next.id).await;
    assert_eq!(next.state, TaskState::Succeeded, "{:?}", next.error);
    assert_eq!(next.provider_session_id, finished.provider_session_id);
    assert_eq!(next.session_id, finished.session_id);
    assert_eq!(next.model.as_deref(), Some("opus"));
    let context = next.permission_context.as_ref().unwrap();
    assert_eq!(context.previous_permission, Some(PermissionMode::ReadOnly));
    assert_eq!(context.source, PermissionSource::Settings);
    assert_eq!(context.native_mode.as_deref(), Some("acceptEdits"));
    assert_eq!(next.permission, Some(PermissionMode::AllowEdits));
    assert_eq!(
        finished
            .permission_context
            .as_ref()
            .unwrap()
            .native_mode
            .as_deref(),
        Some("plan")
    );
    assert_eq!(next.reasoning_effort.as_deref(), Some("low"));
    let args = fixture_arguments(&harness.workspace);
    assert!(args.windows(2).any(|args| args[0] == "--resume"
        && Some(args[1].as_str()) == finished.provider_session_id.as_deref()));
    assert!(
        args.windows(2)
            .any(|args| args == ["--permission-mode", "acceptEdits"])
    );
    assert_eq!(harness.client.resume(&resume).await.unwrap().id, next.id);
    resume.output_schema = None;
    assert_eq!(
        harness.client.resume(&resume).await.unwrap_err().code,
        "idempotency_conflict"
    );
    let plain = harness
        .client
        .resume(&harness.continuation(&next.id, "recall"))
        .await
        .unwrap();
    let plain = harness.finished(&plain.id).await;
    assert_eq!(plain.state, TaskState::Succeeded, "{:?}", plain.error);
    assert_eq!(plain.output, "Claude context");
    assert_eq!(plain.provider_session_id, finished.provider_session_id);
    assert!(
        !fixture_arguments(&harness.workspace)
            .iter()
            .any(|arg| arg == "--json-schema")
    );
    assert!(
        !std::fs::read_dir(harness.dir.path().join("data"))
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".pivor-output-schema-"))
    );
    harness.close().await;
}

#[tokio::test]
async fn antigravity_uses_the_native_schema_for_each_requested_turn() {
    let harness = Harness::new().await;
    let schema =
        json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    let mut request = harness.request("remember:Antigravity context");
    request.cli_id = Some(CliId::Antigravity);
    request.output_schema = Some(schema);
    let started = harness.client.start(&request).await.unwrap();
    let started = harness.finished(&started.id).await;
    assert_eq!(started.state, TaskState::Succeeded, "{:?}", started.error);
    assert_eq!(started.output, r#"{"answer":"fixture structured answer"}"#);
    let args = fixture_arguments(&harness.workspace);
    let schema_path = &args
        .windows(2)
        .find(|args| args[0] == "--json-schema")
        .unwrap()[1];
    assert!(!std::path::Path::new(schema_path).exists());

    let mut resume = harness.continuation(&started.id, "recall");
    let schema = json!({"type":"object","description":"This turn only"});
    resume.output_schema = Some(schema.clone());
    let resumed = harness.client.resume(&resume).await.unwrap();
    let resumed = harness.finished(&resumed.id).await;
    assert_eq!(resumed.state, TaskState::Succeeded, "{:?}", resumed.error);
    assert_eq!(resumed.provider_session_id, started.provider_session_id);
    assert_eq!(resumed.output, started.output);
    assert_eq!(
        serde_json::from_slice::<Value>(
            &std::fs::read(harness.workspace.join("fixture-schema.json")).unwrap()
        )
        .unwrap(),
        schema
    );

    let mut resume = harness.continuation(&resumed.id, "missing-structured-output");
    resume.output_schema = Some(schema);
    let failed = harness.client.resume(&resume).await.unwrap();
    let failed = harness.finished(&failed.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(failed.validation, Some(OutputValidation::Missing));
    assert!(
        failed
            .error
            .unwrap()
            .contains("did not return structured output")
    );

    let plain = harness
        .client
        .resume(&harness.continuation(&failed.id, "recall"))
        .await
        .unwrap();
    let plain = harness.finished(&plain.id).await;
    assert_eq!(plain.state, TaskState::Succeeded, "{:?}", plain.error);
    assert_eq!(plain.output, "Antigravity context");
    assert!(
        !fixture_arguments(&harness.workspace)
            .iter()
            .any(|arg| arg == "--json-schema")
    );
    harness.close().await;
}

#[tokio::test]
async fn cli_without_json_schema_rejects_schema_before_start_and_resume() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    let clis = [
        (CliId::Claude, "claude-no-schema"),
        (CliId::Antigravity, "agy-no-schema"),
    ];
    for (id, name) in clis {
        let fixture = harness
            .dir
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(env!("CARGO_BIN_EXE_pivor-test-agent"), &fixture).unwrap();
        settings
            .clis
            .iter_mut()
            .find(|cli| cli.id == id)
            .unwrap()
            .executable = fixture.to_string_lossy().into_owned();
    }
    harness.client.save_settings(&settings).await.unwrap();
    for (index, (id, _)) in clis.into_iter().enumerate() {
        let mut request = harness.request("ready");
        request.cli_id = Some(id);
        request.output_schema = Some(json!({"type":"object"}));
        assert_eq!(
            harness.client.start(&request).await.unwrap_err().code,
            "unsupported_capability"
        );
        assert_eq!(harness.client.tasks().await.unwrap().len(), index);
        request.output_schema = None;
        let started = harness.client.start(&request).await.unwrap();
        assert_eq!(
            harness.finished(&started.id).await.state,
            TaskState::Succeeded
        );
        let mut resume = harness.continuation(&started.id, "ready");
        resume.output_schema = Some(json!({"type":"object"}));
        assert_eq!(
            harness.client.resume(&resume).await.unwrap_err().code,
            "unsupported_capability"
        );
        assert_eq!(harness.client.tasks().await.unwrap().len(), index + 1);
    }
    harness.close().await;
}

#[tokio::test]
async fn output_schema_rejects_unsupported_adapters_and_codex_subcommands_before_enqueue() {
    let harness = Harness::new().await;
    let schema = json!({"type":"object"});
    for status in harness.client.clis().await.unwrap() {
        let id = status.config.id;
        let supported = matches!(id, CliId::Codex | CliId::Antigravity | CliId::Claude);
        assert_eq!(status.capabilities.output_schema, supported);
        if supported {
            continue;
        }
        let mut request = harness.request("ready");
        request.cli_id = Some(id);
        request.output_schema = Some(schema.clone());
        assert_eq!(
            harness.client.start(&request).await.unwrap_err().code,
            "unsupported_capability"
        );
        request.output_schema = None;
        let task = harness.client.start(&request).await.unwrap();
        assert_eq!(harness.finished(&task.id).await.state, TaskState::Succeeded);
        let mut resume = harness.continuation(&task.id, "ready");
        resume.output_schema = Some(schema.clone());
        assert_eq!(
            harness.client.resume(&resume).await.unwrap_err().code,
            "unsupported_capability"
        );
    }
    let mut request = harness.request("ready");
    for invalid in [
        json!(false),
        json!([]),
        json!({}),
        json!({"description":"x".repeat(65536)}),
        json!({"properties":{"answer":{"type":"typo"}}}),
        json!({"$ref":"#/$defs/missing"}),
        json!({"$ref":"https://example.invalid/schema.json"}),
        json!({"$ref":"file:///tmp/schema.json"}),
    ] {
        request.output_schema = Some(invalid);
        assert_eq!(
            harness.client.start(&request).await.unwrap_err().code,
            "invalid_request"
        );
    }
    let mut settings = harness.client.settings().await.unwrap();
    for name in ["codex-no-schema", "codex-exec-only"] {
        let fixture = harness
            .dir
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(env!("CARGO_BIN_EXE_pivor-test-agent"), &fixture).unwrap();
        settings.clis[0].executable = fixture.to_string_lossy().into_owned();
        settings = harness.client.save_settings(&settings).await.unwrap();
        request.output_schema = Some(schema.clone());
        if name == "codex-no-schema" {
            assert_eq!(
                harness.client.start(&request).await.unwrap_err().code,
                "unsupported_capability"
            );
        } else {
            let task = harness.client.start(&request).await.unwrap();
            assert_eq!(harness.finished(&task.id).await.state, TaskState::Succeeded);
            let mut resume = harness.continuation(&task.id, "ready");
            resume.output_schema = Some(json!({}));
            assert_eq!(
                harness.client.resume(&resume).await.unwrap_err().code,
                "invalid_request"
            );
            resume.output_schema = Some(schema.clone());
            assert_eq!(
                harness.client.resume(&resume).await.unwrap_err().code,
                "unsupported_capability"
            );
        }
    }
    assert_eq!(
        harness.client.tasks().await.unwrap().len(),
        CliId::ALL.len() - 2
    );
    harness.close().await;
}
