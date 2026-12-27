# Symbiote Governance Rules

Symbiote runs as an epistemic control plane across four recursive scopes:
`Session (L0) -> Repository (L1) -> Project (L2) -> WorkEnvironment (L3)`.

## Required Agent Conduct

1. **Plan before editing:** Call `symbiote_get_active_lens` at the start of nontrivial tasks, then anchor your intents, invariants/theses, target artifacts, and verification commands with `symbiote_plan_upsert`.
2. **Gate risky mutations:** Call `symbiote_check_mutation` before changing `BoundaryContract` artifacts or high-churn modules.
3. **Never fight a `RequireVerification` block:** If Symbiote denies further mutations because churn exceeded budget or convergence ($\eta$) dropped, run the blocking verification check immediately and record the result via `symbiote_record_verification` (when `passed: true` or `verification_outcome: "Verified"`, provide either a non-zero 64-hex `content_sha256` digest or raw command output in `artifact_bytes_utf8` for server-side SHA-256 hashing).
4. **Reconcile drift with the user:** When Symbiote surfaces `AllowedWithFriction`, `OscillatingConflict` (A -> B -> A thrashing), or `BoundaryShockwave` (broken downstream contract), stop editing, surface `.symbiote/active_lens.md` and `symbiote_get_component_theory`, confirm the winning invariant with the user, and call `symbiote_reconcile_thesis`.
5. **Preserve layer boundaries:** Keep internal file details inside `Session`/`Repository` scopes; let `symbiote_get_federated_alignment` handle distilled upward synchronization.
6. **Advisory vs. authoritative enforcement:** Ring 1 (MCP tools and `.symbiote/active_lens.md`) is advisory; Ring 2 (`$PATH` shims via `symbioted shim`) and Ring 3 (passive FS watcher + `.symbiote/permission_lease.json` OS read-only locks) are authoritative. Operators monitor and adjudicate gates via `symbioted tui` (attached to `symbioted serve-ipc`).
