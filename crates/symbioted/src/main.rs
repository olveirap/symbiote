mod feedback;
mod theory_views;
mod tui;

use mod_exocortex::{
    commit_graph_delta, execute_shim, install_path_shims, load_project_graph_bin,
    save_project_graph_bin, ActionKind, ActionVerdict, ActorActionProposal, ClearanceGate,
    EnvInterposer, ExocortexConfig, ExocortexDirective, ExocortexDriver, ExocortexHost,
    FederatedAlignmentReport, PassiveFsWatcher, WorkstationArenaDriver,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use symbiote_core::{
    uuid::Uuid, ArenaScope, ArtifactNode, ArtifactRole, DomainId, GraphDelta, IntentExecutionGraph,
    IntentLifecycleState, IntentNode, InvariantStatus, ProjectScopeNode, SessionTrajectoryDelta,
    VerificationStatus, MAX_TRAJECTORY_HISTORY,
};

#[derive(Clone, Debug, PartialEq)]
enum Command {
    Help,
    Version,
    Init {
        workspace: Option<PathBuf>,
        scope: ArenaScope,
        parent: Option<String>,
        arena_id: Option<String>,
        churn_threshold: f32,
    },
    Inspect {
        workspace: Option<PathBuf>,
        json: bool,
    },
    McpStdio {
        workspace: Option<PathBuf>,
    },
    Hook {
        event: HookEvent,
        workspace: Option<PathBuf>,
    },
    RecoverLocks {
        workspace: Option<PathBuf>,
    },
    Seed {
        workspace: Option<PathBuf>,
        source: PathBuf,
    },
    InstallShims {
        workspace: Option<PathBuf>,
        shim_dir: Option<PathBuf>,
        commands: Vec<String>,
    },
    Shim {
        command: String,
        workspace: Option<PathBuf>,
        shim_dir: Option<PathBuf>,
        args: Vec<String>,
    },
    Watch {
        workspace: Option<PathBuf>,
        duration_ms: Option<u64>,
    },
    Feedback {
        workspace: Option<PathBuf>,
        options: feedback::FeedbackOptions,
    },
    ServeIpc {
        workspace: Option<PathBuf>,
        endpoint: Option<String>,
    },
    Tui {
        workspace: Option<PathBuf>,
        endpoint: Option<String>,
        quiet: bool,
        once: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HookEvent {
    SessionStart,
    PreInvocation,
    PreToolUse,
    PostToolUse,
}

impl HookEvent {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "session-start" | "sessionstart" => Ok(Self::SessionStart),
            "pre-invocation" | "preinvocation" => Ok(Self::PreInvocation),
            "pre-tool-use" | "pretooluse" => Ok(Self::PreToolUse),
            "post-tool-use" | "posttooluse" => Ok(Self::PostToolUse),
            other => Err(format!(
                "Unknown hook event '{other}'. Expected session-start, pre-invocation, pre-tool-use, or post-tool-use."
            )),
        }
    }
}

fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

fn help_text() -> String {
    concat!(
        "symbioted ",
        env!("CARGO_PKG_VERSION"),
        " - Recursive epistemic governance daemon, MCP stdio server, and harness hook runner\n\n",
        "USAGE:\n",
        "  symbioted init [--workspace <path>] [--scope <session|repository|project|work_environment>] [--parent <arena_id>] [--arena-id <id>] [--churn-threshold <num>]\n",
        "  symbioted inspect [--workspace <path>] [--json]\n",
        "  symbioted mcp-stdio [--workspace <path>]\n",
        "  symbioted hook <session-start|pre-invocation|pre-tool-use|post-tool-use> [--workspace <path>]\n",
        "  symbioted recover-locks [--workspace <path>]\n",
        "  symbioted seed [--workspace <path>] --source <seed_timeline.json>\n",
        "  symbioted install-shims [--workspace <path>] [--shim-dir <path>] [--commands <csv>]\n",
        "  symbioted shim <command> [--workspace <path>] [--shim-dir <path>] -- [args...]\n",
        "  symbioted watch [--workspace <path>] [--duration-ms <ms>]\n",
        "  symbioted feedback [--workspace <path>] [--title <text>] [--summary <text>] [--error <text>] [--repo <owner/name>] [--dry-run] [--yes]\n",
        "  symbioted serve-ipc [--workspace <path>] [--endpoint <name>]\n",
        "  symbioted tui [--workspace <path>] [--endpoint <name>] [--quiet] [--once]\n",
        "  symbioted --version | --help\n"
    )
    .to_string()
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    if args.is_empty() {
        return Ok(Command::Help);
    }
    match args[0].as_str() {
        "--help" | "-h" | "help" => Ok(Command::Help),
        "--version" | "-V" | "version" => Ok(Command::Version),
        "init" => parse_init_args(&args[1..]),
        "inspect" => parse_inspect_args(&args[1..]),
        "mcp-stdio" => Ok(Command::McpStdio {
            workspace: parse_workspace_flag(&args[1..])?,
        }),
        "hook" => {
            if args.len() < 2 {
                return Err("Missing hook event name after 'hook'".to_string());
            }
            let event = HookEvent::parse(&args[1])?;
            let workspace = parse_workspace_flag(&args[2..])?;
            Ok(Command::Hook { event, workspace })
        }
        "recover-locks" => Ok(Command::RecoverLocks {
            workspace: parse_workspace_flag(&args[1..])?,
        }),
        "seed" => parse_seed_args(&args[1..]),
        "install-shims" => parse_install_shims_args(&args[1..]),
        "shim" => parse_shim_args(&args[1..]),
        "watch" => parse_watch_args(&args[1..]),
        "feedback" => parse_feedback_args(&args[1..]),
        "serve-ipc" => parse_serve_ipc_args(&args[1..]),
        "tui" => parse_tui_args(&args[1..]),
        other => Err(format!(
            "Unknown subcommand '{other}'. Run 'symbioted --help'."
        )),
    }
}

fn parse_feedback_args(args: &[String]) -> Result<Command, String> {
    let mut workspace = None;
    let mut title = None;
    let mut summary = None;
    let mut error = None;
    let mut repo = feedback::DEFAULT_FEEDBACK_REPO.to_string();
    let mut dry_run = false;
    let mut yes = false;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--title" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected text after '--title'".to_string())?;
                title = Some(val.clone());
                i += 2;
            }
            "--summary" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected text after '--summary'".to_string())?;
                summary = Some(val.clone());
                i += 2;
            }
            "--error" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected text after '--error'".to_string())?;
                error = Some(val.clone());
                i += 2;
            }
            "--repo" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected owner/name after '--repo'".to_string())?;
                repo = val.clone();
                i += 2;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            "--yes" | "-y" => {
                yes = true;
                i += 1;
            }
            other => return Err(format!("Unexpected argument '{other}' for feedback")),
        }
    }

    Ok(Command::Feedback {
        workspace,
        options: feedback::FeedbackOptions {
            title,
            summary,
            error,
            repo,
            dry_run,
            yes,
        },
    })
}

fn parse_serve_ipc_args(args: &[String]) -> Result<Command, String> {
    let mut workspace = None;
    let mut endpoint = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--endpoint" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected name after '--endpoint'".to_string())?;
                endpoint = Some(val.clone());
                i += 2;
            }
            other => return Err(format!("Unexpected argument '{other}' for serve-ipc")),
        }
    }
    Ok(Command::ServeIpc {
        workspace,
        endpoint,
    })
}

fn parse_tui_args(args: &[String]) -> Result<Command, String> {
    let mut workspace = None;
    let mut endpoint = None;
    let mut quiet = false;
    let mut once = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--endpoint" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected name after '--endpoint'".to_string())?;
                endpoint = Some(val.clone());
                i += 2;
            }
            "--quiet" => {
                quiet = true;
                i += 1;
            }
            "--once" => {
                once = true;
                i += 1;
            }
            other => return Err(format!("Unexpected argument '{other}' for tui")),
        }
    }
    Ok(Command::Tui {
        workspace,
        endpoint,
        quiet,
        once,
    })
}

fn parse_install_shims_args(args: &[String]) -> Result<Command, String> {
    let mut workspace = None;
    let mut shim_dir = None;
    let mut commands = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--shim-dir" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected path after '--shim-dir'".to_string())?;
                shim_dir = Some(PathBuf::from(val));
                i += 2;
            }
            "--commands" => {
                let val = args.get(i + 1).ok_or_else(|| {
                    "Expected comma-separated commands after '--commands'".to_string()
                })?;
                commands = val
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                i += 2;
            }
            other => return Err(format!("Unexpected argument '{other}'")),
        }
    }
    Ok(Command::InstallShims {
        workspace,
        shim_dir,
        commands,
    })
}

fn parse_shim_args(args: &[String]) -> Result<Command, String> {
    if args.is_empty() {
        return Err("Missing command name after 'shim'".to_string());
    }
    let command = args[0].clone();
    let mut workspace = None;
    let mut shim_dir = None;
    let mut forwarded = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--" => {
                forwarded.extend(args[i + 1..].iter().cloned());
                break;
            }
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--shim-dir" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected path after '--shim-dir'".to_string())?;
                shim_dir = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                forwarded.push(other.to_string());
                i += 1;
            }
        }
    }
    Ok(Command::Shim {
        command,
        workspace,
        shim_dir,
        args: forwarded,
    })
}

fn parse_watch_args(args: &[String]) -> Result<Command, String> {
    let mut workspace = None;
    let mut duration_ms = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--duration-ms" => {
                let val = args.get(i + 1).ok_or_else(|| {
                    "Expected integer milliseconds after '--duration-ms'".to_string()
                })?;
                duration_ms = Some(
                    val.parse::<u64>()
                        .map_err(|_| format!("Invalid --duration-ms value '{val}'"))?,
                );
                i += 2;
            }
            other => return Err(format!("Unexpected argument '{other}'")),
        }
    }
    Ok(Command::Watch {
        workspace,
        duration_ms,
    })
}

fn parse_workspace_flag(args: &[String]) -> Result<Option<PathBuf>, String> {
    let mut workspace = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--workspace" || args[i] == "-w" {
            let val = args
                .get(i + 1)
                .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
            workspace = Some(PathBuf::from(val));
            i += 2;
        } else {
            return Err(format!("Unexpected argument '{}'", args[i]));
        }
    }
    Ok(workspace)
}

fn parse_init_args(args: &[String]) -> Result<Command, String> {
    let mut workspace = None;
    let mut scope = ArenaScope::Repository;
    let mut parent = None;
    let mut arena_id = None;
    let mut churn_threshold = 25.0f32;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--scope" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected scope value after '--scope'".to_string())?;
                scope = ArenaScope::from_key(val).ok_or_else(|| {
                    format!(
                        "Invalid scope '{val}'. Expected session, repository, project, or work_environment."
                    )
                })?;
                i += 2;
            }
            "--parent" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected arena id after '--parent'".to_string())?;
                parent = Some(val.clone());
                i += 2;
            }
            "--arena-id" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected arena id after '--arena-id'".to_string())?;
                arena_id = Some(val.clone());
                i += 2;
            }
            "--churn-threshold" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Expected float after '--churn-threshold'".to_string())?;
                churn_threshold = val
                    .parse::<f32>()
                    .map_err(|_| format!("Invalid '--churn-threshold' value '{val}'"))?;
                i += 2;
            }
            other => return Err(format!("Unexpected argument '{other}' for 'init'")),
        }
    }

    Ok(Command::Init {
        workspace,
        scope,
        parent,
        arena_id,
        churn_threshold,
    })
}

fn parse_inspect_args(args: &[String]) -> Result<Command, String> {
    let mut workspace = None;
    let mut json = false;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--json" => {
                json = true;
                i += 1;
            }
            other => return Err(format!("Unexpected argument '{other}' for 'inspect'")),
        }
    }

    Ok(Command::Inspect { workspace, json })
}

fn parse_seed_args(args: &[String]) -> Result<Command, String> {
    let mut workspace = None;
    let mut source = None;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--workspace" | "-w" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                workspace = Some(PathBuf::from(val));
                i += 2;
            }
            "--source" | "-s" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| format!("Expected path after '{}'", args[i]))?;
                source = Some(PathBuf::from(val));
                i += 2;
            }
            other => return Err(format!("Unexpected argument '{other}' for 'seed'")),
        }
    }

    let source =
        source.ok_or_else(|| "Missing required '--source <path>' for 'seed'".to_string())?;
    Ok(Command::Seed { workspace, source })
}

fn resolve_workspace_root(explicit: Option<&Path>, payload_cwd: Option<&str>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    if let Some(cwd) = payload_cwd.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(cwd);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Resolves a Git worktree back to its parent repository root so all worktrees share a single
/// `.symbiote/` directory (and discover the parent repository's L2 `Project` ancestor).
fn resolve_symbiote_root(workspace: &Path) -> PathBuf {
    let dot_git = workspace.join(".git");
    if !dot_git.is_file() {
        return workspace.to_path_buf();
    }
    let Ok(contents) = std::fs::read_to_string(&dot_git) else {
        return workspace.to_path_buf();
    };
    let Some(raw_gitdir) = contents
        .lines()
        .find_map(|line| line.trim().strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return workspace.to_path_buf();
    };

    let gitdir_path = PathBuf::from(raw_gitdir);
    let resolved_gitdir = if gitdir_path.is_absolute() {
        gitdir_path
    } else {
        workspace.join(gitdir_path)
    };

    // Standard Git worktree layout: <main_repo>/.git/worktrees/<name>
    // Also honor an explicit <gitdir>/commondir file when present.
    let commondir_file = resolved_gitdir.join("commondir");
    if commondir_file.is_file() {
        if let Ok(raw_common) = std::fs::read_to_string(&commondir_file) {
            let trimmed = raw_common.trim();
            if !trimmed.is_empty() {
                let common_path = PathBuf::from(trimmed);
                let common_dir = if common_path.is_absolute() {
                    common_path
                } else {
                    resolved_gitdir.join(common_path)
                };
                let normalized = std::fs::canonicalize(&common_dir).unwrap_or(common_dir);
                if normalized.file_name().and_then(|n| n.to_str()) == Some(".git") {
                    if let Some(repo_root) = normalized.parent() {
                        if repo_root.is_dir() {
                            return repo_root.to_path_buf();
                        }
                    }
                }
            }
        }
    }

    if let Some(worktrees_dir) = resolved_gitdir.parent() {
        if worktrees_dir.file_name().and_then(|n| n.to_str()) == Some("worktrees") {
            if let Some(git_dir) = worktrees_dir.parent() {
                if git_dir.file_name().and_then(|n| n.to_str()) == Some(".git") {
                    if let Some(repo_root) = git_dir.parent() {
                        if repo_root.is_dir() {
                            return repo_root.to_path_buf();
                        }
                    }
                }
            }
        }
    }

    workspace.to_path_buf()
}

fn default_arena_id(workspace: &Path) -> String {
    let root = resolve_symbiote_root(workspace);
    root.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace")
        .to_string()
}

fn graph_paths(workspace: &Path) -> (PathBuf, PathBuf) {
    let symbiote_dir = resolve_symbiote_root(workspace).join(".symbiote");
    (
        symbiote_dir.join("project_graph.bin"),
        symbiote_dir.join("active_lens.md"),
    )
}

fn load_or_create_workspace_graph(workspace: &Path) -> IntentExecutionGraph {
    let (graph_path, _) = graph_paths(workspace);
    if graph_path.is_file() {
        if let Ok(graph) = load_project_graph_bin(&graph_path) {
            return graph;
        }
    }
    IntentExecutionGraph::with_arena(
        default_arena_id(workspace),
        ArenaScope::Repository,
        Some(DomainId::Architecture),
        25.0,
    )
}

fn build_host_and_tick(
    workspace: &Path,
    graph: &IntentExecutionGraph,
    now_utc: u64,
) -> Result<(ExocortexHost, ExocortexDirective, FederatedAlignmentReport), String> {
    let driver = WorkstationArenaDriver::with_workspace_root(workspace.to_path_buf());
    let mut config = ExocortexConfig::default();
    if graph.churn_threshold > 0.0 {
        config.default_churn_budget = graph.churn_threshold;
    }
    let mut host = ExocortexHost::new(config, driver);
    let symbiote_root = resolve_symbiote_root(workspace);
    let _ = host.federation.discover_hierarchy(&symbiote_root);
    let report = host.federation.synchronize_and_evaluate();
    let (directive, _) = host
        .tick_and_realize(now_utc, graph, graph.mean_convergence_eta(), None)
        .map_err(|e| e.to_string())?;
    Ok((host, directive, report))
}

fn run_init(
    workspace: Option<&Path>,
    scope: ArenaScope,
    parent: Option<&str>,
    arena_id: Option<&str>,
    churn_threshold: f32,
) -> Result<String, String> {
    let ws = resolve_workspace_root(workspace, None);
    let resolved_id = arena_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| default_arena_id(&ws));

    let symbiote_root = resolve_symbiote_root(&ws);
    let target_path = if scope == ArenaScope::Session {
        symbiote_root
            .join(".symbiote")
            .join("sessions")
            .join(format!("{resolved_id}.bin"))
    } else {
        symbiote_root.join(".symbiote").join("project_graph.bin")
    };

    let mut graph = if target_path.is_file() {
        load_project_graph_bin(&target_path).unwrap_or_else(|_| {
            IntentExecutionGraph::with_arena(
                resolved_id.clone(),
                scope,
                Some(DomainId::Architecture),
                churn_threshold,
            )
        })
    } else {
        IntentExecutionGraph::with_arena(
            resolved_id.clone(),
            scope,
            Some(DomainId::Architecture),
            churn_threshold,
        )
    };

    graph.arena_id = resolved_id.clone();
    graph.arena_scope = scope;
    if let Some(p) = parent.map(str::trim).filter(|s| !s.is_empty()) {
        graph.parent_arena_id = Some(p.to_string());
    }
    graph.churn_threshold = churn_threshold.max(1.0);

    save_project_graph_bin(&graph, &target_path).map_err(|e| e.to_string())?;

    let (_, lens_path) = graph_paths(&ws);
    if scope != ArenaScope::Session
        || !symbiote_root
            .join(".symbiote")
            .join("project_graph.bin")
            .exists()
    {
        let (_, _, _) = build_host_and_tick(&ws, &graph, now_unix_seconds())?;
    }

    let summary = json!({
        "status": "initialized",
        "arena_id": graph.resolved_arena_id(),
        "scope": scope.as_str(),
        "parent_arena_id": graph.parent_arena_id,
        "graph_path": target_path.display().to_string(),
        "active_lens_path": lens_path.display().to_string(),
    });
    serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())
}

fn slugify_seed_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = out.trim_end_matches('_');
    if trimmed.is_empty() {
        "untitled".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn domain_from_scope_hint(scope: &str) -> DomainId {
    match scope {
        "mod_exocortex" | "repo_architecture" => DomainId::Architecture,
        "ci_and_verification" => DomainId::Verification,
        "mod_sensory_ingest" | "symbiote_cartridges" | "symbiote_companion" => {
            DomainId::Implementation
        }
        _ => DomainId::Research,
    }
}

/// Parses ISO-8601 UTC timestamps (`YYYY-MM-DDTHH:MM:SSZ` or `YYYY-MM-DD HH:MM:SS`).
fn parse_iso8601_utc(raw: &str) -> Option<u64> {
    let s = raw.trim().trim_end_matches('Z').replace('T', " ");
    let mut parts = s.split(' ');
    let date = parts.next()?;
    let time = parts.next().unwrap_or("00:00:00");
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    let mut t = time.split(':');
    let hour: u64 = t.next()?.parse().ok()?;
    let min: u64 = t.next()?.parse().ok()?;
    let sec: u64 = t.next().unwrap_or("0").parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    // Howard Hinnant's civil-from-days inverse (days since 1970-01-01).
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let m = u64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86_400 + hour * 3_600 + min * 60 + sec)
}

fn run_seed(workspace: Option<&Path>, source: &Path) -> Result<String, String> {
    let ws = resolve_workspace_root(workspace, None);
    let raw = std::fs::read_to_string(source)
        .map_err(|e| format!("Failed to read seed timeline '{}': {e}", source.display()))?;
    let payload: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Invalid seed timeline JSON '{}': {e}", source.display()))?;

    let (graph_path, lens_path) = graph_paths(&ws);
    let mut graph = load_or_create_workspace_graph(&ws);
    let now = now_unix_seconds();

    let mut existing_scopes: BTreeSet<String> =
        graph.scopes.iter().map(|s| s.scope_id.clone()).collect();
    let mut scopes_upserted = 0usize;
    let mut intents_upserted = 0usize;
    let mut chat_intent_map: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();

    if let Some(chats) = payload.get("chats").and_then(Value::as_array) {
        for chat in chats {
            let title = chat
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Untitled Chat");
            let scope_hint = chat
                .get("scope_hint")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("general");
            if existing_scopes.insert(scope_hint.to_string()) {
                graph.scopes.push(ProjectScopeNode {
                    scope_id: scope_hint.to_string(),
                    upstream_contract_dependencies: Vec::new(),
                });
                scopes_upserted += 1;
            }

            let intent_id = format!("seed:{}", slugify_seed_id(title));
            chat_intent_map.insert(title.to_string(), intent_id.clone());
            let inferred_at = chat
                .get("first_timestamp")
                .and_then(Value::as_str)
                .and_then(parse_iso8601_utc)
                .unwrap_or(now);
            let mention_count = chat
                .get("turn_count")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 255) as u8;

            if let Some(existing) = graph.intents.iter_mut().find(|n| n.intent_id == intent_id) {
                existing.label = title.to_string();
                existing.domain_slot = domain_from_scope_hint(scope_hint);
                if matches!(
                    existing.lifecycle_state,
                    IntentLifecycleState::Candidate { .. }
                ) {
                    existing.lifecycle_state = IntentLifecycleState::Candidate {
                        inferred_at_utc: inferred_at,
                        mention_count,
                    };
                }
            } else {
                graph.intents.push(IntentNode {
                    intent_id,
                    label: title.to_string(),
                    domain_slot: domain_from_scope_hint(scope_hint),
                    deadline_window_active: false,
                    lifecycle_state: IntentLifecycleState::Candidate {
                        inferred_at_utc: inferred_at,
                        mention_count,
                    },
                    verified_proof_hashes: BTreeSet::new(),
                    is_proof_satisfied: false,
                });
                intents_upserted += 1;
            }
        }
    }

    let default_trust = payload
        .get("default_trust_weight")
        .and_then(Value::as_f64)
        .unwrap_or(0.50) as f32;

    let mut existing_sessions: BTreeSet<String> = graph
        .trajectory_history
        .iter()
        .map(|d| d.session_id.clone())
        .collect();
    let mut new_deltas = Vec::new();
    let mut events_replayed = 0usize;

    if let Some(events) = payload.get("events").and_then(Value::as_array) {
        for ev in events {
            let ev_id = ev
                .get("event_id")
                .and_then(Value::as_str)
                .unwrap_or("event");
            let session_id = format!("seed:{ev_id}");
            if existing_sessions.contains(&session_id) {
                continue;
            }
            let source_chat = ev
                .get("source_chat")
                .and_then(Value::as_str)
                .unwrap_or("Untitled Chat");
            let scope_hint = ev
                .get("scope_hint")
                .and_then(Value::as_str)
                .unwrap_or("general");
            let active_intent_id = chat_intent_map
                .get(source_chat)
                .cloned()
                .unwrap_or_else(|| format!("seed:{}", slugify_seed_id(source_chat)));
            let ts = ev
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(parse_iso8601_utc)
                .unwrap_or(now);
            let trust = ev
                .get("trust_weight")
                .and_then(Value::as_f64)
                .map(|v| v as f32)
                .unwrap_or(default_trust)
                .clamp(0.0, 1.0);

            existing_sessions.insert(session_id.clone());
            new_deltas.push(SessionTrajectoryDelta {
                session_id,
                timestamp_utc: ts,
                active_intent_id,
                touched_artifact_ids: vec![format!("seed_scope:{scope_hint}")],
                boundary_churn: 0.0,
                leaf_churn: 0.0,
                verification_outcome: InvariantStatus::UnverifiedChurn,
                session_eta: trust,
                ..Default::default()
            });
            events_replayed += 1;
        }
    }

    graph.trajectory_history.extend(new_deltas);
    graph
        .trajectory_history
        .sort_by_key(|d| (d.timestamp_utc, d.session_id.clone()));
    if graph.trajectory_history.len() > MAX_TRAJECTORY_HISTORY {
        let drop_count = graph.trajectory_history.len() - MAX_TRAJECTORY_HISTORY;
        graph.trajectory_history.drain(0..drop_count);
    }

    save_project_graph_bin(&graph, &graph_path).map_err(|e| e.to_string())?;
    let (_, _, _) = build_host_and_tick(&ws, &graph, now)?;

    let summary = json!({
        "status": "seeded",
        "arena_id": graph.resolved_arena_id(),
        "scope": graph.arena_scope.as_str(),
        "source": source.display().to_string(),
        "scopes_upserted": scopes_upserted,
        "intents_upserted": intents_upserted,
        "events_replayed": events_replayed,
        "events_retained": graph.trajectory_history.len(),
        "graph_path": graph_path.display().to_string(),
        "active_lens_path": lens_path.display().to_string(),
    });
    serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())
}

fn clearance_gate_label(gate: &ClearanceGate) -> &'static str {
    match gate {
        ClearanceGate::Unrestricted => "Unrestricted",
        ClearanceGate::AdvisoryFriction => "AdvisoryFriction",
        ClearanceGate::RequireVerification { .. } => "RequireVerification",
        ClearanceGate::RequireTheoryReconciliation { .. } => "RequireTheoryReconciliation",
        ClearanceGate::ReadOnlyHalt => "ReadOnlyHalt",
        ClearanceGate::EmergencyHalt { .. } => "EmergencyHalt",
    }
}

fn run_inspect(workspace: Option<&Path>, as_json: bool) -> Result<String, String> {
    let ws = resolve_workspace_root(workspace, None);
    let graph = load_or_create_workspace_graph(&ws);
    let (_host, directive, report) = build_host_and_tick(&ws, &graph, now_unix_seconds())?;

    if as_json {
        let payload = json!({
            "workspace": ws.display().to_string(),
            "arena_id": graph.resolved_arena_id(),
            "arena_scope": graph.arena_scope.as_str(),
            "parent_arena_id": graph.parent_arena_id,
            "intents": graph.intents.len(),
            "theses": graph.theses.len(),
            "artifacts": graph.artifacts.len(),
            "verifications": graph.verifications.len(),
            "mean_convergence_eta": graph.mean_convergence_eta(),
            "mean_crystallization_theta": graph.mean_crystallization_theta(),
            "clearance_gate": clearance_gate_label(&directive.clearance_gate),
            "active_bottleneck": directive.active_bottleneck,
            "federation": report,
        });
        return serde_json::to_string_pretty(&payload).map_err(|e| e.to_string());
    }

    let mut out = format!(
        "Symbiote Workspace: {}\nArena: {} (scope={}, parent={})\nNodes: {} intents, {} theses, {} artifacts, {} verifications\nMetrics: eta={:.2}, theta={:.2}, gate={}\n",
        ws.display(),
        graph.resolved_arena_id(),
        graph.arena_scope.as_str(),
        graph.parent_arena_id.as_deref().unwrap_or("<none>"),
        graph.intents.len(),
        graph.theses.len(),
        graph.artifacts.len(),
        graph.verifications.len(),
        graph.mean_convergence_eta(),
        graph.mean_crystallization_theta(),
        clearance_gate_label(&directive.clearance_gate),
    );
    if let Some(ref b) = directive.active_bottleneck {
        out.push_str(&format!(
            "Active Bottleneck: {} ({:?}, churn={:.1}, check={})\n",
            b.artifact_label,
            b.churn_signature,
            b.unverified_hours_or_churn,
            b.broken_or_unrun_verification
        ));
    }
    out.push_str(&format!(
        "Federation: {} arenas (sessions={}, repos={}, projects={}), align={:.2}, drift_warnings={}\n",
        report.mounted_arena_count,
        report.session_count,
        report.repository_count,
        report.project_count,
        report.trajectory_alignment_score,
        report.drift_warnings.len(),
    ));
    Ok(out)
}

fn is_mutating_rpc_tool(line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    if v.get("method").and_then(Value::as_str) != Some("tools/call") {
        return false;
    }
    matches!(
        v.get("params")
            .and_then(|p| p.get("name"))
            .and_then(Value::as_str),
        Some(
            "symbiote_plan_upsert"
                | "symbiote_record_verification"
                | "symbiote_record_session_delta"
                | "symbiote_reconcile_thesis"
        )
    )
}

fn process_mcp_lines<R: BufRead, W: Write>(
    workspace: &Path,
    reader: R,
    mut writer: W,
) -> Result<(), String> {
    let (graph_path, _) = graph_paths(workspace);
    let mut graph = load_or_create_workspace_graph(workspace);
    let (mut host, mut directive, _) = build_host_and_tick(workspace, &graph, now_unix_seconds())?;

    for line_res in reader.lines() {
        let line = line_res.map_err(|e| format!("Failed reading MCP stdin: {e}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(reply) = host
            .workstation
            .handle_json_rpc_message(trimmed, &directive, &mut graph)
        {
            writeln!(writer, "{reply}").map_err(|e| format!("Failed writing MCP stdout: {e}"))?;
            writer
                .flush()
                .map_err(|e| format!("Failed flushing MCP stdout: {e}"))?;
        }

        if is_mutating_rpc_tool(trimmed) {
            save_project_graph_bin(&graph, &graph_path).map_err(|e| e.to_string())?;
            let _ = host.federation.discover_hierarchy(workspace);
            let _ = host.federation.synchronize_and_evaluate();
            let (next_directive, _) = host
                .tick_and_realize(
                    now_unix_seconds(),
                    &graph,
                    graph.mean_convergence_eta(),
                    None,
                )
                .map_err(|e| e.to_string())?;
            directive = next_directive;
        }
    }
    Ok(())
}

fn normalize_path_str(raw: &str) -> String {
    raw.trim().replace('\\', "/")
}

fn extract_target_path(tool_input: &Value) -> Option<String> {
    for key in ["path", "file_path", "TargetFile", "file", "artifact_id"] {
        if let Some(s) = tool_input.get(key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn match_artifact_id(graph: &IntentExecutionGraph, target_path: Option<&str>) -> Option<String> {
    let raw = target_path?;
    let norm = normalize_path_str(raw);
    if let Some(exact) = graph
        .artifacts
        .iter()
        .find(|a| a.artifact_id == raw || normalize_path_str(&a.label) == norm)
    {
        return Some(exact.artifact_id.clone());
    }
    graph
        .artifacts
        .iter()
        .find(|a| {
            let alabel = normalize_path_str(&a.label);
            norm.ends_with(&alabel) || alabel.ends_with(&norm)
        })
        .map(|a| a.artifact_id.clone())
}

fn classify_tool_action(tool_name: &str, tool_input: &Value) -> ActionKind {
    let lower = tool_name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "edit_file"
            | "write_file"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "write_to_file"
            | "edit"
            | "write"
    ) {
        return ActionKind::MutateArtifact;
    }
    if lower == "symbiote_reconcile_thesis" {
        return ActionKind::UpdateThesisContract;
    }
    if matches!(
        lower.as_str(),
        "run_command" | "bash" | "exec" | "symbiote_record_verification"
    ) {
        let cmd = tool_input
            .get("CommandLine")
            .or_else(|| tool_input.get("command"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if cmd.contains("test")
            || cmd.contains("check")
            || cmd.contains("clippy")
            || cmd.contains("vitest")
            || cmd.contains("pytest")
            || lower == "symbiote_record_verification"
        {
            return ActionKind::ExecuteVerification;
        }
    }
    ActionKind::ReadContext
}

fn summarize_session_message(
    graph: &IntentExecutionGraph,
    directive: &ExocortexDirective,
    report: &FederatedAlignmentReport,
) -> String {
    let gate = clearance_gate_label(&directive.clearance_gate);
    let bottleneck = directive
        .active_bottleneck
        .as_ref()
        .map(|b| {
            format!(
                "bottleneck={} ({:?}, check={})",
                b.artifact_label, b.churn_signature, b.broken_or_unrun_verification
            )
        })
        .unwrap_or_else(|| "bottleneck=none".to_string());
    format!(
        "[Symbiote] arena={} scope={} gate={} eta={:.2} theta={:.2} {} federated_arenas={} drift_warnings={}",
        graph.resolved_arena_id(),
        graph.arena_scope.as_str(),
        gate,
        graph.mean_convergence_eta(),
        graph.mean_crystallization_theta(),
        bottleneck,
        report.mounted_arena_count,
        report.drift_warnings.len(),
    )
}

fn response_failed(payload: &Value) -> bool {
    let Some(resp) = payload.get("tool_response") else {
        return false;
    };
    if resp.get("is_error").and_then(Value::as_bool) == Some(true)
        || resp.get("isError").and_then(Value::as_bool) == Some(true)
    {
        return true;
    }
    if let Some(code) = resp
        .get("exitCode")
        .or_else(|| resp.get("exit_code"))
        .and_then(Value::as_i64)
    {
        return code != 0;
    }
    false
}

fn apply_post_tool_observation(
    graph: &mut IntentExecutionGraph,
    tool_name: &str,
    tool_input: &Value,
    payload: &Value,
    now_utc: u64,
) -> bool {
    let action_kind = classify_tool_action(tool_name, tool_input);
    let target_path = extract_target_path(tool_input);
    let active_intent_id = graph
        .intents
        .iter()
        .find(|i| i.lifecycle_state == IntentLifecycleState::StrictContract)
        .map(|i| i.intent_id.clone())
        .unwrap_or_default();

    match action_kind {
        ActionKind::MutateArtifact => {
            let mut matched = match_artifact_id(graph, target_path.as_deref());
            if matched.is_none() {
                if let Some(ref p) = target_path {
                    let norm = normalize_path_str(p);
                    let id = format!("art_{}", norm.replace(['/', '.', ':', ' '], "_"));
                    let linked_intent_ids = if active_intent_id.is_empty() {
                        Vec::new()
                    } else {
                        vec![active_intent_id.clone()]
                    };
                    let _ = commit_graph_delta(
                        graph,
                        "symbioted:hook_post_tool_use",
                        now_utc,
                        GraphDelta {
                            upserted_artifacts: vec![ArtifactNode {
                                artifact_id: id.clone(),
                                label: norm,
                                linked_intent_ids,
                                role: ArtifactRole::InternalImplementation,
                                scope_id: Some(graph.resolved_arena_id()),
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                    );
                    matched = Some(id);
                }
            }
            if let Some(art_id) = matched {
                let is_boundary = graph
                    .artifacts
                    .iter()
                    .find(|a| a.artifact_id == art_id)
                    .is_some_and(|a| a.role == ArtifactRole::BoundaryContract);
                let prior_churn = graph
                    .artifacts
                    .iter()
                    .find(|a| a.artifact_id == art_id)
                    .map(|a| a.accumulated_churn)
                    .unwrap_or(0.0);
                let delta_churn = 8.0;
                let next_eta = if prior_churn + delta_churn >= graph.churn_threshold {
                    (graph.mean_convergence_eta() - 0.25).clamp(0.15, 0.90)
                } else {
                    (graph.mean_convergence_eta() - 0.08).clamp(0.25, 0.95)
                };
                graph.record_session_delta(SessionTrajectoryDelta {
                    session_id: format!("hook_{}_{}", tool_name, now_utc),
                    timestamp_utc: now_utc,
                    active_intent_id,
                    touched_artifact_ids: vec![art_id],
                    boundary_churn: if is_boundary { delta_churn } else { 0.0 },
                    leaf_churn: if is_boundary { 0.0 } else { delta_churn },
                    verification_outcome: InvariantStatus::UnverifiedChurn,
                    session_eta: next_eta,
                    ..Default::default()
                });
                return true;
            }
            false
        }
        ActionKind::ExecuteVerification => {
            let failed = response_failed(payload);
            let target_ids: BTreeSet<String> = graph
                .verifications
                .iter()
                .filter(|v| {
                    matches!(
                        v.status,
                        VerificationStatus::Untested | VerificationStatus::Failing
                    )
                })
                .map(|v| v.linked_artifact_id.clone())
                .collect();
            if target_ids.is_empty() && !failed {
                return false;
            }
            let touched: Vec<String> = if target_ids.is_empty() {
                graph
                    .artifacts
                    .iter()
                    .map(|a| a.artifact_id.clone())
                    .collect()
            } else {
                target_ids.into_iter().collect()
            };
            if touched.is_empty() {
                return false;
            }
            graph.record_session_delta(SessionTrajectoryDelta {
                session_id: format!("hook_verify_{now_utc}"),
                timestamp_utc: now_utc,
                active_intent_id,
                touched_artifact_ids: touched,
                boundary_churn: 0.0,
                leaf_churn: if failed { 4.0 } else { 0.0 },
                verification_outcome: if failed {
                    InvariantStatus::BrokenConstraint
                } else {
                    InvariantStatus::Verified
                },
                session_eta: if failed { 0.25 } else { 0.90 },
                ..Default::default()
            });
            true
        }
        _ => false,
    }
}

fn handle_hook_event(
    event: HookEvent,
    explicit_workspace: Option<&Path>,
    stdin_json: &str,
) -> Result<Value, String> {
    let payload: Value = serde_json::from_str(stdin_json).unwrap_or_else(|_| json!({}));
    let payload_cwd = payload.get("cwd").and_then(Value::as_str);
    let ws = resolve_workspace_root(explicit_workspace, payload_cwd);

    let mut graph = load_or_create_workspace_graph(&ws);
    let now_utc = now_unix_seconds();

    if event == HookEvent::PostToolUse {
        let tool_name = payload
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or("");
        let tool_input = payload
            .get("tool_input")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if apply_post_tool_observation(&mut graph, tool_name, &tool_input, &payload, now_utc) {
            let (graph_path, _) = graph_paths(&ws);
            save_project_graph_bin(&graph, &graph_path).map_err(|e| e.to_string())?;
            let _ = build_host_and_tick(&ws, &graph, now_utc)?;
        }
        return Ok(json!({}));
    }

    let (mut host, directive, report) = build_host_and_tick(&ws, &graph, now_utc)?;

    match event {
        HookEvent::SessionStart => Ok(json!({
            "systemMessage": summarize_session_message(&graph, &directive, &report)
        })),
        HookEvent::PreInvocation => {
            let inv_num = payload
                .get("invocationNum")
                .or_else(|| payload.get("invocation_num"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let strained = !matches!(directive.clearance_gate, ClearanceGate::Unrestricted)
                || directive.active_bottleneck.is_some();
            if inv_num == 0 || strained {
                Ok(json!({
                    "systemMessage": summarize_session_message(&graph, &directive, &report)
                }))
            } else {
                Ok(json!({}))
            }
        }
        HookEvent::PreToolUse => {
            let tool_name = payload
                .get("tool_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let tool_input = payload
                .get("tool_input")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let action_kind = classify_tool_action(tool_name, &tool_input);
            let target_path = extract_target_path(&tool_input);
            let matched_artifact = match_artifact_id(&graph, target_path.as_deref());
            let proposal = ActorActionProposal {
                proposal_id: Uuid::new_v4(),
                actor_id: "harness_hook".to_string(),
                action_kind,
                target_artifact_id: matched_artifact,
                target_verification_id: None,
                estimated_magnitude: if action_kind == ActionKind::MutateArtifact {
                    10.0
                } else {
                    0.0
                },
            };
            match host
                .workstation
                .on_actor_proposal(&proposal, &directive, &graph)
            {
                ActionVerdict::Allowed { .. } => Ok(json!({ "decision": "allow" })),
                ActionVerdict::AllowedWithFriction {
                    socratic_warning, ..
                } => Ok(json!({
                    "decision": "allow",
                    "systemMessage": socratic_warning
                })),
                ActionVerdict::Denied {
                    reason,
                    required_verification,
                    socratic_challenge,
                } => {
                    let msg = match required_verification {
                        Some(ver) => format!("{socratic_challenge} Required verification: {ver}"),
                        None => socratic_challenge,
                    };
                    Ok(json!({
                        "decision": "deny",
                        "reason": reason,
                        "systemMessage": msg
                    }))
                }
            }
        }
        HookEvent::PostToolUse => Ok(json!({})),
    }
}

fn run_recover_locks(workspace: Option<&Path>) -> Result<String, String> {
    let ws = resolve_workspace_root(workspace, None);
    let unlocked = mod_exocortex::recover_or_release_all_locks(&ws).map_err(|e| e.to_string())?;
    let unlocked_files: Vec<String> = unlocked.iter().map(|p| p.display().to_string()).collect();
    serde_json::to_string_pretty(&json!({
        "status": "recovered",
        "workspace": ws.display().to_string(),
        "unlocked_files": unlocked_files,
    }))
    .map_err(|e| e.to_string())
}

fn run_cli(args: &[String]) -> Result<i32, String> {
    match parse_args(args)? {
        Command::Help => {
            print!("{}", help_text());
            Ok(0)
        }
        Command::Version => {
            println!("symbioted {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Command::Init {
            workspace,
            scope,
            parent,
            arena_id,
            churn_threshold,
        } => {
            let out = run_init(
                workspace.as_deref(),
                scope,
                parent.as_deref(),
                arena_id.as_deref(),
                churn_threshold,
            )?;
            println!("{out}");
            Ok(0)
        }
        Command::Inspect { workspace, json } => {
            let out = run_inspect(workspace.as_deref(), json)?;
            print!("{out}");
            if !out.ends_with('\n') {
                println!();
            }
            Ok(0)
        }
        Command::McpStdio { workspace } => {
            let ws = resolve_workspace_root(workspace.as_deref(), None);
            let stdin = io::stdin();
            let stdout = io::stdout();
            process_mcp_lines(&ws, stdin.lock(), stdout.lock())?;
            Ok(0)
        }
        Command::Hook { event, workspace } => {
            let mut input = String::new();
            let _ = io::stdin().read_to_string(&mut input);
            let out = handle_hook_event(event, workspace.as_deref(), &input)?;
            println!("{out}");
            Ok(0)
        }
        Command::RecoverLocks { workspace } => {
            let out = run_recover_locks(workspace.as_deref())?;
            println!("{out}");
            Ok(0)
        }
        Command::Seed { workspace, source } => {
            let out = run_seed(workspace.as_deref(), &source)?;
            println!("{out}");
            Ok(0)
        }
        Command::InstallShims {
            workspace,
            shim_dir,
            commands,
        } => {
            let ws = resolve_workspace_root(workspace.as_deref(), None);
            let dir = shim_dir.unwrap_or_else(|| ws.join(".symbiote").join("shims"));
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let defaults: Vec<&str> = mod_exocortex::interposer::DEFAULT_SHIM_COMMANDS.to_vec();
            let owned_refs: Vec<&str> = commands.iter().map(String::as_str).collect();
            let selected = if owned_refs.is_empty() {
                defaults
            } else {
                owned_refs
            };
            let installed =
                install_path_shims(&dir, &exe, &ws, &selected).map_err(|e| e.to_string())?;
            let paths: Vec<String> = installed.iter().map(|p| p.display().to_string()).collect();
            let out = serde_json::to_string_pretty(&json!({
                "status": "installed",
                "shim_dir": dir.display().to_string(),
                "shims": paths,
            }))
            .map_err(|e| e.to_string())?;
            println!("{out}");
            Ok(0)
        }
        Command::Shim {
            command,
            workspace,
            shim_dir,
            args,
        } => {
            let ws = resolve_workspace_root(workspace.as_deref(), None);
            let res = execute_shim(&ws, &command, &args, shim_dir.as_deref())
                .map_err(|e| e.to_string())?;
            Ok(res.exit_code)
        }
        Command::Watch {
            workspace,
            duration_ms,
        } => {
            let ws = resolve_workspace_root(workspace.as_deref(), None);
            let mut graph = load_or_create_workspace_graph(&ws);
            let mut interposer = EnvInterposer::new(ws.clone(), ExocortexConfig::default());
            let _ = interposer
                .synchronize(&graph, now_unix_seconds())
                .map_err(|e| e.to_string())?;
            let watcher = interposer.start_watcher().map_err(|e| e.to_string())?;
            let deadline = duration_ms.map(|ms| Instant::now() + Duration::from_millis(ms));
            eprintln!("symbioted watch active on {}", ws.display());
            let _ = io::stderr().flush();
            loop {
                if let Some(end) = deadline {
                    if Instant::now() >= end {
                        break;
                    }
                }
                let modified = watcher.drain_modified_source_paths(Duration::from_millis(100));
                if !modified.is_empty() {
                    let ts = now_unix_seconds();
                    if PassiveFsWatcher::record_churn_for_paths(&mut graph, &modified, 10.0, ts)
                        .unwrap_or(false)
                    {
                        let (gpath, _) = graph_paths(&ws);
                        let _ = save_project_graph_bin(&graph, &gpath);
                        let _ = interposer.synchronize(&graph, ts);
                    }
                }
            }
            let _ = mod_exocortex::recover_or_release_all_locks(&ws);
            Ok(0)
        }
        Command::Feedback { workspace, options } => {
            let ws = resolve_workspace_root(workspace.as_deref(), None);
            feedback::run_feedback_interactive(&ws, &options)
        }
        Command::ServeIpc {
            workspace,
            endpoint,
        } => {
            let ws = resolve_workspace_root(workspace.as_deref(), None);
            let ep = endpoint.unwrap_or_else(|| mod_exocortex::default_ipc_endpoint(&ws));
            let mut server =
                mod_exocortex::IpcServer::bind(ep, ws).map_err(|e| format!("{e:?}"))?;
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            server.serve_until(stop).map_err(|e| format!("{e:?}"))?;
            Ok(0)
        }
        Command::Tui {
            workspace,
            endpoint,
            quiet,
            once,
        } => {
            let ws = resolve_workspace_root(workspace.as_deref(), None);
            tui::run_tui(ws, endpoint, quiet, once)?;
            Ok(0)
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run_cli(&args) {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("symbioted error: {err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Cursor;
    use symbiote_core::{IntentNode, VerificationNode};

    fn temp_ws(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("symbioted_test_{label}_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cli_init_and_inspect_support_all_four_recursive_scopes() {
        let root = temp_ws("init_inspect");
        let proj_dir = root.join("proj_alpha");
        let repo_dir = proj_dir.join("repo_api");
        fs::create_dir_all(&repo_dir).unwrap();

        let proj_out = run_init(
            Some(&proj_dir),
            ArenaScope::Project,
            Some("work_environment"),
            Some("proj_alpha"),
            40.0,
        )
        .unwrap();
        assert!(proj_out.contains("\"scope\": \"project\""));

        let repo_out = run_init(
            Some(&repo_dir),
            ArenaScope::Repository,
            Some("proj_alpha"),
            Some("repo_api"),
            20.0,
        )
        .unwrap();
        assert!(repo_out.contains("\"parent_arena_id\": \"proj_alpha\""));

        let sess_out = run_init(
            Some(&repo_dir),
            ArenaScope::Session,
            Some("repo_api"),
            Some("sess_fix"),
            15.0,
        )
        .unwrap();
        assert!(sess_out.contains("sess_fix.bin"));

        let inspect_json: Value =
            serde_json::from_str(&run_inspect(Some(&repo_dir), true).unwrap()).unwrap();
        assert_eq!(inspect_json["arena_id"], "repo_api");
        assert_eq!(inspect_json["arena_scope"], "repository");
        assert_eq!(inspect_json["federation"]["session_count"], 1);
        assert_eq!(inspect_json["federation"]["repository_count"], 1);
        assert_eq!(inspect_json["federation"]["project_count"], 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn mcp_stdio_roundtrip_silences_notifications_and_persists_plan_and_lens() {
        let ws = temp_ws("mcp_stdio");
        run_init(
            Some(&ws),
            ArenaScope::Repository,
            None,
            Some("repo_mcp"),
            20.0,
        )
        .unwrap();

        let req_lines = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\",\"params\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"symbiote_plan_upsert\",\"arguments\":{\"intents\":[{\"intent_id\":\"i_auth\",\"label\":\"Harden OAuth refresh\"}],\"artifacts\":[{\"artifact_id\":\"art_oauth\",\"label\":\"src/oauth.rs\",\"linked_intent_ids\":[\"i_auth\"]}],\"verifications\":[{\"verification_id\":\"ver_oauth\",\"label\":\"cargo test oauth\",\"linked_artifact_id\":\"art_oauth\"}]}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"symbiote_get_active_lens\",\"arguments\":{}}}\n"
        );
        let mut out_buf = Vec::new();
        process_mcp_lines(&ws, Cursor::new(req_lines.as_bytes()), &mut out_buf).unwrap();

        let out_str = String::from_utf8(out_buf).unwrap();
        let lines: Vec<&str> = out_str.lines().collect();
        // notifications/initialized emits nothing, so exactly 3 JSON-RPC replies
        assert_eq!(lines.len(), 3);

        let plan_reply: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(plan_reply["result"]["isError"], false);
        assert_eq!(
            plan_reply["result"]["structuredContent"]["upserted_intents"],
            1
        );

        let lens_reply: Value = serde_json::from_str(lines[2]).unwrap();
        assert_eq!(lens_reply["result"]["isError"], false);
        let persisted =
            load_project_graph_bin(&ws.join(".symbiote").join("project_graph.bin")).unwrap();
        assert_eq!(persisted.intents.len(), 1);
        assert_eq!(persisted.verifications.len(), 1);
        assert!(ws.join(".symbiote").join("active_lens.md").is_file());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn hooks_enforce_protojson_contracts_and_block_circular_thrashing() {
        let ws = temp_ws("hooks");
        let mut graph = IntentExecutionGraph::with_arena(
            "repo_hook_test",
            ArenaScope::Repository,
            Some(DomainId::Implementation),
            15.0,
        );
        mod_exocortex::commit_graph_delta(
            &mut graph,
            "test",
            0,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: "i_core".into(),
                    label: "Stabilize parser".into(),
                    domain_slot: DomainId::Implementation,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    deadline_window_active: true,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "art_parser".into(),
                    label: "src/parser.rs".into(),
                    linked_intent_ids: vec!["i_core".into()],
                    accumulated_churn: 0.0,
                    mean_convergence_eta: 0.85,
                    ..Default::default()
                }],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_parser".into(),
                    label: "cargo test parser".into(),
                    linked_artifact_id: "art_parser".into(),
                    status: VerificationStatus::Untested,
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
        save_project_graph_bin(&graph, &ws.join(".symbiote").join("project_graph.bin")).unwrap();

        let ws_str = ws.display().to_string();

        // SessionStart returns systemMessage
        let start_res = handle_hook_event(
            HookEvent::SessionStart,
            None,
            &json!({ "cwd": ws_str }).to_string(),
        )
        .unwrap();
        assert!(start_res["systemMessage"]
            .as_str()
            .unwrap()
            .contains("[Symbiote]"));

        // PreInvocation debounces when invocationNum > 0 and no bottleneck
        let inv0 = handle_hook_event(
            HookEvent::PreInvocation,
            Some(&ws),
            &json!({ "invocationNum": 0 }).to_string(),
        )
        .unwrap();
        assert!(inv0.get("systemMessage").is_some());

        let inv1 = handle_hook_event(
            HookEvent::PreInvocation,
            Some(&ws),
            &json!({ "invocationNum": 1 }).to_string(),
        )
        .unwrap();
        assert_eq!(inv1, json!({}));

        // PreToolUse initially allows mutation on clean parser.rs
        let pre_allow = handle_hook_event(
            HookEvent::PreToolUse,
            Some(&ws),
            &json!({
                "tool_name": "edit_file",
                "tool_input": { "path": "src/parser.rs" }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(pre_allow["decision"], "allow");

        // PostToolUse edits src/parser.rs repeatedly without running verification -> accumulates churn
        for _ in 0..3 {
            let post = handle_hook_event(
                HookEvent::PostToolUse,
                Some(&ws),
                &json!({
                    "tool_name": "edit_file",
                    "tool_input": { "path": "src/parser.rs" }
                })
                .to_string(),
            )
            .unwrap();
            assert_eq!(post, json!({}));
        }

        // Now Symbiote blocks further blind edits to src/parser.rs until verification runs
        let pre_deny = handle_hook_event(
            HookEvent::PreToolUse,
            Some(&ws),
            &json!({
                "tool_name": "edit_file",
                "tool_input": { "path": "src/parser.rs" }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(pre_deny["decision"], "deny");
        assert!(pre_deny["systemMessage"]
            .as_str()
            .unwrap()
            .contains("cargo test parser"));

        // Running test command is allowed as verification escape hatch
        let pre_verify = handle_hook_event(
            HookEvent::PreToolUse,
            Some(&ws),
            &json!({
                "tool_name": "run_command",
                "tool_input": { "CommandLine": "cargo test parser" }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(pre_verify["decision"], "allow");

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn cli_recover_locks_restores_readonly_files_after_crash() {
        let ws = temp_ws("recover_locks");
        let impl_file = ws.join("src").join("lib.rs");
        fs::create_dir_all(impl_file.parent().unwrap()).unwrap();
        fs::write(&impl_file, "pub fn ok() {}\n").unwrap();

        let mut locks = mod_exocortex::WorkspaceLockManager::new(ws.clone());
        assert!(locks.lock_implementation_file("src/lib.rs").unwrap());
        assert!(mod_exocortex::is_file_readonly(&impl_file).unwrap());

        let out = run_recover_locks(Some(&ws)).unwrap();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["status"], "recovered");
        assert_eq!(parsed["unlocked_files"].as_array().unwrap().len(), 1);
        assert!(!mod_exocortex::is_file_readonly(&impl_file).unwrap());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn cli_seed_replays_timeline_idempotently_and_preserves_trust_ceiling() {
        let ws = temp_ws("seed_timeline");
        run_init(
            Some(&ws),
            ArenaScope::Project,
            None,
            Some("symbiote-project"),
            40.0,
        )
        .unwrap();

        let seed_path = ws.join("seed_timeline.json");
        let seed_json = json!({
            "schema_version": "0.1.0",
            "default_trust_weight": 0.50,
            "chats": [
                {
                    "title": "Architecting a Symbiote Ingestion Module",
                    "scope_hint": "mod_sensory_ingest",
                    "first_timestamp": "2026-11-13T13:41:10Z",
                    "turn_count": 2
                }
            ],
            "events": [
                {
                    "event_id": "01_t02",
                    "timestamp": "2026-11-14T10:00:00Z",
                    "source_chat": "Architecting a Symbiote Ingestion Module",
                    "scope_hint": "mod_sensory_ingest",
                    "trust_weight": 0.50
                },
                {
                    "event_id": "01_t01",
                    "timestamp": "2026-11-13T13:41:10Z",
                    "source_chat": "Architecting a Symbiote Ingestion Module",
                    "scope_hint": "mod_sensory_ingest",
                    "trust_weight": 0.50
                }
            ]
        });
        fs::write(
            &seed_path,
            serde_json::to_string_pretty(&seed_json).unwrap(),
        )
        .unwrap();

        let parsed = parse_args(&[
            "seed".to_string(),
            "--workspace".to_string(),
            ws.display().to_string(),
            "--source".to_string(),
            seed_path.display().to_string(),
        ])
        .unwrap();
        assert!(matches!(parsed, Command::Seed { .. }));

        let first: Value = serde_json::from_str(&run_seed(Some(&ws), &seed_path).unwrap()).unwrap();
        assert_eq!(first["status"], "seeded");
        assert_eq!(first["scopes_upserted"], 1);
        assert_eq!(first["intents_upserted"], 1);
        assert_eq!(first["events_replayed"], 2);
        assert_eq!(first["events_retained"], 2);

        let graph =
            load_project_graph_bin(&ws.join(".symbiote").join("project_graph.bin")).unwrap();
        assert_eq!(graph.arena_scope, ArenaScope::Project);
        assert_eq!(graph.scopes.len(), 1);
        assert_eq!(graph.intents.len(), 1);
        assert!(matches!(
            graph.intents[0].lifecycle_state,
            IntentLifecycleState::Candidate {
                mention_count: 2,
                ..
            }
        ));
        assert_eq!(graph.trajectory_history.len(), 2);
        assert_eq!(graph.trajectory_history[0].session_id, "seed:01_t01");
        assert_eq!(graph.trajectory_history[1].session_id, "seed:01_t02");
        assert_eq!(graph.trajectory_history[0].leaf_churn, 0.0);
        assert_eq!(graph.trajectory_history[0].boundary_churn, 0.0);
        assert!((graph.trajectory_history[0].session_eta - 0.50).abs() < 1e-5);

        // Re-running is idempotent: no duplicate scopes, intents, or deltas.
        let second: Value =
            serde_json::from_str(&run_seed(Some(&ws), &seed_path).unwrap()).unwrap();
        assert_eq!(second["scopes_upserted"], 0);
        assert_eq!(second["intents_upserted"], 0);
        assert_eq!(second["events_replayed"], 0);
        assert_eq!(second["events_retained"], 2);

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn worktree_resolves_shared_symbiote_dir_and_parent_repo_arena_id() {
        let root = temp_ws("worktree_shared");
        let main_repo = root.join("my_repo");
        let git_wt_admin = main_repo.join(".git").join("worktrees").join("feat_branch");
        let wt_dir = root.join("my_repo.worktrees").join("feat_branch");
        fs::create_dir_all(&git_wt_admin).unwrap();
        fs::create_dir_all(&wt_dir).unwrap();
        fs::write(
            wt_dir.join(".git"),
            format!("gitdir: {}\n", git_wt_admin.display()),
        )
        .unwrap();

        let resolved = resolve_symbiote_root(&wt_dir);
        assert_eq!(resolved, main_repo);
        assert_eq!(default_arena_id(&wt_dir), "my_repo");

        let (graph_path, lens_path) = graph_paths(&wt_dir);
        assert_eq!(
            graph_path,
            main_repo.join(".symbiote").join("project_graph.bin")
        );
        assert_eq!(
            lens_path,
            main_repo.join(".symbiote").join("active_lens.md")
        );

        let out = run_init(
            Some(&wt_dir),
            ArenaScope::Session,
            Some("my_repo"),
            Some("sess_wt"),
            20.0,
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            PathBuf::from(parsed["graph_path"].as_str().unwrap()),
            main_repo
                .join(".symbiote")
                .join("sessions")
                .join("sess_wt.bin")
        );

        let _ = fs::remove_dir_all(&root);
    }
}
