use crate::state::{AppState, WorkflowPhase};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::Emitter;

/// Watches `.workflow-state.json` for phase changes and updates the kanban.
/// Keeps a separate `RecommendedWatcher` per workspace — earlier versions
/// stored a single `Option<RecommendedWatcher>` and overwrote it on every
/// `watch()` call, which silently dropped previously-watched workspaces.
pub struct WorkflowStateWatcher {
    /// workspace_id → (watcher, watched_dir). Watcher is owned here; dropping
    /// it stops observation. Kept per-workspace so adding a second watcher
    /// doesn't kick out the first.
    watchers: HashMap<String, (RecommendedWatcher, PathBuf)>,
}

impl WorkflowStateWatcher {
    pub fn new() -> Self {
        Self {
            watchers: HashMap::new(),
        }
    }

    /// Start watching a workspace's `.workflow-state.json`.
    /// Watches the parent directory so we catch the file being created after
    /// the JJ workspace is set up.
    pub fn watch(
        &mut self,
        workspace_id: String,
        workflow_state_path: PathBuf,
        app: tauri::AppHandle,
        state: Arc<Mutex<AppState>>,
    ) {
        // Drop any prior watcher for this workspace before re-registering —
        // path may have changed (jj workspace re-bound).
        self.watchers.remove(&workspace_id);

        let watch_dir = workflow_state_path
            .parent()
            .unwrap_or(&workflow_state_path)
            .to_path_buf();
        if !watch_dir.exists() {
            tracing::warn!(
                "Skip workflow watch for {}: dir missing ({})",
                workspace_id,
                watch_dir.display()
            );
            return;
        }

        let workspace_id_clone = workspace_id.clone();
        let state_clone = state.clone();
        let app_clone = app.clone();
        let file_name = workflow_state_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| ".workflow-state.json".to_string());

        let watcher_result = RecommendedWatcher::new(
            move |result: Result<Event, notify::Error>| {
                let event = match result {
                    Ok(e) => e,
                    Err(_) => return,
                };
                let is_target_file = event.paths.iter().any(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy() == file_name)
                        .unwrap_or(false)
                });
                if !is_target_file {
                    return;
                }
                if !event.kind.is_modify() && !event.kind.is_create() {
                    return;
                }
                Self::sync_workflow_state(&workspace_id_clone, &state_clone, &app_clone);
            },
            notify::Config::default().with_poll_interval(std::time::Duration::from_secs(1)),
        );

        let mut watcher = match watcher_result {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("Failed to create watcher for {}: {}", workspace_id, e);
                return;
            }
        };

        if let Err(e) = watcher.watch(&watch_dir, RecursiveMode::NonRecursive) {
            tracing::warn!(
                "Failed to watch dir {}: {}",
                watch_dir.display(),
                e
            );
            return;
        }
        tracing::info!(
            "Watching workflow state dir for {}: {}",
            workspace_id,
            watch_dir.display()
        );
        self.watchers.insert(workspace_id, (watcher, watch_dir));
    }

    /// Stop watching a workspace's workflow state.
    pub fn unwatch(&mut self, workspace_id: &str) {
        self.watchers.remove(workspace_id);
    }

    /// Read .workflow-state.json for `workspace_id`, sync `phase` + `phase_status`
    /// into AppState, and emit `workflow-phase-changed` if anything changed.
    /// Pulled out into a free fn so it can be called both from the file-change
    /// callback and explicitly (e.g., on app startup).
    pub fn sync_workflow_state(
        workspace_id: &str,
        state: &Arc<Mutex<AppState>>,
        app: &tauri::AppHandle,
    ) {
        let mut st = match state.lock() {
            Ok(s) => s,
            Err(_) => return,
        };
        let ws_dir = match st.workspaces.get(workspace_id) {
            Some(ws) => ws
                .jj_workspace_path
                .clone()
                .unwrap_or_else(|| ws.worktree_path.clone()),
            None => return,
        };
        let state_json = match AppState::read_workflow_state(&ws_dir) {
            Ok(v) => v,
            Err(_) => return,
        };
        let features = match state_json.get("features").and_then(|f| f.as_object()) {
            Some(f) => f,
            None => return,
        };

        let mut emit_payloads: Vec<serde_json::Value> = Vec::new();
        let mut changed = false;
        for (slug, feature_val) in features {
            let phase_str = feature_val
                .get("phase")
                .and_then(|p| p.as_str())
                .unwrap_or("todo");
            let new_phase = WorkflowPhase::from_str(phase_str);
            let phase_status = feature_val
                .get("phase_status")
                .and_then(|p| p.as_str())
                .map(|s| s.to_string());

            for ws in st.workspaces.values_mut() {
                if ws.feature_slug != *slug {
                    continue;
                }
                let phase_changed = ws.phase != new_phase;
                let status_changed = ws.phase_status != phase_status;
                if phase_changed {
                    ws.phase = new_phase;
                }
                if status_changed {
                    ws.phase_status = phase_status.clone();
                }
                if phase_changed || status_changed {
                    tracing::info!(
                        "Synced workspace {} (slug={}): phase={} status={:?}",
                        ws.id, slug, phase_str, phase_status
                    );
                    emit_payloads.push(serde_json::json!({
                        "workspace_id": ws.id,
                        "phase": phase_str,
                        "phase_status": phase_status,
                    }));
                    changed = true;
                }
            }
        }
        if changed {
            let _ = st.save_workspaces();
        }
        drop(st);
        for payload in emit_payloads {
            let _ = app.emit("workflow-phase-changed", payload);
        }
    }
}
