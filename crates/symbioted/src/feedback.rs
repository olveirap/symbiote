use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::process::Command;

use mod_exocortex::load_project_graph_bin;
use symbiote_core::{ArtifactRole, VerificationStatus};

pub const DEFAULT_FEEDBACK_REPO: &str = "olveirap/symbiote";

#[derive(Clone, Debug, PartialEq)]
pub struct FeedbackOptions {
    pub title: Option<String>,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub repo: String,
    pub dry_run: bool,
    pub yes: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderedFeedback {
    pub repo: String,
    pub title: String,
    pub body: String,
}

/// Deterministically strip personal data, filesystem paths, credentials, and
/// project identifiers from free-form text before displaying or submitting.
pub fn sanitize_text(input: &str, sensitive_terms: &[String]) -> String {
    let mut out = input.to_string();

    // 1. Replace URLs with embedded credentials (https://user:pass@host/...)
    out = redact_credential_urls(&out);

    // 2. Replace common secret/token prefixes and Bearer tokens
    out = redact_bearer_tokens(&out);
    out = redact_token_prefixes(&out);

    // 3. Replace Windows paths (C:\..., G:\..., \\server\share\...) and Unix home/temp paths
    out = redact_windows_paths(&out);
    out = redact_unix_paths(&out);

    // 4. Replace email addresses
    out = redact_emails(&out);

    // 5. Replace explicit sensitive terms (e.g., local username, workspace basename)
    for term in sensitive_terms {
        let trimmed = term.trim();
        if trimmed.len() >= 3 {
            out = replace_case_insensitive(&out, trimmed, "<REDACTED>");
        }
    }

    out
}

fn collect_sensitive_terms(workspace: &Path) -> Vec<String> {
    let mut terms = Vec::new();
    for var in ["USER", "USERNAME"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if trimmed.len() >= 3 {
                terms.push(trimmed.to_string());
            }
        }
    }
    if let Some(name) = workspace.file_name().and_then(|n| n.to_str()) {
        let trimmed = name.trim();
        if trimmed.len() >= 3 {
            terms.push(trimmed.to_string());
        }
    }
    terms
}

fn redact_credential_urls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find("://") {
        let prefix_end = idx + 3;
        out.push_str(&rest[..prefix_end]);
        rest = &rest[prefix_end..];

        // Scan until whitespace or quote/angle bracket
        let url_end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '>' | ')' | ']'))
            .unwrap_or(rest.len());
        let url_body = &rest[..url_end];
        if let Some(at_pos) = url_body.find('@') {
            if url_body[..at_pos].contains(':') {
                out.push_str("<REDACTED_URL>");
                rest = &rest[url_end..];
                continue;
            }
        }
        out.push_str(url_body);
        rest = &rest[url_end..];
    }
    out.push_str(rest);
    out
}

fn redact_bearer_tokens(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    let needle = "bearer ";
    while let Some(rel) = lower[cursor..].find(needle) {
        let start = cursor + rel;
        out.push_str(&input[cursor..start]);
        out.push_str("Bearer <REDACTED_SECRET>");
        let mut end = start + needle.len();
        while end < input.len() {
            let b = input.as_bytes()[end];
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+' | b'/' | b'=') {
                end += 1;
            } else {
                break;
            }
        }
        cursor = end;
    }
    out.push_str(&input[cursor..]);
    out
}

fn redact_token_prefixes(input: &str) -> String {
    const PREFIXES: &[&str] = &[
        "github_pat_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "sk-",
        "AIza",
        "AKIA",
        "ASIA",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "xoxs-",
    ];
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = None;
        let at_boundary = i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric()
                || bytes[i - 1] == b'_'
                || bytes[i - 1] == b'-');
        if at_boundary {
            for prefix in PREFIXES {
                if input[i..].starts_with(prefix) {
                    let mut j = i + prefix.len();
                    while j < bytes.len()
                        && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'-'))
                    {
                        j += 1;
                    }
                    if j - i >= prefix.len() + 8 {
                        matched = Some(j);
                        break;
                    }
                }
            }
        }
        if let Some(end) = matched {
            out.push_str("<REDACTED_SECRET>");
            i = end;
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn is_path_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | ',' | ';' | ')' | ']')
}

fn redact_windows_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let drive_path = i + 2 < bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] == b':'));
        let unc_path = i + 2 < bytes.len()
            && bytes[i] == b'\\'
            && bytes[i + 1] == b'\\'
            && bytes[i + 2].is_ascii_alphanumeric();
        if drive_path || unc_path {
            out.push_str("<REDACTED_PATH>");
            let rest = &input[i..];
            let end_rel = rest.find(is_path_delimiter).unwrap_or(rest.len());
            i += end_rel;
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn redact_unix_paths(input: &str) -> String {
    const ROOTS: &[&str] = &["/Users/", "/home/", "/var/", "/tmp/", "/private/"];
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let at_boundary = i == 0
            || is_path_delimiter(input[..i].chars().last().unwrap_or(' '))
            || input[..i].ends_with('=');
        let mut matched = false;
        if at_boundary {
            for root in ROOTS {
                if input[i..].starts_with(root) {
                    out.push_str("<REDACTED_PATH>");
                    let rest = &input[i..];
                    let end_rel = rest.find(is_path_delimiter).unwrap_or(rest.len());
                    i += end_rel;
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn redact_emails(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        let token_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric()
                || matches!(bytes[i], b'.' | b'_' | b'%' | b'+' | b'-' | b'@'))
        {
            i += 1;
        }
        if i > token_start {
            let tok = &input[token_start..i];
            if looks_like_email(tok) {
                out.push_str("<REDACTED_EMAIL>");
            } else {
                out.push_str(tok);
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn looks_like_email(tok: &str) -> bool {
    let mut parts = tok.split('@');
    let Some(local) = parts.next() else {
        return false;
    };
    let Some(domain) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain.len() >= 4
}

fn replace_case_insensitive(input: &str, needle: &str, replacement: &str) -> String {
    let lower_input = input.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();
    if lower_needle.is_empty() {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(rel) = lower_input[cursor..].find(&lower_needle) {
        let start = cursor + rel;
        out.push_str(&input[cursor..start]);
        out.push_str(replacement);
        cursor = start + lower_needle.len();
    }
    out.push_str(&input[cursor..]);
    out
}

/// Collect strictly anonymized structural & epistemic diagnostics from `.symbiote/`.
/// Never includes workspace paths, arena IDs, repo names, intent labels, thesis text,
/// scope names, artifact paths, verification command strings, or usernames.
fn collect_anonymized_diagnostics(workspace: &Path) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "- **symbioted version**: `{}`",
        env!("CARGO_PKG_VERSION")
    ));
    lines.push(format!(
        "- **platform**: `{}-{}`",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));

    let symbiote_dir = workspace.join(".symbiote");
    let graph_path = symbiote_dir.join("project_graph.bin");
    let sessions_dir = symbiote_dir.join("sessions");
    let session_count = std::fs::read_dir(&sessions_dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("bin"))
                .count()
        })
        .unwrap_or(0);

    if let Ok(graph) = load_project_graph_bin(&graph_path) {
        let boundary_count = graph
            .artifacts
            .iter()
            .filter(|a| a.role == ArtifactRole::BoundaryContract)
            .count();
        let internal_count = graph.artifacts.len().saturating_sub(boundary_count);

        let mut verification_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for v in &graph.verifications {
            let label = match v.status {
                VerificationStatus::Untested => "Untested",
                VerificationStatus::Passing => "Passing",
                VerificationStatus::Failing => "Failing",
            };
            *verification_counts.entry(label).or_insert(0) += 1;
        }
        let ver_summary = if verification_counts.is_empty() {
            "none".to_string()
        } else {
            verification_counts
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", ")
        };

        lines.push(format!(
            "- **arena_scope**: `{}`",
            graph.arena_scope.as_str()
        ));
        lines.push(format!(
            "- **mean_convergence_eta**: `{:.2}`",
            graph.mean_convergence_eta()
        ));
        lines.push(format!(
            "- **mean_crystallization_theta**: `{:.2}`",
            graph.mean_crystallization_theta()
        ));
        lines.push(format!(
            "- **counts**: intents={}, scopes={}, theses={}, artifacts={} (boundary={}, internal={}), verifications={} ({}), trajectories={}, session_files={}",
            graph.intents.len(),
            graph.scopes.len(),
            graph.theses.len(),
            graph.artifacts.len(),
            boundary_count,
            internal_count,
            graph.verifications.len(),
            ver_summary,
            graph.trajectory_history.len(),
            session_count
        ));
    } else {
        lines.push(format!(
            "- **graph_state**: unavailable (session_files={session_count})"
        ));
    }

    lines.join("\n")
}

pub fn render_feedback(workspace: &Path, opts: &FeedbackOptions) -> RenderedFeedback {
    let sensitive = collect_sensitive_terms(workspace);
    let sanitized_error = opts
        .error
        .as_deref()
        .map(|s| sanitize_text(s, &sensitive))
        .filter(|s| !s.trim().is_empty());
    let sanitized_summary = opts
        .summary
        .as_deref()
        .map(|s| sanitize_text(s, &sensitive))
        .filter(|s| !s.trim().is_empty());

    let raw_title = opts.title.clone().unwrap_or_else(|| {
        if let Some(err) = &sanitized_error {
            let first = err.lines().next().unwrap_or("Unexpected symbioted error");
            let truncated: String = first.chars().take(72).collect();
            format!("bug: {truncated}")
        } else if let Some(sum) = &sanitized_summary {
            let first = sum.lines().next().unwrap_or("Symbiote feedback report");
            let truncated: String = first.chars().take(72).collect();
            format!("feedback: {truncated}")
        } else {
            "feedback: symbiote diagnostic report".to_string()
        }
    });
    let title = sanitize_text(&raw_title, &sensitive);
    let diagnostics = collect_anonymized_diagnostics(workspace);

    let mut body_parts = Vec::new();
    body_parts.push("## Summary".to_string());
    body_parts
        .push(sanitized_summary.unwrap_or_else(|| "_No additional summary provided._".to_string()));

    if let Some(err) = sanitized_error {
        body_parts.push(String::new());
        body_parts.push("## Error".to_string());
        body_parts.push(format!("```\n{err}\n```"));
    }

    body_parts.push(String::new());
    body_parts.push("## Anonymized Environment & Graph Diagnostics".to_string());
    body_parts.push(diagnostics);

    body_parts.push(String::new());
    body_parts.push("## Privacy Redaction Checklist".to_string());
    body_parts.push(
        "- [x] Workspace paths, usernames, emails, URL credentials, and token patterns redacted"
            .to_string(),
    );
    body_parts.push("- [x] Arena IDs, repo/project names, intent labels, thesis claims, scope names, and artifact paths excluded".to_string());
    body_parts.push("- [ ] Reviewed by user prior to submission".to_string());

    RenderedFeedback {
        repo: opts.repo.clone(),
        title,
        body: body_parts.join("\n"),
    }
}

pub fn format_preview(feedback: &RenderedFeedback) -> String {
    format!(
        "=== Symbiote Feedback Preview (NOT YET SUBMITTED) ===\n\
         Target Repo: {}\n\
         Title: {}\n\
         --- Body ---\n\
         {}\n\
         === End Preview ===",
        feedback.repo, feedback.title, feedback.body
    )
}

pub fn run_feedback_command<R: BufRead, W: Write>(
    workspace: &Path,
    opts: &FeedbackOptions,
    reader: &mut R,
    writer: &mut W,
) -> Result<i32, String> {
    let feedback = render_feedback(workspace, opts);
    writeln!(writer, "{}", format_preview(&feedback)).map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())?;

    if opts.dry_run {
        writeln!(writer, "Dry run complete. No issue was created.").map_err(|e| e.to_string())?;
        return Ok(0);
    }

    if !opts.yes {
        write!(
            writer,
            "Submit this sanitized issue to {}? [y/N]: ",
            feedback.repo
        )
        .map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        reader.read_line(&mut line).map_err(|e| e.to_string())?;
        let answer = line.trim().to_ascii_lowercase();
        if answer != "y" && answer != "yes" {
            writeln!(writer, "Aborted. No issue was created.").map_err(|e| e.to_string())?;
            return Ok(0);
        }
    }

    let output = Command::new("gh")
        .args([
            "issue",
            "create",
            "--repo",
            &feedback.repo,
            "--title",
            &feedback.title,
            "--body",
            &feedback.body,
        ])
        .output()
        .map_err(|e| {
            format!("Failed to invoke 'gh' CLI ({e}). Ensure GitHub CLI is installed and authenticated.")
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("gh issue create failed: {}", stderr.trim()));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    writeln!(writer, "{}", stdout.trim()).map_err(|e| e.to_string())?;
    Ok(0)
}

#[allow(dead_code)]
pub fn run_feedback_interactive(workspace: &Path, opts: &FeedbackOptions) -> Result<i32, String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    run_feedback_command(workspace, opts, &mut reader, &mut writer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_exocortex::{commit_graph_delta, save_project_graph_bin};
    use std::fs;
    use std::io::Cursor;
    use symbiote_core::{
        uuid::Uuid, ArenaScope, ArtifactNode, DomainId, GraphDelta, IntentExecutionGraph,
        IntentLifecycleState, IntentNode, ThesisNode, VerificationNode,
    };

    #[test]
    fn sanitize_text_redacts_paths_emails_tokens_urls_and_sensitive_terms() {
        let input = concat!(
            "Failed in G:\\Users\\alice\\secret-proj\\src\\main.rs ",
            "and /Users/alice/secret-proj/lib.rs ",
            "for alice@example.com with ghp_1234567890abcdef1234 ",
            "Bearer eyJhbGciOiJIUzI1NiJ9.abcdef.123456 ",
            "and https://alice:hunter2@git.internal/repo.git ",
            "on project secret-proj owned by alice."
        );
        let sensitive = vec!["alice".to_string(), "secret-proj".to_string()];
        let out = sanitize_text(input, &sensitive);

        assert!(!out.contains("G:\\Users\\alice"));
        assert!(!out.contains("/Users/alice"));
        assert!(!out.contains("alice@example.com"));
        assert!(!out.contains("ghp_1234567890abcdef1234"));
        assert!(!out.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(!out.contains("hunter2"));
        assert!(!out.contains("secret-proj"));
        assert!(!out.contains("alice"));
        assert!(out.contains("<REDACTED_PATH>"));
        assert!(out.contains("<REDACTED_EMAIL>"));
        assert!(out.contains("<REDACTED_SECRET>"));
        assert!(out.contains("<REDACTED_URL>"));
    }

    #[test]
    fn render_feedback_excludes_all_graph_identifiers_and_prose() {
        let ws = std::env::temp_dir().join(format!("symbiote_feedback_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&ws).unwrap();

        let mut graph = IntentExecutionGraph::with_arena(
            "TOP_SECRET_ARENA_NAME",
            ArenaScope::Repository,
            Some(DomainId::Implementation),
            20.0,
        );
        commit_graph_delta(
            &mut graph,
            "test",
            0,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: "intent_secret_billing".into(),
                    label: "Rewrite Confidential Payroll Engine".into(),
                    domain_slot: DomainId::Implementation,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    deadline_window_active: true,
                    ..Default::default()
                }],
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_secret_tax".into(),
                    scope_id: "scope_payroll_core".into(),
                    statement: "Withholding formula matches proprietary law X".into(),
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "src/confidential/payroll_calc.rs".into(),
                    label: "src/confidential/payroll_calc.rs".into(),
                    role: ArtifactRole::BoundaryContract,
                    linked_intent_ids: vec!["intent_secret_billing".into()],
                    ..Default::default()
                }],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_secret_cmd".into(),
                    label: "cargo test --package payroll_secret".into(),
                    linked_artifact_id: "src/confidential/payroll_calc.rs".into(),
                    status: VerificationStatus::Failing,
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
        save_project_graph_bin(&graph, &ws.join(".symbiote").join("project_graph.bin")).unwrap();

        let opts = FeedbackOptions {
            title: None,
            summary: Some("Hit receipt digest validation error".into()),
            error: Some("symbiote_record_verification requires 64-hex content_sha256".into()),
            repo: DEFAULT_FEEDBACK_REPO.into(),
            dry_run: true,
            yes: false,
        };
        let rendered = render_feedback(&ws, &opts);
        let combined = format!("{}\n{}", rendered.title, rendered.body);

        assert!(!combined.contains("TOP_SECRET_ARENA_NAME"));
        assert!(!combined.contains("intent_secret_billing"));
        assert!(!combined.contains("Confidential Payroll Engine"));
        assert!(!combined.contains("thesis_secret_tax"));
        assert!(!combined.contains("scope_payroll_core"));
        assert!(!combined.contains("proprietary law X"));
        assert!(!combined.contains("payroll_calc.rs"));
        assert!(!combined.contains("payroll_secret"));
        assert!(!combined.contains(&ws.display().to_string()));
        assert!(combined.contains("artifacts=1 (boundary=1, internal=0)"));
        assert!(combined.contains("verifications=1 (Failing=1)"));

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn dry_run_and_declined_prompt_never_submit() {
        let ws = std::env::temp_dir().join(format!("symbiote_feedback_dry_{}", Uuid::new_v4()));
        fs::create_dir_all(&ws).unwrap();

        let dry_opts = FeedbackOptions {
            title: Some("bug: receipt digest error".into()),
            summary: Some("Saw error in test".into()),
            error: None,
            repo: DEFAULT_FEEDBACK_REPO.into(),
            dry_run: true,
            yes: false,
        };
        let mut out = Vec::new();
        let mut input = Cursor::new(b"");
        let code = run_feedback_command(&ws, &dry_opts, &mut input, &mut out).unwrap();
        assert_eq!(code, 0);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Symbiote Feedback Preview"));
        assert!(text.contains("Dry run complete"));

        let decline_opts = FeedbackOptions {
            dry_run: false,
            ..dry_opts
        };
        let mut out2 = Vec::new();
        let mut input2 = Cursor::new(b"n\n");
        let code2 = run_feedback_command(&ws, &decline_opts, &mut input2, &mut out2).unwrap();
        assert_eq!(code2, 0);
        let text2 = String::from_utf8(out2).unwrap();
        assert!(text2.contains("Aborted. No issue was created."));

        let _ = fs::remove_dir_all(&ws);
    }
}
