use crate::state::{AppState, RepoInfo};
use std::sync::{Arc, Mutex};
use tauri::State;
use uuid::Uuid;

use super::helpers::{detect_default_branch, repo_display_name};

#[derive(Clone, serde::Serialize)]
pub struct RepoDetail {
    #[serde(flatten)]
    pub info: RepoInfo,
    pub display_name: String,
    pub default_branch: String,
}

#[tauri::command]
pub async fn add_repo(path: String, state: State<'_, Arc<Mutex<AppState>>>, app: tauri::AppHandle) -> Result<RepoDetail, String> {
    let state = state.inner().clone();
    let path = std::path::PathBuf::from(&path);
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        register_repo(path, None, state, app_clone)
    })
    .await
    .map_err(|e| format!("Task failed: {}", e))?
}

#[tauri::command]
pub fn remove_repo(
    repo_id: String,
    state: State<'_, Arc<Mutex<AppState>>>,
    lsp_manager: State<'_, Arc<Mutex<crate::lsp::server::LspServerPool>>>,
) -> Result<(), String> {
    if let Ok(mut mgr) = lsp_manager.lock() {
        mgr.shutdown_repo(&repo_id);
    }

    let mut state = state.lock().map_err(|e| e.to_string())?;
    state.repos.remove(&repo_id).ok_or("Repo not found")?;
    state.workspaces.retain(|_, w| w.repo_id != repo_id);
    state.save_repos()?;
    Ok(())
}

#[tauri::command]
pub fn list_repos(state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<RepoDetail>, String> {
    let mut state = state.lock().map_err(|e| e.to_string())?;
    let mut details = Vec::new();
    let mut needs_save = false;
    let repo_ids: Vec<String> = state.repos.keys().cloned().collect();
    for id in &repo_ids {
        let repo = state.repos.get(id).unwrap();
        let default_branch = if let Some(ref branch) = repo.default_branch {
            branch.clone()
        } else {
            let branch = detect_default_branch(&repo.path).unwrap_or_default();
            let repo_mut = state.repos.get_mut(id).unwrap();
            repo_mut.default_branch = Some(branch.clone());
            needs_save = true;
            branch
        };
        let display_name = repo_display_name(&state.repos[id].path);
        details.push(RepoDetail {
            info: state.repos[id].clone(),
            display_name,
            default_branch,
        });
    }
    if needs_save {
        let _ = state.save_repos();
    }
    details.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    Ok(details)
}

/// Shared helper to register a repo in app state.
pub(super) fn register_repo(
    path: std::path::PathBuf,
    gh_profile: Option<String>,
    state: Arc<Mutex<AppState>>,
    app: tauri::AppHandle,
) -> Result<RepoDetail, String> {
    let path = path
        .canonicalize()
        .map_err(|e| format!("Invalid path: {}", e))?;

    // Check if this is a workflow workspace (master frndOS folder)
    let is_workflow = AppState::is_workflow_workspace(&path);
    let workflow_state_path = if is_workflow {
        Some(path.join(".workflow-state.json"))
    } else {
        // For non-workflow folders, require git repo
        AppState::is_git_repo(&path)?;
        None
    };

    let default_branch = if is_workflow {
        // Workflow master folders don't have a git branch
        String::new()
    } else {
        detect_default_branch(&path)?
    };
    let display_name = repo_display_name(&path);

    let mut st = state.lock().map_err(|e| e.to_string())?;

    // Deduplicate by path
    if let Some(existing_id) = st.repos.values().find(|r| r.path == path).map(|r| r.id.clone()) {
        if gh_profile.is_some() {
            if let Some(repo) = st.repos.get_mut(&existing_id) {
                repo.gh_profile = gh_profile;
            }
            st.save_repos()?;
        }
        let existing = st.repos[&existing_id].clone();
        return Ok(RepoDetail {
            info: existing,
            display_name,
            default_branch,
        });
    }

    let repo = RepoInfo {
        id: Uuid::new_v4().to_string(),
        path,
        gh_profile,
        default_branch: if !default_branch.is_empty() { Some(default_branch.clone()) } else { None },
        is_workflow_workspace: is_workflow,
        workflow_state_path,
    };

    st.repos.insert(repo.id.clone(), repo.clone());
    st.save_repos()?;

    // Start watching workflow state for phase sync
    if let Some(ws_path) = &repo.workflow_state_path {
        use tauri::Manager;
        let watcher = app.app_handle().state::<std::sync::Arc<std::sync::Mutex<crate::workflow_watcher::WorkflowStateWatcher>>>();
        let state_arc = state.clone();
        watcher.lock().unwrap().watch(
            repo.id.clone(),
            ws_path.clone(),
            app.app_handle().clone(),
            state_arc,
        );
    }

    tracing::info!("Registered repo {} at {} (workflow={})", repo.id, repo.path.display(), is_workflow);
    Ok(RepoDetail {
        info: repo,
        display_name,
        default_branch,
    })
}
