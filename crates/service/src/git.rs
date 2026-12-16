use std::{
    ffi::{OsStr, OsString},
    io::{self, Read},
    path::Path,
    process::{Command, ExitStatus, Stdio},
};

pub(crate) struct Git<'a> {
    root: &'a Path,
    filter_overrides: Vec<OsString>,
}

impl<'a> Git<'a> {
    pub(crate) fn new(root: &'a Path) -> Self {
        Self {
            root,
            filter_overrides: Vec::new(),
        }
    }

    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(self.root)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "--no-pager",
                "--literal-pathspecs",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.quotePath=false",
            ]);
        for (key, _) in std::env::vars_os() {
            if key != "GIT_OPTIONAL_LOCKS" && key.to_string_lossy().starts_with("GIT_") {
                command.env_remove(key);
            }
        }
        for override_value in &self.filter_overrides {
            command.arg("-c").arg(override_value);
        }
        command
    }

    pub(crate) fn disable_filters(&mut self) -> io::Result<()> {
        let config = output(
            self.command().args([
                "config",
                "--null",
                "--name-only",
                "--get-regexp",
                r"^filter\..*\.(clean|process|required)$",
            ]),
            true,
        )?;
        for key in fields(&config) {
            let mut entry = os_string(key);
            entry.push(if key.ends_with(b".required") {
                "=false"
            } else {
                "="
            });
            self.filter_overrides.push(entry);
        }
        Ok(())
    }

    pub(crate) fn output(
        &self,
        args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) -> io::Result<Vec<u8>> {
        output(self.command().args(args), false)
    }

    pub(crate) fn reference<const N: usize>(&self, args: [&str; N]) -> Option<String> {
        let value = self.output(args).ok()?;
        Some(String::from_utf8_lossy(strip_newline(&value)).into_owned())
    }
}

pub(crate) fn output(command: &mut Command, allow_difference: bool) -> io::Result<Vec<u8>> {
    let output = command.output()?;
    check_status(output.status, allow_difference)?;
    Ok(output.stdout)
}

pub(crate) fn append_output(
    command: &mut Command,
    allow_difference: bool,
    buffer: &mut Vec<u8>,
    limit: usize,
) -> io::Result<()> {
    let remaining = limit.saturating_sub(buffer.len());
    if remaining == 0 {
        return Ok(());
    }
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let result = stdout
        .by_ref()
        .take(remaining as u64)
        .read_to_end(buffer)
        .and_then(|_| io::copy(&mut stdout, &mut io::sink()));
    drop(stdout);
    check_status(child.wait()?, allow_difference)?;
    result?;
    Ok(())
}

fn check_status(status: ExitStatus, allow_difference: bool) -> io::Result<()> {
    if status.success() || (allow_difference && status.code() == Some(1)) {
        Ok(())
    } else {
        Err(io::Error::other("Git command failed"))
    }
}

pub(crate) fn fields(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
}

pub(crate) fn complete_fields(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let end = bytes
        .iter()
        .rposition(|byte| *byte == 0)
        .map_or(0, |index| index + 1);
    fields(&bytes[..end])
}

pub(crate) fn strip_newline(bytes: &[u8]) -> &[u8] {
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    if cfg!(windows) {
        bytes.strip_suffix(b"\r").unwrap_or(bytes)
    } else {
        bytes
    }
}

pub(crate) fn os_string(bytes: &[u8]) -> OsString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        OsStr::from_bytes(bytes).to_os_string()
    }
    #[cfg(not(unix))]
    {
        String::from_utf8_lossy(bytes).into_owned().into()
    }
}
