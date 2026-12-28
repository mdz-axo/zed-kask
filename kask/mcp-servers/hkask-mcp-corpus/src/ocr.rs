//! OCR Pipeline — Typed, single-backend, self-verifying document processing.
//!
//! Architecture:
//! ```text
//! PDF → [Decimate] → PageQueue → [OCR (the configured OCR model)] → ResultBuffer → [Assembly] → VerifiedDocument
//!                                                                                              ↓
//!                                                                                       [Quality gates]
//!                                                                                              ↓
//!                                                                                       [Verification]
//!                                                                                              ↓
//!                                                                                       PipelineOutcome
//! ```
//!
//! Every page goes to the configured OCR model via the vision transport:
//! image in, text out. Failures are typed and surfaced without substituting
//! another backend; output quality is gated deterministically.

pub(crate) mod blank;
pub(crate) mod config;
pub(crate) mod decimation;
pub(crate) mod document;
pub(crate) mod llm_ocr;
pub(crate) mod pipeline;
pub(crate) mod quality;
pub(crate) mod response;
pub(crate) mod triage;
pub(crate) mod verification;

pub(crate) use config::*;
pub(crate) use document::*;

/// Wall-clock bound for one local PDF tool invocation (`pdftotext`,
/// `pdfimages`, `pdftoppm`). A malformed or hung PDF must not block the corpus
/// server indefinitely, and concurrent conversions must not accumulate
/// unbounded child processes.
pub(crate) const PDF_TOOL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Typed failures for local PDF tool execution. No `Result<_, String>`.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PdfToolError {
    #[error("{tool} failed to spawn: {source}")]
    Spawn {
        tool: &'static str,
        source: std::io::Error,
    },
    #[error("{tool} timed out after {}s", .timeout.as_secs())]
    Timeout {
        tool: &'static str,
        timeout: std::time::Duration,
    },
}

/// Run one PDF tool child under a wall-clock bound, killing it on timeout.
///
/// The child is `kill_on_drop`, so a timeout drops the future and reaps
/// the process rather than leaving it behind. The caller maps the typed
/// error into its own domain error; nothing is swallowed.
pub(crate) async fn run_pdf_tool(
    mut command: tokio::process::Command,
    timeout: std::time::Duration,
    tool: &'static str,
) -> Result<std::process::Output, PdfToolError> {
    command.kill_on_drop(true);
    match tokio::time::timeout(timeout, command.output()).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(source)) => Err(PdfToolError::Spawn { tool, source }),
        Err(_) => Err(PdfToolError::Timeout { tool, timeout }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stalled_pdf_tool_times_out_with_typed_error() {
        let started = std::time::Instant::now();
        let mut command = tokio::process::Command::new("sleep");
        command.arg("30");
        let result = run_pdf_tool(command, std::time::Duration::from_millis(100), "sleep").await;
        assert!(
            matches!(result, Err(PdfToolError::Timeout { tool: "sleep", .. })),
            "{result:?}"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "timeout did not fire promptly: {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn fast_pdf_tool_returns_stdout() {
        let mut command = tokio::process::Command::new("printf");
        command.arg("hi");
        let output = run_pdf_tool(command, std::time::Duration::from_secs(5), "printf")
            .await
            .expect("fast child succeeds");
        assert_eq!(output.stdout, b"hi");
    }
}
