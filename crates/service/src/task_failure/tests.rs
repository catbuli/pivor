use super::*;
use serde_json::json;

#[test]
fn structured_codes_and_status_preserve_original_message() {
    for (value, expected) in [
        (
            json!({"error":{"message":"Limit reached", "code":"insufficient_quota", "status":429}}),
            TaskFailureCategory::QuotaExceeded,
        ),
        (
            json!({"message":"Try later", "status_code":429}),
            TaskFailureCategory::RateLimit,
        ),
        (
            json!({"message":"Temporarily down", "http_status":503}),
            TaskFailureCategory::ServiceUnavailable,
        ),
        (
            json!({"message":"Credentials rejected", "status":401}),
            TaskFailureCategory::Authentication,
        ),
        (
            json!({"message":"Access rejected", "status":403}),
            TaskFailureCategory::PermissionDenied,
        ),
        (
            json!({"message":"Previous request had a network error", "status":401}),
            TaskFailureCategory::Authentication,
        ),
        (
            json!({"message":"Previously received 429 Too Many Requests", "status":503}),
            TaskFailureCategory::ServiceUnavailable,
        ),
        (
            json!({"message":"429 Too Many Requests: exceeded your current quota", "status":429}),
            TaskFailureCategory::QuotaExceeded,
        ),
        (
            json!({"message":"Limit reached", "status":0, "status_code":429}),
            TaskFailureCategory::RateLimit,
        ),
    ] {
        let failure = from_error(&value, "Fallback");
        assert_eq!(failure.category, expected);
        assert_ne!(failure.message, "Fallback");
        assert_eq!(failure.source, TaskFailureSource::Cli);
        assert!(failure.http_status.is_some());
    }
}

#[test]
fn text_fallback_does_not_invent_a_cause_from_exit_codes_or_arbitrary_numbers() {
    for (message, expected) in [
        (
            "getaddrinfo ENOTFOUND example.com",
            TaskFailureCategory::Network,
        ),
        (
            "listen EPERM 127.0.0.1:5180",
            TaskFailureCategory::PermissionDenied,
        ),
        ("429 Too Many Requests", TaskFailureCategory::RateLimit),
        (
            "503 Service Unavailable",
            TaskFailureCategory::ServiceUnavailable,
        ),
        ("Task timed out", TaskFailureCategory::Timeout),
        (
            "Command exited with exit code 1",
            TaskFailureCategory::Unknown,
        ),
        ("Failed to parse 429 records", TaskFailureCategory::Unknown),
    ] {
        let failure = from_message(
            message,
            TaskFailureSource::Cli,
            TaskFailureCategory::Unknown,
        );
        assert_eq!(failure.category, expected, "{message}");
        assert_eq!(failure.message, message);
    }
}
