use super::{TaskManager, source_context};
use crate::{
    adapters::{self, ActionEvidence, AnswerEvidence, DiagnosticEvidence, EvidencePolicy},
    manager::output::clip_handoff_output,
};
use pivor_core::{
    AnswerSpan, ApiError, CliId, HandoffHistoryScope, TaskHandoff, TaskRecord, TaskState,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_SESSIONS: usize = 3;
const MAX_RECENT_TURNS: u32 = 5;
const MAX_UPSTREAM_TURNS: u32 = 2;
const MAX_TURNS: usize = 10;
const MAX_STEPS: usize = 16;
const MAX_ANSWER_BYTES: usize = 12 * 1024;

pub(in crate::manager) enum PreparedHandoffContext {
    Legacy {
        data: Option<Value>,
        projection: Option<Box<EnhancedContext>>,
        output_truncated: bool,
    },
    Enhanced(EnhancedContext),
    Summarized(Value),
}

impl PreparedHandoffContext {
    pub(super) fn summary_projection(&self) -> Option<&EnhancedContext> {
        match self {
            Self::Legacy { projection, .. } => projection.as_deref(),
            Self::Enhanced(context) => Some(context),
            Self::Summarized(_) => None,
        }
    }

    pub(super) fn legacy_output_truncated(&self) -> bool {
        matches!(
            self,
            Self::Legacy {
                output_truncated: true,
                ..
            }
        )
    }

    pub(in crate::manager) async fn recheck_upstream(
        &self,
        manager: &TaskManager,
        source_session_id: &str,
    ) -> Result<(), ApiError> {
        if let Self::Enhanced(context) = self {
            let upstream_ids = context
                .turns
                .iter()
                .filter(|turn| turn.session_id != source_session_id)
                .map(|turn| turn.task_id.as_str())
                .collect::<Vec<_>>();
            if !upstream_ids.is_empty()
                && !manager.0.store.handoff_turns_exist(&upstream_ids).await?
            {
                return Err(ApiError::new(
                    "task_not_found",
                    "Upstream handoff history was removed while preparing the task",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub(in crate::manager) struct EnhancedContext {
    history_scope: HandoffHistoryScope,
    turns: Vec<ProjectedTurn>,
    turns_omitted: usize,
    lineage_incomplete: bool,
    lineage_authorization_limited: bool,
}

impl EnhancedContext {
    fn latest_prompt_index(&self) -> Option<usize> {
        self.turns.iter().position(|turn| turn.prompt.is_some())
    }

    pub(super) fn projection_bytes(&self) -> usize {
        self.turns
            .iter()
            .map(|turn| {
                turn.prompt.as_ref().map_or(0, String::len)
                    + turn.answer.as_ref().map_or(0, |answer| answer.text.len())
            })
            .sum()
    }

    pub(super) fn history_clipped(&self) -> bool {
        self.turns_omitted > 0
            || self.turns.iter().any(|turn| {
                turn.answer.as_ref().is_some_and(|answer| answer.truncated)
                    || turn.output_incomplete == Some(true)
            })
    }

    pub(super) fn summary_text(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let latest = self.latest_prompt_index();
        self.turns
            .iter()
            .enumerate()
            .flat_map(move |(index, turn)| {
                [
                    (
                        "historical_user_prompt",
                        turn.prompt.as_deref().filter(|_| latest != Some(index)),
                    ),
                    (
                        "historical_answer",
                        turn.answer.as_ref().map(|answer| answer.text.as_str()),
                    ),
                ]
                .into_iter()
                .filter_map(|(key, value)| {
                    value
                        .filter(|text| !text.trim().is_empty())
                        .map(|text| (key, text))
                })
            })
    }

    pub(super) fn fixed_facts(&self, handoff: &TaskHandoff) -> Value {
        let latest = self.latest_prompt_index();
        let turns = self
            .turns
            .iter()
            .enumerate()
            .map(|(index, turn)| {
                let mut facts = json!({
                    "task_id": turn.task_id,
                    "session_id": turn.session_id,
                    "cli_id": turn.cli_id,
                    "state": turn.state,
                });
                if let Some(code) = turn.exit_code {
                    facts["exit_code"] = json!(code);
                }
                if latest == Some(index) {
                    facts["prompt"] = json!(turn.prompt);
                }
                for (key, value) in [
                    (
                        "answer_truncated",
                        turn.answer.as_ref().map(|answer| answer.truncated),
                    ),
                    ("prompt_truncated", turn.prompt_truncated),
                    ("output_incomplete", turn.output_incomplete),
                    ("output_file_missing", turn.output_file_missing),
                    ("event_history_truncated", turn.event_history_truncated),
                ] {
                    if value == Some(true) {
                        facts[key] = json!(true);
                    }
                }
                if turn.tool_trace_available == Some(false) {
                    facts["tool_trace_available"] = json!(false);
                }
                if let Some(omitted) = turn.actions_omitted.filter(|count| *count > 0) {
                    facts["actions_omitted"] = json!(omitted);
                }
                if let Some(actions) = turn.actions.as_ref().filter(|actions| !actions.is_empty()) {
                    facts["actions"] = json!(actions);
                }
                if let Some(diagnostics) = &turn.diagnostics {
                    facts["diagnostics"] = json!(diagnostics);
                }
                facts
            })
            .collect::<Vec<_>>();
        json!({
            "source_task_id": handoff.source_task_id,
            "source_session_id": handoff.source_session_id,
            "source_cli_id": handoff.source_cli_id,
            "source_agent_id": handoff.source_agent_id,
            "source_agent_name": handoff.source_agent_name,
            "history_scope": self.history_scope,
            "turns": turns,
            "turns_omitted": self.turns_omitted,
            "lineage_incomplete": self.lineage_incomplete,
            "lineage_authorization_limited": self.lineage_authorization_limited,
        })
    }
}

#[derive(Serialize)]
struct ProjectedTurn {
    task_id: String,
    session_id: String,
    cli_id: CliId,
    state: TaskState,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt_truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer: Option<AnswerEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_incomplete: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_file_missing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actions: Option<Vec<ActionEvidence>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actions_omitted: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_history_truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_trace_available: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostics: Option<Vec<DiagnosticEvidence>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct HistoryAccess {
    scope: HandoffHistoryScope,
    prompt: bool,
    output: bool,
    steps: bool,
}

impl From<&TaskHandoff> for HistoryAccess {
    fn from(info: &TaskHandoff) -> Self {
        Self {
            scope: info.history_scope,
            prompt: info.include_prompt,
            output: info.include_output,
            steps: info.include_steps,
        }
    }
}

impl HistoryAccess {
    fn has_content(self) -> bool {
        self.prompt || self.output || self.steps
    }

    fn intersect(self, link: &TaskHandoff) -> Self {
        use HandoffHistoryScope::{Chain, Session, Turn};
        let scope = match (self.scope, link.history_scope) {
            (Turn, _) | (_, Turn) => Turn,
            (Session, _) | (_, Session) => Session,
            (Chain, Chain) => Chain,
        };
        Self {
            scope,
            prompt: self.prompt && link.include_prompt,
            output: self.output && link.include_output,
            steps: self.steps && link.include_steps,
        }
    }
}

pub(in crate::manager) async fn prepare_context(
    manager: &TaskManager,
    source: &TaskRecord,
    info: &TaskHandoff,
    enhanced: bool,
    summary_enabled: bool,
) -> Result<PreparedHandoffContext, ApiError> {
    if !enhanced {
        let data = source_context(source, info);
        let output_truncated = data
            .as_ref()
            .is_some_and(|value| value["output_truncated"] == true);
        let projection = if summary_enabled && data.is_some() {
            Some(Box::new(EnhancedContext {
                history_scope: info.history_scope,
                turns: vec![project_turn(manager, source.clone(), info.into(), true, 0).await],
                turns_omitted: 0,
                lineage_incomplete: false,
                lineage_authorization_limited: false,
            }))
        } else {
            None
        };
        return Ok(PreparedHandoffContext::Legacy {
            data,
            projection,
            output_truncated,
        });
    }
    let mut context = EnhancedContext {
        history_scope: info.history_scope,
        turns: Vec::new(),
        turns_omitted: 0,
        lineage_incomplete: false,
        lineage_authorization_limited: false,
    };
    let mut access = HistoryAccess::from(info);
    if !access.has_content() {
        return Ok(PreparedHandoffContext::Enhanced(context));
    }

    let mut session_id = source.session_id.clone();
    let mut task_id = source.id.clone();
    let mut before = i64::MAX;
    let mut visited_sessions = HashSet::new();
    let mut visited_tasks = HashSet::new();
    let mut remaining_steps = MAX_STEPS;

    for depth in 0..MAX_SESSIONS {
        let direct = depth == 0;
        let include_first = access.scope != HandoffHistoryScope::Turn;
        let recent = match (direct, include_first) {
            (_, false) => 1,
            (true, true) => MAX_RECENT_TURNS,
            (false, true) => MAX_UPSTREAM_TURNS - 1,
        };
        if !visited_sessions.insert(session_id.clone()) || visited_tasks.contains(&task_id) {
            context.lineage_incomplete = true;
            break;
        }
        let Some(history) = manager
            .0
            .store
            .handoff_history(session_id, task_id, recent, include_first, before)
            .await?
        else {
            if direct {
                return Err(ApiError::new("task_not_found", "Source task not found"));
            }
            context.lineage_incomplete = true;
            break;
        };
        before = history.cutoff;
        context.turns_omitted += history.omitted;
        let link = history.turns.first().and_then(|turn| turn.handoff.clone());
        for (index, turn) in history.turns.into_iter().enumerate() {
            if context.turns.len() == MAX_TURNS || !visited_tasks.insert(turn.id.clone()) {
                context.turns_omitted += 1;
                continue;
            }
            let projected =
                project_turn(manager, turn, access, direct && index == 0, remaining_steps).await;
            remaining_steps -= projected.actions.as_ref().map_or(0, Vec::len);
            context.turns.push(projected);
        }
        let Some(link) = link else { break };
        if access.scope != HandoffHistoryScope::Chain {
            context.lineage_authorization_limited |= !direct;
            break;
        }
        if depth + 1 == MAX_SESSIONS {
            context.lineage_incomplete = true;
            break;
        }
        let narrowed = access.intersect(&link);
        context.lineage_authorization_limited |= narrowed != access;
        access = narrowed;
        if !access.has_content() {
            context.lineage_authorization_limited = true;
            break;
        }
        session_id = link.source_session_id;
        task_id = link.source_task_id;
    }
    Ok(PreparedHandoffContext::Enhanced(context))
}

async fn project_turn(
    manager: &TaskManager,
    mut task: TaskRecord,
    access: HistoryAccess,
    allow_file: bool,
    remaining_steps: usize,
) -> ProjectedTurn {
    let preview_only = task.answer_span.map_or_else(
        || {
            task.output_next_offset.is_some()
                || task.output_truncated && task.output_source_truncated != Some(true)
        },
        |span| span.end as usize > task.output.len(),
    );
    let mut file_missing = false;
    let mut sampled = false;
    if access.output && allow_file && preview_only {
        if let Some(output) = manager.read_handoff_output(&task, MAX_ANSWER_BYTES).await {
            task.answer_span = task.answer_span.map(|span| AnswerSpan {
                start: span.start,
                end: span.start + output.text.len() as u32,
            });
            task.output_offset = task.answer_span.map(|span| u64::from(span.start));
            task.output = output.text;
            task.output_next_offset = None;
            task.output_truncated = task.output_source_truncated.unwrap_or_default();
            sampled = output.clipped;
        } else {
            task.output_storage_shortfall = Some(true);
            file_missing = true;
        }
    }
    let evidence = adapters::handoff_evidence(
        &task,
        &EvidencePolicy {
            max_answer_bytes: pivor_core::MAX_LOG_BYTES,
            max_actions: if access.steps { remaining_steps } else { 0 },
            ..EvidencePolicy::default()
        },
    );
    let answer = if access.output {
        evidence.answer.map(|mut answer| {
            answer.truncated |= sampled || file_missing || answer.text.len() > MAX_ANSWER_BYTES;
            if answer.text.len() > MAX_ANSWER_BYTES {
                answer.text = clip_handoff_output(&answer.text, MAX_ANSWER_BYTES);
            }
            answer
        })
    } else {
        None
    };
    let prompt_end = task.prompt.floor_char_boundary(super::MAX_SOURCE_PROMPT);
    ProjectedTurn {
        task_id: task.id,
        session_id: task.session_id,
        cli_id: task.cli_id,
        state: evidence.state,
        exit_code: (access.output || access.steps)
            .then_some(evidence.exit_code)
            .flatten(),
        prompt: access.prompt.then(|| task.prompt[..prompt_end].to_owned()),
        prompt_truncated: access.prompt.then_some(prompt_end < task.prompt.len()),
        answer,
        output_incomplete: access
            .output
            .then_some(evidence.completeness.output_incomplete)
            .flatten(),
        output_file_missing: file_missing.then_some(true),
        actions: access.steps.then_some(evidence.actions),
        actions_omitted: access
            .steps
            .then_some(evidence.completeness.actions_omitted),
        event_history_truncated: (access.steps || access.output)
            .then_some(evidence.completeness.event_history_truncated),
        tool_trace_available: access
            .steps
            .then_some(evidence.completeness.tool_trace_available),
        diagnostics: (access.output && !evidence.diagnostics.is_empty())
            .then_some(evidence.diagnostics),
    }
}
