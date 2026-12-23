---
description: Run a Symbiote-governed session with plan anchoring, mutation gating, and drift reconciliation
---

Before editing files for this task, initialize your Symbiote view:
1. Call `symbiote_get_active_lens` to inspect active bottlenecks, crystallization ($\Theta$), and federated drift warnings across Session, Repository, Project, and WorkEnvironment scopes.
2. Call `symbiote_plan_upsert` to record the active intent, the component thesis/invariant you intend to preserve, target artifacts, and the verification command that proves completion.
3. Call `symbiote_check_mutation` before touching shared `BoundaryContract` artifacts or high-churn modules, and respect any `RequireVerification` or `RequireTheoryReconciliation` verdict.
4. Record verification outcomes with `symbiote_record_verification` and close with `symbiote_record_session_delta`.
5. If a Symbiote tool or hook errors unexpectedly, run `symbioted feedback --dry-run --summary "..." --error "..."` and show the sanitized preview to the user for approval before submitting an issue.
6. Ring 1 MCP/lens hints are advisory; Ring 2 (`$PATH` shims) and Ring 3 (FS watcher + `.symbiote/permission_lease.json`) are authoritative. Use `symbioted tui` for live control-plane monitoring and multi-session theory coalescing (`[t]`, `[p]`, `[m]`, `[c]`).

User request: $@
