use fs2::FileExt;
use pivor_core::ServiceLogLevel;
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

const FILE_NAME: &str = "pivor.log";
const ROTATE_BYTES: u64 = 2 * 1024 * 1024;
const ARCHIVES: u8 = 3;

pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

pub fn ensure_file(data_dir: &Path) -> io::Result<PathBuf> {
    let _lock = lock(data_dir)?;
    let path = path(data_dir);
    private_file(&path)?;
    Ok(path)
}

pub fn append(
    data_dir: &Path,
    level: ServiceLogLevel,
    target: &str,
    message: &str,
    detail: Option<&str>,
) -> io::Result<()> {
    let _lock = lock(data_dir)?;
    let path = path(data_dir);
    let mut file = private_file(&path)?;
    if file.metadata()?.len() > ROTATE_BYTES {
        drop(file);
        rotate(data_dir)?;
        file = private_file(&path)?;
    }
    file.write_all(format_line(level, target, message, detail).as_bytes())
}

pub fn format_line(
    level: ServiceLogLevel,
    target: &str,
    message: &str,
    detail: Option<&str>,
) -> String {
    let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let level = match level {
        ServiceLogLevel::Info => "INFO",
        ServiceLogLevel::Warn => "WARN",
        ServiceLogLevel::Error => "ERROR",
    };
    let target = single_line(target);
    let message = single_line(message);
    match detail {
        Some(detail) => format!(
            "{timestamp} {level:<5} [{target}] {message} | {}\n",
            single_line(detail)
        ),
        None => format!("{timestamp} {level:<5} [{target}] {message}\n"),
    }
}

fn single_line(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut in_break = false;
    for character in text.chars() {
        if matches!(character, '\r' | '\n') {
            if !in_break {
                result.push(' ');
            }
            in_break = true;
        } else {
            result.push(character);
            in_break = false;
        }
    }
    result
}

fn lock(data_dir: &Path) -> io::Result<File> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(data_dir)?;
    let file = private_file(&data_dir.join("pivor.log.lock"))?;
    FileExt::lock_exclusive(&file)?;
    Ok(file)
}

pub(super) fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if file.metadata()?.permissions().mode() & 0o777 != 0o600 {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(file)
}

fn rotate(data_dir: &Path) -> io::Result<()> {
    let archive = |index| data_dir.join(format!("{FILE_NAME}.{index}"));
    match fs::remove_file(archive(ARCHIVES)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    for index in (1..ARCHIVES).rev() {
        match fs::rename(archive(index), archive(index + 1)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    fs::rename(path(data_dir), archive(1))
}

#[cfg(test)]
mod tests;
