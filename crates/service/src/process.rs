use std::{
    io,
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::process::{Child, Command};

mod capture;
pub(crate) mod model_query;
#[cfg(unix)]
pub(crate) use capture::collect_output;
pub(crate) use capture::{CommandTimeout, capture_output, collect_output_until, read_bounded};

const CLEANUP_TIMEOUT: Duration = Duration::from_millis(1500);
const CLEANUP_POLL: Duration = Duration::from_millis(25);
#[cfg(unix)]
const TERMINATION_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub pgid: Option<i32>,
    pub started_at_us: Option<u64>,
}

#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrphanCleanupOutcome {
    AlreadyExited,
    Terminated,
    IdentityMismatch,
    Unavailable,
    Failed(String),
}

#[cfg(target_os = "linux")]
fn spawn_child(command: &mut Command) -> io::Result<Child> {
    for attempt in 0..5 {
        match command.spawn() {
            Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy && attempt < 4 => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
    unreachable!()
}

#[cfg(not(target_os = "linux"))]
fn spawn_child(command: &mut Command) -> io::Result<Child> {
    command.spawn()
}

pub struct ManagedChild {
    pub child: Child,
    #[cfg(unix)]
    group: Option<i32>,
    #[cfg(unix)]
    group_signalled: bool,
    #[cfg(windows)]
    job_signalled: bool,
    #[cfg(windows)]
    job: windows_sys::Win32::Foundation::HANDLE,
}

impl ManagedChild {
    pub fn spawn(command: Command) -> io::Result<Self> {
        Self::spawn_with_stdin(command, Stdio::null())
    }

    pub fn spawn_with_stdin(mut command: Command, stdin: Stdio) -> io::Result<Self> {
        command.stdin(stdin);
        #[cfg(unix)]
        command.process_group(0);
        Self::spawn_managed(command, Stdio::piped())
    }

    #[cfg(unix)]
    pub fn spawn_without_terminal(mut command: Command, stderr: Stdio) -> io::Result<Self> {
        command.stdin(Stdio::null());
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Self::spawn_managed(command, stderr)
    }

    fn spawn_managed(mut command: Command, stderr: Stdio) -> io::Result<Self> {
        command
            .stdout(Stdio::piped())
            .stderr(stderr)
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(
            windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP
                | windows_sys::Win32::System::Threading::CREATE_SUSPENDED,
        );
        let child = spawn_child(&mut command)?;
        #[cfg(windows)]
        {
            use std::mem::size_of;
            use windows_sys::Win32::{
                Foundation::CloseHandle,
                System::{JobObjects::*, Threading::*},
            };
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let configured = unsafe {
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as _,
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            let process = unsafe {
                OpenProcess(
                    PROCESS_SET_QUOTA | PROCESS_TERMINATE,
                    0,
                    child.id().unwrap_or(0),
                )
            };
            let assigned = if process.is_null() {
                0
            } else {
                unsafe { AssignProcessToJobObject(job, process) }
            };
            if !process.is_null() {
                unsafe {
                    CloseHandle(process);
                }
            }
            if configured == 0 || assigned == 0 {
                let error = io::Error::last_os_error();
                unsafe {
                    CloseHandle(job);
                }
                return Err(error);
            }
            let managed = Self {
                child,
                job,
                job_signalled: false,
            };
            resume_suspended_process(managed.child.id().unwrap_or(0))?;
            Ok(managed)
        }
        #[cfg(not(windows))]
        {
            #[cfg(unix)]
            let group = child.id().map(|pid| pid as i32);
            Ok(Self {
                child,
                #[cfg(unix)]
                group,
                #[cfg(unix)]
                group_signalled: false,
            })
        }
    }

    pub fn identity(&self) -> Option<ProcessIdentity> {
        let pid = self.child.id()?;
        Some(ProcessIdentity {
            pid,
            pgid: self.process_group(),
            started_at_us: process_start_time(pid),
        })
    }

    fn process_group(&self) -> Option<i32> {
        #[cfg(unix)]
        {
            self.group
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    pub async fn wait_for_exit(&mut self) -> io::Result<()> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(pid) = self.child.id() {
            use tokio::signal::unix::{SignalKind, signal};

            let mut exits = signal(SignalKind::child())?;
            loop {
                if waitid_exited(pid)? {
                    break;
                }
                exits.recv().await;
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        self.child.wait().await?;
        Ok(())
    }

    pub async fn wait_for_exit_and_terminate(&mut self) -> io::Result<ExitStatus> {
        self.wait_for_exit().await?;
        self.terminate_process_tree().await
    }

    pub async fn terminate_process_tree_gracefully(&mut self) -> io::Result<ExitStatus> {
        #[cfg(unix)]
        if let Some(group) = self.group
            && !self.group_signalled
            && self.child.id() == Some(group as u32)
            && signal_group(group, libc::SIGTERM).is_ok()
        {
            let deadline = tokio::time::Instant::now() + TERMINATION_GRACE;
            if wait_for_cleanup(deadline, || group_running(group))
                .await
                .is_ok()
            {
                self.group_signalled = true;
            }
        }
        self.terminate_process_tree().await
    }

    pub async fn terminate_process_tree(&mut self) -> io::Result<ExitStatus> {
        let deadline = tokio::time::Instant::now() + CLEANUP_TIMEOUT;
        #[cfg(unix)]
        let mut group_eperm = None;
        #[cfg(unix)]
        if let Some(group) = self.group
            && !self.group_signalled
        {
            if self.child.id() != Some(group as u32) {
                self.group = None;
                return Err(io::Error::other(
                    "The process group leader was reaped. Cannot safely terminate the group",
                ));
            }
            match signal_group(group, libc::SIGKILL) {
                Ok(_) => self.group_signalled = true,
                Err(error) if error.raw_os_error() == Some(libc::EPERM) => {
                    group_eperm = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        #[cfg(windows)]
        if !self.job_signalled {
            let result =
                unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.job, 1) };
            if result == 0 {
                return Err(io::Error::last_os_error());
            }
            self.job_signalled = true;
        }
        let status = tokio::time::timeout_at(deadline, self.child.wait())
            .await
            .map_err(|_| cleanup_timeout())??;
        #[cfg(unix)]
        if let Some(group) = self.group {
            if let Some(error) = group_eperm {
                if group_exists(group)? {
                    return Err(error);
                }
            } else {
                wait_for_cleanup(deadline, || group_exists(group)).await?;
            }
            self.group = None;
        }
        #[cfg(windows)]
        {
            let job = self.job as usize;
            wait_for_cleanup(deadline, move || job_has_processes(job as _)).await?;
        }
        Ok(status)
    }
}

fn cleanup_timeout() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "Could not confirm that the process group exited within 1.5 seconds",
    )
}

#[cfg(any(unix, windows))]
async fn wait_for_cleanup(
    deadline: tokio::time::Instant,
    mut has_processes: impl FnMut() -> io::Result<bool>,
) -> io::Result<()> {
    while has_processes()? {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Err(cleanup_timeout());
        }
        tokio::time::sleep_until(deadline.min(now + CLEANUP_POLL)).await;
    }
    Ok(())
}

#[cfg(windows)]
fn job_has_processes(job: windows_sys::Win32::Foundation::HANDLE) -> io::Result<bool> {
    use windows_sys::Win32::System::JobObjects::*;

    let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
    let result = unsafe {
        QueryInformationJobObject(
            job,
            JobObjectBasicAccountingInformation,
            (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
            std::ptr::null_mut(),
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.ActiveProcesses != 0)
}
#[cfg(windows)]
fn resume_suspended_process(pid: u32) -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{Diagnostics::ToolHelp::*, Threading::*},
    };
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let result = (|| {
        let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut found = unsafe { Thread32First(snapshot, &mut entry) };
        while found != 0 {
            if entry.th32OwnerProcessID == pid {
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if thread.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let resumed = unsafe { ResumeThread(thread) };
                let error = io::Error::last_os_error();
                unsafe {
                    CloseHandle(thread);
                }
                return if resumed == u32::MAX {
                    Err(error)
                } else {
                    Ok(())
                };
            }
            found = unsafe { Thread32Next(snapshot, &mut entry) };
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Could not find the managed process's initial thread",
        ))
    })();
    unsafe {
        CloseHandle(snapshot);
    }
    result
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn waitid_exited(pid: u32) -> io::Result<bool> {
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result != 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        return Ok(unsafe { info.si_pid() } != 0);
    }
}

#[cfg(unix)]
fn signal_group(pgid: i32, signal: i32) -> io::Result<bool> {
    if pgid <= 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid process group ID",
        ));
    }
    if unsafe { libc::kill(-pgid, signal) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(false);
    }
    Err(error)
}

#[cfg(unix)]
fn group_exists(pgid: i32) -> io::Result<bool> {
    match signal_group(pgid, 0) {
        Err(error) if error.raw_os_error() == Some(libc::EPERM) => Ok(true),
        result => result,
    }
}

#[cfg(target_os = "macos")]
fn group_running(group: i32) -> io::Result<bool> {
    if !waitid_exited(group as u32)? {
        return Ok(true);
    }
    let mut members = [0i32; 2];
    let count = unsafe {
        libc::proc_listpgrppids(
            group,
            members.as_mut_ptr().cast(),
            std::mem::size_of_val(&members) as i32,
        )
    };
    if count <= 0 {
        return group_exists(group);
    }
    Ok(members.iter().any(|&pid| pid > 0 && pid != group))
}

#[cfg(target_os = "linux")]
fn group_running(group: i32) -> io::Result<bool> {
    if !waitid_exited(group as u32)? {
        return Ok(true);
    }
    for entry in std::fs::read_dir("/proc")? {
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        if pid != group && unsafe { libc::getpgid(pid) } == group {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn group_running(group: i32) -> io::Result<bool> {
    group_exists(group)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn terminate_orphaned_processes(identities: Vec<ProcessIdentity>) -> Vec<OrphanCleanupOutcome> {
    let deadline = std::time::Instant::now() + CLEANUP_TIMEOUT;
    let mut pending: Vec<_> = identities.iter().map(signal_orphaned_process).collect();
    loop {
        let now = std::time::Instant::now();
        for result in &mut pending {
            let Ok(pgid) = *result else { continue };
            match group_exists(pgid) {
                Ok(false) => *result = Err(OrphanCleanupOutcome::Terminated),
                Ok(true) if now >= deadline => {
                    *result = Err(OrphanCleanupOutcome::Failed(cleanup_timeout().to_string()));
                }
                Ok(true) => {}
                Err(error) => *result = Err(OrphanCleanupOutcome::Failed(error.to_string())),
            }
        }
        if pending.iter().all(Result::is_err) {
            return pending.into_iter().map(Result::unwrap_err).collect();
        }
        std::thread::sleep(CLEANUP_POLL.min(deadline.saturating_duration_since(now)));
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn terminate_orphaned_processes(identities: Vec<ProcessIdentity>) -> Vec<OrphanCleanupOutcome> {
    vec![OrphanCleanupOutcome::Unavailable; identities.len()]
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn signal_orphaned_process(identity: &ProcessIdentity) -> Result<i32, OrphanCleanupOutcome> {
    let Some(pgid) = identity.pgid else {
        return Err(OrphanCleanupOutcome::Unavailable);
    };
    if pgid <= 1 || u32::try_from(pgid) != Ok(identity.pid) {
        return Err(OrphanCleanupOutcome::IdentityMismatch);
    }
    match probe_process(pgid) {
        ProcessProbe::Present {
            pgid: actual,
            started_at_us,
        } => {
            let Some(expected) = identity.started_at_us else {
                return Err(OrphanCleanupOutcome::Unavailable);
            };
            if actual != pgid || started_at_us != expected {
                return Err(OrphanCleanupOutcome::IdentityMismatch);
            }
        }
        ProcessProbe::Missing => return Err(unconfirmed_or_exited(pgid)),
        ProcessProbe::Unknown => return Err(OrphanCleanupOutcome::Unavailable),
    }
    match signal_group(pgid, libc::SIGKILL) {
        Ok(true) => Ok(pgid),
        Ok(false) => Err(unconfirmed_or_exited(pgid)),
        Err(error) => Err(OrphanCleanupOutcome::Failed(error.to_string())),
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn unconfirmed_or_exited(pgid: i32) -> OrphanCleanupOutcome {
    match group_exists(pgid) {
        Ok(false) => OrphanCleanupOutcome::AlreadyExited,
        Ok(true) => OrphanCleanupOutcome::Unavailable,
        Err(error) => OrphanCleanupOutcome::Failed(error.to_string()),
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
enum ProcessProbe {
    Present { pgid: i32, started_at_us: u64 },
    Missing,
    Unknown,
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn unreadable_process(pid: i32) -> ProcessProbe {
    if unsafe { libc::kill(pid, 0) } != 0
        && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    {
        ProcessProbe::Missing
    } else {
        ProcessProbe::Unknown
    }
}

#[cfg(target_os = "macos")]
fn probe_process(pid: i32) -> ProcessProbe {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            1,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    if read != size || info.pbi_pid != pid as u32 {
        return unreadable_process(pid);
    }
    let Ok(pgid) = i32::try_from(info.pbi_pgid) else {
        return ProcessProbe::Unknown;
    };
    ProcessProbe::Present {
        pgid,
        started_at_us: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
    }
}

#[cfg(target_os = "linux")]
fn probe_process(pid: i32) -> ProcessProbe {
    let stat = match std::fs::read(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat,
        Err(_) => return unreadable_process(pid),
    };
    match linux_stat_identity(&stat) {
        Some((pgid, ticks)) => match linux_start_time(ticks) {
            Some(started_at_us) => ProcessProbe::Present {
                pgid,
                started_at_us,
            },
            None => ProcessProbe::Unknown,
        },
        None => ProcessProbe::Unknown,
    }
}

#[cfg(target_os = "linux")]
fn linux_stat_identity(stat: &[u8]) -> Option<(i32, u64)> {
    let name_end = stat.iter().rposition(|byte| *byte == b')')?;
    let mut fields = stat[name_end + 1..]
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty());
    let pgid = std::str::from_utf8(fields.nth(2)?).ok()?.parse().ok()?;
    let ticks = std::str::from_utf8(fields.nth(16)?).ok()?.parse().ok()?;
    Some((pgid, ticks))
}

#[cfg(target_os = "linux")]
fn linux_start_time(ticks: u64) -> Option<u64> {
    let ticks_per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks_per_second <= 0 {
        return None;
    }
    let boot_time = std::fs::read_to_string("/proc/stat").ok()?;
    let boot_time = boot_time
        .lines()
        .find_map(|line| line.strip_prefix("btime "))?
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(
        boot_time
            .saturating_mul(1_000_000)
            .saturating_add(ticks.saturating_mul(1_000_000) / ticks_per_second as u64),
    )
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn process_start_time(pid: u32) -> Option<u64> {
    let pid = i32::try_from(pid).ok().filter(|pid| *pid > 1)?;
    match probe_process(pid) {
        ProcessProbe::Present { started_at_us, .. } => Some(started_at_us),
        _ => None,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn process_start_time(_pid: u32) -> Option<u64> {
    None
}

#[cfg(unix)]
impl Drop for ManagedChild {
    fn drop(&mut self) {
        if let Some(group) = self.group
            && !self.group_signalled
            && self.child.id() == Some(group as u32)
        {
            let _ = signal_group(group, libc::SIGKILL);
        }
    }
}

#[cfg(windows)]
unsafe impl Send for ManagedChild {}

#[cfg(windows)]
impl Drop for ManagedChild {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job);
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests;
