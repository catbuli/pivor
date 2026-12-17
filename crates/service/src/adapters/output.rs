use super::{execution_steps, ingest_output};
use pivor_core::{AnswerSpan, CliId, ExecutionStep, MAX_LOG_BYTES, TaskFailure};
use serde_json::Value;

#[derive(Default)]
pub(crate) struct ParsedOutput {
    pub steps: Vec<ExecutionStep>,
    pub session_id: Option<String>,
    pub resolved_model: Option<String>,
    pub resolved_reasoning_effort: Option<String>,
    pub answer: String,
    pub final_answer: Option<std::ops::Range<usize>>,
    pub answer_span: Option<AnswerSpan>,
    pub completed: bool,
    pub cancelled: bool,
    pub failure: Option<String>,
    pub failure_detail: Option<TaskFailure>,
    pub truncated: bool,
    pub execution_unconfirmed: bool,
    pub output_schema: bool,
}

impl ParsedOutput {
    pub fn set_resolved_model(&mut self, model: Option<&str>) -> bool {
        update_resolved_value(&mut self.resolved_model, model)
    }

    pub fn set_resolved_reasoning_effort(&mut self, effort: Option<&str>) -> bool {
        update_resolved_value(&mut self.resolved_reasoning_effort, effort)
    }

    pub fn report_failure(&mut self, error: &Value, fallback: &str) {
        let failure = crate::task_failure::from_error(error, fallback);
        self.failure = Some(failure.message.clone());
        self.failure_detail = Some(failure);
    }

    pub fn ingest(&mut self, id: CliId, line: &str) -> String {
        self.steps.clear();
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return "output".into();
        };
        let kind = value["type"]
            .as_str()
            .or_else(|| value["event"].as_str())
            .unwrap_or("event");
        ingest_output(self, id, kind, &value);
        self.steps = execution_steps(id, kind, &value);
        self.steps.truncate(16);
        for step in &mut self.steps {
            for text in std::iter::once(&mut step.title).chain(step.id.iter_mut()) {
                if text.len() > 512 {
                    let mut end = 512;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.truncate(end);
                }
            }
        }
        kind.into()
    }

    pub fn append_answer(&mut self, text: &str) {
        if !self.answer.is_empty() {
            self.append_delta("\n");
        }
        self.append_delta(text);
    }

    pub fn append_final_answer(&mut self, text: &str) {
        let range = self.append_answer_range(text);
        self.mark_answer(range.start);
        self.final_answer = Some(range);
    }

    pub fn append_schema_candidate(&mut self, text: &str) {
        self.final_answer = Some(self.append_answer_range(text));
    }

    fn append_answer_range(&mut self, text: &str) -> std::ops::Range<usize> {
        let start = self.answer.len() + usize::from(!self.answer.is_empty());
        self.append_answer(text);
        start.min(self.answer.len())..self.answer.len()
    }

    pub fn set_session_id(&mut self, session: Option<&str>) {
        if let Some(session) = session.filter(|session| !session.trim().is_empty()) {
            self.session_id = Some(session.into());
        }
    }

    pub fn append_delta(&mut self, text: &str) {
        if !self.truncated {
            let end = text.floor_char_boundary(MAX_LOG_BYTES - self.answer.len());
            self.answer.push_str(&text[..end]);
            self.truncated = end < text.len();
        }
    }

    pub fn replace_answer(&mut self, text: &str) {
        self.answer.clear();
        self.answer_span = None;
        self.final_answer = None;
        self.truncated = false;
        self.append_delta(text);
    }

    pub fn replace_final_answer(&mut self, text: &str) {
        self.replace_answer(text);
        self.final_answer = Some(0..self.answer.len());
        self.mark_answer(0);
    }

    fn mark_answer(&mut self, start: usize) {
        let end = self.answer.len();
        self.answer_span = Some(AnswerSpan {
            start: start as u32,
            end: end as u32,
        });
    }
}

fn update_resolved_value(target: &mut Option<String>, value: Option<&str>) -> bool {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return false;
    };
    if target.as_deref() == Some(value) {
        return false;
    }
    *target = Some(value.into());
    true
}
