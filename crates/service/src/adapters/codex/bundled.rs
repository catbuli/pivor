use std::path::{Path, PathBuf};

const CODEX_ENTRY: &str = "Codex.app/Contents/Resources/codex";
const CHATGPT_ENTRY: &str =
    "ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex";

pub fn detect_app(path: &Path) -> Option<&'static str> {
    crate::adapters::detect_bundled_app(path, |entry| {
        [(CODEX_ENTRY, "Codex"), (CHATGPT_ENTRY, "ChatGPT")]
            .into_iter()
            .find_map(|(suffix, app)| entry.ends_with(suffix).then_some(app))
    })
}

pub fn executable_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let applications = home
            .map(|home| home.join("Applications"))
            .into_iter()
            .chain(std::iter::once(PathBuf::from("/Applications")));
        applications
            .flat_map(|path| [path.join(CODEX_ENTRY), path.join(CHATGPT_ENTRY)])
            .collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        Vec::new()
    }
}
