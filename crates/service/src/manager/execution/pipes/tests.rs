use super::*;
use crate::adapters::ParsedOutput;
use pivor_core::CliId;

struct BrokenOutput(&'static [u8]);

impl tokio::io::AsyncRead for BrokenOutput {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.0.is_empty() {
            return std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "fixture pipe read failed",
            )));
        }
        let count = self.0.len().min(buffer.remaining());
        buffer.put_slice(&self.0[..count]);
        self.0 = &self.0[count..];
        std::task::Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn output_read_errors_are_reported_even_after_a_completion_event() {
    for stderr in [false, true] {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(2);
        read_lines(
            BrokenOutput(b"{\"type\":\"turn.completed\"}\n"),
            sender,
            stderr,
        )
        .await;
        assert!(receiver.recv().await.unwrap().is_ok());
        let error = receiver.recv().await.unwrap().unwrap_err();
        assert_eq!(error.code, "cli_output_error");
        assert!(
            error
                .message
                .contains(if stderr { "stderr" } else { "stdout" })
        );
        assert!(error.message.contains("fixture pipe read failed"));
        assert!(receiver.recv().await.is_none());
    }
}

#[tokio::test]
async fn invalid_stdout_is_rejected_while_stderr_remains_a_bounded_diagnostic() {
    for newline in [false, true] {
        let mut input = vec![b'x'; 2 * MAX_LOG_BYTES + 1];
        if newline {
            input.push(b'\n');
        }
        for stderr in [false, true] {
            let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
            read_lines(input.as_slice(), sender, stderr).await;
            let event = receiver.recv().await.unwrap();
            if stderr {
                let (stream, text, truncated) = event.unwrap();
                assert!(stream && truncated);
                assert_eq!(text.len(), MAX_OUTPUT_BYTES);
            } else {
                let error = event.unwrap_err();
                assert_eq!(error.code, "cli_output_error");
                assert!(error.message.contains("stdout line exceeds"));
            }
        }
    }
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    read_lines(&b"\xff\n"[..], sender, false).await;
    assert!(
        receiver
            .recv()
            .await
            .unwrap()
            .unwrap_err()
            .message
            .contains("invalid UTF-8")
    );
}

#[tokio::test]
async fn long_protocol_line_is_read_without_a_trailing_newline() {
    let answer = "€✓🙂\n".repeat(16_000);
    let line = serde_json::to_vec(&serde_json::json!({
        "type": "item.completed",
        "item": {"type": "agent_message", "text": answer}
    }))
    .unwrap();
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    read_lines(line.as_slice(), sender, false).await;
    let (_, line, truncated) = receiver.recv().await.unwrap().unwrap();
    assert!(!truncated);
    let mut parsed = ParsedOutput::default();
    parsed.ingest(CliId::Codex, &line);
    assert_eq!(parsed.answer, answer);
    assert!(receiver.recv().await.is_none());
}
