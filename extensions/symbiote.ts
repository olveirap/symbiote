import { spawn, spawnSync, type ChildProcessWithoutNullStreams } from "child_process";
import * as fs from "fs";
import * as path from "path";
import * as readline from "readline";
import { Type } from "@sinclair/typebox";

interface JsonRpcResponse {
  jsonrpc: string;
  id?: number | string | null;
  result?: Record<string, unknown>;
  error?: { code: number; message: string };
}

interface PendingRequest {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
}

function resolveSymbioteBinary(): string {
  if (process.env.SYMBIOTE_BIN && process.env.SYMBIOTE_BIN.trim().length > 0) {
    return process.env.SYMBIOTE_BIN.trim();
  }
  const exe = process.platform === "win32" ? "symbioted.exe" : "symbioted";
  const repoRoot = path.resolve(__dirname, "..");
  const candidates = [
    path.join(repoRoot, "target", "release", exe),
    path.join(repoRoot, "target", "debug", exe),
  ];
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  }
  return exe;
}

class SymbioteMcpBridge {
  private readonly workspace: string;
  private child: ChildProcessWithoutNullStreams | null = null;
  private nextId = 1;
  private readonly pending = new Map<number, PendingRequest>();
  private initialized: Promise<void> | null = null;

  constructor(workspace: string) {
    this.workspace = workspace;
  }

  private async ensureStarted(): Promise<void> {
    if (this.child && !this.child.killed && this.initialized) {
      return this.initialized;
    }
    const bin = resolveSymbioteBinary();
    const child = spawn(bin, ["mcp-stdio", "--workspace", this.workspace], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    this.child = child;

    const rl = readline.createInterface({ input: child.stdout });
    rl.on("line", (line) => {
      const trimmed = line.trim();
      if (!trimmed) return;
      try {
        const msg = JSON.parse(trimmed) as JsonRpcResponse;
        if (typeof msg.id === "number") {
          const entry = this.pending.get(msg.id);
          if (entry) {
            this.pending.delete(msg.id);
            if (msg.error) {
              entry.reject(new Error(`symbioted RPC error (${msg.error.code}): ${msg.error.message}`));
            } else {
              entry.resolve(msg.result);
            }
          }
        }
      } catch {
        // Ignore malformed output lines cleanly
      }
    });

    child.on("exit", (code) => {
      this.child = null;
      this.initialized = null;
      for (const [, entry] of this.pending) {
        entry.reject(new Error(`symbioted exited unexpectedly (code=${code ?? "null"})`));
      }
      this.pending.clear();
    });

    this.initialized = (async () => {
      await this.sendRpc("initialize", {});
      this.sendNotification("notifications/initialized", {});
    })();
    return this.initialized;
  }

  private sendNotification(method: string, params: Record<string, unknown>): void {
    if (!this.child) return;
    const payload = JSON.stringify({ jsonrpc: "2.0", method, params });
    this.child.stdin.write(`${payload}\n`);
  }

  private sendRpc(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (!this.child) {
      return Promise.reject(new Error("symbioted process is not running"));
    }
    const id = this.nextId++;
    const payload = JSON.stringify({ jsonrpc: "2.0", id, method, params });
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.child!.stdin.write(`${payload}\n`);
    });
  }

  async callTool(name: string, args: Record<string, unknown>): Promise<unknown> {
    await this.ensureStarted();
    const res = (await this.sendRpc("tools/call", {
      name,
      arguments: args,
    })) as {
      isError?: boolean;
      structuredContent?: unknown;
      content?: Array<{ type?: string; text?: string }>;
    };
    if (res?.structuredContent !== undefined) {
      return res.structuredContent;
    }
    const text = res?.content?.[0]?.text;
    if (typeof text === "string") {
      try {
        return JSON.parse(text);
      } catch {
        return text;
      }
    }
    return res;
  }
}

const bridges = new Map<string, SymbioteMcpBridge>();

function bridgeForWorkspace(workspace?: string): SymbioteMcpBridge {
  const ws = path.resolve(workspace && workspace.trim() ? workspace : process.cwd());
  let bridge = bridges.get(ws);
  if (!bridge) {
    bridge = new SymbioteMcpBridge(ws);
    bridges.set(ws, bridge);
  }
  return bridge;
}

function runSymbioteHook(event: string, workspace: string, payload: Record<string, unknown>): Record<string, unknown> {
  const bin = resolveSymbioteBinary();
  const proc = spawnSync(bin, ["hook", event, "--workspace", workspace], {
    input: JSON.stringify(payload),
    encoding: "utf-8",
    timeout: 5000,
  });
  if (proc.status !== 0 || !proc.stdout) {
    return {};
  }
  try {
    return JSON.parse(proc.stdout.trim()) as Record<string, unknown>;
  } catch {
    return {};
  }
}

export const tools = [
  {
    name: "symbiote_get_active_lens",
    description:
      "Read the active Symbiote cognitive lens (.symbiote/active_lens.md), active intents, bottlenecks, crystallization (Theta), convergence (eta), and recursive federated status.",
    parameters: Type.Object({
      workspace: Type.Optional(Type.String({ description: "Workspace path (defaults to cwd)." })),
    }),
    execute: async ({ workspace }: { workspace?: string }) =>
      bridgeForWorkspace(workspace).callTool("symbiote_get_active_lens", {}),
  },
  {
    name: "symbiote_plan_upsert",
    description:
      "Anchor or update intents, component scopes/dependencies, theses (invariants), artifacts, and verifications in Symbiote Graph C before coding.",
    parameters: Type.Object({
      workspace: Type.Optional(Type.String({ description: "Workspace path (defaults to cwd)." })),
      scopes: Type.Optional(Type.Array(Type.Record(Type.String(), Type.Unknown()))),
      intents: Type.Optional(Type.Array(Type.Record(Type.String(), Type.Unknown()))),
      theses: Type.Optional(Type.Array(Type.Record(Type.String(), Type.Unknown()))),
      artifacts: Type.Optional(Type.Array(Type.Record(Type.String(), Type.Unknown()))),
      verifications: Type.Optional(Type.Array(Type.Record(Type.String(), Type.Unknown()))),
    }),
    execute: async ({ workspace, ...args }: { workspace?: string; [k: string]: unknown }) =>
      bridgeForWorkspace(workspace).callTool("symbiote_plan_upsert", args),
  },
  {
    name: "symbiote_check_mutation",
    description:
      "Evaluate whether a planned file mutation or verification is allowed against active bottlenecks, theory conflicts, and churn budgets.",
    parameters: Type.Object({
      workspace: Type.Optional(Type.String({ description: "Workspace path (defaults to cwd)." })),
      actor_id: Type.Optional(Type.String({ description: "Agent or caller identifier." })),
      artifact_id: Type.Optional(Type.String({ description: "Target artifact id or path." })),
      verification_id: Type.Optional(Type.String({ description: "Target verification id when running an escape-hatch check." })),
      action_kind: Type.Optional(Type.String({ description: "ActionKind: MutateArtifact, ExecuteVerification, UpdateThesisContract, or ReadContext." })),
      estimated_magnitude: Type.Optional(Type.Number({ description: "Estimated churn magnitude (default 10.0)." })),
      escape_hatch: Type.Optional(Type.Boolean({ description: "Set true when executing a verification check to unblock a bottleneck." })),
    }),
    execute: async ({ workspace, ...args }: { workspace?: string; [k: string]: unknown }) =>
      bridgeForWorkspace(workspace).callTool("symbiote_check_mutation", args),
  },
  {
    name: "symbiote_record_verification",
    description:
      "Record an objective verification result (e.g., cargo test, vitest, pytest) into Symbiote to update verification nodes and clear unverified churn.",
    parameters: Type.Object({
      workspace: Type.Optional(Type.String({ description: "Workspace path (defaults to cwd)." })),
      verification_id: Type.String({ description: "Identifier of the verification check." }),
      passed: Type.Boolean({ description: "Whether the verification check passed." }),
      content_sha256: Type.Optional(Type.String({ description: "Non-zero 64-hex SHA-256 receipt digest (required when passed is true unless artifact_bytes_utf8 is provided)." })),
      artifact_bytes_utf8: Type.Optional(Type.String({ description: "Raw test/command output (UTF-8); Symbiote computes SHA-256 server-side when content_sha256 is omitted." })),
      command_output_digest: Type.Optional(Type.String({ description: "Deprecated alias: SHA-256 hex digest (mapped to content_sha256) or raw output summary (mapped to artifact_bytes_utf8)." })),
    }),
    execute: async ({ workspace, command_output_digest, ...args }: { workspace?: string; command_output_digest?: string; [k: string]: unknown }) => {
      const payload = { ...args };
      if (command_output_digest && !payload.content_sha256 && !payload.artifact_bytes_utf8) {
        if (/^(0x)?[0-9a-fA-F]{64}$/.test(command_output_digest.trim())) {
          payload.content_sha256 = command_output_digest.trim();
        } else {
          payload.artifact_bytes_utf8 = command_output_digest;
        }
      }
      return bridgeForWorkspace(workspace).callTool("symbiote_record_verification", payload);
    },
  },
  {
    name: "symbiote_get_component_theory",
    description:
      "Retrieve the architectural theses (crystallization Theta, contradiction counts), bottlenecks, and upstream/downstream drift warnings for a scope.",
    parameters: Type.Object({
      workspace: Type.Optional(Type.String({ description: "Workspace path (defaults to cwd)." })),
      scope_id: Type.Optional(Type.String({ description: "Component or repository scope id." })),
    }),
    execute: async ({ workspace, ...args }: { workspace?: string; [k: string]: unknown }) =>
      bridgeForWorkspace(workspace).callTool("symbiote_get_component_theory", args),
  },
  {
    name: "symbiote_record_session_delta",
    description:
      "Record a milestone trajectory delta with boundary vs leaf churn, invariant verification outcome, and session convergence eta.",
    parameters: Type.Object({
      workspace: Type.Optional(Type.String({ description: "Workspace path (defaults to cwd)." })),
      session_id: Type.Optional(Type.String()),
      timestamp_utc: Type.Optional(Type.Number()),
      active_intent_id: Type.String(),
      touched_artifact_ids: Type.Array(Type.String()),
      boundary_churn: Type.Optional(Type.Number()),
      leaf_churn: Type.Optional(Type.Number()),
      verification_outcome: Type.String({ description: "Verified, UnverifiedChurn, or BrokenConstraint." })),
      session_eta: Type.Number({ description: "Convergence score in [0.0, 1.0]." })),
      verification_id: Type.Optional(Type.String()),
      content_sha256: Type.Optional(Type.String({ description: "Non-zero 64-hex SHA-256 receipt digest (required when verification_outcome is Verified unless artifact_bytes_utf8 is provided)." })),
      artifact_bytes_utf8: Type.Optional(Type.String({ description: "Raw test/command output (UTF-8); Symbiote computes SHA-256 server-side when content_sha256 is omitted." })),
      command_output_digest: Type.Optional(Type.String({ description: "Deprecated alias: SHA-256 hex digest (mapped to content_sha256) or raw output summary (mapped to artifact_bytes_utf8)." })),
    }),
    execute: async ({ workspace, command_output_digest, ...args }: { workspace?: string; command_output_digest?: string; [k: string]: unknown }) => {
      const payload = { ...args };
      if (command_output_digest && !payload.content_sha256 && !payload.artifact_bytes_utf8) {
        if (/^(0x)?[0-9a-fA-F]{64}$/.test(command_output_digest.trim())) {
          payload.content_sha256 = command_output_digest.trim();
        } else {
          payload.artifact_bytes_utf8 = command_output_digest;
        }
      }
      return bridgeForWorkspace(workspace).callTool("symbiote_record_session_delta", payload);
    },
  },
  {
    name: "symbiote_reconcile_thesis",
    description:
      "Reconcile oscillating goals, user-agent drift, or broken cross-contract theory conflicts by crystallizing the updated architectural thesis statement.",
    parameters: Type.Object({
      workspace: Type.Optional(Type.String({ description: "Workspace path (defaults to cwd)." })),
      thesis_id: Type.String(),
      scope_id: Type.String(),
      updated_statement: Type.String(),
      timestamp_utc: Type.Optional(Type.Number()),
      verification_receipt_digest: Type.Optional(Type.String()),
    }),
    execute: async ({ workspace, ...args }: { workspace?: string; [k: string]: unknown }) =>
      bridgeForWorkspace(workspace).callTool("symbiote_reconcile_thesis", args),
  },
  {
    name: "symbiote_get_federated_alignment",
    description:
      "Inspect recursive alignment across mounted Session, Repository, Project, and WorkEnvironment scopes plus cross-project drift warnings.",
    parameters: Type.Object({
      workspace: Type.Optional(Type.String({ description: "Workspace path (defaults to cwd)." })),
      arena_id: Type.Optional(Type.String({ description: "Optional arena id filter." })),
    }),
    execute: async ({ workspace, ...args }: { workspace?: string; [k: string]: unknown }) =>
      bridgeForWorkspace(workspace).callTool("symbiote_get_federated_alignment", args),
  },
];

interface PiExtensionApi {
  registerTool?: (tool: {
    name: string;
    label?: string;
    description: string;
    parameters: unknown;
    execute: (toolCallId: string, params: Record<string, unknown>, signal?: unknown, onUpdate?: unknown, ctx?: { cwd?: string }) => Promise<unknown>;
  }) => void;
  on?: (event: string, handler: (event: Record<string, unknown>, ctx?: { cwd?: string }) => Promise<unknown> | unknown) => void;
}

export default function registerSymbioteExtension(pi?: PiExtensionApi): void {
  if (!pi || typeof pi.registerTool !== "function") {
    return;
  }

  for (const tool of tools) {
    pi.registerTool({
      name: tool.name,
      label: tool.name,
      description: tool.description,
      parameters: tool.parameters,
      execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
        const merged = {
          workspace: ctx?.cwd,
          ...params,
        };
        const result = await tool.execute(merged as never);
        return {
          content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
          details: result,
        };
      },
    });
  }

  if (typeof pi.on === "function") {
    pi.on("tool_call", async (event, ctx) => {
      const ws = ctx?.cwd || process.cwd();
      const verdict = runSymbioteHook("pre-tool-use", ws, {
        cwd: ws,
        tool_name: event.toolName,
        tool_input: event.input ?? {},
      });
      if (verdict.decision === "deny") {
        return {
          block: true,
          reason: String(verdict.systemMessage || verdict.reason || "Blocked by Symbiote governance"),
        };
      }
      return undefined;
    });

    pi.on("tool_result", async (event, ctx) => {
      const ws = ctx?.cwd || process.cwd();
      runSymbioteHook("post-tool-use", ws, {
        cwd: ws,
        tool_name: event.toolName,
        tool_input: event.input ?? {},
        tool_response: { isError: Boolean(event.isError) },
      });
      return undefined;
    });
  }
}
