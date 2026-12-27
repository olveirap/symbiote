---
name: symbiote
description: Epistemic project governance, planning graph, verification gating, and drift reconciliation via Symbiote (`symbioted`). Use when starting a coding task, planning multi-step work, changing shared contracts, or recovering when the user or agent starts drifting or thrashing.
---

# Symbiote Governance Workflow

Symbiote maintains a persistent binary execution graph (`.symbiote/project_graph.bin`) and a live cognitive lens (`.symbiote/active_lens.md`) across four recursive hierarchy layers:

`Session (L0) -> Repository (L1) -> Project (L2) -> WorkEnvironment (L3)`

Each layer tracks **intents**, **scopes**, **theses** ($\Theta$ epistemic crystallization), **artifacts** (`BoundaryContract` vs `InternalImplementation`), **verifications**, and **trajectory convergence** ($\eta$), rolling up distilled summaries to parent scopes automatically.

## Standard Workflow

1. **Orient at session start:**
   Call `symbiote_get_active_lens` (or `symbiote_get_federated_alignment`) to see active intents, active bottlenecks, thesis crystallization ($\Theta$), and any cross-repo or cross-project drift warnings.
2. **Anchor the plan before writing code:**
   Call `symbiote_plan_upsert` to register the active intent(s), scope dependencies, theses/invariants being upheld, artifacts to modify, and verification checks required before completion.
3. **Check mutations against the graph:**
   Before editing shared interfaces or high-churn files, call `symbiote_check_mutation` with the target `artifact_id` and `estimated_magnitude`:
   - `Allowed` / `AllowedWithFriction`: Proceed cleanly; note any advisory friction on strain/deadline alignment.
   - `RequireVerification`: **Stop editing new code.** Run the blocking verification check (using `escape_hatch: true` / `VerifyArtifact`), then record the result with `symbiote_record_verification`.
   - `RequireTheoryReconciliation`: **Stop.** Read `.symbiote/active_lens.md` and `symbiote_get_component_theory`, align with the user on which invariant wins (user/thesis drift, `OscillatingConflict`, or `BoundaryShockwave`), and update the theory via `symbiote_reconcile_thesis`.
4. **Close the loop with evidence:**
   Call `symbiote_record_verification` whenever tests/checks run, and `symbiote_record_session_delta` at milestone boundaries with real `boundary_churn`, `leaf_churn`, and `session_eta`.
   When recording a passing verification (`passed: true`) or `verification_outcome: "Verified"`, pass **either** a non-zero 64-hex SHA-256 digest in `content_sha256` **or** raw test/command output in `artifact_bytes_utf8` (Symbiote computes the SHA-256 digest server-side).

## Recovering from Drift or Thrashing

- **Agent circular thrashing (`BlindDrift` / high churn without verification):** Symbiote blocks further blind edits (`RequireVerification`) until an objective verification passes.
- **Oscillating goals or user-agent conflict (`OscillatingConflict` / `AllowedWithFriction`):** Symbiote detects A -> B -> A alternation across intents/theses on the same artifact and requires explicit `symbiote_reconcile_thesis` before resuming.
- **Breaking downstream contracts (`BoundaryShockwave`):** When changing a `BoundaryContract` breaks downstream dependents, `RequireTheoryReconciliation` prevents local hacks and preserves upstream/downstream consensus across repositories and projects.

## Reporting Symbiote Issues (Sanitized Feedback)

When a Symbiote tool or hook hits an unexpected error, generate a **sanitized preview** for the user to review before opening a GitHub issue:

```powershell
symbioted feedback --dry-run --summary "<what happened>" --error "<tool error text>"
```

The command strips workspace paths, usernames, emails, URL credentials, token patterns, and all project graph identifiers/prose (keeping only anonymous counts and metrics). Only run without `--dry-run` (or with `--yes`) after the user explicitly approves the preview.

## Live Operator TUI & External `projections` Adapter

- Start the local IPC control plane with `symbioted serve-ipc --workspace <path>` and attach the 3-tier keyboard-first TUI with `symbioted tui --workspace <path>` (use `--quiet` or `[m]` for 0-motion mode).
- Use `[t]` for multi-session theory coalescing (provisional `ThesisNode` cards, `OscillatingConflict` diffs, and `BoundaryShockwave` ripple acknowledgment), `[c]` for the end-of-session receipt modal, and `[p]` to open external `githubnext/projections` comparison diffs (pinned CLI version `0.1.0`; gracefully falls back offline when no artifact is present).
