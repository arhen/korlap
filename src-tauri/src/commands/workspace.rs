use crate::state::{AppState, TaskType, WorkspaceInfo, WorkspaceStatus, WorkflowPhase};
use std::sync::{Arc, Mutex};
use tauri::State;
use uuid::Uuid;

use super::helpers::{detect_default_branch, now_unix};

// ── Bind workspace to an existing JJ workspace ───────────────────────

#[tauri::command]
pub async fn bind_workspace(
    repo_id: String,
    feature_slug: String,
    task_title: String,
    task_description: Option<String>,
    task_type: String,
    prd_url: Option<String>,
    skip_wireframe: bool,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<WorkspaceInfo, String> {
    let (repo_path, gh_profile, _is_workflow, _repo_dir) = {
        let st = state.lock().map_err(|e| e.to_string())?;
        let repo = st.repos.get(&repo_id).ok_or("Repo not found")?;
        (
            repo.path.clone(),
            repo.gh_profile.clone(),
            repo.is_workflow_workspace,
            repo.path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| repo.path.clone()),
        )
    };

    let task_type = TaskType::from_str(&task_type);
    let base_branch = detect_default_branch(&repo_path).unwrap_or_else(|_| "main".to_string());

    // All tasks start in Todo phase, agent moves them forward after creating JJ workspace
    let phase = WorkflowPhase::Todo;

    let id = Uuid::new_v4().to_string();
    let display_name = feature_slug.clone();

    // For workflow workspaces, the worktree_path points to the repo root
    // The actual JJ workspace will be discovered from agent output
    let ws = WorkspaceInfo {
        id: id.clone(),
        name: display_name.clone(),
        branch: format!("feature/{}", feature_slug),
        worktree_path: repo_path.clone(),
        repo_id: repo_id.clone(),
        gh_profile,
        status: WorkspaceStatus::Waiting,
        created_at: now_unix(),
        task_title: Some(task_title.clone()),
        task_description,
        source_todo_id: None,
        custom_branch: true,
        source_pr: None,
        source_prs: None,
        base_branch: Some(base_branch),
        phase,
        task_type,
        prd_url,
        skip_wireframe,
        feature_slug,
        jj_workspace_path: None,
        provider_override: None,
        phase_status: None,
    };

    let mut st = state.lock().map_err(|e| e.to_string())?;
    st.workspaces.insert(id, ws.clone());
    st.save_workspaces()?;

    tracing::info!(
        "Bound workspace {} for feature {} (phase={}, type={})",
        ws.id,
        ws.feature_slug,
        ws.phase.as_str(),
        ws.task_type.as_str()
    );
    Ok(ws)
}

// ── Discover workspaces from .workflow-state.json ────────────────────

#[tauri::command]
pub async fn discover_workspaces(
    repo_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Vec<WorkspaceInfo>, String> {
    let (repo_path, gh_profile, base_branch) = {
        let st = state.lock().map_err(|e| e.to_string())?;
        let repo = st.repos.get(&repo_id).ok_or("Repo not found")?;
        let branch = repo.default_branch.clone().unwrap_or_else(|| "main".to_string());
        (repo.path.clone(), repo.gh_profile.clone(), branch)
    };

    // Read .workflow-state.json
    let workflow_state = AppState::read_workflow_state(&repo_path)?;

    let features = workflow_state.get("features")
        .and_then(|f| f.as_object())
        .ok_or("No features found in workflow state")?;

    let mut discovered = Vec::new();
    let mut st = state.lock().map_err(|e| e.to_string())?;

    for (slug, feature_val) in features {
        let phase_str = feature_val.get("phase")
            .and_then(|p| p.as_str())
            .unwrap_or("idle");
        let phase = WorkflowPhase::from_str(phase_str);

        // Skip idle features
        if phase_str == "idle" {
            continue;
        }

        let task_title = feature_val.get("prd_path")
            .and_then(|p| p.as_str())
            .map(|p| {
                p.split('/')
                    .last()
                    .unwrap_or(slug)
                    .trim_end_matches(".md")
                    .to_string()
            })
            .unwrap_or_else(|| slug.clone());

        let task_type = feature_val.get("task_type")
            .and_then(|t| t.as_str())
            .map(|t| TaskType::from_str(t))
            .unwrap_or_default();

        let prd_url = feature_val.get("source_lark_doc")
            .and_then(|u| u.as_str())
            .map(String::from);

        let skip_wireframe = feature_val.get("wireframe_skipped")
            .or(feature_val.get("wireframes_skipped"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let branch = feature_val.get("branch")
            .and_then(|b| b.as_str())
            .unwrap_or(&format!("feature/{}", slug))
            .to_string();

        let task_description = feature_val.get("prd_path")
            .and_then(|p| p.as_str())
            .map(String::from);

        // Check if we already have a workspace for this feature
        let existing = st.workspaces.values().find(|w| w.feature_slug == *slug && w.repo_id == repo_id);
        if let Some(existing_ws) = existing {
            // Update phase from workflow state
            let mut ws = existing_ws.clone();
            ws.phase = phase;
            st.workspaces.insert(ws.id.clone(), ws.clone());
            discovered.push(ws);
            continue;
        }

        let id = Uuid::new_v4().to_string();
        let ws = WorkspaceInfo {
            id: id.clone(),
            name: slug.clone(),
            branch,
            worktree_path: repo_path.clone(),
            repo_id: repo_id.clone(),
            gh_profile: gh_profile.clone(),
            status: WorkspaceStatus::Waiting,
            created_at: now_unix(),
            task_title: Some(task_title.clone()),
            task_description,
            source_todo_id: None,
            custom_branch: true,
            source_pr: None,
            source_prs: None,
            base_branch: Some(base_branch.clone()),
            phase,
            task_type,
            prd_url,
            skip_wireframe,
            feature_slug: slug.clone(),
            jj_workspace_path: None,
            provider_override: None,
        phase_status: None,
        };

        st.workspaces.insert(id, ws.clone());
        discovered.push(ws);
    }

    st.save_workspaces()?;
    Ok(discovered)
}

// ── Advance phase ────────────────────────────────────────────────────

#[tauri::command]
pub async fn advance_phase(
    workspace_id: String,
    new_phase: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<WorkspaceInfo, String> {
    let mut st = state.lock().map_err(|e| e.to_string())?;

    // Extract data needed for workflow state update before mutable borrow
    let (_repo_id, feature_slug, is_workflow, repo_path) = {
        let ws = st.workspaces.get(&workspace_id).ok_or("Workspace not found")?;
        let repo = st.repos.get(&ws.repo_id);
        (
            ws.repo_id.clone(),
            ws.feature_slug.clone(),
            repo.map(|r| r.is_workflow_workspace).unwrap_or(false),
            repo.map(|r| r.path.clone()),
        )
    };

    let ws = st.workspaces.get_mut(&workspace_id).ok_or("Workspace not found")?;
    let target_phase = WorkflowPhase::from_str(&new_phase);
    ws.phase = target_phase;
    let ws_clone = ws.clone();
    drop(ws);
    // Clear session so next agent starts fresh with correct phase system prompt
    st.session_ids.remove(&workspace_id);
    st.save_workspaces()?;

    // Also update .workflow-state.json if this is a workflow workspace
    if is_workflow {
        if let Some(path) = repo_path {
            let _ = update_workflow_state_phase(&path, &feature_slug, &new_phase);
        }
    }

    tracing::info!(
        "Advanced workspace {} to phase {}",
        workspace_id,
        new_phase
    );
    Ok(ws_clone)
}

/// Update .workflow-state.json with new phase for a feature
fn update_workflow_state_phase(
    repo_path: &std::path::Path,
    feature_slug: &str,
    new_phase: &str,
) -> Result<(), String> {
    let state_path = repo_path.join(".workflow-state.json");
    let data = std::fs::read_to_string(&state_path)
        .map_err(|e| format!("Failed to read workflow state: {}", e))?;
    let mut state: serde_json::Value = serde_json::from_str(&data)
        .map_err(|e| format!("Failed to parse workflow state: {}", e))?;

    if let Some(features) = state.get_mut("features") {
        if let Some(feature) = features.get_mut(feature_slug) {
            if let Some(phase) = feature.get_mut("phase") {
                *phase = serde_json::Value::String(new_phase.to_string());
            }
        }
    }

    let updated = serde_json::to_string_pretty(&state)
        .map_err(|e| format!("Failed to serialize workflow state: {}", e))?;
    std::fs::write(&state_path, updated)
        .map_err(|e| format!("Failed to write workflow state: {}", e))?;
    Ok(())
}

// ── Update JJ workspace path from agent output ───────────────────────

#[tauri::command]
pub async fn update_jj_workspace_path(
    workspace_id: String,
    jj_workspace_path: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    app: tauri::AppHandle,
) -> Result<WorkspaceInfo, String> {
    let mut st = state.lock().map_err(|e| e.to_string())?;
    let ws = st.workspaces.get_mut(&workspace_id)
        .ok_or("Workspace not found")?;

    let path = std::path::PathBuf::from(&jj_workspace_path);
    if !path.exists() {
        return Err(format!("JJ workspace path does not exist: {}", jj_workspace_path));
    }

    // Reject WORKSPACE_PATH equal to the managed repo root — the agent must
    // create an isolated JJ workspace folder, not reuse the main repo. Without
    // this guard, agents that skip JJ setup end up writing directly into
    // the shared repo, violating the workspace-isolation rule.
    let repo_id = ws.repo_id.clone();
    if let Some(repo) = st.repos.get(&repo_id) {
        let repo_canon = std::fs::canonicalize(&repo.path).unwrap_or_else(|_| repo.path.clone());
        let path_canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if path_canon == repo_canon {
            return Err(format!(
                "WORKSPACE_PATH ({}) equals the main repo path. \
                 Create a separate JJ workspace folder (e.g., under ~/jj-workspaces/<feature>) \
                 and emit its absolute path. Refusing to bind workspace to the shared repo.",
                jj_workspace_path
            ));
        }
    }
    let ws = st.workspaces.get_mut(&workspace_id)
        .ok_or("Workspace not found")?;

    ws.jj_workspace_path = Some(path.clone());
    ws.worktree_path = path.clone();
    let ws_clone = ws.clone();
    drop(ws);
    // Clear session_id — the old session was created in the previous
    // working directory and cannot be resumed after the path changes.
    st.session_ids.remove(&workspace_id);
    st.save_workspaces()?;

    // Start watching the workspace's own .workflow-state.json for phase changes.
    // We always start the watcher — the parent directory is watched so we catch
    // the file being created by the agent after workspace setup.
    let ws_state_path = path.join(".workflow-state.json");
    use tauri::Manager;
    if let Ok(mut watcher) = app.state::<std::sync::Arc<std::sync::Mutex<crate::workflow_watcher::WorkflowStateWatcher>>>().inner().lock() {
        let state_arc = state.inner().clone();
        watcher.watch(
            workspace_id.clone(),
            ws_state_path,
            app.clone(),
            state_arc,
        );
    }

    tracing::info!(
        "Updated JJ workspace path for {}: {}",
        workspace_id,
        jj_workspace_path
    );
    Ok(ws_clone)
}

// ── List workspaces ──────────────────────────────────────────────────

#[tauri::command]
pub fn list_workspaces(
    repo_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<Vec<WorkspaceInfo>, String> {
    let state = state.lock().map_err(|e| e.to_string())?;
    Ok(state
        .workspaces
        .values()
        .filter(|w| w.repo_id == repo_id)
        .cloned()
        .collect())
}

// ── Remove workspace ─────────────────────────────────────────────────

#[tauri::command]
pub async fn remove_workspace(
    workspace_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    lsp_manager: State<'_, Arc<Mutex<crate::lsp::server::LspServerPool>>>,
) -> Result<(), String> {
    let mut st = state.lock().map_err(|e| e.to_string())?;

    // Kill agent if running
    if let Some(mut handle) = st.agents.remove(&workspace_id) {
        let _ = handle.child.kill();
        let _ = handle.child.wait();
    }

    // Kill all terminals for this workspace
    super::terminal::kill_workspace_terminals(&mut st.terminals, &workspace_id);

    let ws = st.workspaces.get(&workspace_id)
        .ok_or("Workspace not found")?;
    let repo_id = ws.repo_id.clone();
    let jj_path = ws.jj_workspace_path.clone();
    let feature_slug = ws.feature_slug.clone();
    let repo_path = st.repos.get(&repo_id).map(|r| r.path.clone());

    // Remove worktree from LSP servers
    if let Ok(mut mgr) = lsp_manager.lock() {
        mgr.remove_worktree(&repo_id, &ws.worktree_path);
    }

    // Delete workspace data (messages, sessions, images)
    st.delete_workspace_data(&workspace_id);
    st.workspaces.remove(&workspace_id);
    st.save_workspaces()?;

    // Drop the lock before doing filesystem / process work — both can be slow.
    drop(st);

    // Tear down the JJ workspace folder if one was created. Two steps:
    //   1. `jj workspace forget` from the main repo so jj's metadata stays consistent.
    //   2. `rm -rf` the folder.
    // Both are best-effort: if jj isn't installed or the folder is already gone
    // we still want the workspace gone from Korlap's POV.
    if let (Some(jj_path), Some(repo_path)) = (jj_path, repo_path.clone()) {
        let jj_canon = std::fs::canonicalize(&jj_path).unwrap_or_else(|_| jj_path.clone());
        let repo_canon = std::fs::canonicalize(&repo_path).unwrap_or_else(|_| repo_path.clone());

        // Safety: never delete the main repo, even if metadata is corrupt.
        if jj_canon == repo_canon {
            tracing::warn!(
                "Skipping JJ folder cleanup for {} — path equals main repo ({}). \
                 Workspace metadata was likely set incorrectly.",
                workspace_id,
                jj_path.display()
            );
        } else {
            // Step 1: jj workspace forget (run from main repo)
            let mut forget_cmd = std::process::Command::new("jj");
            forget_cmd.args(["workspace", "forget", &feature_slug]);
            forget_cmd.current_dir(&repo_path);
            crate::commands::helpers::inject_shell_env(&mut forget_cmd);
            match forget_cmd.output() {
                Ok(o) if o.status.success() => {
                    tracing::info!(
                        "jj workspace forget {} succeeded for {}",
                        feature_slug,
                        workspace_id
                    );
                }
                Ok(o) => {
                    let stderr = String::from_utf8_lossy(&o.stderr);
                    tracing::warn!(
                        "jj workspace forget failed (continuing with folder delete): {}",
                        stderr.trim()
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        "jj binary unavailable (continuing with folder delete): {}",
                        e
                    );
                }
            }

            // Step 2: delete the folder
            if jj_canon.exists() {
                if let Err(e) = std::fs::remove_dir_all(&jj_canon) {
                    tracing::warn!(
                        "Failed to remove JJ workspace folder {}: {}",
                        jj_canon.display(),
                        e
                    );
                } else {
                    tracing::info!(
                        "Removed JJ workspace folder {} for workspace {}",
                        jj_canon.display(),
                        workspace_id
                    );
                }
            }
        }
    }

    // Clean up workflow-state.json in the main repo: drop the feature entry
    // for this workspace's slug, and clear `active_feature` if it points at us.
    // Best-effort — corrupt or missing state files are non-fatal.
    if let Some(repo_path) = repo_path {
        let state_path = repo_path.join(".workflow-state.json");
        if state_path.exists() {
            match std::fs::read_to_string(&state_path) {
                Ok(data) => match serde_json::from_str::<serde_json::Value>(&data) {
                    Ok(mut v) => {
                        let mut mutated = false;
                        if let Some(features) = v.get_mut("features").and_then(|f| f.as_object_mut()) {
                            if features.remove(&feature_slug).is_some() {
                                mutated = true;
                            }
                        }
                        if v.get("active_feature")
                            .and_then(|s| s.as_str())
                            .map(|s| s == feature_slug)
                            .unwrap_or(false)
                        {
                            v["active_feature"] = serde_json::Value::Null;
                            mutated = true;
                        }
                        if mutated {
                            match serde_json::to_string_pretty(&v) {
                                Ok(out) => {
                                    if let Err(e) = std::fs::write(&state_path, out) {
                                        tracing::warn!(
                                            "Failed to write cleaned .workflow-state.json: {}",
                                            e
                                        );
                                    } else {
                                        tracing::info!(
                                            "Removed feature `{}` from {}",
                                            feature_slug,
                                            state_path.display()
                                        );
                                    }
                                }
                                Err(e) => {
                                    tracing::warn!("Failed to serialize cleaned state: {}", e);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            "Failed to parse {} (skipping cleanup): {}",
                            state_path.display(),
                            e
                        );
                    }
                },
                Err(e) => {
                    tracing::warn!("Failed to read {}: {}", state_path.display(), e);
                }
            }
        }
    }

    tracing::info!("Removed workspace {}", workspace_id);
    Ok(())
}

// ── Branch rename ────────────────────────────────────────────────────

#[tauri::command]
pub fn rename_branch(
    workspace_id: String,
    new_name: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<WorkspaceInfo, String> {
    let mut st = state.lock().map_err(|e| e.to_string())?;
    let ws = st.workspaces.get(&workspace_id)
        .ok_or("Workspace not found")?;

    let worktree_path = ws.worktree_path.clone();
    let fallback_branch = ws.branch.clone();

    crate::state::rename_git_branch(&worktree_path, &new_name, &fallback_branch)?;

    let ws = st.workspaces.get_mut(&workspace_id)
        .ok_or("Workspace not found")?;
    ws.branch = new_name.clone();
    ws.name = new_name;
    let ws_clone = ws.clone();
    st.save_workspaces()?;

    tracing::info!("Renamed workspace {} to {}", workspace_id, ws_clone.name);
    Ok(ws_clone)
}

// ── Workflow state read ──────────────────────────────────────────────

/// Read .workflow-state.json for a workspace and return the slice for its feature_slug.
/// Returns the full feature object with `phase`, `phase_status`, etc. Empty object on
/// missing file or feature so the frontend can fallback gracefully.
#[tauri::command]
pub fn get_workflow_state(
    workspace_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<serde_json::Value, String> {
    let (dir, slug) = {
        let st = state.lock().map_err(|e| e.to_string())?;
        let ws = st.workspaces.get(&workspace_id).ok_or("Workspace not found")?;
        let dir = ws.jj_workspace_path.clone().unwrap_or_else(|| ws.worktree_path.clone());
        (dir, ws.feature_slug.clone())
    };
    let workflow_state = match AppState::read_workflow_state(&dir) {
        Ok(v) => v,
        Err(_) => return Ok(serde_json::json!({})), // Missing file is non-fatal
    };
    let feature = workflow_state
        .get("features")
        .and_then(|f| f.as_object())
        .and_then(|m| m.get(&slug))
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    Ok(feature)
}

// ── Session management ──────────────────────────────────────────────

/// Drop the cached claude session_id for a workspace. Forces the next message
/// to start a fresh conversation. Used when phase advances make prior context stale.
#[tauri::command]
pub fn clear_session(
    workspace_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
) -> Result<(), String> {
    let mut st = state.lock().map_err(|e| e.to_string())?;
    st.session_ids.remove(&workspace_id);
    let _ = st.save_workspaces();
    Ok(())
}
