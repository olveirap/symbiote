//! 3-tier, keyboard-first Terminal TUI for `symbioted` (`symbiote-work`).
//!
//! Renders over `ratatui` with event-driven / throttled redraws (4 Hz cap),
//! a `0-motion` quiet toggle (`[m]`), a Live Session view, a Multi-Session
//! Theory Coalescing tab (`[t]`), an End-of-Session Receipt modal (`[c]`),
//! and a `[p]` keybind to launch external `githubnext/projections` diffs.

use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use mod_exocortex::{
    ClearanceGate, CoalescingAction, ConflictResolution, ControlPlaneSnapshot,
    GateResolutionAction, IpcClient, IpcHandler, IpcRequest, IpcResponse, LeaseStatusView,
    SessionCloseReceipt,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};
use ratatui::{Frame, Terminal};

/// Redraw throttle cap (250ms = 4 Hz max).
pub const REDRAW_INTERVAL: Duration = Duration::from_millis(250);

/// Active top-level view in the TUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ActiveTab {
    #[default]
    LiveSession,
    TheoryCoalescing,
}

/// Active modal overlay in the TUI.
#[derive(Clone, Debug, PartialEq)]
pub enum ModalState {
    None,
    OverrideRationale(String),
    EditThesis { thesis_id: String, draft: String },
    SessionReceipt(SessionCloseReceipt),
}

/// Client transport backing the TUI (attached IPC daemon or standalone in-process fallback).
pub enum TuiTransport {
    Ipc(IpcClient),
    Local(IpcHandler),
}

impl TuiTransport {
    pub fn send(&mut self, request: &IpcRequest) -> Result<IpcResponse, String> {
        match self {
            Self::Ipc(client) => client.send(request).map_err(|e| format!("{e:?}")),
            Self::Local(handler) => Ok(handler.handle_request(request.clone())),
        }
    }
}

/// Injectable launcher for opening `projections` comparison HTML/viewer artifacts.
pub type ProjectionLauncher = fn(&str) -> Result<(), String>;

/// Default cross-platform browser opener for `[p]` projection diffs.
pub fn open_projection_in_browser(path: &str) -> Result<(), String> {
    #[cfg(windows)]
    let status = Command::new("cmd").args(["/C", "start", "", path]).status();
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg(path).status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = Command::new("xdg-open").arg(path).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("Viewer exited with status {s}")),
        Err(e) => Err(format!("Failed to launch viewer: {e}")),
    }
}

/// Stateful controller for the 3-tier `symbiote-work` TUI.
pub struct TuiApp {
    pub snapshot: ControlPlaneSnapshot,
    pub active_tab: ActiveTab,
    pub modal: ModalState,
    pub quiet_mode: bool,
    pub selected_index: usize,
    pub status_notice: Option<String>,
    pub should_quit: bool,
    pub dirty: bool,
}

impl TuiApp {
    pub fn new(snapshot: ControlPlaneSnapshot, quiet_mode: bool) -> Self {
        Self {
            snapshot,
            active_tab: ActiveTab::LiveSession,
            modal: ModalState::None,
            quiet_mode,
            selected_index: 0,
            status_notice: None,
            should_quit: false,
            dirty: true,
        }
    }

    pub fn is_gate_tripped(&self) -> bool {
        matches!(
            self.snapshot.directive.clearance_gate,
            ClearanceGate::RequireVerification { .. }
                | ClearanceGate::RequireTheoryReconciliation { .. }
                | ClearanceGate::ReadOnlyHalt
                | ClearanceGate::EmergencyHalt { .. }
        )
    }

    pub fn handle_key(
        &mut self,
        code: KeyCode,
        transport: &mut TuiTransport,
        launcher: ProjectionLauncher,
    ) {
        self.dirty = true;

        // Handle active modal input first
        match self.modal.clone() {
            ModalState::SessionReceipt(_) => {
                if matches!(code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                    self.modal = ModalState::None;
                }
            }
            ModalState::OverrideRationale(mut buf) => match code {
                KeyCode::Esc => self.modal = ModalState::None,
                KeyCode::Backspace => {
                    buf.pop();
                    self.modal = ModalState::OverrideRationale(buf);
                }
                KeyCode::Char(c) => {
                    buf.push(c);
                    self.modal = ModalState::OverrideRationale(buf);
                }
                KeyCode::Enter => {
                    self.apply_response(transport.send(&IpcRequest::ResolveGate {
                        action: GateResolutionAction::OverrideWithRationale { rationale: buf },
                    }));
                    self.modal = ModalState::None;
                }
                _ => {}
            },
            ModalState::EditThesis {
                thesis_id,
                mut draft,
            } => match code {
                KeyCode::Esc => self.modal = ModalState::None,
                KeyCode::Backspace => {
                    draft.pop();
                    self.modal = ModalState::EditThesis { thesis_id, draft };
                }
                KeyCode::Char(c) => {
                    draft.push(c);
                    self.modal = ModalState::EditThesis { thesis_id, draft };
                }
                KeyCode::Enter => {
                    self.apply_response(transport.send(&IpcRequest::AdjudicateCoalescing {
                        action: CoalescingAction::AcceptDraft {
                            thesis_id,
                            edited_statement: Some(draft),
                        },
                    }));
                    self.modal = ModalState::None;
                }
                _ => {}
            },
            ModalState::None => self.handle_main_key(code, transport, launcher),
        }
    }

    fn handle_main_key(
        &mut self,
        code: KeyCode,
        transport: &mut TuiTransport,
        launcher: ProjectionLauncher,
    ) {
        match code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('m') => {
                self.quiet_mode = !self.quiet_mode;
                self.status_notice = Some(if self.quiet_mode {
                    "Quiet 0-motion mode enabled.".to_string()
                } else {
                    "Standard mode enabled.".to_string()
                });
            }
            KeyCode::Char('t') => {
                self.active_tab = match self.active_tab {
                    ActiveTab::LiveSession => ActiveTab::TheoryCoalescing,
                    ActiveTab::TheoryCoalescing => ActiveTab::LiveSession,
                };
                self.selected_index = 0;
            }
            KeyCode::Up => {
                self.selected_index = self.selected_index.saturating_sub(1);
            }
            KeyCode::Down => {
                self.selected_index = self.selected_index.saturating_add(1);
            }
            KeyCode::Char('p') => {
                if let Some(path) = self
                    .snapshot
                    .projections_summary
                    .as_ref()
                    .and_then(|p| p.viewer_artifact_path.clone())
                {
                    match launcher(&path) {
                        Ok(()) => self.status_notice = Some(format!("Opened projections: {path}")),
                        Err(e) => self.status_notice = Some(e),
                    }
                } else if let Some(ripple) = self.snapshot.ripple_queue.get(self.selected_index) {
                    let scope_id = ripple.downstream_scope_id.clone();
                    self.apply_response(transport.send(&IpcRequest::AdjudicateCoalescing {
                        action: CoalescingAction::AcknowledgeRipple {
                            scope_id,
                            mark_pending_review: true,
                        },
                    }));
                } else {
                    self.status_notice = Some(
                        "No projections artifact found (offline fallback active).".to_string(),
                    );
                }
            }
            KeyCode::Char('c') => match transport.send(&IpcRequest::CloseSessionReceipt) {
                Ok(IpcResponse::Receipt(receipt)) => {
                    self.modal = ModalState::SessionReceipt(receipt);
                }
                Ok(IpcResponse::Error { message, .. }) => self.status_notice = Some(message),
                Err(e) => self.status_notice = Some(e),
                _ => {}
            },
            KeyCode::Char('v') => {
                self.apply_response(transport.send(&IpcRequest::TriggerVerify {
                    verification_id: None,
                }));
            }
            KeyCode::Char('o') => {
                self.modal = ModalState::OverrideRationale(String::new());
            }
            KeyCode::Char('r') => {
                self.active_tab = ActiveTab::TheoryCoalescing;
            }
            KeyCode::Char('a') => {
                if let Some(draft) = self.first_provisional_thesis() {
                    let thesis_id = draft.thesis_id.clone();
                    self.apply_response(transport.send(&IpcRequest::AdjudicateCoalescing {
                        action: CoalescingAction::AcceptDraft {
                            thesis_id,
                            edited_statement: None,
                        },
                    }));
                }
            }
            KeyCode::Char('e') if self.active_tab == ActiveTab::TheoryCoalescing => {
                if let Some(draft) = self.first_provisional_thesis() {
                    self.modal = ModalState::EditThesis {
                        thesis_id: draft.thesis_id.clone(),
                        draft: draft.statement.clone(),
                    };
                }
            }
            KeyCode::Char('d') if self.active_tab == ActiveTab::TheoryCoalescing => {
                if let Some(draft) = self.first_provisional_thesis() {
                    let thesis_id = draft.thesis_id.clone();
                    self.apply_response(transport.send(&IpcRequest::AdjudicateCoalescing {
                        action: CoalescingAction::DiscardDraft { thesis_id },
                    }));
                }
            }
            KeyCode::Char('1') if self.active_tab == ActiveTab::TheoryCoalescing => {
                if let Some(c) = self.snapshot.oscillating_conflicts.first() {
                    let artifact_id = c.artifact_id.clone();
                    self.apply_response(transport.send(&IpcRequest::AdjudicateCoalescing {
                        action: CoalescingAction::ResolveConflict {
                            artifact_id,
                            resolution: ConflictResolution::UnifyContract {
                                unified_statement: "Unified contract via TUI".to_string(),
                            },
                        },
                    }));
                }
            }
            KeyCode::Char('2') if self.active_tab == ActiveTab::TheoryCoalescing => {
                if let Some(c) = self.snapshot.oscillating_conflicts.first() {
                    let artifact_id = c.artifact_id.clone();
                    self.apply_response(transport.send(&IpcRequest::AdjudicateCoalescing {
                        action: CoalescingAction::ResolveConflict {
                            artifact_id,
                            resolution: ConflictResolution::SplitScopeLease,
                        },
                    }));
                }
            }
            KeyCode::Char('x') if self.active_tab == ActiveTab::TheoryCoalescing => {
                if let Some(c) = self.snapshot.oscillating_conflicts.first() {
                    let artifact_id = c.artifact_id.clone();
                    self.apply_response(transport.send(&IpcRequest::AdjudicateCoalescing {
                        action: CoalescingAction::ResolveConflict {
                            artifact_id,
                            resolution: ConflictResolution::HoldGate,
                        },
                    }));
                }
            }
            KeyCode::Char('k') if self.active_tab == ActiveTab::TheoryCoalescing => {
                if let Some(r) = self.snapshot.ripple_queue.first() {
                    let scope_id = r.downstream_scope_id.clone();
                    self.apply_response(transport.send(&IpcRequest::AdjudicateCoalescing {
                        action: CoalescingAction::AcknowledgeRipple {
                            scope_id,
                            mark_pending_review: false,
                        },
                    }));
                }
            }
            _ => {}
        }
    }

    fn first_provisional_thesis(&self) -> Option<&mod_exocortex::ThesisLedgerEntry> {
        self.snapshot.theses.iter().find(|t| t.is_provisional)
    }

    fn apply_response(&mut self, result: Result<IpcResponse, String>) {
        match result {
            Ok(IpcResponse::Snapshot(snap)) => self.snapshot = snap,
            Ok(IpcResponse::Ack { message, snapshot }) => {
                self.status_notice = Some(message);
                self.snapshot = snapshot;
            }
            Ok(IpcResponse::Error { message, .. }) => self.status_notice = Some(message),
            Ok(IpcResponse::Receipt(r)) => self.modal = ModalState::SessionReceipt(r),
            Err(e) => self.status_notice = Some(e),
        }
    }
}

/// Pure render function for both live terminal and `ratatui::backend::TestBackend`.
pub fn render_app(frame: &mut Frame<'_>, app: &TuiApp) {
    let area = frame.area();
    let gate_tripped = app.is_gate_tripped();
    let footer_height = if gate_tripped { 5 } else { 3 };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(6),
            Constraint::Length(footer_height),
        ])
        .split(area);

    let accent = if app.quiet_mode {
        Color::Reset
    } else if gate_tripped {
        Color::Yellow
    } else {
        Color::Cyan
    };

    // Tier 1: Header strip
    let lock_label = match app.snapshot.lease_status {
        LeaseStatusView::Leased { locked_count } => format!("LEASED({locked_count})"),
        LeaseStatusView::Unlocked => "UNLOCKED".to_string(),
        LeaseStatusView::CheckedOut { seq } => format!("CHECKED_OUT({seq})"),
    };
    let quiet_tag = if app.quiet_mode { " [QUIET]" } else { "" };
    let sig_name = format!("{:?}", app.snapshot.churn_signature)
        .split('{')
        .next()
        .unwrap_or("Unknown")
        .trim()
        .to_string();
    let line1 = format!(
        "symbiote-workd -- repo: {} -- η:{:.2} [{}] -- lock:{}{}",
        app.snapshot.repo_name, app.snapshot.rolling_eta, sig_name, lock_label, quiet_tag
    );
    let intent_str = app
        .snapshot
        .active_intent_label
        .as_deref()
        .unwrap_or("none");
    let thesis_str = app
        .snapshot
        .active_thesis_label
        .as_deref()
        .unwrap_or("none");
    let theta_val = app.snapshot.active_thesis_theta.unwrap_or(0.0);
    let line2 =
        format!("Active: Intent \"{intent_str}\" -> Thesis \"{thesis_str}\" (Θ {theta_val:.2})");
    let header = Paragraph::new(vec![Line::from(line1), Line::from(line2)]).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(accent)),
    );
    frame.render_widget(header, chunks[0]);

    // Tier 2: Body (Live Session split OR Theory Coalescing tab)
    match app.active_tab {
        ActiveTab::LiveSession => render_live_panes(frame, chunks[1], app),
        ActiveTab::TheoryCoalescing => render_theory_tab(frame, chunks[1], app),
    }

    // Tier 3: Footer rail (quiet during normal work, expanded on gate trips)
    let proj_line = app
        .snapshot
        .projections_summary
        .as_ref()
        .map(|p| p.compact_line.clone())
        .unwrap_or_else(|| "proj: none (offline fallback)".to_string());

    let mut footer_lines = vec![Line::from(proj_line)];
    if gate_tripped {
        let gate_text = format!(
            "GATE / ADJUDICATION: [{:?}]",
            app.snapshot.directive.clearance_gate
        );
        footer_lines.push(Line::from(Span::styled(
            gate_text,
            Style::default()
                .fg(if app.quiet_mode {
                    Color::Reset
                } else {
                    Color::Yellow
                })
                .add_modifier(Modifier::BOLD),
        )));
        footer_lines.push(Line::from(
            "Keys: [r] reconcile  [a] accept draft  [v] run verify  [o] override  [t] theory  [p] proj",
        ));
    } else if let Some(ref notice) = app.status_notice {
        footer_lines.push(Line::from(notice.as_str()));
    } else {
        footer_lines.push(Line::from(
            "Keys: [t] theory  [p] proj  [m] quiet  [c] receipt  [q] quit",
        ));
    }

    let footer = Paragraph::new(footer_lines)
        .wrap(Wrap { trim: true })
        .block(Block::default().borders(Borders::ALL));
    frame.render_widget(footer, chunks[2]);

    // Active modal overlay
    match &app.modal {
        ModalState::None => {}
        ModalState::OverrideRationale(buf) => {
            let popup = centered_rect(60, 30, area);
            frame.render_widget(Clear, popup);
            let p = Paragraph::new(format!(
                "Rationale (Enter to submit, Esc to cancel):\n> {buf}"
            ))
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .title("Override Gate")
                    .borders(Borders::ALL),
            );
            frame.render_widget(p, popup);
        }
        ModalState::EditThesis { thesis_id, draft } => {
            let popup = centered_rect(70, 35, area);
            frame.render_widget(Clear, popup);
            let p = Paragraph::new(format!(
                "Editing {thesis_id} (Enter to accept, Esc to cancel):\n> {draft}"
            ))
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .title("Edit Invariant")
                    .borders(Borders::ALL),
            );
            frame.render_widget(p, popup);
        }
        ModalState::SessionReceipt(receipt) => {
            let popup = centered_rect(70, 50, area);
            frame.render_widget(Clear, popup);
            let uri = receipt.continuity_uri.as_deref().unwrap_or("none");
            let proj = receipt
                .projections_summary
                .as_ref()
                .map(|p| p.compact_line.as_str())
                .unwrap_or("none");
            let body = format!(
                "Net Δη: {:+.2}\nUnverified churn remaining: {:.1}\nNewly coalesced theses: {}\nProjections: {proj}\nContinuity URI: {uri}\n\nPress Esc or Enter to close.",
                receipt.net_delta_eta,
                receipt.unverified_churn_remaining,
                receipt.newly_coalesced_theses.len()
            );
            let p = Paragraph::new(body).wrap(Wrap { trim: true }).block(
                Block::default()
                    .title("End-of-Session Receipt")
                    .borders(Borders::ALL),
            );
            frame.render_widget(p, popup);
        }
    }
}

fn render_live_panes(frame: &mut Frame<'_>, area: ratatui::layout::Rect, app: &TuiApp) {
    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    let telemetry_items: Vec<ListItem<'_>> = if app.snapshot.telemetry_stream.is_empty() {
        vec![ListItem::new("  (no passive telemetry recorded yet)")]
    } else {
        app.snapshot
            .telemetry_stream
            .iter()
            .map(|e| {
                let marker = if e.is_bottleneck { "!" } else { " " };
                ListItem::new(format!(
                    "{marker} {:4}  {}  τ={:.2}",
                    e.kind, e.summary, e.trust_tau
                ))
            })
            .collect()
    };
    let left = List::new(telemetry_items).block(
        Block::default()
            .title("SESSION TELEMETRY (Passive + Receipts)")
            .borders(Borders::ALL),
    );
    frame.render_widget(left, panes[0]);

    let mut ledger_items: Vec<ListItem<'_>> = app
        .snapshot
        .theses
        .iter()
        .map(|t| {
            let icon = if t.is_drifted {
                "[!]"
            } else if t.is_provisional {
                "[~]"
            } else {
                "[✓]"
            };
            let suffix = if t.is_provisional {
                format!(" ({} sess)", t.supporting_sessions)
            } else if t.is_drifted {
                " DRIFT".to_string()
            } else {
                format!(" τ={:.2} Θ{:.2}", t.trust_tau, t.crystallization_theta)
            };
            ListItem::new(format!(" {icon} {} {suffix}", t.statement))
        })
        .collect();

    for r in &app.snapshot.ripple_queue {
        let state = if r.acknowledged {
            "ACK"
        } else if r.pending_review {
            "REVIEW"
        } else {
            "RIPPLE"
        };
        ledger_items.push(ListItem::new(format!(" [↑] {state}: {}", r.summary)));
    }

    if ledger_items.is_empty() {
        ledger_items.push(ListItem::new("  (no theses or seams anchored yet)"));
    }

    let right = List::new(ledger_items).block(
        Block::default()
            .title("THEORY & SEAM LEDGER")
            .borders(Borders::ALL),
    );
    frame.render_widget(right, panes[1]);
}

fn render_theory_tab(frame: &mut Frame<'_>, area: ratatui::layout::Rect, app: &TuiApp) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(40),
            Constraint::Percentage(35),
            Constraint::Percentage(25),
        ])
        .split(area);

    // 1. Candidate coalescing cards
    let drafts: Vec<ListItem<'_>> = app
        .snapshot
        .theses
        .iter()
        .filter(|t| t.is_provisional)
        .map(|t| {
            ListItem::new(format!(
                " [~] {} ({} sess, {} receipts) :: [a] accept [e] edit [d] discard",
                t.statement,
                t.supporting_sessions,
                t.receipt_hashes.len()
            ))
        })
        .collect();
    let draft_list = if drafts.is_empty() {
        List::new(vec![ListItem::new("  (no provisional candidates)")])
    } else {
        List::new(drafts)
    }
    .block(
        Block::default()
            .title("1. CANDIDATE COALESCING CARDS (>=2 sessions)")
            .borders(Borders::ALL),
    );
    frame.render_widget(draft_list, rows[0]);

    // 2. Side-by-side OscillatingConflict diff
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[1]);
    if let Some(conflict) = app.snapshot.oscillating_conflicts.first() {
        let left = Paragraph::new(format!(
            "Artifact: {}\nSession: {}\nIntent: {}\nChurn: {:.1}",
            conflict.artifact_id,
            conflict.left_session_id,
            conflict.left_intent_id,
            conflict.left_churn
        ))
        .block(
            Block::default()
                .title("2A. CONFLICT LEFT ([1] unify [2] split [x] hold)")
                .borders(Borders::ALL),
        );
        let right = Paragraph::new(format!(
            "Artifact: {}\nSession: {}\nIntent: {}\nChurn: {:.1}",
            conflict.artifact_id,
            conflict.right_session_id,
            conflict.right_intent_id,
            conflict.right_churn
        ))
        .block(
            Block::default()
                .title("2B. CONFLICT RIGHT")
                .borders(Borders::ALL),
        );
        frame.render_widget(left, cols[0]);
        frame.render_widget(right, cols[1]);
    } else {
        let empty = Paragraph::new("  (no oscillating conflicts)").block(
            Block::default()
                .title("2. OSCILLATING CONFLICT DIFF")
                .borders(Borders::ALL),
        );
        frame.render_widget(empty, rows[1]);
    }

    // 3. Ripple queue
    let ripples: Vec<ListItem<'_>> = app
        .snapshot
        .ripple_queue
        .iter()
        .map(|r| {
            let status = if r.acknowledged {
                "ACK"
            } else if r.pending_review {
                "PENDING"
            } else {
                "NEW"
            };
            ListItem::new(format!(
                " [↑] [{status}] {} :: [p] pending [k] ack",
                r.summary
            ))
        })
        .collect();
    let ripple_list = if ripples.is_empty() {
        List::new(vec![ListItem::new("  (no downstream ripples)")])
    } else {
        List::new(ripples)
    }
    .block(
        Block::default()
            .title("3. RIPPLE QUEUE (BoundaryShockwave)")
            .borders(Borders::ALL),
    );
    frame.render_widget(ripple_list, rows[2]);
}

fn centered_rect(
    percent_x: u16,
    percent_y: u16,
    area: ratatui::layout::Rect,
) -> ratatui::layout::Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

/// Runs the interactive terminal event loop, connecting to `endpoint` when available
/// or falling back to an in-process [`IpcHandler`] for standalone use.
pub fn run_tui(
    workspace_root: PathBuf,
    endpoint: Option<String>,
    quiet_mode: bool,
    once: bool,
) -> Result<(), String> {
    let ep = endpoint.unwrap_or_else(|| mod_exocortex::default_ipc_endpoint(&workspace_root));
    let client = IpcClient::new(ep);
    let (mut transport, initial_snapshot) = match client.send(&IpcRequest::GetSnapshot) {
        Ok(IpcResponse::Snapshot(snap)) => (TuiTransport::Ipc(client), snap),
        _ => {
            let mut local = IpcHandler::new(workspace_root);
            let snap = match local.handle_request(IpcRequest::GetSnapshot) {
                IpcResponse::Snapshot(s) => s,
                other => return Err(format!("Unexpected snapshot response: {other:?}")),
            };
            (TuiTransport::Local(local), snap)
        }
    };

    let mut app = TuiApp::new(initial_snapshot, quiet_mode);
    if once {
        return Ok(());
    }

    enable_raw_mode().map_err(|e| e.to_string())?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen).map_err(|e| e.to_string())?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).map_err(|e| e.to_string())?;

    let mut last_draw = Instant::now() - REDRAW_INTERVAL;
    let res = (|| -> Result<(), String> {
        while !app.should_quit {
            if app.dirty && last_draw.elapsed() >= REDRAW_INTERVAL {
                terminal
                    .draw(|f| render_app(f, &app))
                    .map_err(|e| e.to_string())?;
                app.dirty = false;
                last_draw = Instant::now();
            }
            if event::poll(Duration::from_millis(50)).map_err(|e| e.to_string())? {
                if let Event::Key(key) = event::read().map_err(|e| e.to_string())? {
                    if key.kind == KeyEventKind::Press {
                        app.handle_key(key.code, &mut transport, open_projection_in_browser);
                    }
                }
            }
        }
        Ok(())
    })();

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_exocortex::ProjectionsSummaryView;
    use ratatui::backend::TestBackend;
    use symbiote_core::{ArenaScope, ChurnSignature};

    fn buffer_text(backend: &TestBackend) -> String {
        let mut out = String::new();
        let buf = backend.buffer();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn make_sample_app(quiet: bool) -> (TuiApp, TuiTransport) {
        let ws = std::env::temp_dir().join(format!(
            "symbiote_tui_test_{}",
            symbiote_core::uuid::Uuid::new_v4()
        ));
        let mut handler = IpcHandler::new(ws);
        let mut snap = match handler.handle_request(IpcRequest::GetSnapshot) {
            IpcResponse::Snapshot(s) => s,
            other => panic!("unexpected {other:?}"),
        };
        snap.repo_name = "auth-svc".to_string();
        snap.arena_scope = ArenaScope::Repository;
        snap.rolling_eta = 0.81;
        snap.churn_signature = ChurnSignature::LeafRefinement;
        snap.projections_summary = Some(ProjectionsSummaryView {
            compact_line: "proj: api -2 breaking, +1 schema".to_string(),
            breaking_count: 2,
            advisory_count: 1,
            viewer_artifact_path: None,
        });
        (TuiApp::new(snap, quiet), TuiTransport::Local(handler))
    }

    #[test]
    fn renders_live_session_quiet_mode_theory_tab_and_missing_proj_fallback() {
        let (mut app, mut transport) = make_sample_app(true);
        let backend = TestBackend::new(100, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal.draw(|f| render_app(f, &app)).unwrap();
        let txt = buffer_text(terminal.backend());
        assert!(txt.contains("auth-svc"));
        assert!(txt.contains("[QUIET]"));
        assert!(txt.contains("proj: api -2 breaking, +1 schema"));

        // Press [p] with no viewer artifact -> graceful offline fallback notice
        app.handle_key(KeyCode::Char('p'), &mut transport, |_| Ok(()));
        assert!(app
            .status_notice
            .as_deref()
            .unwrap_or("")
            .contains("offline fallback"));

        // Switch to [t] Theory Coalescing tab
        app.handle_key(KeyCode::Char('t'), &mut transport, |_| Ok(()));
        assert_eq!(app.active_tab, ActiveTab::TheoryCoalescing);
        terminal.draw(|f| render_app(f, &app)).unwrap();
        let tab_txt = buffer_text(terminal.backend());
        assert!(tab_txt.contains("CANDIDATE COALESCING CARDS"));
        assert!(tab_txt.contains("RIPPLE QUEUE"));
    }
}
