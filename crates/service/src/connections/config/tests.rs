use super::*;

#[test]
fn failed_commit_restores_created_replaced_and_removed_files() {
    let directory = tempfile::tempdir().unwrap();
    let created = directory.path().join("created");
    let replaced = directory.path().join("replaced");
    let removed = directory.path().join("removed");
    let last = directory.path().join("last");
    std::fs::write(&replaced, b"original").unwrap();
    std::fs::write(&removed, b"obsolete").unwrap();
    let mut installation = Installation::default();
    installation
        .prepare(created.clone(), None, Some(b"new".to_vec()), false)
        .unwrap();
    installation
        .prepare(
            replaced.clone(),
            Some(b"original".to_vec()),
            Some(b"updated".to_vec()),
            true,
        )
        .unwrap();
    installation
        .prepare(removed.clone(), Some(b"obsolete".to_vec()), None, true)
        .unwrap();
    installation
        .prepare(last.clone(), None, Some(b"last".to_vec()), false)
        .unwrap();
    std::fs::remove_file(
        installation
            .changes
            .last()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .path(),
    )
    .unwrap();
    assert!(installation.commit(|| Ok(())).is_err());
    assert!(!created.exists());
    assert!(!last.exists());
    assert_eq!(std::fs::read(&replaced).unwrap(), b"original");
    assert_eq!(std::fs::read(&removed).unwrap(), b"obsolete");
    assert_eq!(
        std::fs::read(installation.backup_path.unwrap()).unwrap(),
        b"original"
    );
}

#[test]
fn failed_verification_rolls_back_and_external_edits_are_preserved() {
    for external_edit in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config");
        std::fs::write(&path, b"original").unwrap();
        let mut installation = Installation::default();
        installation
            .prepare(
                path.clone(),
                Some(b"original".to_vec()),
                Some(b"updated".to_vec()),
                true,
            )
            .unwrap();
        let error = installation
            .commit(|| {
                assert_eq!(std::fs::read(&path).unwrap(), b"updated");
                if external_edit {
                    std::fs::write(&path, b"external edit").unwrap();
                }
                Err::<(), _>(ApiError::new("verification_failed", "Verification failed"))
            })
            .unwrap_err();
        if external_edit {
            assert_eq!(error.code, "install_rollback_failed");
            assert!(error.message.contains("recovery copy:"));
            assert_eq!(std::fs::read(&path).unwrap(), b"external edit");
        } else {
            assert_eq!(error.code, "verification_failed");
            assert_eq!(std::fs::read(&path).unwrap(), b"original");
        }
    }
}

#[test]
fn external_edit_before_commit_leaves_all_files_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first");
    let second = directory.path().join("second");
    let mut installation = Installation::default();
    installation
        .prepare(first.clone(), None, Some(b"new".to_vec()), false)
        .unwrap();
    installation
        .prepare(second.clone(), None, Some(b"new".to_vec()), false)
        .unwrap();
    std::fs::write(&second, b"external").unwrap();
    assert_eq!(
        installation.commit(|| Ok(())).unwrap_err().code,
        "config_changed"
    );
    assert!(!first.exists());
    assert_eq!(std::fs::read(&second).unwrap(), b"external");
}
