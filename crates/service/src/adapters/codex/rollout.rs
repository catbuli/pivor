use crate::{adapters::ResolvedSettings, executables::ExecutableEnvironment};
use chrono::{DateTime, Utc};
use pivor_core::{CliConfig, CliId};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::mpsc;
use uuid::Uuid;

const MAX_ENTRIES: usize = 16_384;
const MAX_WINDOW_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) struct RolloutLookup {
    sessions: PathBuf,
    started_at: i64,
}

impl RolloutLookup {
    pub fn for_execution(
        config: &CliConfig,
        environment: &ExecutableEnvironment,
        cwd: &Path,
    ) -> Option<Self> {
        if config.id != CliId::Codex || config.interactive_approval {
            return None;
        }
        let home = environment.directories(CliId::Codex).execution?;
        Some(Self {
            sessions: cwd.join(home).join("sessions"),
            started_at: Utc::now().timestamp_millis(),
        })
    }

    pub fn watch(&self, thread: &str) -> Option<mpsc::Receiver<ResolvedSettings>> {
        let thread = thread_uuid(thread)?;
        let sessions = self.sessions.clone();
        let started_at = self.started_at;
        let (sender, receiver) = mpsc::channel(1);
        tokio::spawn(async move {
            let mut rollout = None;
            for delay in [0, 150, 500, 1500] {
                tokio::select! {
                    _ = sender.closed() => break,
                    _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
                }
                let sessions = sessions.clone();
                let result = tokio::task::spawn_blocking(move || {
                    let rollout = rollout.or_else(|| find_rollout(&sessions, thread));
                    let settings = rollout
                        .as_deref()
                        .and_then(|path| read_rollout(&sessions, path, started_at));
                    (rollout, settings)
                })
                .await;
                let Ok((path, settings)) = result else {
                    break;
                };
                rollout = path;
                if let Some(settings) = settings {
                    let complete = settings.model.is_some() && settings.reasoning_effort.is_some();
                    if sender.send(settings).await.is_err() || complete {
                        break;
                    }
                }
            }
        });
        Some(receiver)
    }

    pub async fn read(&self, thread: &str) -> Option<ResolvedSettings> {
        let thread = thread_uuid(thread)?;
        let sessions = self.sessions.clone();
        let started_at = self.started_at;
        tokio::task::spawn_blocking(move || {
            let path = find_rollout(&sessions, thread)?;
            read_rollout(&sessions, &path, started_at)
        })
        .await
        .ok()
        .flatten()
    }
}

fn thread_uuid(thread: &str) -> Option<Uuid> {
    if thread.len() != 36 {
        return None;
    }
    Uuid::try_parse(thread).ok()
}

fn find_rollout(sessions: &Path, thread: Uuid) -> Option<PathBuf> {
    if !sessions.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let suffix = format!("-{thread}.jsonl");
    let mut remaining = MAX_ENTRIES;
    let mut directories = vec![(sessions.to_owned(), 0)];
    while let Some((path, depth)) = directories.pop() {
        let Ok(entries) = fs::read_dir(path) else {
            continue;
        };
        let mut children = Vec::new();
        for entry in entries {
            remaining = remaining.checked_sub(1)?;
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if kind.is_file() && name.starts_with("rollout-") && name.ends_with(&suffix) {
                return Some(entry.path());
            }
            if kind.is_dir()
                && depth < 3
                && name.len() == if depth == 0 { 4 } else { 2 }
                && name.bytes().all(|byte| byte.is_ascii_digit())
            {
                children.push((entry.path(), depth + 1));
            }
        }
        children.sort_unstable();
        directories.extend(children);
    }
    None
}

fn read_rollout(sessions: &Path, path: &Path, started_at: i64) -> Option<ResolvedSettings> {
    if !sessions.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let root = sessions.canonicalize().ok()?;
    if !path.canonicalize().ok()?.starts_with(root) || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let mut settings = ResolvedSettings::default();
    let size = metadata.len();
    if size <= 2 * MAX_WINDOW_BYTES {
        scan_window(&mut file, size, false, started_at, &mut settings).ok()?;
    } else {
        scan_window(
            &mut file,
            MAX_WINDOW_BYTES,
            false,
            started_at,
            &mut settings,
        )
        .ok()?;
        file.seek(SeekFrom::Start(size - MAX_WINDOW_BYTES - 1))
            .ok()?;
        scan_window(
            &mut file,
            MAX_WINDOW_BYTES + 1,
            true,
            started_at,
            &mut settings,
        )
        .ok()?;
    }
    (settings.model.is_some() || settings.reasoning_effort.is_some()).then_some(settings)
}

fn scan_window(
    file: &mut File,
    limit: u64,
    skip_partial_line: bool,
    started_at: i64,
    settings: &mut ResolvedSettings,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(file.take(limit));
    if skip_partial_line {
        reader.skip_until(b'\n')?;
    }
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        if let Ok(event) = serde_json::from_slice::<Value>(&line)
            && event["type"] == "turn_context"
            && event["timestamp"]
                .as_str()
                .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
                .is_some_and(|time| time.timestamp_millis() >= started_at)
        {
            let payload = &event["payload"];
            let collaboration = &payload["collaboration_mode"]["settings"];
            let observation = ResolvedSettings::new(
                super::super::first_nonblank([&payload["model"], &collaboration["model"]]),
                super::super::first_nonblank([
                    &payload["effort"],
                    &collaboration["reasoning_effort"],
                    &payload["reasoning_effort"],
                ]),
            );
            settings.model = observation.model.or(settings.model.take());
            settings.reasoning_effort = observation
                .reasoning_effort
                .or(settings.reasoning_effort.take());
        }
        line.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
