use pivor_core::{ApiError, MAX_INPUT_BYTES, StartTaskRequest};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

const MAX_FILES: usize = 32;
const MAX_PATH_BYTES: usize = 1024;
const MAX_SCHEMA_BYTES: usize = 64 * 1024;
const TASK_INSTRUCTIONS: &str = "Task instructions:\n";

pub(super) fn attach_references(
    request: &mut StartTaskRequest,
    instructions: Option<&str>,
    handoff: Option<&str>,
) -> Result<(), ApiError> {
    let references = checked_reference_prefix(
        &request.prompt,
        request.files.as_deref(),
        instructions,
        handoff,
    )?;
    request.prompt.insert_str(0, &references);
    Ok(())
}

pub(super) fn validate_known_input(
    prompt: &str,
    files: Option<&[String]>,
    instructions: Option<&str>,
) -> Result<(), ApiError> {
    checked_reference_prefix(prompt, files, instructions, None).map(|_| ())
}

pub(super) fn handoff_budget(
    request: &StartTaskRequest,
    instructions: Option<&str>,
) -> Result<usize, ApiError> {
    let references = reference_prefix(request.files.as_deref(), instructions)?;
    Ok(MAX_INPUT_BYTES
        .saturating_sub(references.len() + request.prompt.len() + TASK_INSTRUCTIONS.len()))
}

fn checked_reference_prefix(
    prompt: &str,
    files: Option<&[String]>,
    instructions: Option<&str>,
    handoff: Option<&str>,
) -> Result<String, ApiError> {
    let mut references = reference_prefix(files, instructions)?;
    if let Some(reference) = handoff {
        references.push_str(reference);
    }
    if !references.is_empty() {
        references.push_str(TASK_INSTRUCTIONS);
    }
    if references.len() + prompt.len() > MAX_INPUT_BYTES {
        return Err(ApiError::new(
            "invalid_request",
            "The combined task input exceeds 64 KiB. Shorten the prompt, agent instructions or references",
        ));
    }
    Ok(references)
}

fn reference_prefix(
    files: Option<&[String]>,
    instructions: Option<&str>,
) -> Result<String, ApiError> {
    let mut references = String::new();
    if let Some(text) = instructions.filter(|text| !text.trim().is_empty()) {
        references.push_str(&format!("Agent instructions:\n{text}\n\n"));
    }
    if let Some(files) = files {
        let paths = serde_json::to_string_pretty(files).map_err(crate::internal)?;
        references.push_str(&format!(
            "Reference files (paths are relative to the task working directory). Read these files directly as needed:\n{paths}\n\n"
        ));
    }
    Ok(references)
}

fn invalid_files(message: &str) -> ApiError {
    ApiError::new("invalid_request", format!("files {message}"))
}

pub(super) fn normalize_files(files: &mut Option<Vec<String>>) -> Result<(), ApiError> {
    let Some(paths) = files else {
        return Ok(());
    };
    if paths.len() > MAX_FILES {
        return Err(invalid_files("Reference at most 32 files"));
    }
    for path in paths.iter_mut() {
        if path.is_empty() || path.len() > MAX_PATH_BYTES || path.contains('\0') {
            return Err(invalid_files(
                "Paths must be 1 to 1024 bytes long and contain no NUL characters",
            ));
        }
        let normalized: PathBuf = Path::new(path)
            .components()
            .filter(|component| *component != Component::CurDir)
            .collect();
        if normalized.as_os_str().is_empty() {
            return Err(invalid_files("The path must point to a regular file"));
        }
        *path = normalized
            .into_os_string()
            .into_string()
            .map_err(|_| invalid_files("The path must be valid UTF-8"))?;
    }
    paths.sort_unstable();
    paths.dedup();
    if paths.is_empty() {
        *files = None;
    }
    Ok(())
}

pub(super) fn resolve_files(
    files: Option<&[String]>,
    cwd: &Path,
    root: &Path,
    original_root: Option<&Path>,
) -> Result<Option<Vec<String>>, ApiError> {
    files
        .map(|files| {
            let mut resolved = Vec::with_capacity(files.len());
            for name in files {
                let path = Path::new(name);
                let invalid =
                    || invalid_files(&format!("References must point to existing regular files inside the task directory: {name:?}"));
                let candidate = if path.is_absolute() {
                    if path.starts_with(root) {
                        path.to_path_buf()
                    } else if let Some(relative) =
                        original_root.and_then(|original| path.strip_prefix(original).ok())
                    {
                        root.join(relative)
                    } else {
                        let canonical = std::fs::canonicalize(path).map_err(|_| invalid())?;
                        if let Some(relative) =
                            original_root.and_then(|original| canonical.strip_prefix(original).ok())
                        {
                            root.join(relative)
                        } else {
                            canonical
                        }
                    }
                } else {
                    if !matches!(
                        path.components().next(),
                        Some(Component::Normal(_) | Component::CurDir | Component::ParentDir)
                    ) {
                        return Err(invalid());
                    }
                    cwd.join(path)
                };
                let relative = candidate.strip_prefix(root).map_err(|_| invalid())?;
                let mut depth = 0usize;
                for component in relative.components() {
                    match component {
                        Component::Normal(_) => depth += 1,
                        Component::ParentDir => depth = depth.checked_sub(1).ok_or_else(invalid)?,
                        _ => {}
                    }
                }
                let canonical = std::fs::canonicalize(candidate).map_err(|_| invalid())?;
                if !canonical.starts_with(root) || !canonical.is_file() {
                    return Err(invalid());
                }
                let from = cwd.components();
                let to = canonical.components();
                let shared = from
                    .clone()
                    .zip(to.clone())
                    .take_while(|(a, b)| a == b)
                    .count();
                let relative: PathBuf = (shared..from.count())
                    .map(|_| Component::ParentDir)
                    .chain(to.skip(shared))
                    .collect();
                let relative = relative.to_str().ok_or_else(invalid)?;
                if relative.len() > MAX_PATH_BYTES {
                    return Err(invalid_files("A normalized path cannot exceed 1024 bytes"));
                }
                resolved.push(relative.to_owned());
            }
            resolved.sort_unstable();
            resolved.dedup();
            if resolved.len() > MAX_FILES {
                return Err(invalid_files("Reference at most 32 files"));
            }
            Ok(resolved)
        })
        .transpose()
}

pub(super) fn validate_schema_size(schema: Option<&Value>) -> Result<(), ApiError> {
    if let Some(schema) = schema
        && (!schema.as_object().is_some_and(|object| !object.is_empty())
            || serde_json::to_vec(schema).map_err(crate::internal)?.len() > MAX_SCHEMA_BYTES)
    {
        return Err(ApiError::new(
            "invalid_request",
            "output_schema must be a non-empty JSON object no larger than 64 KiB when serialized",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
