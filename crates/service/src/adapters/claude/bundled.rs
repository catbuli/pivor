use std::path::{Path, PathBuf};

pub fn detect_app(path: &Path) -> Option<&'static str> {
    crate::adapters::detect_bundled_app(path, |entry| {
        if entry.ends_with("claude.app/Contents/MacOS/claude")
            || entry.ends_with("Claude.app/Contents/MacOS/claude")
        {
            return Some("Claude");
        }
        let version_dir = entry.parent()?;
        (entry.file_name()? == "claude"
            && version_dir.parent()?.ends_with("Claude/claude-code")
            && version_number(version_dir.file_name()?.to_str()?).is_some())
        .then_some("Claude")
    })
}

fn version_number(name: &str) -> Option<semver::Version> {
    semver::Version::parse(name.strip_prefix('v').unwrap_or(name)).ok()
}

pub fn executable_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home.map(|home| {
            bundled_executable_candidates(
                &home.join("Library/Application Support/Claude/claude-code"),
            )
        })
        .unwrap_or_default()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        Vec::new()
    }
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn bundled_executable_candidates(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut versions: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let version = version_number(name)?;
            entry.path().is_dir().then_some((version, entry.path()))
        })
        .collect();
    versions
        .sort_by(|(a, path_a), (b, path_b)| b.cmp_precedence(a).then_with(|| path_b.cmp(path_a)));
    versions
        .into_iter()
        .flat_map(|(_, path)| {
            [
                path.join("claude.app/Contents/MacOS/claude"),
                path.join("claude"),
            ]
        })
        .filter(|path| {
            std::fs::symlink_metadata(path)
                .is_ok_and(|metadata| metadata.is_file() || metadata.is_symlink())
        })
        .collect()
}
