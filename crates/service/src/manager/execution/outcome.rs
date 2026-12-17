use crate::{adapters::deepseek, task_failure};
use pivor_core::{ApiError, TaskFailure, TaskFailureCategory, TaskFailureSource, TaskState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StopReason {
    Cancelled,
    Timeout,
    ApprovalTimeout,
    ProtocolTimeout,
    OutputError,
}

impl StopReason {
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Timeout => "timeout",
            Self::ApprovalTimeout => "approval_timeout",
            Self::ProtocolTimeout => "protocol_timeout",
            Self::OutputError => "output_error",
        }
    }
}

pub(super) enum ExitEvidence {
    Success,
    Unsuccessful {
        code: Option<i32>,
        diagnostic: String,
    },
}

impl ExitEvidence {
    fn code(&self) -> Option<i32> {
        match self {
            Self::Success => Some(0),
            Self::Unsuccessful { code, .. } => *code,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum CleanupEvidence<'a> {
    Confirmed,
    Unconfirmed(&'a str),
}

impl CleanupEvidence<'_> {
    pub(super) fn confirmed(self) -> bool {
        matches!(self, Self::Confirmed)
    }
}

pub(super) struct PlatformEvidence<'a> {
    pub(super) gateway_disconnect: Option<&'a str>,
    pub(super) deepseek_acp: bool,
    pub(super) unresolved_approved_tool: bool,
}

pub(super) struct ObservedOutcome<'a> {
    pub(super) stop_reason: Option<StopReason>,
    pub(super) exit: ExitEvidence,
    pub(super) cleanup: CleanupEvidence<'a>,
    pub(super) platform: PlatformEvidence<'a>,
    pub(super) completed: bool,
    pub(super) execution_unconfirmed: bool,
    pub(super) failure: Option<String>,
    pub(super) failure_detail: Option<TaskFailure>,
    pub(super) expected_session_id: Option<&'a str>,
    pub(super) reported_session_id: Option<String>,
    pub(super) is_summary: bool,
}

pub(super) enum OutcomeEvidence<'a> {
    CancelledBeforeSpawn,
    BeforeSpawnError {
        error: ApiError,
        cancel_requested: bool,
    },
    AfterSpawnError {
        error: ApiError,
        cancel_requested: bool,
        cleanup: CleanupEvidence<'a>,
        platform: PlatformEvidence<'a>,
    },
    Observed(ObservedOutcome<'a>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ExitUpdate {
    Preserve,
    Set(Option<i32>),
}

pub(super) struct TaskOutcome {
    pub(super) state: TaskState,
    pub(super) error: Option<String>,
    pub(super) failure: Option<TaskFailure>,
    pub(super) exit: ExitUpdate,
    pub(super) log_code: Option<String>,
    pub(super) process_cleanup_confirmed: bool,
    pub(super) execution_cleanup_confirmed: bool,
}

impl TaskOutcome {
    fn mark_unconfirmed_approved_tool(&mut self) {
        let failure = deepseek::unconfirmed_stop_failure(self.error.take());
        self.error = Some(failure.message.clone());
        self.failure = Some(failure);
        self.state = TaskState::Interrupted;
        self.execution_cleanup_confirmed = false;
    }
}

pub(super) fn effective_stop(
    stop_reason: Option<StopReason>,
    cancel_requested: bool,
    completed: bool,
    native_cancelled: bool,
    native_failed: bool,
    exit_succeeded: bool,
) -> Option<StopReason> {
    if cancel_requested
        || (stop_reason.is_none()
            && completed
            && native_cancelled
            && !native_failed
            && exit_succeeded)
    {
        Some(StopReason::Cancelled)
    } else {
        stop_reason
    }
}

pub(super) fn decide(
    evidence: OutcomeEvidence<'_>,
    previous_error: Option<String>,
    previous_failure: Option<TaskFailure>,
) -> TaskOutcome {
    let mut outcome = TaskOutcome {
        state: TaskState::Cancelled,
        error: previous_error,
        failure: previous_failure,
        exit: ExitUpdate::Preserve,
        log_code: None,
        process_cleanup_confirmed: true,
        execution_cleanup_confirmed: true,
    };
    match evidence {
        OutcomeEvidence::CancelledBeforeSpawn
        | OutcomeEvidence::BeforeSpawnError {
            cancel_requested: true,
            ..
        } => {}
        OutcomeEvidence::BeforeSpawnError {
            error,
            cancel_requested: false,
        } => {
            outcome.state = TaskState::Failed;
            if let Some(category) = match error.code.as_str() {
                "zcode_login_required" => Some(TaskFailureCategory::Authentication),
                "execution_deadline" => Some(TaskFailureCategory::Timeout),
                _ => None,
            } {
                outcome.failure = Some(task_failure::from_message(
                    &error.message,
                    TaskFailureSource::Service,
                    category,
                ));
            }
            outcome.error = Some(error.message);
            outcome.log_code = Some(error.code);
        }
        OutcomeEvidence::AfterSpawnError {
            error,
            cancel_requested,
            cleanup,
            platform,
        } => {
            outcome.process_cleanup_confirmed = cleanup.confirmed();
            outcome.execution_cleanup_confirmed = cleanup.confirmed();
            if !cancel_requested || !cleanup.confirmed() || platform.deepseek_acp {
                outcome.state = TaskState::Failed;
                outcome.error = with_cleanup_error(Some(error.message), cleanup);
            }
            outcome.log_code = Some(error.code);
            if platform.unresolved_approved_tool {
                outcome.mark_unconfirmed_approved_tool();
            }
        }
        OutcomeEvidence::Observed(observed) => return decide_observed(observed),
    }
    outcome
}

fn decide_observed(observed: ObservedOutcome<'_>) -> TaskOutcome {
    let ObservedOutcome {
        stop_reason,
        exit,
        cleanup,
        platform,
        completed,
        execution_unconfirmed,
        failure: native_error,
        failure_detail,
        expected_session_id,
        reported_session_id,
        is_summary,
    } = observed;
    let unconfirmed = platform
        .gateway_disconnect
        .filter(|_| stop_reason.is_some() || !completed || execution_unconfirmed);
    let exit_code = exit.code();
    let (mut error, mut failure) = match stop_reason {
        Some(StopReason::Timeout) => timeout_diagnostics("Task timed out"),
        Some(StopReason::ApprovalTimeout) => timeout_diagnostics("Approval timed out"),
        Some(StopReason::ProtocolTimeout) => {
            timeout_diagnostics("Interactive CLI handshake or shutdown timed out")
        }
        Some(StopReason::Cancelled) => (
            None,
            failure_detail.filter(|_| platform.deepseek_acp && native_error.is_some()),
        ),
        Some(StopReason::OutputError) => (native_error, failure_detail),
        None => (
            match (exit, native_error) {
                (ExitEvidence::Success, Some(error)) => Some(error),
                (ExitEvidence::Unsuccessful { diagnostic, .. }, error) => {
                    Some(append_diagnostic(error, &diagnostic))
                }
                (ExitEvidence::Success, None) if !completed => Some(
                    "The CLI returned no supported completion event. Check the CLI version and output protocol".into(),
                ),
                (ExitEvidence::Success, None)
                    if expected_session_id
                        .zip(reported_session_id.as_deref())
                        .is_some_and(|(expected, actual)| expected != actual) =>
                {
                    Some("The CLI returned a different session ID from the one requested. This turn did not resume successfully".into())
                }
                (ExitEvidence::Success, None) => None,
            },
            failure_detail,
        ),
    };
    if let Some(disconnect) = unconfirmed {
        error = Some(append_diagnostic(error, disconnect));
    }
    error = with_cleanup_error(error, cleanup);
    if failure.is_none()
        && let Some(message) = error.as_deref()
    {
        let source = if cleanup.confirmed() {
            TaskFailureSource::Cli
        } else {
            TaskFailureSource::Service
        };
        let category = if unconfirmed.is_some() {
            TaskFailureCategory::Interrupted
        } else if exit_code != Some(0) {
            TaskFailureCategory::Process
        } else {
            TaskFailureCategory::Protocol
        };
        failure = Some(task_failure::from_message(message, source, category));
    }
    if is_summary && let Some(failure) = &mut failure {
        let message = "The context summary execution did not complete successfully";
        failure.message = message.into();
        failure.code = None;
        error = Some(message.into());
    }
    let state = if unconfirmed.is_some() {
        TaskState::Interrupted
    } else if !cleanup.confirmed() || error.is_some() {
        TaskState::Failed
    } else if stop_reason == Some(StopReason::Cancelled) {
        TaskState::Cancelled
    } else {
        TaskState::Succeeded
    };
    let mut outcome = TaskOutcome {
        state,
        error,
        failure,
        exit: ExitUpdate::Set(exit_code),
        log_code: stop_reason.map(|reason| reason.code().into()),
        process_cleanup_confirmed: cleanup.confirmed(),
        execution_cleanup_confirmed: cleanup.confirmed() && unconfirmed.is_none(),
    };
    if platform.unresolved_approved_tool {
        outcome.mark_unconfirmed_approved_tool();
    }
    outcome
}

fn timeout_diagnostics(message: &str) -> (Option<String>, Option<TaskFailure>) {
    (
        Some(message.into()),
        Some(task_failure::from_message(
            message,
            TaskFailureSource::Service,
            TaskFailureCategory::Timeout,
        )),
    )
}

fn with_cleanup_error(error: Option<String>, cleanup: CleanupEvidence<'_>) -> Option<String> {
    match cleanup {
        CleanupEvidence::Confirmed => error,
        CleanupEvidence::Unconfirmed(diagnostic) => Some(append_diagnostic(
            error,
            &format!("Could not confirm that the CLI process group exited ({diagnostic})"),
        )),
    }
}

fn append_diagnostic(error: Option<String>, diagnostic: &str) -> String {
    match error {
        Some(error) => format!("{error}. {diagnostic}"),
        None => diagnostic.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StopReason::*;
    use TaskFailureCategory::{
        Authentication, Interrupted, Process, Protocol, Timeout as TimedOut,
    };
    use TaskFailureSource::{Cli, Service};

    const GATEWAY: &str = "Gateway completion is unconfirmed";
    const CLEANUP: &str = "Could not confirm that the CLI process group exited (fixture)";
    const SUMMARY: &str = "The context summary execution did not complete successfully";

    fn platform(
        gateway_disconnect: Option<&'static str>,
        deepseek_acp: bool,
    ) -> PlatformEvidence<'static> {
        PlatformEvidence {
            gateway_disconnect,
            deepseek_acp,
            unresolved_approved_tool: false,
        }
    }

    fn observed() -> ObservedOutcome<'static> {
        ObservedOutcome {
            stop_reason: None,
            exit: ExitEvidence::Success,
            cleanup: CleanupEvidence::Confirmed,
            platform: platform(None, false),
            completed: true,
            execution_unconfirmed: false,
            failure: None,
            failure_detail: None,
            expected_session_id: None,
            reported_session_id: None,
            is_summary: false,
        }
    }

    fn unsuccessful(code: Option<i32>) -> ExitEvidence {
        ExitEvidence::Unsuccessful {
            code,
            diagnostic: "Exit diagnostic".into(),
        }
    }

    fn native_detail() -> TaskFailure {
        TaskFailure {
            source: Cli,
            category: Authentication,
            message: "Native detail".into(),
            http_status: Some(401),
            code: Some("native_code".into()),
        }
    }

    fn assert_diagnostics(
        outcome: &TaskOutcome,
        error: &str,
        source: TaskFailureSource,
        category: TaskFailureCategory,
    ) {
        assert_eq!(outcome.error.as_deref(), Some(error));
        let failure = outcome.failure.as_ref().unwrap();
        assert_eq!(failure.source, source);
        assert_eq!(failure.category, category);
    }

    fn assert_cleanup(outcome: &TaskOutcome, process: bool, execution: bool) {
        assert_eq!(outcome.process_cleanup_confirmed, process);
        assert_eq!(outcome.execution_cleanup_confirmed, execution);
    }

    #[test]
    fn cancellation_before_spawn_outranks_preparation_errors() {
        let outcome = decide(OutcomeEvidence::CancelledBeforeSpawn, None, None);
        assert_eq!(outcome.state, TaskState::Cancelled);
        assert_eq!(outcome.exit, ExitUpdate::Preserve);
        assert_cleanup(&outcome, true, true);
        for code in [
            "invalid_request",
            "spawn_failed",
            "execution_deadline",
            "zcode_login_required",
        ] {
            let outcome = decide(
                OutcomeEvidence::BeforeSpawnError {
                    error: ApiError::new(code, "Preparation failed"),
                    cancel_requested: true,
                },
                None,
                None,
            );
            assert_eq!(outcome.state, TaskState::Cancelled);
            assert_eq!(outcome.exit, ExitUpdate::Preserve);
            assert!(outcome.error.is_none());
            assert!(outcome.failure.is_none());
            assert!(outcome.log_code.is_none());
            assert_cleanup(&outcome, true, true);
        }
    }

    #[test]
    fn errors_before_spawn_keep_the_exit_code_and_use_preparation_classification() {
        for (code, category) in [
            ("invalid_request", None),
            ("spawn_failed", None),
            ("zcode_login_required", Some(Authentication)),
            ("execution_deadline", Some(TimedOut)),
        ] {
            let outcome = decide(
                OutcomeEvidence::BeforeSpawnError {
                    error: ApiError::new(code, "Preparation failed"),
                    cancel_requested: false,
                },
                None,
                None,
            );
            assert_eq!(outcome.state, TaskState::Failed);
            assert_eq!(outcome.exit, ExitUpdate::Preserve);
            assert_eq!(outcome.log_code.as_deref(), Some(code));
            assert_eq!(outcome.error.as_deref(), Some("Preparation failed"));
            assert_eq!(
                outcome.failure.as_ref().map(|failure| failure.category),
                category
            );
            if let Some(failure) = outcome.failure {
                assert_eq!(failure.source, Service);
            }
        }
    }

    #[test]
    fn direct_errors_after_spawn_only_yield_to_confirmed_non_acp_cancellation() {
        use CleanupEvidence::{Confirmed, Unconfirmed};
        for (gateway, acp, cancel, cleanup, state, message) in [
            (None, false, true, Confirmed, TaskState::Cancelled, None),
            (
                Some(GATEWAY),
                false,
                true,
                Confirmed,
                TaskState::Cancelled,
                None,
            ),
            (
                None,
                false,
                false,
                Confirmed,
                TaskState::Failed,
                Some("Driver failed"),
            ),
            (
                Some(GATEWAY),
                false,
                false,
                Confirmed,
                TaskState::Failed,
                Some("Driver failed"),
            ),
            (
                None,
                true,
                true,
                Confirmed,
                TaskState::Failed,
                Some("Driver failed"),
            ),
            (
                None,
                true,
                false,
                Confirmed,
                TaskState::Failed,
                Some("Driver failed"),
            ),
            (
                None,
                false,
                true,
                Unconfirmed("fixture"),
                TaskState::Failed,
                Some(
                    "Driver failed. Could not confirm that the CLI process group exited (fixture)",
                ),
            ),
            (
                Some(GATEWAY),
                false,
                true,
                Unconfirmed("fixture"),
                TaskState::Failed,
                Some(
                    "Driver failed. Could not confirm that the CLI process group exited (fixture)",
                ),
            ),
        ] {
            let outcome = decide(
                OutcomeEvidence::AfterSpawnError {
                    error: ApiError::new("driver_error", "Driver failed"),
                    cancel_requested: cancel,
                    cleanup,
                    platform: platform(gateway, acp),
                },
                None,
                None,
            );
            assert_eq!(outcome.state, state);
            assert_eq!(outcome.error.as_deref(), message);
            assert!(outcome.failure.is_none());
            assert_eq!(outcome.exit, ExitUpdate::Preserve);
            assert_eq!(outcome.log_code.as_deref(), Some("driver_error"));
            assert_cleanup(&outcome, cleanup.confirmed(), cleanup.confirmed());
        }
    }

    #[test]
    fn requested_cancellation_overrides_every_observed_stop() {
        for prior in [
            None,
            Some(Cancelled),
            Some(Timeout),
            Some(ApprovalTimeout),
            Some(ProtocolTimeout),
            Some(OutputError),
        ] {
            assert_eq!(
                effective_stop(prior, true, false, false, true, false),
                Some(Cancelled)
            );
            assert_eq!(
                effective_stop(prior, false, true, true, false, true),
                prior.or(Some(Cancelled))
            );
        }
        for (completed, cancelled, failed, exit_succeeded) in [
            (false, true, false, true),
            (true, false, false, true),
            (true, true, true, true),
            (true, true, false, false),
        ] {
            assert_eq!(
                effective_stop(None, false, completed, cancelled, failed, exit_succeeded),
                None
            );
        }
    }

    #[test]
    fn timeout_reasons_outrank_native_failure_exit_and_session_mismatch() {
        for (reason, message) in [
            (Timeout, "Task timed out"),
            (ApprovalTimeout, "Approval timed out"),
            (
                ProtocolTimeout,
                "Interactive CLI handshake or shutdown timed out",
            ),
        ] {
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    stop_reason: Some(reason),
                    exit: unsuccessful(Some(9)),
                    failure: Some("Native error".into()),
                    failure_detail: Some(native_detail()),
                    expected_session_id: Some("expected"),
                    reported_session_id: Some("other".into()),
                    ..observed()
                }),
                None,
                None,
            );
            assert_eq!(outcome.state, TaskState::Failed);
            assert_diagnostics(&outcome, message, Service, TimedOut);
            assert_eq!(outcome.failure.unwrap().code, None);
            assert_eq!(outcome.exit, ExitUpdate::Set(Some(9)));
            assert_eq!(outcome.log_code.as_deref(), Some(reason.code()));
        }
    }

    #[test]
    fn observed_cancellation_keeps_native_failure_detail_only_for_acp_with_a_native_error() {
        for (deepseek_acp, native_failed, retain_detail) in [
            (false, true, false),
            (true, true, true),
            (true, false, false),
        ] {
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    stop_reason: Some(Cancelled),
                    exit: unsuccessful(None),
                    platform: platform(None, deepseek_acp),
                    failure: native_failed.then(|| "Native error".into()),
                    failure_detail: Some(native_detail()),
                    ..observed()
                }),
                None,
                None,
            );
            assert_eq!(outcome.state, TaskState::Cancelled);
            assert_eq!(outcome.exit, ExitUpdate::Set(None));
            assert!(outcome.error.is_none());
            assert_eq!(outcome.failure.is_some(), retain_detail);
            assert_eq!(outcome.log_code.as_deref(), Some("cancelled"));
        }
    }

    #[test]
    fn output_error_wins_over_completion_and_nonzero_exit() {
        let outcome = decide(
            OutcomeEvidence::Observed(ObservedOutcome {
                stop_reason: Some(OutputError),
                exit: unsuccessful(Some(9)),
                failure: Some("Output could not be read".into()),
                failure_detail: Some(task_failure::from_message(
                    "Output could not be read",
                    Service,
                    Protocol,
                )),
                ..observed()
            }),
            None,
            None,
        );
        assert_eq!(outcome.state, TaskState::Failed);
        assert_diagnostics(&outcome, "Output could not be read", Service, Protocol);
        assert_eq!(outcome.exit, ExitUpdate::Set(Some(9)));
        assert_eq!(outcome.log_code.as_deref(), Some("output_error"));
    }

    #[test]
    fn native_failure_uses_the_exit_diagnostic_only_for_unsuccessful_exit() {
        for (exit, code, expected) in [
            (ExitEvidence::Success, Some(0), "Native error"),
            (
                unsuccessful(Some(9)),
                Some(9),
                "Native error. Exit diagnostic",
            ),
            (unsuccessful(None), None, "Native error. Exit diagnostic"),
        ] {
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    exit,
                    failure: Some("Native error".into()),
                    failure_detail: Some(native_detail()),
                    completed: false,
                    ..observed()
                }),
                None,
                None,
            );
            assert_eq!(outcome.state, TaskState::Failed);
            assert_diagnostics(&outcome, expected, Cli, Authentication);
            assert_eq!(
                outcome.failure.unwrap().code.as_deref(),
                Some("native_code")
            );
            assert_eq!(outcome.exit, ExitUpdate::Set(code));
            assert!(outcome.log_code.is_none());
        }
    }

    #[test]
    fn exit_failure_without_native_error_outranks_missing_completion() {
        for code in [Some(9), None] {
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    exit: unsuccessful(code),
                    completed: false,
                    ..observed()
                }),
                None,
                None,
            );
            assert_eq!(outcome.state, TaskState::Failed);
            assert_diagnostics(&outcome, "Exit diagnostic", Cli, Process);
            assert_eq!(outcome.exit, ExitUpdate::Set(code));
        }
    }

    #[test]
    fn successful_exit_requires_completion_and_checks_session_ids_when_both_exist() {
        for (completed, expected, reported, message) in [
            (
                false,
                Some("old"),
                Some("new"),
                Some(
                    "The CLI returned no supported completion event. Check the CLI version and output protocol",
                ),
            ),
            (
                true,
                Some("old"),
                Some("new"),
                Some(
                    "The CLI returned a different session ID from the one requested. This turn did not resume successfully",
                ),
            ),
            (true, Some("old"), Some("old"), None),
            (true, Some("old"), None, None),
            (true, None, Some("new"), None),
            (true, None, None, None),
        ] {
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    completed,
                    expected_session_id: expected,
                    reported_session_id: reported.map(str::to_owned),
                    ..observed()
                }),
                None,
                None,
            );
            if let Some(message) = message {
                assert_eq!(outcome.state, TaskState::Failed);
                assert_diagnostics(&outcome, message, Cli, Protocol);
            } else {
                assert_eq!(outcome.state, TaskState::Succeeded);
                assert!(outcome.error.is_none() && outcome.failure.is_none());
            }
            assert_eq!(outcome.exit, ExitUpdate::Set(Some(0)));
            assert_cleanup(&outcome, true, true);
        }
    }

    #[test]
    fn gateway_interruption_preserves_the_original_stop_classification() {
        for (stop_reason, completed, unconfirmed, message, source, category) in [
            (
                Some(Timeout),
                true,
                false,
                "Task timed out. Gateway completion is unconfirmed",
                Service,
                TimedOut,
            ),
            (Some(Cancelled), true, false, GATEWAY, Cli, Interrupted),
            (
                Some(OutputError),
                true,
                false,
                "Output error. Gateway completion is unconfirmed",
                Service,
                Protocol,
            ),
            (
                None,
                false,
                false,
                "The CLI returned no supported completion event. Check the CLI version and output protocol. Gateway completion is unconfirmed",
                Cli,
                Interrupted,
            ),
            (None, true, true, GATEWAY, Cli, Interrupted),
        ] {
            let output_error = stop_reason == Some(OutputError);
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    stop_reason,
                    completed,
                    execution_unconfirmed: unconfirmed,
                    platform: platform(Some(GATEWAY), false),
                    failure: output_error.then(|| "Output error".into()),
                    failure_detail: output_error
                        .then(|| task_failure::from_message("Output error", Service, Protocol)),
                    ..observed()
                }),
                None,
                None,
            );
            assert_eq!(outcome.state, TaskState::Interrupted);
            assert_diagnostics(&outcome, message, source, category);
            assert_cleanup(&outcome, true, false);
        }
    }

    #[test]
    fn gateway_completion_can_fail_with_confirmed_execution_cleanup() {
        for (exit, error, message, category) in [
            (
                ExitEvidence::Success,
                Some("Native error"),
                "Native error",
                Protocol,
            ),
            (unsuccessful(Some(9)), None, "Exit diagnostic", Process),
        ] {
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    exit,
                    platform: platform(Some(GATEWAY), false),
                    failure: error.map(str::to_owned),
                    ..observed()
                }),
                None,
                None,
            );
            assert_eq!(outcome.state, TaskState::Failed);
            assert_diagnostics(&outcome, message, Cli, category);
            assert_cleanup(&outcome, true, true);
        }
    }

    #[test]
    fn failed_process_cleanup_overrides_cli_cancellation_but_not_gateway_interruption() {
        for (gateway, state, message, category) in [
            (None, TaskState::Failed, CLEANUP, Process),
            (
                Some(GATEWAY),
                TaskState::Interrupted,
                "Gateway completion is unconfirmed. Could not confirm that the CLI process group exited (fixture)",
                Interrupted,
            ),
        ] {
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    stop_reason: Some(Cancelled),
                    exit: unsuccessful(None),
                    cleanup: CleanupEvidence::Unconfirmed("fixture"),
                    platform: platform(gateway, false),
                    ..observed()
                }),
                None,
                None,
            );
            assert_eq!(outcome.state, state);
            assert_diagnostics(&outcome, message, Service, category);
            assert_cleanup(&outcome, false, false);
        }
    }

    #[test]
    fn unconfirmed_approved_tool_overrides_direct_and_observed_results() {
        for cleanup in [
            CleanupEvidence::Confirmed,
            CleanupEvidence::Unconfirmed("fixture"),
        ] {
            let platform = || PlatformEvidence {
                unresolved_approved_tool: true,
                ..platform(None, true)
            };
            for (evidence, expected, exit) in [
                (
                    OutcomeEvidence::AfterSpawnError {
                        error: ApiError::new("deepseek_acp_eof", "Driver failed"),
                        cancel_requested: true,
                        cleanup,
                        platform: platform(),
                    },
                    "Driver failed",
                    ExitUpdate::Preserve,
                ),
                (
                    OutcomeEvidence::Observed(ObservedOutcome {
                        stop_reason: Some(Timeout),
                        cleanup,
                        platform: platform(),
                        ..observed()
                    }),
                    "Task timed out",
                    ExitUpdate::Set(Some(0)),
                ),
            ] {
                let outcome = decide(evidence, None, None);
                let expected = if cleanup.confirmed() {
                    expected.into()
                } else {
                    format!("{expected}. {CLEANUP}")
                };
                let message = format!(
                    "{expected}. {}",
                    deepseek::UNCONFIRMED_STOP.disconnect_message
                );
                assert_eq!(outcome.state, TaskState::Interrupted);
                assert_eq!(outcome.exit, exit);
                assert_diagnostics(&outcome, &message, Service, Interrupted);
                let failure = outcome.failure.unwrap();
                assert_eq!(failure.code.as_deref(), Some("deepseek_stop_unconfirmed"));
                assert!(failure.http_status.is_none());
                assert_eq!(outcome.process_cleanup_confirmed, cleanup.confirmed());
                assert!(!outcome.execution_cleanup_confirmed);
            }
        }
    }

    #[test]
    fn summary_redaction_keeps_classification_and_precedes_the_deepseek_override() {
        for deepseek_unconfirmed in [false, true] {
            let outcome = decide(
                OutcomeEvidence::Observed(ObservedOutcome {
                    failure: Some("Private error".into()),
                    failure_detail: Some(native_detail()),
                    is_summary: true,
                    platform: PlatformEvidence {
                        unresolved_approved_tool: deepseek_unconfirmed,
                        ..platform(None, deepseek_unconfirmed)
                    },
                    ..observed()
                }),
                None,
                None,
            );
            if deepseek_unconfirmed {
                let message = format!(
                    "{SUMMARY}. {}",
                    deepseek::UNCONFIRMED_STOP.disconnect_message
                );
                assert_eq!(outcome.state, TaskState::Interrupted);
                assert_diagnostics(&outcome, &message, Service, Interrupted);
                assert_eq!(
                    outcome.failure.unwrap().code.as_deref(),
                    Some("deepseek_stop_unconfirmed")
                );
            } else {
                assert_eq!(outcome.state, TaskState::Failed);
                assert_diagnostics(&outcome, SUMMARY, Cli, Authentication);
                let failure = outcome.failure.unwrap();
                assert_eq!(failure.message, SUMMARY);
                assert_eq!(failure.http_status, Some(401));
                assert!(failure.code.is_none());
            }
        }
    }

    #[test]
    fn direct_answer_save_error_keeps_its_message_and_previous_failure_detail() {
        let outcome = decide(
            OutcomeEvidence::AfterSpawnError {
                error: ApiError::new("internal_error", "Could not save the answer"),
                cancel_requested: false,
                cleanup: CleanupEvidence::Confirmed,
                platform: platform(None, false),
            },
            Some("Previous error".into()),
            Some(native_detail()),
        );
        assert_eq!(outcome.state, TaskState::Failed);
        assert_diagnostics(&outcome, "Could not save the answer", Cli, Authentication);
        assert_eq!(outcome.failure.unwrap().message, "Native detail");
        assert_eq!(outcome.exit, ExitUpdate::Preserve);
        assert_eq!(outcome.log_code.as_deref(), Some("internal_error"));
    }
}
