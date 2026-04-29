use crate::commands::agent_backend::{
    self, build_mcp_server_map, claude_extract_usage, get_backend, ParsedEvent, SessionContext,
};
use crate::commands::helpers::{detect_default_branch, get_shell_env, inject_shell_env, strip_ansi};
use crate::state::{AgentHandle, AppState, WorkspaceStatus};
use std::io::BufRead;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};

// ── Available models ─────────────────────────────────────────────────

#[derive(Clone, serde::Serialize)]
pub struct ModelOption {
    pub value: String,
    pub label: String,
}

#[tauri::command]
pub fn list_models(
    _repo_id: Option<String>,
    _state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Vec<ModelOption>, String> {
    Ok(get_backend().list_models())
}

#[derive(Clone, serde::Serialize)]
pub struct ProviderInfo {
    pub provider: String,
    pub supports_thinking: bool,
    pub supports_plan_mode: bool,
    pub models: Vec<ModelOption>,
}

#[tauri::command]
pub fn get_provider_info(
    _repo_id: String,
    _state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<ProviderInfo, String> {
    let backend = get_backend();
    Ok(ProviderInfo {
        provider: "claude".to_string(),
        supports_thinking: backend.supports_thinking(),
        supports_plan_mode: backend.supports_plan_mode(),
        models: backend.list_models(),
    })
}

#[tauri::command]
pub fn get_workspace_provider_info(
    _workspace_id: String,
    _state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<ProviderInfo, String> {
    let backend = get_backend();
    Ok(ProviderInfo {
        provider: "claude".to_string(),
        supports_thinking: backend.supports_thinking(),
        supports_plan_mode: backend.supports_plan_mode(),
        models: backend.list_models(),
    })
}

#[tauri::command]
pub fn switch_workspace_provider(
    _workspace_id: String,
    _provider: String,
    _state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    // Claude-only now — no-op
    Ok(())
}

// ── Agent event types (sent to frontend via Channel) ─────────────────

#[derive(Clone, serde::Serialize)]
pub struct ToolUseInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_string: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_string: Option<String>,
}

#[derive(Clone, serde::Serialize)]
#[serde(tag = "type")]
pub enum AgentEvent {
    #[serde(rename = "assistant_message")]
    AssistantMessage {
        text: String,
        tool_uses: Vec<ToolUseInfo>,
        #[serde(skip_serializing_if = "Option::is_none")]
        thinking: Option<String>,
    },
    #[serde(rename = "usage")]
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        /// true = cumulative session total (from result event), replaces previous count
        /// false = single API call (from assistant event), added to running total
        cumulative: bool,
    },
    #[serde(rename = "jj_workspace_path")]
    JjWorkspacePath { path: String },
    #[serde(rename = "done")]
    Done,
    #[serde(rename = "error")]
    #[allow(dead_code)]
    Error { message: String },
}

// ── Agent commands ───────────────────────────────────────────────────

#[tauri::command]
pub fn send_message(
    workspace_id: String,
    prompt: String,
    on_event: Channel<AgentEvent>,
    plan_mode: Option<bool>,
    thinking_mode: Option<bool>,
    model: Option<String>,
    state: State<'_, Arc<Mutex<AppState>>>,
    app: AppHandle,
) -> Result<(), String> {
    let plan_mode = plan_mode.unwrap_or(false);
    let thinking_mode = thinking_mode.unwrap_or(false);

    // Extract all needed data from state in one lock
    let (
        worktree_path,
        ws_branch,
        repo_path,
        user_system_prompt,
        context_dir,
        is_custom_branch,
        user_mcp_servers,
        mcp_api_port,
        data_dir,
        session_id,
        phase,
        task_type,
        prd_url,
        skip_wireframe,
        feature_slug,
    ) = {
        let mut st = state.lock().map_err(|e| e.to_string())?;
        // Self-heal: if a stale handle remains for a process that already
        // exited (reader thread missed the EOF cleanup, app restart race,
        // etc.), reap it instead of refusing the send.
        if let Some(handle) = st.agents.get_mut(&workspace_id) {
            match handle.child.try_wait() {
                Ok(Some(_)) => {
                    st.agents.remove(&workspace_id);
                }
                Ok(None) => {
                    return Err("Agent is already processing a message".into());
                }
                Err(_) => {
                    st.agents.remove(&workspace_id);
                }
            }
        }
        let ws = st
            .workspaces
            .get(&workspace_id)
            .ok_or("Workspace not found")?;
        let repo = st.repos.get(&ws.repo_id).ok_or("Repo not found")?;
        let repo_settings = st.repo_settings.get(&ws.repo_id);
        let user_sp = repo_settings.map(|s| s.system_prompt.clone()).unwrap_or_default();
        let mcp_servers = repo_settings.map(|s| s.mcp_servers.clone()).unwrap_or_default();
        let ctx_dir = st.context_dir(&ws.repo_id);
        let sid = st.session_ids.get(&workspace_id).cloned();
        (
            ws.worktree_path.clone(),
            ws.branch.clone(),
            repo.path.clone(),
            user_sp,
            ctx_dir,
            ws.custom_branch,
            mcp_servers,
            st.mcp_api_port,
            st.data_dir.clone(),
            sid,
            ws.phase.as_str().to_string(),
            ws.task_type.as_str().to_string(),
            ws.prd_url.clone(),
            ws.skip_wireframe,
            ws.feature_slug.clone(),
        )
    };

    let backend = get_backend();

    // Resolve MCP server script path
    let mcp_dir = data_dir.join("mcp");
    let mcp_server_path = {
        let dev_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("src-mcp")
            .join("server.ts");
        if dev_path.exists() {
            Some(dev_path)
        } else {
            let bundled = mcp_dir.join("server.ts");
            if bundled.exists() {
                Some(bundled)
            } else {
                None
            }
        }
    };

    // Build merged MCP server map
    let mcp_servers = build_mcp_server_map(
        mcp_server_path.as_deref(),
        mcp_api_port,
        &workspace_id,
        plan_mode,
        &user_mcp_servers,
    );

    // Build system prompt (only on first message)
    let system_prompt = if session_id.is_none() {
        Some(build_system_prompt(
            &worktree_path,
            &repo_path,
            &ws_branch,
            is_custom_branch,
            &context_dir,
            &prompt,
            &user_system_prompt,
            &phase,
            &task_type,
            prd_url.as_deref(),
            skip_wireframe,
            &feature_slug,
        ))
    } else {
        None
    };

    let is_new_session = session_id.is_none();
    let prompt_for_rename = if is_new_session && !is_custom_branch {
        Some(prompt.clone())
    } else {
        None
    };

    let images_dir = data_dir.join("images");
    let main_repo_canon = std::fs::canonicalize(&repo_path)
        .unwrap_or_else(|_| repo_path.clone());

    // Todo phase: cwd MUST be the main repo so the JJ workflow skill can
    // discover the source repo (.jj/, CLAUDE.md, .claude/, AGENTS.md, .mcp.json,
    // etc.) and create a properly linked workspace. A scratch dir starves the
    // skill of context. The watchdog (`kill_agent_for_alias`) + IPC guard
    // (`update_jj_workspace_path` rejects path == repo) still prevent the
    // agent from aliasing the main repo as the workspace.
    let cwd_for_session = worktree_path.clone();

    let ctx = SessionContext {
        prompt,
        worktree_path: cwd_for_session,
        repo_path,
        session_id,
        plan_mode,
        thinking_mode,
        model,
        system_prompt,
        mcp_servers,
        mcp_dir,
        workspace_id: workspace_id.clone(),
        images_dir,
        git_auth_env: Vec::new(),
        disallowed_tools: agent_backend::DISALLOWED_WORKTREE_TOOLS,
        phase: phase.clone(),
    };

    let (mut cmd, _mcp_cleanup_names) = backend.build_session_command(&ctx)?;
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn {}: {}", backend.binary_name(), e))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("Failed to capture {} stdout", backend.binary_name()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("Failed to capture {} stderr", backend.binary_name()))?;

    // Store child handle
    {
        let mut st = state.lock().map_err(|e| e.to_string())?;
        st.agents
            .insert(workspace_id.clone(), AgentHandle { child });
        if let Some(ws) = st.workspaces.get_mut(&workspace_id) {
            ws.status = WorkspaceStatus::Running;
        }
        st.save_workspaces()?;
    }

    let _ = app.emit(
        "agent-status",
        serde_json::json!({
            "workspace_id": workspace_id,
            "status": "running"
        }),
    );

    // Auto-rename branch on first message (unless manually named)
    if let Some(rename_prompt) = prompt_for_rename {
        let state_arc = state.inner().clone();
        spawn_auto_rename(
            rename_prompt,
            workspace_id.clone(),
            worktree_path.clone(),
            state_arc,
            app.clone(),
        );
    }

    // Read stdout in background thread
    let ws_id = workspace_id.clone();
    let app_clone = app.clone();
    let wt_path_str = worktree_path.to_string_lossy().to_string();
    let main_repo_canon = main_repo_canon.clone();
    std::thread::spawn(move || {
        let reader = std::io::BufReader::new(stdout);
        let mut new_session_id: Option<String> = None;
        let mut any_event_sent = false;

        for line in reader.lines() {
            match line {
                Ok(line) if !line.is_empty() => {
                    if let Some(event) = backend.parse_stream_line(&line, &wt_path_str) {
                        any_event_sent = true;
                        match event {
                            ParsedEvent::SessionId(sid) => {
                                new_session_id = Some(sid);
                            }
                            ParsedEvent::AssistantMessage {
                                text,
                                tool_uses,
                                thinking,
                            } => {
                                let _ = on_event.send(AgentEvent::AssistantMessage {
                                    text,
                                    tool_uses,
                                    thinking,
                                });
                            }
                            ParsedEvent::Usage {
                                input_tokens,
                                output_tokens,
                                cumulative,
                            } => {
                                let _ = on_event.send(AgentEvent::Usage {
                                    input_tokens,
                                    output_tokens,
                                    cumulative,
                                });
                            }
                            ParsedEvent::Done => {
                                let _ = on_event.send(AgentEvent::Done);
                            }
                        }
                    }

                    // Extract usage and session info from raw JSON
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                        let msg_type = v.get("type").and_then(|t| t.as_str());
                        match msg_type {
                            Some("assistant") => {
                                if let Some(usage) =
                                    v.get("message").and_then(|m| m.get("usage"))
                                {
                                    let (input, output) = claude_extract_usage(usage);
                                    if input > 0 || output > 0 {
                                        let _ = on_event.send(AgentEvent::Usage {
                                            input_tokens: input,
                                            output_tokens: output,
                                            cumulative: false,
                                        });
                                    }
                                }
                                // Detect WORKSPACE_PATH from assistant message text
                                if let Some(content) = v.get("message").and_then(|m| m.get("content")).and_then(|c| c.as_array()) {
                                    for block in content {
                                        if let Some(text) = block.get("text").and_then(|t| t.as_str()) {
                                            if let Some(path) = text.lines().find_map(|line| {
                                                line.strip_prefix("WORKSPACE_PATH: ").map(|p| p.trim().to_string())
                                            }) {
                                                if is_main_repo_alias(&path, &main_repo_canon) {
                                                    kill_agent_for_alias(&app_clone, &ws_id, &path);
                                                } else {
                                                    let _ = on_event.send(AgentEvent::JjWorkspacePath { path });
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            Some("result") => {
                                if let Some(sid) =
                                    v.get("session_id").and_then(|s| s.as_str())
                                {
                                    new_session_id = Some(sid.to_string());
                                }
                                if let Some(usage) = v.get("usage") {
                                    let (input, output) = claude_extract_usage(usage);
                                    if input > 0 || output > 0 {
                                        let _ = on_event.send(AgentEvent::Usage {
                                            input_tokens: input,
                                            output_tokens: output,
                                            cumulative: true,
                                        });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }

                    // Detect WORKSPACE_PATH: /path from raw non-JSON lines
                    if let Some(path) = line.strip_prefix("WORKSPACE_PATH: ") {
                        let trimmed = path.trim();
                        if !trimmed.is_empty() {
                            if is_main_repo_alias(trimmed, &main_repo_canon) {
                                kill_agent_for_alias(&app_clone, &ws_id, trimmed);
                            } else {
                                let _ = on_event.send(AgentEvent::JjWorkspacePath {
                                    path: trimmed.to_string(),
                                });
                            }
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::debug!("stdout read error for {}: {}", ws_id, e);
                    break;
                }
            }
        }

        // Read stderr and surface errors
        let stderr_output = {
            let mut buf = String::new();
            let mut stderr_reader = std::io::BufReader::new(stderr);
            let _ = std::io::Read::read_to_string(&mut stderr_reader, &mut buf);
            buf
        };
        let stderr_trimmed = stderr_output.trim();
        if !stderr_trimmed.is_empty() {
            tracing::warn!("claude stderr for {}: {}", ws_id, stderr_trimmed);
        }

        // Stale session detection: claude refuses to resume a missing session
        // with "No conversation found". Drop the cached id so the next user
        // message starts fresh — we surface a friendly error below.
        let stale_session = stderr_trimmed.contains("No conversation found")
            || stderr_trimmed.contains("session not found");
        if stale_session {
            let state: State<'_, Arc<Mutex<AppState>>> = app_clone.state();
            if let Ok(mut st) = state.lock() {
                st.session_ids.remove(&ws_id);
            }
            tracing::warn!(
                "Cleared stale session id for {} (claude reported no conversation). \
                 Next message will start a fresh session.",
                ws_id
            );
        }

        if !any_event_sent {
            let error_msg = if !stderr_trimmed.is_empty() {
                format!("claude error: {}", stderr_trimmed)
            } else {
                "claude exited without producing any output".to_string()
            };
            let _ = on_event.send(AgentEvent::AssistantMessage {
                text: error_msg,
                tool_uses: vec![],
                thinking: None,
            });
            let _ = on_event.send(AgentEvent::Done);
        }

        // Clean up state
        let state: State<'_, Arc<Mutex<AppState>>> = app_clone.state();
        if let Ok(mut st) = state.lock() {
            if let Some(mut handle) = st.agents.remove(&ws_id) {
                let _ = handle.child.wait();
            }
            // Persist the session id captured during this run so the next
            // message can `--resume` and the agent retains conversation memory
            // across separate `claude` process invocations. If a resume ever
            // fails (e.g., session file missing) the spawn path falls back to
            // a fresh session and clears the stale id automatically.
            // If kill_setup_agent (or another forced-fresh path) ran during
            // this session, drop the captured id instead of persisting it —
            // otherwise the next send tries `--resume` on a session that was
            // killed before claude flushed it (claude returns "No conversation
            // found" and we waste a turn on the fallback).
            let discard = st.discard_next_session.remove(&ws_id);
            if let Some(sid) = new_session_id.clone() {
                if !discard {
                    st.session_ids.insert(ws_id.clone(), sid);
                }
            }
            if let Some(ws) = st.workspaces.get_mut(&ws_id) {
                ws.status = WorkspaceStatus::Waiting;
                let _ = st.save_workspaces();
            }
        }

        let _ = app_clone.emit(
            "agent-status",
            serde_json::json!({
                "workspace_id": ws_id,
                "status": "waiting"
            }),
        );

        tracing::info!("Agent finished for workspace {}", ws_id);
    });

    tracing::info!("Spawned claude agent for workspace {}", workspace_id);
    Ok(())
}

/// True when the agent's WORKSPACE_PATH points at (or aliases) the main repo
/// root. Used to short-circuit the JJ-workspace bind when the agent skipped
/// JJ setup. Compares canonicalised forms so symlinks/relative paths can't
/// sneak past the guard.
fn is_main_repo_alias(candidate: &str, main_repo_canon: &std::path::Path) -> bool {
    let p = std::path::PathBuf::from(candidate);
    let canon = std::fs::canonicalize(&p).unwrap_or(p);
    canon == main_repo_canon
}

/// Kill the running agent for a workspace because it tried to alias the main
/// repo as its JJ workspace. Subsequent tool calls would target the shared
/// repo (claude runs with `current_dir = worktree_path` which is still the
/// main repo until WORKSPACE_PATH is accepted), so the only safe move is to
/// stop the process immediately. Surfaces a chat message + emits Done so the
/// UI marks the workspace waiting.
fn kill_agent_for_alias(app: &AppHandle, ws_id: &str, attempted_path: &str) {
    use tauri::{Emitter, Manager};

    let state: tauri::State<'_, Arc<Mutex<AppState>>> = app.state();
    if let Ok(mut st) = state.lock() {
        if let Some(mut handle) = st.agents.remove(ws_id) {
            let _ = handle.child.kill();
            let _ = handle.child.wait();
        }
        if let Some(ws) = st.workspaces.get_mut(ws_id) {
            ws.status = WorkspaceStatus::Waiting;
            let _ = st.save_workspaces();
        }
    }

    let msg = format!(
        "❌ Korlap killed the agent: WORKSPACE_PATH `{}` equals the main repo. \
         The agent must create a SEPARATE JJ workspace folder (NOT the main repo) \
         before any code changes. Editing the main repo directly is forbidden — \
         it would corrupt other workspaces. \
         Restart the workspace and let the agent create a real JJ workspace this time.",
        attempted_path
    );
    let _ = app.emit(
        "agent-event",
        serde_json::json!({
            "workspace_id": ws_id,
            "type": "assistant_message",
            "text": msg,
            "tool_uses": [],
            "thinking": null,
        }),
    );
    let _ = app.emit(
        "agent-status",
        serde_json::json!({
            "workspace_id": ws_id,
            "status": "waiting"
        }),
    );
    tracing::warn!(
        "Killed agent for {} — attempted to alias main repo as WORKSPACE_PATH ({})",
        ws_id,
        attempted_path
    );
}

/// Build the system prompt for a new session, tailored to the current workflow phase.
fn build_system_prompt(
    worktree_path: &Path,
    repo_path: &Path,
    ws_branch: &str,
    is_custom_branch: bool,
    context_dir: &Path,
    prompt: &str,
    user_system_prompt: &str,
    phase: &str,
    task_type: &str,
    prd_url: Option<&str>,
    skip_wireframe: bool,
    feature_slug: &str,
) -> String {
    let base_branch = detect_default_branch(repo_path).unwrap_or_else(|_| "main".to_string());
    let wt_display = worktree_path.to_string_lossy();
    let repo_display = repo_path.to_string_lossy();
    let rename_instruction = if !is_custom_branch {
        "Branch will be auto-renamed based on your task. \
         If the auto-name is wrong, call rename_branch to fix it."
    } else {
        "Branch was manually named. Do NOT rename unless explicitly asked."
    };

    // Phase-specific instructions
    let phase_instructions = match phase {
        "todo" => "\n\n## Current Phase: Todo — JJ Workspace Setup\n\n\
            You are starting a new feature task. Your FIRST job is to create an isolated JJ workspace folder \
            in a DIFFERENT directory from the main repo. Do NOT reuse the main repo path.\n\n\
            HARD RULES:\n\
            - You MUST create a fresh JJ workspace using the JJ workflow skill.\n\
            - The workspace path MUST NOT equal the main repo path. Korlap will reject the path otherwise.\n\
            - Do not skip this step under any circumstance, including 'auto mode' or autopilot. \
              Editing the main repo directly is forbidden — it violates workspace isolation and can \
              corrupt other workspaces.\n\n\
            After the workspace is created, output the absolute path on its own line:\n\
            WORKSPACE_PATH: /absolute/path/to/new/jj-workspace\n\
            Then advance to the next phase based on the task type by updating .workflow-state.json.\n\
            Only after WORKSPACE_PATH is accepted should you begin any code changes.",
        "brainstorming" => "\n\n## Current Phase: Brainstorming\n\n\
            Brainstorm and refine the feature requirements. Ask clarifying questions if needed.\n\
            Focus on understanding the feature goals, constraints, and success criteria.\n\
            When ready, advance to PRD Creation by updating .workflow-state.json.",
        "prd_creation" => "\n\n## Current Phase: PRD Creation\n\n\
            Draft a Product Requirements Document (PRD). \
            You can ask the user clarifying questions via AskUserQuestion. \
            Focus on understanding the feature, its goals, constraints, and success metrics. \
            Output a structured PRD with: overview, goals, user stories, technical requirements, and acceptance criteria.\n\
            When the PRD is complete, advance to PRD Splitting by updating .workflow-state.json.",
        "prd_splitting" => "\n\n## Current Phase: PRD Splitting\n\n\
            Split the main PRD into per-service PRDs (api, web, ai-service, data-service). \
            Each service PRD should contain only the requirements relevant to that service.\n\
            When ready, advance to Implementation by updating .workflow-state.json.",
        "implementation" => "\n\n## Current Phase: Implementation\n\n\
            Implement the feature according to the service PRDs. \
            Write code, tests, and ensure everything works. \
            Follow the project's coding conventions and architecture patterns.\n\
            When implementation is complete, create a PR and advance to PR Submission by updating .workflow-state.json.",
        "pr_submission" => "\n\n## Current Phase: PR Submission\n\n\
            The implementation is complete and a PR has been created. \
            Submit the PR for review. Ensure the PR description links to the PRD and track file.\n\
            Once submitted, advance to PR Review by updating .workflow-state.json.",
        "pr_review" => "\n\n## Current Phase: PR Review\n\n\
            Monitor the PR for review feedback. Address any comments or requested changes. \
            Once the PR is approved and merged, advance to Completion by updating .workflow-state.json.",
        "completion" => "\n\n## Current Phase: Completion\n\n\
            Finalize everything. Ensure all acceptance criteria are met. \
            Verify tests pass and the feature is ready.\n\
            Mark the feature as complete by updating .workflow-state.json.",
        _ => "",
    };

    let mut system_prompt = format!(
        "You are a coding agent inside Korlap, working in a JJ workspace for the frndOS workflow.\n\
         Workspace: {wt_display} | Main repo: {repo_display} (DO NOT access)\n\
         Target branch: {ws_branch} | Base branch: {base_branch}\n\
         Task type: {task_type} | Feature slug: {feature_slug}\n\
         \n\
         ISOLATION: All file operations MUST stay under {wt_display}. \n\
         {rename_instruction}\n\
         Keep all changes on target branch.\n\
         \n\
         LSP tools available (prefer over grep for precise navigation, 1-based positions):\n\
         lsp_goto_definition, lsp_find_references, lsp_hover, lsp_workspace_symbols, lsp_diagnostics, lsp_rename\n\
         After edits, call lsp_diagnostics. For renames, prefer lsp_rename over find-and-replace.\n\
         \n\
         TOKEN EFFICIENCY — minimize tool output to save context:\n\
         • Bash: pipe verbose commands through `head -80` or `tail -40` (e.g. `cargo check 2>&1 | head -80`)\n\
         • Read: use offset/limit to read only the section you need, not entire files\n\
         • Grep: set head_limit to cap results (e.g. 20). Never run unbounded searches.\n\
         • Git: use `git diff --stat` first; only read full diff for files you need to change\n\
         • Avoid re-reading files you already have in context\n\
         {phase_instructions}",
    );

    // Phase advancement instructions
    system_prompt.push_str(
        "\n\n## Phase Advancement\n\n\
         You are responsible for advancing through workflow phases yourself. \
         When you complete a phase, update .workflow-state.json in the repo root to set the new phase. \
         You may skip phases that are not needed for this task type (e.g. skip wireframe for improvement tasks). \
         The host will NOT manually advance phases — you must do it by writing to .workflow-state.json.",
    );

    // Inject PRD link if available
    if let Some(url) = prd_url {
        system_prompt.push_str(&format!(
            "\n\n## PRD Reference\n\n\
             The PRD for this feature is available at: {}\n\
             Refer to it for requirements and acceptance criteria.",
            url,
        ));
    }

    if skip_wireframe {
        system_prompt.push_str(
            "\n\nWireframe is skipped for this feature. Proceed directly to implementation after PRD.",
        );
    }

    // Inject warm context from knowledge base (if built)
    if context_dir.exists() {
        let max_context_chars: usize = 20_000;
        let mut injected = 0usize;

        if let Ok(inv) = std::fs::read_to_string(context_dir.join("invariants.md")) {
            let inv = inv.trim();
            if !inv.is_empty() && injected + inv.len() < max_context_chars {
                system_prompt.push_str("\n\n## Repository Invariants (MUST follow)\n\n");
                system_prompt.push_str(inv);
                injected += inv.len();
            }
        }

        if let Ok(hot) = std::fs::read_to_string(context_dir.join("hot.md")) {
            let hot = hot.trim();
            if !hot.is_empty() && injected + hot.len() < max_context_chars {
                system_prompt.push_str("\n\n");
                system_prompt.push_str(hot);
                injected += hot.len();
            }
        }

        if let Ok(facts) = std::fs::read_to_string(context_dir.join("facts.md")) {
            let facts = facts.trim();
            if !facts.is_empty() {
                let abbreviated: String =
                    facts.lines().take(80).collect::<Vec<_>>().join("\n");
                if injected + abbreviated.len() < max_context_chars {
                    system_prompt.push_str("\n\n## Repository Facts\n\n");
                    system_prompt.push_str(&abbreviated);
                    injected += abbreviated.len();
                }
            }
        }

        if let Ok(index) = std::fs::read_to_string(context_dir.join("index.md")) {
            if let Ok(context_md) = std::fs::read_to_string(context_dir.join("context.md")) {
                let relevant_ids = find_relevant_context_ids(&index, prompt);
                if !relevant_ids.is_empty() {
                    let relevant =
                        super::context::extract_entries_by_id(&context_md, &relevant_ids);
                    if !relevant.is_empty() && injected + relevant.len() < max_context_chars {
                        system_prompt.push_str("\n\n## Relevant Context\n\n");
                        system_prompt.push_str(&relevant);
                    }
                }
            }
        }
    }

    if !user_system_prompt.is_empty() {
        system_prompt.push_str("\n\nUser preferences:\n");
        system_prompt.push_str(user_system_prompt);
    }

    system_prompt
}

#[tauri::command]
pub fn stop_agent(
    workspace_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    app: AppHandle,
) -> Result<(), String> {
    let mut st = state.lock().map_err(|e| e.to_string())?;

    // Idempotent: if no agent running, just return Ok
    if let Some(mut handle) = st.agents.remove(&workspace_id) {
        let _ = handle.child.kill();
        let _ = handle.child.wait();
    }

    if let Some(ws) = st.workspaces.get_mut(&workspace_id) {
        ws.status = WorkspaceStatus::Waiting;
    }
    st.save_workspaces()?;

    let _ = app.emit(
        "agent-status",
        serde_json::json!({
            "workspace_id": workspace_id,
            "status": "waiting"
        }),
    );

    tracing::info!("Stopped agent for workspace {}", workspace_id);
    Ok(())
}

/// Internal: silently kill the setup-phase (todo) agent once it has emitted its
/// `WORKSPACE_PATH`. Session 1 is fire-and-forget — its only deliverable is the
/// path. Killing here prevents trailing tool calls from hitting either the
/// scratch dir or (worse) the main repo. Distinct from `stop_agent` because
/// it surfaces no chat noise; the frontend follows up with session 2.
#[tauri::command]
pub fn kill_setup_agent(
    workspace_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    app: AppHandle,
) -> Result<(), String> {
    let mut st = state.lock().map_err(|e| e.to_string())?;

    if let Some(mut handle) = st.agents.remove(&workspace_id) {
        let _ = handle.child.kill();
        let _ = handle.child.wait();
    }

    // Drop any session_id captured by session 1 — it must NOT be reused for
    // session 2. session 2 spawns fresh in the new jj path with its own id.
    st.session_ids.remove(&workspace_id);

    // Mark the in-flight read-thread cleanup so it skips persisting the
    // session_id captured during session 1. Without this, the cleanup races
    // our remove() above and re-inserts a session id that points at a
    // process we just killed before claude flushed the conversation file.
    st.discard_next_session.insert(workspace_id.clone());

    if let Some(ws) = st.workspaces.get_mut(&workspace_id) {
        ws.status = WorkspaceStatus::Waiting;
    }
    st.save_workspaces()?;

    let _ = app.emit(
        "agent-status",
        serde_json::json!({
            "workspace_id": workspace_id,
            "status": "waiting"
        }),
    );

    tracing::info!("Killed setup agent (session 1) for workspace {}", workspace_id);
    Ok(())
}

// ── Warm context helpers ─────────────────────────────────────────────

/// Parse the file affinity section of index.md and find context entry IDs
/// relevant to file paths mentioned in the prompt.
fn find_relevant_context_ids(index_content: &str, prompt: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut in_affinity = false;

    for line in index_content.lines() {
        if line.contains("## File affinity") {
            in_affinity = true;
            continue;
        }
        if in_affinity {
            if line.starts_with("## ") {
                break;
            }
            // Format: "src/auth/*       → auth-a3f8c2"
            if let Some((glob_part, entry_id)) = line.split_once('→') {
                let glob_base = glob_part.trim().trim_end_matches('*').trim_end_matches('/');
                let entry_id = entry_id.trim().to_string();
                // Check if any path fragment from the affinity appears in the prompt
                if !glob_base.is_empty() && prompt.contains(glob_base) && !ids.contains(&entry_id)
                {
                    ids.push(entry_id);
                }
            }
        }
    }
    ids
}

// ── AI-powered utilities ─────────────────────────────────────────────

#[tauri::command]
pub async fn generate_commit_message(
    workspace_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<String, String> {
    let (worktree_path, base_branch) = {
        let st = state.lock().map_err(|e| e.to_string())?;
        let ws = st.workspaces.get(&workspace_id).ok_or("Workspace not found")?;
        let repo = st.repos.get(&ws.repo_id).ok_or("Repo not found")?;
        let base = repo.default_branch.clone().unwrap_or_else(|| "main".to_string());
        (ws.worktree_path.clone(), base)
    };

    tauri::async_runtime::spawn_blocking(move || {
        // Stage everything first
        let _ = std::process::Command::new("git")
            .args(["add", "-A"])
            .current_dir(&worktree_path)
            .output();

        // Get staged diff
        let diff_output = std::process::Command::new("git")
            .args(["diff", "--cached"])
            .current_dir(&worktree_path)
            .output()
            .map_err(|e| format!("Failed to get diff: {}", e))?;

        let mut diff = String::from_utf8_lossy(&diff_output.stdout).to_string();

        // If diff is too large, fall back to stat summary
        if diff.len() > 50_000 {
            let stat_output = std::process::Command::new("git")
                .args(["diff", "--cached", "--stat"])
                .current_dir(&worktree_path)
                .output()
                .map_err(|e| format!("Failed to get diff stat: {}", e))?;
            diff = format!(
                "[Diff too large for full context. Summary:]\n{}",
                String::from_utf8_lossy(&stat_output.stdout)
            );
        }

        // Also get the log of commits vs base for context
        let log_output = std::process::Command::new("git")
            .args(["log", "--oneline", &format!("origin/{}..HEAD", base_branch)])
            .current_dir(&worktree_path)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();

        let prompt = if log_output.is_empty() {
            format!(
                "Write a conventional commit message for this diff. First line under 72 chars. \
                 Use conventional commit format (feat:, fix:, chore:, etc). \
                 Output ONLY the commit message, nothing else.\n\n{}",
                diff
            )
        } else {
            format!(
                "Write a conventional commit message for the latest staged changes. \
                 First line under 72 chars. Use conventional commit format (feat:, fix:, chore:, etc). \
                 Output ONLY the commit message, nothing else.\n\n\
                 Previous commits on this branch:\n{}\n\nStaged diff:\n{}",
                log_output, diff
            )
        };

        // Spawn claude CLI for one-shot message generation
        let claude_bin = get_shell_env()
            .claude_path
            .as_deref()
            .unwrap_or("claude");

        let mut cmd = std::process::Command::new(claude_bin);
        cmd.arg("-p").arg(&prompt);
        cmd.args(["--output-format", "text"]);
        cmd.args(["--model", "claude-haiku-4-5-20251001"]);
        cmd.args(["--max-turns", "1"]);
        cmd.args(["--disallowedTools", super::agent_backend::DISALLOWED_WORKTREE_TOOLS]);
        cmd.current_dir(&worktree_path);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::null());
        inject_shell_env(&mut cmd);

        let child = cmd.spawn().map_err(|e| format!("Failed to spawn claude: {}", e))?;

        // Wait with 30s timeout
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let output = child.wait_with_output();
            let _ = tx.send(output);
        });

        match rx.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(Ok(output)) if output.status.success() => {
                let msg = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if msg.is_empty() {
                    Ok("chore: update files".to_string())
                } else {
                    Ok(msg)
                }
            }
            Ok(Ok(_output)) => {
                tracing::warn!("claude exited with non-zero for commit message generation");
                Ok("chore: update files".to_string())
            }
            Ok(Err(e)) => {
                tracing::warn!("claude failed for commit message: {}", e);
                Ok("chore: update files".to_string())
            }
            Err(_) => {
                tracing::warn!("claude timed out generating commit message");
                drop(handle);
                Ok("chore: update files".to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))?
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SuggestedReplies {
    pub replies: Vec<String>,
    /// "high" when the model is confident a generic reply is safe,
    /// "low" when the question requires human judgement (e.g., design decisions,
    /// credentials, irreversible actions, ambiguous scope).
    pub confidence: String,
}

/// Parse Haiku output into SuggestedReplies. Strips markdown fences,
/// tries strict object schema, falls back to legacy bare-array shape.
fn parse_suggested_replies(raw: &str) -> Option<SuggestedReplies> {
    let trimmed = raw.trim();
    let json_str = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .map(|s| s.trim())
        .unwrap_or(trimmed);
    if let Ok(s) = serde_json::from_str::<SuggestedReplies>(json_str) {
        return Some(s);
    }
    if let Ok(legacy) = serde_json::from_str::<Vec<String>>(json_str) {
        return Some(SuggestedReplies {
            replies: legacy,
            confidence: "high".to_string(),
        });
    }
    None
}

/// Run a single Haiku call. Returns the raw stdout on success so the caller
/// can log it on parse failure before retrying.
fn run_suggest_replies_once(prompt: &str) -> Result<String, String> {
    let claude_bin = get_shell_env()
        .claude_path
        .as_deref()
        .unwrap_or("claude")
        .to_string();

    let mut cmd = std::process::Command::new(&claude_bin);
    cmd.arg("-p").arg(prompt);
    cmd.args(["--output-format", "text"]);
    cmd.args(["--model", "claude-haiku-4-5-20251001"]);
    cmd.args(["--max-turns", "1"]);
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    inject_shell_env(&mut cmd);

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn claude: {}", e))?;

    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let output = child.wait_with_output();
        let _ = tx.send(output);
    });

    match rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(Ok(output)) if output.status.success() => {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        }
        Ok(Ok(output)) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(format!(
                "Claude exited with non-zero status: {}",
                stderr.trim()
            ))
        }
        Ok(Err(e)) => Err(format!("Claude failed: {}", e)),
        Err(_) => {
            let _ = std::process::Command::new("kill")
                .args(["-9", &pid.to_string()])
                .output();
            Err("Timed out generating suggestions".to_string())
        }
    }
}

#[tauri::command]
pub async fn suggest_replies(text: String) -> Result<SuggestedReplies, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let prompt = format!(
            "Given this AI assistant message that ends with a question, decide:\n\
             1. Suggest 2-4 short reply options the user would likely send back.\n\
             2. Rate confidence as \"high\" if a generic auto-reply is safe (yes/no, proceed, \
                pick reasonable default). Rate \"low\" if the question requires human judgement: \
                design choices with no clear default, credentials/secrets, irreversible actions, \
                ambiguous scope, or anything where guessing wrong has consequences.\n\n\
             Return ONLY valid JSON, no markdown: \
             {{\"replies\": [\"...\", \"...\"], \"confidence\": \"high\"|\"low\"}}\n\n\
             Message:\n{}",
            text
        );

        // First attempt
        match run_suggest_replies_once(&prompt) {
            Ok(raw) => {
                if let Some(parsed) = parse_suggested_replies(&raw) {
                    return Ok(parsed);
                }
                tracing::warn!(
                    "suggest_replies: first parse failed — raw output: {}",
                    raw
                );
                // Retry once on parse failure
                match run_suggest_replies_once(&prompt) {
                    Ok(raw2) => {
                        if let Some(parsed) = parse_suggested_replies(&raw2) {
                            return Ok(parsed);
                        }
                        tracing::warn!(
                            "suggest_replies: retry parse also failed — raw output: {}",
                            raw2
                        );
                        Err(format!(
                            "Failed to parse suggestions after retry — first: {} | retry: {}",
                            raw, raw2
                        ))
                    }
                    Err(e) => {
                        tracing::warn!("suggest_replies: retry call failed: {}", e);
                        Err(format!("Retry failed: {} (first raw: {})", e, raw))
                    }
                }
            }
            Err(e) => {
                tracing::warn!("suggest_replies: call failed: {}", e);
                Err(e)
            }
        }
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))?
}

// ── Phase completion detector ──────────────────────────────────────

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct PhaseCompletionResult {
    pub completed: bool,
    /// "high" → fire-and-forget advance. "low" → defer to user/agent.
    pub confidence: String,
    pub reason: String,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AgentBlockerResult {
    /// "external_blocker" — quota / infra / rate limit / not code-fixable.
    /// "code_fix_attempted" — agent pushed/attempted a fix; wait for next CI.
    /// "code_fix_impossible" — agent says cannot be fixed in code, needs human.
    /// "in_progress" — agent still working, mid-task.
    /// "normal" — nothing notable; standard rule path applies.
    pub kind: String,
    pub confidence: String,
    pub summary: String,
}

/// Classify the agent's last assistant message to decide whether autopilot
/// should keep prompting (e.g. "fix failing checks") or escalate to human.
/// Cheap Haiku call, used to break loops where the structural signal
/// (pr.checks=failing) keeps firing while the agent has already declared the
/// failure external and unfixable.
#[tauri::command]
pub async fn classify_agent_blocker(
    last_assistant_text: String,
) -> Result<AgentBlockerResult, String> {
    if last_assistant_text.trim().is_empty() {
        return Ok(AgentBlockerResult {
            kind: "normal".to_string(),
            confidence: "low".to_string(),
            summary: "no agent text".to_string(),
        });
    }

    tauri::async_runtime::spawn_blocking(move || {
        let prompt = format!(
            "Classify the agent's most recent message into ONE of these kinds:\n\
             - external_blocker: failure is external (CI quota exhausted, GitHub Actions \
               rate limit, infra outage, third-party service down). Not code-fixable. \
               Examples: 'Quota-blocked', 'rate limited', 'wait until 17:40 UTC', \
               'infra outage', 'no code-side fix'.\n\
             - code_fix_attempted: agent investigated and pushed/applied a code fix; \
               waiting for next CI run.\n\
             - code_fix_impossible: agent says the issue cannot be resolved in code \
               (architectural, requires human decision, missing access).\n\
             - in_progress: agent still mid-task, no conclusion yet.\n\
             - normal: nothing of the above; routine status update.\n\n\
             Rate confidence 'high' if the message is unambiguous, 'low' if mixed signals.\n\n\
             Agent's message:\n---\n{}\n---\n\n\
             Return ONLY valid JSON, no markdown:\n\
             {{\"kind\": \"<one-of-the-five>\", \"confidence\": \"high\"|\"low\", \"summary\": \"<short reason>\"}}",
            last_assistant_text
        );

        let claude_bin = get_shell_env()
            .claude_path
            .as_deref()
            .unwrap_or("claude")
            .to_string();

        let mut cmd = std::process::Command::new(&claude_bin);
        cmd.arg("-p").arg(&prompt);
        cmd.args(["--output-format", "text"]);
        cmd.args(["--model", "claude-haiku-4-5-20251001"]);
        cmd.args(["--max-turns", "1"]);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());
        inject_shell_env(&mut cmd);

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn claude: {}", e))?;

        let pid = child.id();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let output = child.wait_with_output();
            let _ = tx.send(output);
        });

        match rx.recv_timeout(std::time::Duration::from_secs(45)) {
            Ok(Ok(output)) if output.status.success() => {
                let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let json_str = raw
                    .strip_prefix("```json")
                    .or_else(|| raw.strip_prefix("```"))
                    .and_then(|s| s.strip_suffix("```"))
                    .map(|s| s.trim())
                    .unwrap_or(&raw);
                tracing::info!("classify_agent_blocker raw response: {}", raw);
                match serde_json::from_str::<AgentBlockerResult>(json_str) {
                    Ok(r) => {
                        tracing::info!(
                            "classify_agent_blocker parsed: kind={} confidence={} summary={}",
                            r.kind, r.confidence, r.summary
                        );
                        Ok(r)
                    }
                    Err(e) => {
                        tracing::warn!(
                            "classify_agent_blocker: parse failed: {} — raw: {}",
                            e, raw
                        );
                        Ok(AgentBlockerResult {
                            kind: "normal".to_string(),
                            confidence: "low".to_string(),
                            summary: format!("parse failed: {}", e),
                        })
                    }
                }
            }
            Ok(Ok(output)) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                Err(format!("Claude exited non-zero: {}", stderr.trim()))
            }
            Ok(Err(e)) => Err(format!("Claude failed: {}", e)),
            Err(_) => {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .output();
                Err("Timed out classifying agent blocker".to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))?
}

/// Decide whether the agent's last assistant text indicates the current workflow
/// phase is complete. Used by autopilot to short-circuit phase advancement when
/// the agent forgot to update `.workflow-state.json`.
#[tauri::command]
pub async fn detect_phase_completion(
    phase: String,
    last_assistant_text: String,
) -> Result<PhaseCompletionResult, String> {
    if last_assistant_text.trim().is_empty() {
        return Ok(PhaseCompletionResult {
            completed: false,
            confidence: "low".to_string(),
            reason: "no last assistant text".to_string(),
        });
    }

    tauri::async_runtime::spawn_blocking(move || {
        let prompt = format!(
            "Workflow phase: {}\n\n\
             The agent's most recent message in this phase:\n\
             ---\n{}\n---\n\n\
             Decide whether the deliverables for the '{}' phase appear complete based on \
             this message. Phases roughly:\n\
             - brainstorming: requirements clarified, scope agreed, ready for PRD.\n\
             - prd_creation: full PRD drafted with goals, requirements, acceptance criteria.\n\
             - prd_splitting: per-service PRDs (api, web, ai-service, data-service) created.\n\
             - implementation: code + tests written, feature works.\n\
             - pr_submission: PR created and submitted.\n\
             - pr_review: PR approved and merged.\n\
             - completion: feature finalized.\n\n\
             Rate confidence 'high' only if the message clearly states or strongly implies \
             completion (e.g., 'plan ready', 'PRD drafted', 'implementation done', \
             'awaiting review'). 'low' if it is mid-work, asks a question, reports a blocker, \
             or is ambiguous.\n\n\
             Return ONLY valid JSON, no markdown:\n\
             {{\"completed\": true|false, \"confidence\": \"high\"|\"low\", \"reason\": \"<short>\"}}",
            phase, last_assistant_text, phase
        );

        let claude_bin = get_shell_env()
            .claude_path
            .as_deref()
            .unwrap_or("claude")
            .to_string();

        let mut cmd = std::process::Command::new(&claude_bin);
        cmd.arg("-p").arg(&prompt);
        cmd.args(["--output-format", "text"]);
        cmd.args(["--model", "claude-haiku-4-5-20251001"]);
        cmd.args(["--max-turns", "1"]);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());
        inject_shell_env(&mut cmd);

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn claude: {}", e))?;

        let pid = child.id();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let output = child.wait_with_output();
            let _ = tx.send(output);
        });

        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(Ok(output)) if output.status.success() => {
                let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let json_str = raw
                    .strip_prefix("```json")
                    .or_else(|| raw.strip_prefix("```"))
                    .and_then(|s| s.strip_suffix("```"))
                    .map(|s| s.trim())
                    .unwrap_or(&raw);
                match serde_json::from_str::<PhaseCompletionResult>(json_str) {
                    Ok(r) => Ok(r),
                    Err(e) => {
                        tracing::warn!(
                            "detect_phase_completion: parse failed: {} — raw: {}",
                            e, raw
                        );
                        Ok(PhaseCompletionResult {
                            completed: false,
                            confidence: "low".to_string(),
                            reason: format!("parse failed: {}", e),
                        })
                    }
                }
            }
            Ok(Ok(output)) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                Err(format!("Claude exited non-zero: {}", stderr.trim()))
            }
            Ok(Err(e)) => Err(format!("Claude failed: {}", e)),
            Err(_) => {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .output();
                Err("Timed out detecting phase completion".to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))?
}

// ── Auto branch rename ──────────────────────────────────────────────

/// Generate a branch name from the user's prompt using Haiku, then rename.
/// Runs in a background thread so it doesn't block the agent.
fn spawn_auto_rename(
    prompt: String,
    workspace_id: String,
    worktree_path: std::path::PathBuf,
    state: Arc<Mutex<AppState>>,
    app: AppHandle,
) {
    std::thread::spawn(move || {
        let claude_bin = get_shell_env()
            .claude_path
            .as_deref()
            .unwrap_or("claude")
            .to_string();

        let system_prompt = "You are a branch name generator. Given a task description, output ONLY a git branch name.\n\
            Rules:\n\
            - Use conventional prefix: feat/, fix/, refactor/, chore/, docs/\n\
            - Use kebab-case after the prefix\n\
            - Keep it concise: max 5 words after prefix\n\
            - No quotes, no explanation, just the branch name\n\
            Examples: feat/add-auth-middleware, fix/login-redirect, refactor/split-utils";

        let mut cmd = std::process::Command::new(&claude_bin);
        cmd.arg("-p").arg(&prompt);
        cmd.args(["--output-format", "text"]);
        cmd.args(["--model", "claude-haiku-4-5-20251001"]);
        cmd.args(["--max-turns", "1"]);
        cmd.arg("--system-prompt").arg(system_prompt);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::null());
        inject_shell_env(&mut cmd);

        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("Auto-rename: failed to spawn claude: {}", e);
                return;
            }
        };

        let pid = child.id();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let output = child.wait_with_output();
            let _ = tx.send(output);
        });

        let branch_name = match rx.recv_timeout(std::time::Duration::from_secs(15)) {
            Ok(Ok(output)) if output.status.success() => {
                let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
                // Sanitize: strip backticks/quotes, keep only valid branch chars
                let cleaned = raw
                    .trim_matches(|c: char| c == '`' || c == '\'' || c == '"' || c.is_whitespace())
                    .to_string();
                if cleaned.is_empty() || !cleaned.contains('/') || cleaned.len() > 60 {
                    tracing::warn!("Auto-rename: invalid branch name from LLM: {:?}", raw);
                    return;
                }
                cleaned
            }
            Ok(Ok(_)) => {
                tracing::warn!("Auto-rename: claude exited with non-zero status");
                return;
            }
            Ok(Err(e)) => {
                tracing::warn!("Auto-rename: claude failed: {}", e);
                return;
            }
            Err(_) => {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .output();
                tracing::warn!("Auto-rename: timed out");
                return;
            }
        };

        // Perform the rename
        let fallback_branch = {
            let st = match state.lock() {
                Ok(st) => st,
                Err(_) => return,
            };
            match st.workspaces.get(&workspace_id) {
                Some(ws) => ws.branch.clone(),
                None => return,
            }
        };

        if let Err(e) = crate::state::rename_git_branch(&worktree_path, &branch_name, &fallback_branch) {
            tracing::warn!("Auto-rename: git rename failed: {}", e);
            return;
        }

        // Update state
        if let Ok(mut st) = state.lock() {
            if let Some(ws) = st.workspaces.get_mut(&workspace_id) {
                ws.branch = branch_name.clone();
                ws.name = branch_name.clone();
                let _ = st.save_workspaces();
            }
        }

        // Notify frontend
        if let Ok(st) = state.lock() {
            if let Some(ws) = st.workspaces.get(&workspace_id) {
                let _ = app.emit("workspace-updated", ws.clone());
            }
        }

        tracing::info!("Auto-renamed branch to: {}", branch_name);
    });
}

// ── Autopilot utilities ──────────────────────────────────────────────

/// Strip markdown code fences from a JSON response.
fn strip_json_fences(raw: &str) -> &str {
    raw.strip_prefix("```json")
        .or_else(|| raw.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .map(|s| s.trim())
        .unwrap_or(raw)
}

#[tauri::command]
pub async fn prioritize_todos(
    todo_json: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Vec<String>, String> {
    let data_dir = {
        let st = state.lock().map_err(|e| e.to_string())?;
        st.data_dir.clone()
    };

    tauri::async_runtime::spawn_blocking(move || {
        let system_prompt = "You are a task scheduler. Analyze these TODO items and return them \
            ordered by priority, considering dependencies. Return ONLY a JSON array of the todo \
            IDs in execution order. Example: [\"id1\", \"id2\", \"id3\"]";

        let prompt = todo_json;

        let claude_bin = get_shell_env()
            .claude_path
            .as_deref()
            .unwrap_or("claude");

        let mut cmd = std::process::Command::new(claude_bin);
        cmd.arg("-p").arg(&prompt);
        cmd.args(["--output-format", "text"]);
        cmd.args(["--model", "claude-haiku-4-5-20251001"]);
        cmd.args(["--max-turns", "1"]);
        cmd.arg("--system-prompt").arg(system_prompt);
        cmd.current_dir(&data_dir);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::null());
        inject_shell_env(&mut cmd);

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn claude: {}", e))?;

        let pid = child.id();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let output = child.wait_with_output();
            let _ = tx.send(output);
        });

        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(Ok(output)) if output.status.success() => {
                let raw = strip_ansi(
                    &String::from_utf8_lossy(&output.stdout).trim().to_string(),
                );
                let json_str = strip_json_fences(&raw);
                let ids: Vec<String> = serde_json::from_str(json_str)
                    .map_err(|e| format!("Failed to parse priority list: {} — raw: {}", e, raw))?;
                Ok(ids)
            }
            Ok(Ok(_)) => Err("Claude exited with non-zero status".to_string()),
            Ok(Err(e)) => Err(format!("Claude failed: {}", e)),
            Err(_) => {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .output();
                Err("Timed out prioritizing todos".to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))?
}

#[tauri::command]
pub async fn determine_dependencies(
    todo_json: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<String, String> {
    let data_dir = {
        let st = state.lock().map_err(|e| e.to_string())?;
        st.data_dir.clone()
    };

    tauri::async_runtime::spawn_blocking(move || {
        let system_prompt = "You are a task dependency analyzer for a software project. Given a list of TODO items \
            (each with id, title, description), determine which tasks depend on other tasks. Task A depends on task B \
            if A requires B's code changes to exist first — e.g., \"write API tests\" depends on \"build the API endpoint\". \
            Only include direct dependencies, not transitive ones. Return ONLY a JSON object mapping task IDs to arrays \
            of dependency task IDs. Only include entries for tasks that have dependencies. \
            Example: {\"id2\": [\"id1\"], \"id3\": [\"id1\"]}. If no dependencies exist, return: {}";

        let claude_bin = get_shell_env()
            .claude_path
            .as_deref()
            .unwrap_or("claude");

        let mut cmd = std::process::Command::new(claude_bin);
        cmd.arg("-p").arg(&todo_json);
        cmd.args(["--output-format", "text"]);
        cmd.args(["--model", "claude-haiku-4-5-20251001"]);
        cmd.args(["--max-turns", "1"]);
        cmd.arg("--system-prompt").arg(system_prompt);
        cmd.current_dir(&data_dir);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::null());
        inject_shell_env(&mut cmd);

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn claude: {}", e))?;

        let pid = child.id();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let output = child.wait_with_output();
            let _ = tx.send(output);
        });

        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(Ok(output)) if output.status.success() => {
                let raw = strip_ansi(
                    &String::from_utf8_lossy(&output.stdout).trim().to_string(),
                );
                let json_str = strip_json_fences(&raw);
                // Validate it's valid JSON before returning
                let _: serde_json::Value = serde_json::from_str(json_str)
                    .map_err(|e| format!("Failed to parse dependencies: {} — raw: {}", e, raw))?;
                Ok(json_str.to_string())
            }
            Ok(Ok(_)) => Err("Claude exited with non-zero status".to_string()),
            Ok(Err(e)) => Err(format!("Claude failed: {}", e)),
            Err(_) => {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .output();
                Err("Timed out determining dependencies".to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))?
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AutopilotAction {
    pub response: String,
    pub action_type: String,
    pub todo_ids: Vec<String>,
    pub reorder: Vec<String>,
}

#[tauri::command]
pub async fn interpret_autopilot_command(
    command: String,
    context_json: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<AutopilotAction, String> {
    let data_dir = {
        let st = state.lock().map_err(|e| e.to_string())?;
        st.data_dir.clone()
    };

    tauri::async_runtime::spawn_blocking(move || {
        let system_prompt = "You are an autopilot orchestrator for a coding agent system. \
            The user may ask questions about workspace status OR give commands to manage automated TODO pickup. \
            Available action_types: 'pause', 'resume', 'skip_todo', 'prioritize', 'none'. \
            Use 'none' for status questions, informational queries, or anything that doesn't require an action. \
            You MUST ALWAYS respond with ONLY valid JSON — no markdown, no explanation outside JSON: \
            {\"response\": \"<human-readable reply>\", \"action_type\": \"<type>\", \
            \"todo_ids\": [\"<affected ids if applicable>\"], \"reorder\": [\"<new order if applicable>\"]}";

        let prompt = format!("Command: {}\n\nCurrent state:\n{}", command, context_json);

        let claude_bin = get_shell_env()
            .claude_path
            .as_deref()
            .unwrap_or("claude");

        let mut cmd = std::process::Command::new(claude_bin);
        cmd.arg("-p").arg(&prompt);
        cmd.args(["--output-format", "text"]);
        cmd.args(["--model", "claude-haiku-4-5-20251001"]);
        cmd.args(["--max-turns", "1"]);
        cmd.arg("--system-prompt").arg(system_prompt);
        cmd.current_dir(&data_dir);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::null());
        inject_shell_env(&mut cmd);

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn claude: {}", e))?;

        let pid = child.id();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let output = child.wait_with_output();
            let _ = tx.send(output);
        });

        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(Ok(output)) if output.status.success() => {
                let raw = strip_ansi(
                    &String::from_utf8_lossy(&output.stdout).trim().to_string(),
                );
                let json_str = strip_json_fences(&raw);
                let action: AutopilotAction = serde_json::from_str(json_str)
                    .unwrap_or_else(|_| AutopilotAction {
                        response: raw,
                        action_type: "none".to_string(),
                        todo_ids: vec![],
                        reorder: vec![],
                    });
                Ok(action)
            }
            Ok(Ok(_)) => Err("Claude exited with non-zero status".to_string()),
            Ok(Err(e)) => Err(format!("Claude failed: {}", e)),
            Err(_) => {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .output();
                Err("Timed out interpreting autopilot command".to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))?
}
