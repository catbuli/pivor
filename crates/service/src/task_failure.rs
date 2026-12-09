use pivor_core::{TaskFailure, TaskFailureCategory, TaskFailureSource};
use serde_json::Value;

pub fn from_error(value: &Value, fallback: &str) -> TaskFailure {
    let mut failure = from_message(
        description(value, 0).as_deref().unwrap_or(fallback),
        TaskFailureSource::Cli,
        TaskFailureCategory::Unknown,
    );
    failure.http_status = status(value, 0).or(failure.http_status);
    failure.code = error_code(value, 0).map(|code| bounded(&code, 256));
    failure.category = category(
        &failure.message,
        failure.http_status,
        failure.code.as_deref(),
    );
    failure
}

pub fn has_description(value: &Value) -> bool {
    description(value, 0).is_some()
}

pub fn from_message(
    message: &str,
    source: TaskFailureSource,
    fallback: TaskFailureCategory,
) -> TaskFailure {
    let message = bounded(message, 8192);
    let http_status = text_status(&message);
    let classified = category(&message, http_status, None);
    TaskFailure {
        source,
        category: if classified == TaskFailureCategory::Unknown {
            fallback
        } else {
            classified
        },
        message,
        http_status,
        code: None,
    }
}

fn bounded(text: &str, limit: usize) -> String {
    text[..text.floor_char_boundary(limit)].to_owned()
}

fn description(value: &Value, depth: usize) -> Option<String> {
    if depth > 5 {
        return None;
    }
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(bounded(text, 8192)),
        Value::Array(values) => {
            let messages: Vec<_> = values
                .iter()
                .take(16)
                .filter_map(|value| description(value, depth + 1))
                .collect();
            (!messages.is_empty()).then(|| bounded(&messages.join("; "), 8192))
        }
        Value::Object(_) => ["message", "error", "errors", "detail", "description"]
            .into_iter()
            .find_map(|key| {
                value
                    .get(key)
                    .and_then(|value| description(value, depth + 1))
            }),
        _ => None,
    }
}

fn status(value: &Value, depth: usize) -> Option<u16> {
    if depth > 5 {
        return None;
    }
    ["http_status", "status_code", "status", "code"]
        .into_iter()
        .filter_map(|key| value.get(key))
        .find_map(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str()?.parse().ok())
                .and_then(|status| u16::try_from(status).ok())
                .filter(|status| (400..=599).contains(status))
        })
        .or_else(|| {
            value
                .get("error")
                .and_then(|value| status(value, depth + 1))
        })
        .or_else(|| {
            value.as_array().and_then(|values| {
                values
                    .iter()
                    .take(16)
                    .find_map(|value| status(value, depth + 1))
            })
        })
}

fn error_code(value: &Value, depth: usize) -> Option<String> {
    if depth > 5 {
        return None;
    }
    ["code"]
        .into_iter()
        .find_map(|key| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            value
                .get("error")
                .and_then(|value| error_code(value, depth + 1))
        })
        .or_else(|| {
            value.as_array().and_then(|values| {
                values
                    .iter()
                    .take(16)
                    .find_map(|value| error_code(value, depth + 1))
            })
        })
        .or_else(|| value.get("type").and_then(Value::as_str).map(str::to_owned))
}

fn text_status(message: &str) -> Option<u16> {
    let text = message.to_ascii_lowercase();
    for status in [401, 403, 408, 429, 500, 502, 503, 504] {
        let number = status.to_string();
        if [
            format!("http {number}"),
            format!("http status {number}"),
            format!("status code: {number}"),
            format!("status code {number}"),
            format!("status: {number}"),
        ]
        .iter()
        .any(|pattern| text.contains(pattern))
        {
            return Some(status);
        }
    }
    for (phrase, status) in [
        ("401 unauthorized", 401),
        ("403 forbidden", 403),
        ("429 too many requests", 429),
        ("500 internal server error", 500),
        ("502 bad gateway", 502),
        ("503 service unavailable", 503),
        ("504 gateway timeout", 504),
    ] {
        if text.contains(phrase) {
            return Some(status);
        }
    }
    None
}

fn category(message: &str, http_status: Option<u16>, code: Option<&str>) -> TaskFailureCategory {
    use TaskFailureCategory::*;
    if let Some(code) = code {
        let category = text_category(code);
        if category != Unknown {
            return category;
        }
    }
    match http_status {
        Some(401) => Authentication,
        Some(403) => PermissionDenied,
        Some(408) => Timeout,
        Some(429) if text_category(message) == QuotaExceeded => QuotaExceeded,
        Some(429) => RateLimit,
        Some(500..=599) => ServiceUnavailable,
        _ => text_category(message),
    }
}

fn text_category(message: &str) -> TaskFailureCategory {
    use TaskFailureCategory::*;
    let text = message.to_ascii_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|pattern| text.contains(pattern));
    if has(&[
        "insufficient_quota",
        "quota_exceeded",
        "quota exceeded",
        "exceeded your current quota",
        "credit balance is too low",
        "insufficient credits",
    ]) {
        return QuotaExceeded;
    }
    if has(&[
        "authentication_error",
        "invalid_api_key",
        "invalid api key",
        "unauthenticated",
    ]) {
        return Authentication;
    }
    if has(&[
        "permission_denied",
        "permission denied",
        "operation not permitted",
        "eacces",
        "eperm",
        "sandbox denied",
    ]) {
        return PermissionDenied;
    }
    if has(&["rate_limit", "rate limit", "too many requests"]) {
        return RateLimit;
    }
    if has(&[
        "service_unavailable",
        "service unavailable",
        "overloaded_error",
    ]) {
        return ServiceUnavailable;
    }
    if has(&["etimedout", "timed out", "timeout_error", "request timeout"]) {
        return Timeout;
    }
    if has(&[
        "enotfound",
        "eai_again",
        "econnreset",
        "econnrefused",
        "enetunreach",
        "ehostunreach",
        "dns resolution",
        "connection reset",
        "connection refused",
        "network is unreachable",
        "network error",
        "error sending request",
        "failed to connect",
    ]) {
        return Network;
    }
    Unknown
}

#[cfg(test)]
mod tests;
