use crate::clis::ParsedOutput;
use jsonschema::Validator;
use pivor_core::{ApiError, OutputValidation};
use serde_json::Value;

pub(super) fn compile(schema: &Value) -> Result<Validator, ApiError> {
    jsonschema::options()
        .offline()
        .build(schema)
        .map_err(|error| {
            ApiError::new(
                "invalid_request",
                format!(
                    "Invalid output_schema at #{} ({})",
                    short_path(error.instance_path().as_str()),
                    error.kind().keyword(),
                ),
            )
        })
}

pub(super) fn check(
    validator: &Validator,
    output: &ParsedOutput,
    stop_reason: Option<&str>,
) -> OutputValidation {
    if output.truncated || stop_reason == Some("output_error") {
        return OutputValidation::Truncated;
    }
    if stop_reason.is_some() || !output.completed {
        return OutputValidation::Missing;
    }
    let Some(answer) = output
        .final_answer
        .as_ref()
        .map(|range| &output.answer[range.clone()])
        .filter(|answer| !answer.trim().is_empty())
    else {
        return OutputValidation::Missing;
    };
    let Ok(value) = serde_json::from_str::<Value>(answer) else {
        return OutputValidation::Invalid {
            path: String::new(),
            reason: "not_json".into(),
        };
    };
    match validator.validate(&value) {
        Ok(()) => OutputValidation::Valid,
        Err(error) => OutputValidation::Invalid {
            path: short_path(error.instance_path().as_str()),
            reason: error.kind().keyword().into(),
        },
    }
}

fn short_path(path: &str) -> String {
    const MAX_PATH_BYTES: usize = 160;
    if path.len() <= MAX_PATH_BYTES {
        path.into()
    } else {
        format!("{}…", &path[..path.floor_char_boundary(MAX_PATH_BYTES)])
    }
}
