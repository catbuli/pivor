use super::{PreparedTask, SubmissionPlan};
use crate::{adapters, manager::configuration::restrict_to_read_only};
use pivor_core::*;

pub(super) fn with_prerequisite(mut plan: SubmissionPlan, prompt: Option<&str>) -> SubmissionPlan {
    let target = &mut plan.target;
    let Some((prompt, handoff)) = prompt.zip(target.record.handoff.as_mut()) else {
        return plan;
    };
    if target.record.parent_task_id.is_some() {
        return plan;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let origin = ContextSummaryOrigin {
        source_task_id: handoff.source_task_id.clone(),
        target_task_id: target.record.id.clone(),
    };
    handoff.summary_task_id = Some(id.clone());
    handoff.summary_status = Some(ContextSummaryStatus::Pending);
    handoff.summary_reason = None;
    let mut record = target.record.clone();
    record.id = id.clone();
    record.session_id = id;
    record.kind = TaskKind::ContextSummary;
    record.summary_origin = Some(origin);
    record.handoff = None;
    record.agent_id = None;
    record.agent_name = None;
    record.agent_fallback_reason = None;
    record.caller = None;
    record.interactive_approval = false;
    record.prompt = prompt.to_owned();
    record.files = None;
    let mut config = target.config.clone();
    restrict_to_read_only(&mut config);
    config.interactive_approval = false;
    record.permission = Some(config.permission);
    if let Some(context) = &mut record.permission_context {
        context.native_mode = adapters::native_mode(&config);
        context.codex_sandbox = adapters::sandbox_summary(&config);
        context.auto_review = config.auto_review;
        context.antigravity_sandbox = adapters::antigravity_sandbox_summary(&config);
        context.deepseek_sandbox = adapters::deepseek::sandbox_summary(&config);
    }
    let mut request = target.request.clone();
    request.prompt = prompt.to_owned();
    request.files = None;
    request.caller = None;
    request.output_schema = None;
    request.idempotency_key = None;
    request.permission = Some(config.permission);
    target.on_prerequisite = Some(Box::new(|record, _, completion| {
        if let Some(handoff) = &mut record.handoff {
            if completion.as_ref().is_some_and(|result| {
                result.task.state == TaskState::Succeeded
                    && result.cleanup_confirmed
                    && result.persisted
            }) {
                handoff.summary_status = Some(ContextSummaryStatus::Summarized);
            } else {
                handoff.summary_status = Some(ContextSummaryStatus::Fallback);
                handoff.summary_reason = Some(match completion.map(|result| result.task.state) {
                    Some(TaskState::Cancelled) => ContextSummaryReason::Cancelled,
                    Some(TaskState::Interrupted) => ContextSummaryReason::Interrupted,
                    _ => ContextSummaryReason::ExecutionFailed,
                });
            }
        }
    }));
    plan.prerequisite = Some(PreparedTask {
        record,
        config,
        request,
        execution_cwd: target.execution_cwd.clone(),
        environment: target.environment.clone(),
        validator: None,
        instructions: None,
        warning_secs: None,
        handoff_context: None,
        on_prerequisite: None,
        summary_execution: None,
    });
    plan
}
