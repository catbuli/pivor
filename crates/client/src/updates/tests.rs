use super::*;
use serde_json::json;

struct MockRelease {
    url: Url,
    task: tokio::task::JoinHandle<()>,
    requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl Drop for MockRelease {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockRelease {
    async fn start(archive: Vec<u8>, checksum: &str, archive_status: u16, version: &str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let url = Url::parse(&format!("http://{address}/latest.json")).unwrap();
        let manifest = serde_json::to_vec(&json!({
                "version": version,
                "tag": format!("v{version}"),
                "published_at": "2026-12-09T00:00:00Z",
                "release_url": "https://example.com/release",
                "notes": "### Added\n\n- **Local** updates",
                "platforms": { current_platform(): { "url": format!("http://{address}/archive.tar.gz"), "signature": "test-signature" } },
                "assets": { current_platform(): { "cli": { "url": format!("http://{address}/archive.tar.gz"), "sha256": checksum } } }
            })).unwrap();
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let received = requests.clone();
        let router =
            axum::Router::new().fallback(axum::routing::get(move |uri: axum::http::Uri| {
                received.lock().unwrap().push(uri.path().to_owned());
                let (status, body) = if uri.path() == "/latest.json" {
                    (200, manifest.clone())
                } else {
                    (archive_status, archive.clone())
                };
                async move {
                    let size = body.len();
                    let chunks: Vec<_> = body
                        .chunks(17)
                        .map(|chunk| Ok::<_, std::io::Error>(chunk.to_vec()))
                        .collect();
                    axum::http::Response::builder()
                        .status(status)
                        .header(axum::http::header::CONTENT_LENGTH, size)
                        .body(axum::body::Body::from_stream(futures_util::stream::iter(
                            chunks,
                        )))
                        .unwrap()
                }
            }));
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            url,
            task,
            requests,
        }
    }
}

fn executable_name() -> &'static str {
    if cfg!(windows) { "pivor.exe" } else { "pivor" }
}

fn cli_archive(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut archive = tar::Builder::new(encoder);
    for (name, kind, contents) in entries {
        let mut header = tar::Header::new_gnu();
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(0o755);
        header.set_size(contents.len() as u64);
        if kind.is_symlink() {
            header.set_link_name("outside").unwrap();
        }
        header.set_cksum();
        archive.append(&header, *contents).unwrap();
    }
    archive.into_inner().unwrap().finish().unwrap()
}

fn installed_cli(directory: &Path) -> PathBuf {
    let executable = directory.join(executable_name());
    fs::write(&executable, b"previous-cli").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    }
    executable
}

#[tokio::test]
async fn downloads_verifies_and_atomically_replaces_cli_with_backup() {
    let directory = tempfile::tempdir().unwrap();
    let executable = installed_cli(directory.path());
    let archive = cli_archive(&[(executable_name(), tar::EntryType::Regular, b"updated-cli")]);
    let checksum = format!("{:X}", Sha256::digest(&archive));
    let server = MockRelease::start(archive, &checksum, 200, "0.2.0").await;
    let result = apply_cli_update_at("0.1.0", Some(server.url.clone()), &executable)
        .await
        .unwrap();
    assert!(result.update_available);
    assert_eq!(
        result.notes.as_deref(),
        Some("### Added\n\n- **Local** updates")
    );
    assert_eq!(fs::read(&executable).unwrap(), b"updated-cli");
    assert_eq!(
        fs::read(executable.with_extension("backup")).unwrap(),
        b"previous-cli"
    );
    assert_eq!(
        *server.requests.lock().unwrap(),
        ["/latest.json", "/archive.tar.gz"]
    );
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&executable).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}

#[tokio::test]
async fn rejects_mismatched_and_invalid_checksums_without_changing_cli() {
    for checksum in [
        "0".repeat(64),
        "a".repeat(63),
        "g".repeat(64),
        String::new(),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let executable = installed_cli(directory.path());
        let archive = cli_archive(&[(executable_name(), tar::EntryType::Regular, b"new")]);
        let server = MockRelease::start(archive, &checksum, 200, "0.2.0").await;
        let error = apply_cli_update_at("0.1.0", Some(server.url.clone()), &executable)
            .await
            .unwrap_err();
        assert_eq!(
            error.code,
            if checksum == "0".repeat(64) {
                "checksum_mismatch"
            } else {
                "invalid_checksum"
            }
        );
        assert_eq!(fs::read(&executable).unwrap(), b"previous-cli");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}

#[tokio::test]
async fn reports_download_failure_and_skips_up_to_date_downloads() {
    let directory = tempfile::tempdir().unwrap();
    let executable = installed_cli(directory.path());
    let server = MockRelease::start(Vec::new(), &"a".repeat(64), 503, "0.2.0").await;
    let error = apply_cli_update_at("0.1.0", Some(server.url.clone()), &executable)
        .await
        .unwrap_err();
    assert_eq!(error.code, "update_download_failed");
    assert_eq!(fs::read(&executable).unwrap(), b"previous-cli");
    let result = apply_cli_update_at("0.2.0", Some(server.url.clone()), &executable)
        .await
        .unwrap();
    assert!(!result.update_available);
    assert_eq!(server.requests.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn rejects_unsafe_corrupt_empty_and_duplicate_archive_entries() {
    let name = executable_name();
    let bad_archives = [
        cli_archive(&[]),
        cli_archive(&[("../pivor", tar::EntryType::Regular, b"bad")]),
        cli_archive(&[("nested/pivor", tar::EntryType::Regular, b"bad")]),
        cli_archive(&[(name, tar::EntryType::Symlink, b"")]),
        cli_archive(&[(name, tar::EntryType::Regular, b"")]),
        cli_archive(&[
            (name, tar::EntryType::Regular, b"one"),
            (name, tar::EntryType::Regular, b"two"),
        ]),
        b"invalid gzip".to_vec(),
    ];
    for archive in bad_archives {
        let directory = tempfile::tempdir().unwrap();
        let executable = installed_cli(directory.path());
        let checksum = format!("{:x}", Sha256::digest(&archive));
        let server = MockRelease::start(archive, &checksum, 200, "0.2.0").await;
        let error = apply_cli_update_at("0.1.0", Some(server.url.clone()), &executable)
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_cli_archive");
        assert_eq!(fs::read(&executable).unwrap(), b"previous-cli");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}

#[tokio::test]
async fn rejects_app_bundle_cli_before_downloading() {
    let directory = tempfile::tempdir().unwrap();
    let bundle = directory.path().join("Pivor.app/Contents/MacOS");
    fs::create_dir_all(&bundle).unwrap();
    let executable = installed_cli(&bundle);
    let error = apply_cli_update_at("0.1.0", None, &executable)
        .await
        .unwrap_err();
    assert_eq!(error.code, "app_bundle_update_required");
    assert!(error.message.contains("Pivor desktop"));
    #[cfg(unix)]
    {
        let symlink = directory.path().join("pivor-link");
        std::os::unix::fs::symlink(&executable, &symlink).unwrap();
        assert_eq!(
            standalone_executable(&symlink).unwrap_err().code,
            "app_bundle_update_required"
        );
    }
    assert_eq!(fs::read(executable).unwrap(), b"previous-cli");
}

#[test]
fn update_transport_requires_https_or_explicit_local_http() {
    for value in [
        "http://example.com/update.tar.gz",
        "file:///tmp/update.tar.gz",
        "https://user:password@example.com/update.tar.gz",
    ] {
        assert!(validate_update_url(value, true).is_err());
    }
    for value in [
        "http://127.0.0.1:8000/update.tar.gz",
        "http://localhost:8000/update.tar.gz",
    ] {
        assert!(validate_update_url(value, false).is_err());
        assert!(validate_update_url(value, true).is_ok());
    }
    assert!(validate_update_url("https://example.com/update.tar.gz", false).is_ok());
}

#[test]
fn replaces_executable_from_archive_and_preserves_previous_binary() {
    let directory = tempfile::tempdir().unwrap();
    let executable = installed_cli(directory.path());
    let staging = tempfile::tempdir_in(directory.path()).unwrap();
    let archive = staging.path().join("valid.tar.gz");
    fs::write(
        &archive,
        cli_archive(&[(executable_name(), tar::EntryType::Regular, b"new-cli")]),
    )
    .unwrap();
    replace_cli_archive(&archive, &executable, staging.path()).unwrap();
    assert_eq!(fs::read(&executable).unwrap(), b"new-cli");
    assert_eq!(
        fs::read(executable.with_extension("backup")).unwrap(),
        b"previous-cli"
    );
    let second = staging.path().join("second");
    fs::create_dir(&second).unwrap();
    fs::write(
        &archive,
        cli_archive(&[(executable_name(), tar::EntryType::Regular, b"next-cli")]),
    )
    .unwrap();
    replace_cli_archive(&archive, &executable, &second).unwrap();
    assert_eq!(fs::read(executable).unwrap(), b"next-cli");
}

#[test]
fn archive_validation_rejects_path_traversal_links_and_broken_gzip() {
    let name = executable_name();
    let valid = cli_archive(&[(name, tar::EntryType::Regular, b"new")]);
    let mut truncated = valid.clone();
    truncated.truncate(truncated.len() - 6);
    let mut corrupted = valid;
    let checksum_offset = corrupted.len() - 8;
    corrupted[checksum_offset] ^= 0xff;
    for contents in [
        cli_archive(&[]),
        cli_archive(&[("../pivor", tar::EntryType::Regular, b"bad")]),
        cli_archive(&[(name, tar::EntryType::Symlink, b"")]),
        cli_archive(&[
            (name, tar::EntryType::Regular, b"one"),
            (name, tar::EntryType::Regular, b"two"),
        ]),
        truncated,
        corrupted,
    ] {
        let directory = tempfile::tempdir().unwrap();
        let executable = installed_cli(directory.path());
        let staging = tempfile::tempdir_in(directory.path()).unwrap();
        let archive = staging.path().join("invalid.tar.gz");
        fs::write(&archive, contents).unwrap();
        assert_eq!(
            replace_cli_archive(&archive, &executable, staging.path())
                .unwrap_err()
                .code,
            "invalid_cli_archive"
        );
        assert_eq!(fs::read(executable).unwrap(), b"previous-cli");
    }
}

#[test]
fn parses_notes_and_updater_availability_without_a_dmg() {
    let manifest = json!({
        "version": "0.2.0", "tag": "v0.2.0", "published_at": "2026-12-09T00:00:00Z",
        "release_url": "https://example.com/release", "notes": "  ### Added\n\n- Update  ", "assets": {},
        "platforms": { "darwin-universal": { "url": "https://example.com/Pivor.app.tar.gz", "signature": "signed" } }
    });
    let parse = |value: &serde_json::Value, target| {
        parse_manifest(
            &serde_json::to_vec(value).unwrap(),
            "0.1.0",
            "darwin-aarch64",
            target,
        )
        .unwrap()
    };
    let result = parse(&manifest, UpdateTarget::Desktop);
    assert!(result.updater_available && result.download_url.is_none());
    assert_eq!(result.notes.as_deref(), Some("### Added\n\n- Update"));
    assert!(!parse(&manifest, UpdateTarget::Cli).updater_available);
    let mut invalid = manifest;
    invalid["platforms"]["darwin-universal"]["signature"] = "".into();
    assert!(!parse(&invalid, UpdateTarget::Desktop).updater_available);
    invalid["platforms"]["darwin-universal"]["signature"] = "signed".into();
    invalid["platforms"]["darwin-universal"]["url"] = "http://example.com/update".into();
    assert!(!parse(&invalid, UpdateTarget::Desktop).updater_available);
}

#[tokio::test]
async fn skips_unconfigured_source() {
    let url = resolve_manifest_url(None, &[], &[]).unwrap();
    let result = check_manifest("0.1.0", url, "darwin-aarch64", UpdateTarget::Desktop)
        .await
        .unwrap();
    assert_eq!(result.current_version, "0.1.0");
    assert!(!result.configured);
    assert!(!result.update_available);
    assert!(result.latest_version.is_none());
    assert_eq!(result.detail, "No release repository is configured");
}

#[test]
fn resolves_sources_in_priority_order() {
    let explicit = "http://localhost/latest.json";
    let runtime = "https://runtime.example/latest.json";
    let compiled = "https://compiled.example/latest.json";
    for (explicit, urls, repos, expected) in [
        (
            Some(explicit),
            &[Some(runtime), Some(compiled)][..],
            &[None, None, Some(DEFAULT_RELEASE_REPO)][..],
            explicit,
        ),
        (
            None,
            &[Some(runtime), Some(compiled)][..],
            &[None, None, Some(DEFAULT_RELEASE_REPO)][..],
            runtime,
        ),
        (
            None,
            &[None, Some(compiled)][..],
            &[Some("example/project"), None, Some(DEFAULT_RELEASE_REPO)][..],
            compiled,
        ),
        (
            None,
            &[None, None][..],
            &[
                Some("example/runtime"),
                Some("example/compiled"),
                Some(DEFAULT_RELEASE_REPO),
            ][..],
            "https://github.com/example/runtime/releases/latest/download/latest.json",
        ),
        (
            None,
            &[None, None][..],
            &[None, Some("example/compiled"), Some(DEFAULT_RELEASE_REPO)][..],
            "https://github.com/example/compiled/releases/latest/download/latest.json",
        ),
        (
            None,
            &[None, None][..],
            &[None, None, Some(DEFAULT_RELEASE_REPO)][..],
            "https://github.com/catbuli/pivor/releases/latest/download/latest.json",
        ),
    ] {
        assert_eq!(
            resolve_manifest_url(explicit, urls, repos)
                .unwrap()
                .unwrap()
                .as_str(),
            expected
        );
    }
    assert!(
        resolve_manifest_url(
            Some("file:///latest.json"),
            &[Some(runtime), None],
            &[None, None]
        )
        .is_err()
    );
    assert!(
        resolve_manifest_url(None, &[None, None], &[Some("example/../project"), None]).is_err()
    );
}

#[test]
fn manifest_update_decisions_follow_semver_precedence() {
    let body = |version: &str| {
        serde_json::to_vec(&json!({
            "version": version,
            "tag": format!("v{version}"),
            "published_at": "2026-12-09T00:00:00Z",
            "release_url": "https://example.com/release",
            "assets": {}
        }))
        .unwrap()
    };
    for (current, latest, available) in [
        ("0.2.0-beta.2", "0.2.0-beta.11", true),
        ("0.2.0-alpha.1", "0.2.0-alpha.beta", true),
        ("0.2.0-rc.1", "0.2.0", true),
        ("0.2.0", "0.2.0-rc.1", false),
        ("0.2.10", "0.10.0", true),
        ("0.2.0+build.01", "0.2.0+build.02", false),
        ("0.2.0+build.02", "0.2.0+build.01", false),
        ("0.2.0", "0.1.0", false),
        ("0.2.0", "0.2.0", false),
    ] {
        let result =
            parse_manifest(&body(latest), current, "darwin-aarch64", UpdateTarget::Cli).unwrap();
        assert_eq!(result.update_available, available, "{current} -> {latest}");
        assert_eq!(result.latest_version.as_deref(), Some(latest));
    }
    for invalid in [
        "0.2",
        "0.02.0",
        "0.2.0-beta.01",
        "0.2.0-",
        "0.2.0+a..b",
        "v0.2.0",
    ] {
        assert_eq!(
            parse_manifest(&body(invalid), "0.1.0", "darwin-aarch64", UpdateTarget::Cli)
                .unwrap_err()
                .code,
            "invalid_manifest"
        );
        assert_eq!(
            parse_manifest(&body("0.2.0"), invalid, "darwin-aarch64", UpdateTarget::Cli)
                .unwrap_err()
                .code,
            "invalid_current_version"
        );
    }
}

#[test]
fn parses_manifest_and_matches_platform_assets() {
    let asset = |name: &str, hex: &str| {
        json!({
            "name": name,
            "url": format!("https://example.com/{name}"),
            "sha256": hex.repeat(64),
            "size": 100,
        })
    };
    let body = serde_json::to_vec(&json!({
        "version": "0.2.0",
        "tag": "v0.2.0",
        "published_at": "2026-12-07T00:00:00.000Z",
        "release_url": "https://example.com/releases/tag/v0.2.0",
        "notes_url": "https://example.com/notes",
        "assets": {
            "darwin-aarch64": {
                "dmg": asset("Pivor_aarch64.dmg", "a"),
                "cli": asset("pivor-aarch64-apple-darwin.tar.gz", "b"),
            },
            "darwin-x86_64": { "cli": asset("pivor-x86_64-apple-darwin.tar.gz", "c") },
            "darwin-universal": { "dmg": asset("Pivor_universal.dmg", "d") },
        }
    }))
    .unwrap();
    for (platform, target, name, hex) in [
        (
            "darwin-aarch64",
            UpdateTarget::Desktop,
            "Pivor_aarch64.dmg",
            "a",
        ),
        (
            "darwin-aarch64",
            UpdateTarget::Cli,
            "pivor-aarch64-apple-darwin.tar.gz",
            "b",
        ),
        (
            "darwin-x86_64",
            UpdateTarget::Cli,
            "pivor-x86_64-apple-darwin.tar.gz",
            "c",
        ),
        (
            "darwin-x86_64",
            UpdateTarget::Desktop,
            "Pivor_universal.dmg",
            "d",
        ),
    ] {
        let result = parse_manifest(&body, "0.2.0-beta.1", platform, target).unwrap();
        assert!(result.configured && result.update_available);
        assert_eq!(result.latest_version.as_deref(), Some("0.2.0"));
        assert_eq!(result.tag.as_deref(), Some("v0.2.0"));
        assert_eq!(
            result.published_at.as_deref(),
            Some("2026-12-07T00:00:00.000Z")
        );
        assert_eq!(
            result.release_url.as_deref(),
            Some("https://example.com/releases/tag/v0.2.0")
        );
        assert_eq!(
            result.download_url,
            Some(format!("https://example.com/{name}"))
        );
        assert_eq!(result.sha256, Some(hex.repeat(64)));
    }
    let result = parse_manifest(&body, "0.2.0", "linux-x86_64", UpdateTarget::Desktop).unwrap();
    assert!(!result.update_available);
    assert!(result.download_url.is_none() && result.sha256.is_none());
    assert!(parse_manifest(b"{}", "0.1.0", "darwin-aarch64", UpdateTarget::Desktop).is_err());
}
