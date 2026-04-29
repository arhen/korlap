<script lang="ts">
  import { open, confirm } from "@tauri-apps/plugin-dialog";
  import { listen } from "@tauri-apps/api/event";
  import { SvelteMap, SvelteSet } from "svelte/reactivity";
  import {
    addRepo,
    removeRepo,
    listRepos,
    bindWorkspace,
    discoverWorkspaces,
    advancePhase,
    updateJjWorkspacePath,
    createWorkspaceFromPr,
    createComboWorkspace,
    removeWorkspace,
    listWorkspaces,
    sendMessage,
    listModels,
    saveImage,
    onAgentStatus,
    onWorkspaceUpdated,
    onTodosChanged,
    stopAgent,
    renameBranch,
    getRepoSettings,
    getPrTemplate,
    getChangedFiles,
    readWorkspaceFile,
    gitCommit,
    gitPush,
    ghPrMerge,
    generateCommitMessage,
    updateFromBase,
    saveTodos,
    loadTodos,
    checkGhCli,
    ghAuthLogin,
    cancelGhAuthLogin,
    listGhRepos,
    cloneRepo,
    createGhRepo,
    setRepoProfile,
    checkRepoGhAccess,
    createStagingWorkspace,
    removeStagingWorkspace,
    getSystemResources,
    checkRequiredTools,
    type RequiredToolsCheck,
    validateFrndosRoot,
    prioritizeTodos,
    determineDependencies,
    interpretAutopilotCommand,
    type RepoDetail,
    type RepoSettings,
    type WorkspaceInfo,
    type WorkflowPhase,
    type TaskType,
    type AgentEvent,
    type PrStatus,
    type GhCliStatus,
    type GhRepoEntry,
    type AutopilotAction,
    suggestReplies,
    getPrReviewActivity,
    getWorkflowState,
    clearSession,
    killSetupAgent,
    detectPhaseCompletion,
    classifyAgentBlocker,
    regenerateHot,
    getContextMeta,
    checkInvariants,
    updateContextAfterMerge,
    lspStartServer,
    lspGetStatus,
    type ContextBuildStatus,
    type ProviderInfo,
    getWorkspaceProviderInfo,
    switchWorkspaceProvider,
    openFile,
  } from "$lib/ipc";
  import {
    addUserMessage,
    addAssistantMessage,
    addActionMessage,
    addTurnTokens,
    finalizeTurnTokens,
    loadPersistedMessages,
    clearWorkspaceData,
    setSending,
    sendingByWorkspace,
    getMessages,
  } from "$lib/stores/messages.svelte";
  import { onMount, tick } from "svelte";
  import TitleBar from "$lib/components/TitleBar.svelte";
  import Sidebar from "$lib/components/Sidebar.svelte";
  import WorkspacePanel, { type PanelTab } from "$lib/components/workspace/WorkspacePanel.svelte";
  import KanbanBoard from "$lib/components/kanban/KanbanBoard.svelte";
  import ReviewAlertBar from "$lib/components/ReviewAlertBar.svelte";
  import { type PastedImage, type ChatPanelApi } from "$lib/chat-utils";
  import type { Mention } from "$lib/components/chat/MentionInput.svelte";
  import RepoSettingsPanel from "$lib/components/RepoSettings.svelte";
  import SearchModal from "$lib/components/SearchModal.svelte";
  import DependencyGraph from "$lib/components/DependencyGraph.svelte";
  import FileBrowser from "$lib/components/workspace/FileBrowser.svelte";
  import TerminalView from "$lib/components/workspace/Terminal.svelte";
  import { closeRepoTerminal } from "$lib/ipc";
  import { Plus } from "lucide-svelte";
  import { type ReviewState } from "$lib/components/workspace/ReviewPill.svelte";
  import Toasts from "$lib/components/Toasts.svelte";
  import { addToast, removeToast } from "$lib/stores/toasts.svelte";
  import { DEFAULT_REVIEW_PROMPT } from "$lib/review-prompt";
  import {
    hydratePrStatusFromCache,
    removePrStatusCacheEntry,
    clearPrStatusCacheForRepo,
    refreshPrStatus as _refreshPrStatus,
    refreshChangeCounts as _refreshChangeCounts,
    refreshBaseUpdates as _refreshBaseUpdates,
  } from "$lib/pr-status";

  // ── State ──────────────────────────────────────────────

  let repos = $state<RepoDetail[]>([]);
  let workspaces = $state<WorkspaceInfo[]>([]);
  let activeRepo = $state<RepoDetail | null>(null);
  let selectedWsId = $state<string | null>(null);
  let activeTab = $state<PanelTab>("chat");
  let chatExpanded = $state(true);
  let terminalPaneVisible = $state(false);

  // App-wide LSP status tracking (keyed by server_id)
  let lspStatusMap = $state(new Map<string, { status: string; message: string; repo_id: string }>());
  let diffRefreshTrigger = $state(0);
  let showSettings = $state(false);
  let creatingWsId = $state<string | null>(null);
  let repoSettings = $state<RepoSettings | null>(null);
  let contextBuildStatus = $state<ContextBuildStatus>("not_built");
  let prStatusMap = new SvelteMap<string, PrStatus>();
  let changeCounts = new SvelteMap<string, { additions: number; deletions: number }>();
  let planModeByWorkspace = new SvelteMap<string, boolean>();
  let thinkingModeByWorkspace = new SvelteMap<string, boolean>();
  let modelByWorkspace = new SvelteMap<string, string>();
  let fileNavigatePath = $state<string | null>(null);
  let fileNavigateLine = $state<number | null>(null);
  let showSearchModal = $state(false);
  let chatPanelApis = new SvelteMap<string, ChatPanelApi>();
  let reviewByWorkspace = new SvelteMap<string, ReviewState>();
  let agentTaskByWorkspace = new SvelteMap<string, string>();
  let providerInfoByWorkspace = new SvelteMap<string, ProviderInfo>();
  let gitOpInProgress = new SvelteMap<string, boolean>();
  let baseBehindMap = new SvelteMap<string, number>();
  let updatingBranchMap = new SvelteMap<string, boolean>();
  let titleBarRef: TitleBar | undefined = $state();
  let wsPanelRef: WorkspacePanel | undefined = $state();
  let kanbanRef: KanbanBoard | undefined = $state();
  let repoDropdownIndex = $state(-1);

  // ── Autopilot state (per-repo) ──────────────────────────
  // TODO: remove after autopilot feature is merged
  const AUTOPILOT_BLACKLISTED_BRANCHES = new Set(["feat/autopilot-mode"]);

  let autopilotEnabled = $state(false);
  let autopilotEvaluating = $state(false);
  let autopilotPrioritizedIds = $state<string[]>([]);
  let autopilotPrioritizing = $state(false);
  let maxConcurrentAgents = $state(3);
  const MAX_AUTO_REVIEW_CYCLES = 5;
  const autoReviewCount = new SvelteMap<string, number>();
  /** Workspaces where autopilot already triggered phase advance — skip further advances until phase changes. */
  const autopilotPhaseAdvancing = new Set<string>();
  const autopilotErrorWs = new Set<string>();
  /** Workspaces that produced an approval prompt (plan mode) — shown as "Need Approval" in kanban. */
  const needsApprovalByWorkspace = new SvelteSet<string>();
  /** Workspaces flagged as needing human input (unanswerable question, PR ready-to-merge, etc). Value = reason. */
  const needsHumanByWorkspace = new SvelteMap<string, string>();
  /** Hash of last assistant text classified — re-classify when text changes (clears needs_human). */
  const lastClassifiedText = new SvelteMap<string, string>();
  /** ISO timestamp of last sync of PR review activity per workspace. */
  const lastPrSyncAt = new SvelteMap<string, string>();
  /** ms timestamp of last PR poll; gates 30s poll cadence. */
  const lastPrPolledAt = new SvelteMap<string, number>();
  /** Workspace IDs currently being acted on by autopilot (one action at a time per ws). */
  const autopilotInflight = new Set<string>();
  /** Workspace IDs autopilot has emitted a "picked up" announcement for since last toggle. */
  const autopilotAnnounced = new SvelteSet<string>();
  /** Count of failing-checks fix-prompts sent per workspace. Reset when checks pass or PR closes. */
  const prFixAttempts = new SvelteMap<string, number>();
  /** Max fix-prompt attempts before flagging needs_human (avoids quota-blocked / external-failure loops). */
  const PR_FIX_MAX_ATTEMPTS = 2;
  /** Workspaces blocked on a service-owner PR merge (PR open + checks not failing). */
  const needsMergeByWorkspace = $derived.by(() => {
    const out = new Set<string>();
    if (!autopilotEnabled) return out;
    for (const ws of workspaces) {
      if (ws.phase !== "pr_submission" && ws.phase !== "pr_review") continue;
      const pr = prStatusMap.get(ws.id);
      if (!pr || pr.state !== "open") continue;
      if (pr.checks === "failing") continue;
      out.add(ws.id);
    }
    return out;
  });
  /** Background ticker handle while autopilot is on. */
  let autopilotTickHandle: ReturnType<typeof setInterval> | null = null;
  const PR_POLL_INTERVAL_MS = 30_000;
  const AUTOPILOT_TICK_MS = 10_000;

  interface AutopilotEvent {
    id: string;
    time: number;
    type:
      | "spawn"
      | "auto_answer"
      | "review_start"
      | "review_done"
      | "pr_created"
      | "conflict_resolve"
      | "prioritized"
      | "staging_rebuild"
      | "user_command"
      | "orchestrator_response"
      | "error"
      | "needs_human"
      | "pr_polling"
      | "pr_feedback"
      | "pr_merged"
      | "phase_advance"
      | "continue"
      | "done";
    message: string;
    wsId?: string;
    wsName?: string;
  }
  let autopilotEvents = $state<AutopilotEvent[]>([]);

  function addAutopilotEvent(type: AutopilotEvent["type"], message: string, wsId?: string, wsName?: string) {
    // Prefer task title for the event panel label; fall back to workspace name,
    // then any caller-provided wsName, then nothing (renderer handles missing).
    let label = wsName;
    if (wsId) {
      const ws = workspaces.find(w => w.id === wsId);
      if (ws) label = ws.task_title ?? ws.name ?? wsName;
    }
    autopilotEvents.push({ id: crypto.randomUUID(), time: Date.now(), type, message, wsId, wsName: label });
    if (autopilotEvents.length > 200) autopilotEvents.splice(0, autopilotEvents.length - 200);
  }

  // ── Dependency graph overlay ─────────────────────────────
  let showDepGraph = $state(false);
  $effect(() => { if (!autopilotEnabled) showDepGraph = false; });

  // ── Staging state ──────────────────────────────────────
  let stagingWsId = $state<string | null>(null);
  let stagingError = $state<string | null>(null);
  let rebuildingStaging = $state(false);
  let stagingMergedBranches = $state<string[]>([]);
  let stagingConflictingBranches = $state<string[]>([]);

  // ── Per-repo autopilot persistence ─────────────────────
  // Saves/restores autopilot + staging state when switching repos so each repo
  // has its own independent autopilot lifecycle.
  interface SavedAutopilotState {
    enabled: boolean;
    evaluating: boolean;
    prioritizedIds: string[];
    prioritizing: boolean;
    events: AutopilotEvent[];
    stagingWsId: string | null;
    stagingError: string | null;
    rebuildingStaging: boolean;
    stagingMergedBranches: string[];
    stagingConflictingBranches: string[];
    needsHuman: Array<[string, string]>;
    lastClassifiedText: Array<[string, string]>;
    lastPrSyncAt: Array<[string, string]>;
  }
  const autopilotByRepo = new Map<string, SavedAutopilotState>();

  function saveAutopilotForRepo(repoId: string) {
    autopilotByRepo.set(repoId, {
      enabled: autopilotEnabled,
      evaluating: autopilotEvaluating,
      prioritizedIds: [...autopilotPrioritizedIds],
      prioritizing: autopilotPrioritizing,
      events: [...autopilotEvents],
      stagingWsId,
      stagingError,
      rebuildingStaging,
      stagingMergedBranches: [...stagingMergedBranches],
      stagingConflictingBranches: [...stagingConflictingBranches],
      needsHuman: [...needsHumanByWorkspace.entries()],
      lastClassifiedText: [...lastClassifiedText.entries()],
      lastPrSyncAt: [...lastPrSyncAt.entries()],
    });
  }

  function restoreAutopilotForRepo(repoId: string) {
    const saved = autopilotByRepo.get(repoId);
    if (saved) {
      autopilotEnabled = saved.enabled;
      autopilotEvaluating = saved.evaluating;
      autopilotPrioritizedIds = saved.prioritizedIds;
      autopilotPrioritizing = saved.prioritizing;
      autopilotEvents = saved.events;
      stagingWsId = saved.stagingWsId;
      stagingError = saved.stagingError;
      rebuildingStaging = saved.rebuildingStaging;
      stagingMergedBranches = saved.stagingMergedBranches;
      stagingConflictingBranches = saved.stagingConflictingBranches;
      needsHumanByWorkspace.clear();
      for (const [k, v] of saved.needsHuman) needsHumanByWorkspace.set(k, v);
      lastClassifiedText.clear();
      for (const [k, v] of saved.lastClassifiedText) lastClassifiedText.set(k, v);
      lastPrSyncAt.clear();
      for (const [k, v] of saved.lastPrSyncAt) lastPrSyncAt.set(k, v);
    } else {
      autopilotEnabled = false;
      autopilotEvaluating = false;
      autopilotPrioritizedIds = [];
      autopilotPrioritizing = false;
      autopilotEvents = [];
      stagingWsId = null;
      stagingError = null;
      rebuildingStaging = false;
      stagingMergedBranches = [];
      stagingConflictingBranches = [];
      needsHumanByWorkspace.clear();
      lastClassifiedText.clear();
      lastPrSyncAt.clear();
      lastPrPolledAt.clear();
    }
  }

  // ── Home screen state ──────────────────────────────────
  let ghStatus = $state<GhCliStatus | null>(null);
  let selectedProfile = $state<string | null>(null);
  let ghRepos = $state<GhRepoEntry[]>([]);
  let repoSearch = $state("");
  let loadingRepos = $state(false);
  let cloning = $state(false);
  let ghCheckLoading = $state(true);
  let ghAuthInProgress = $state(false);
  let ghAuthCode = $state<string | null>(null);
  let ghSearchTriggered = $state(false);
  let showCreateForm = $state(false);
  let createName = $state("");
  let createPrivate = $state(true);
  let createDescription = $state("");
  let createReadme = $state(true);
  let creating = $state(false);

  let searchDebounceTimer: ReturnType<typeof setTimeout> | undefined;

  // Filtered local repos based on search
  let filteredRepos = $derived(
    repoSearch
      ? repos.filter((r) => {
          const q = repoSearch.toLowerCase();
          return r.display_name.toLowerCase().includes(q) || r.path.toLowerCase().includes(q);
        })
      : repos,
  );

  // GitHub results excluding repos already added locally (match by name)
  let filteredGhRepos = $derived(
    ghRepos.filter((gh) => {
      const ghName = gh.full_name.split("/").pop()?.toLowerCase() ?? "";
      return !repos.some((r) => r.display_name.toLowerCase() === ghName);
    }),
  );

  let toolsCheck = $state<RequiredToolsCheck | null>(null);
  const statusGhOk = $derived(!!(ghStatus?.installed && ghStatus?.authenticated));
  const statusGitOk = $derived(toolsCheck?.tools.find(t => t.name === "git")?.installed ?? false);
  const statusGhCliOk = $derived(toolsCheck?.tools.find(t => t.name === "gh")?.installed ?? false);
  const statusLarkOk = $derived(toolsCheck?.tools.find(t => t.name === "lark-cli")?.installed ?? false);
  const statusClaudeOk = $derived(toolsCheck?.tools.find(t => t.name === "claude")?.installed ?? false);

  async function refreshToolsCheck() {
    try {
      toolsCheck = await checkRequiredTools();
    } catch (e) {
      console.warn("checkRequiredTools failed:", e);
    }
  }

  async function checkGhStatus() {
    ghCheckLoading = true;
    try {
      ghStatus = await checkGhCli();
      // Single-account mode: always use the first profile.
      if (ghStatus.profiles.length > 0) {
        selectedProfile = ghStatus.profiles[0].login;
      }
      // Auto-detect profiles for existing repos that don't have one
      if (ghStatus.authenticated) {
        bindProfilesForExistingRepos(ghStatus.profiles);
      }
    } catch (e) {
      addToast(String(e));
    } finally {
      ghCheckLoading = false;
    }
  }

  async function handleGhLogin() {
    ghAuthInProgress = true;
    ghAuthCode = null;
    let unlisten: (() => void) | undefined;
    try {
      unlisten = await listen<string>("gh-auth-code", (e) => {
        ghAuthCode = e.payload;
      });
      await ghAuthLogin();
      await checkGhStatus();
    } catch (e) {
      addToast(String(e));
    } finally {
      ghAuthInProgress = false;
      ghAuthCode = null;
      unlisten?.();
    }
  }

  async function bindProfilesForExistingRepos(profiles: { login: string }[]) {
    const logins = profiles.map((p) => p.login);
    const unbound = repos.filter((r) => !r.gh_profile);
    if (unbound.length === 0) return;

    const results = await Promise.allSettled(
      unbound.map(async (repo) => {
        const matchedLogin = await checkRepoGhAccess(repo.path, logins);
        if (matchedLogin) {
          await setRepoProfile(repo.id, matchedLogin);
          repo.gh_profile = matchedLogin;
          return true;
        }
        return false;
      }),
    );

    const anyChanged = results.some((r) => r.status === "fulfilled" && r.value);
    if (anyChanged) repos = [...repos];

    for (const r of results) {
      if (r.status === "rejected") {
        addToast(`Failed to check GitHub access: ${r.reason}`);
      }
    }
  }

  async function fetchGhRepos(search?: string) {
    if (!selectedProfile) return;
    loadingRepos = true;
    ghSearchTriggered = true;
    try {
      ghRepos = await listGhRepos(selectedProfile, search);
    } catch (e) {
      addToast(String(e));
    } finally {
      loadingRepos = false;
    }
  }

  function handleRepoSearch(value: string) {
    repoSearch = value;
    clearTimeout(searchDebounceTimer);
    if (selectedProfile && value) {
      searchDebounceTimer = setTimeout(() => {
        loadingRepos = true;
        fetchGhRepos(value);
      }, 400);
    } else if (!value) {
      ghRepos = [];
      ghSearchTriggered = false;
      loadingRepos = false;
    }
  }

  async function handleCloneRepo(repo: GhRepoEntry) {
    if (!selectedProfile) return;
    cloning = true;
    try {
      const repoName = repo.full_name.split("/").pop() ?? repo.full_name;
      const result = await cloneRepo(repo.clone_url, repoName, selectedProfile);
      if (!repos.find((r) => r.id === result.id)) {
        repos = [...repos, result];
      }
      await selectRepo(result);
    } catch (e) {
      addToast(String(e));
    } finally {
      cloning = false;
    }
  }

  async function handleCreateRepo() {
    if (!selectedProfile || !createName.trim()) return;
    const name = createName.trim();
    const description = createDescription.trim() || null;
    const isPrivate = createPrivate;
    const readme = createReadme;
    const profile = selectedProfile;

    // Close form immediately so the UI isn't blocked
    showCreateForm = false;
    createName = "";
    createDescription = "";
    creating = true;

    const toastId = addToast(`Creating "${name}"...`, "info", 0);

    try {
      const result = await createGhRepo(
        { name, private: isPrivate, description, add_readme: readme },
        profile,
      );
      removeToast(toastId);
      addToast(`Repository "${name}" created`, "success");
      if (!repos.find((r) => r.id === result.id)) {
        repos = [...repos, result];
      }
      await selectRepo(result);
    } catch (e) {
      removeToast(toastId);
      addToast(String(e));
    } finally {
      creating = false;
    }
  }

  async function handleOpenRepoWithProfile() {
    try {
      const selected = await open({
        directory: true,
        title: "Open a frndos root folder",
      });
      if (!selected) return;

      // Restrict to frndos meta-repos (.agentic-workflows marker or service dirs).
      const validation = await validateFrndosRoot(selected);
      if (!validation.valid) {
        addToast(validation.reason || "Folder is not a frndos root");
        return;
      }
      // Reject duplicates by canonical path
      if (repos.some((r) => r.path === selected)) {
        addToast("This folder is already added");
        return;
      }

      // Add the folder — backend will accept it if it's a git repo OR has .workflow-state.json
      const repo = await addRepo(selected);

      // Bind GitHub profile only for actual git repos (not workflow master folders)
      if (selectedProfile && !repo.is_workflow_workspace) {
        try { await setRepoProfile(repo.id, selectedProfile); } catch {}
        repo.gh_profile = selectedProfile;
      }
      if (!repos.find((r) => r.id === repo.id)) {
        repos = [...repos, repo];
      }
      await selectRepo(repo);
    } catch (e) {
      addToast(String(e));
    }
  }

  async function handleRemoveRepoFromHome(repoId: string) {
    try {
      await removeRepo(repoId);
      repos = repos.filter((r) => r.id !== repoId);
    } catch (e) {
      addToast(String(e));
    }
  }

  // ── App mode + Todos ────────────────────────────────────
  type AppMode = "work" | "plan";
  let appMode = $state<AppMode>("plan");

  // ── Plan sub-views (kanban / files / terminal) ─────────
  type PlanView = "kanban" | "files" | "terminal";
  let planView = $state<PlanView>("kanban");

  interface PlanTerminalTab {
    id: string;
    label: string;
  }
  let planTerminalTabs = $state<PlanTerminalTab[]>([]);
  let planActiveTerminalTab = $state<string | null>(null);
  let planTerminalCounter = $state(0);

  function addPlanTerminalTab() {
    const count = ++planTerminalCounter;
    const id = crypto.randomUUID();
    planTerminalTabs = [...planTerminalTabs, { id, label: `Terminal ${count}` }];
    planActiveTerminalTab = id;
  }

  function removePlanTerminalTab(tabId: string) {
    if (planTerminalTabs.length <= 1) return;
    const idx = planTerminalTabs.findIndex((t) => t.id === tabId);
    if (idx === -1) return;
    planTerminalTabs = planTerminalTabs.filter((t) => t.id !== tabId);
    if (activeRepo) closeRepoTerminal(activeRepo.id, tabId).catch(() => {});
    if (planActiveTerminalTab === tabId) {
      const newIdx = Math.min(idx, planTerminalTabs.length - 1);
      planActiveTerminalTab = planTerminalTabs[newIdx].id;
    }
  }

  function cleanupPlanTerminals() {
    for (const tab of planTerminalTabs) {
      if (activeRepo) closeRepoTerminal(activeRepo.id, tab.id).catch(() => {});
    }
    planTerminalTabs = [];
    planActiveTerminalTab = null;
    planTerminalCounter = 0;
  }

  // Lazy-init first terminal tab when switching to terminal view
  $effect(() => {
    if (planView === "terminal" && planTerminalTabs.length === 0) {
      addPlanTerminalTab();
    }
  });

  interface TodoItem {
    id: string;
    repo_id: string;
    title: string;
    description: string;
    imagePaths?: string[];
    mentionPaths?: string[];
    planMode?: boolean;
    thinkingMode?: boolean;
    model?: string;
    ready?: boolean;
    depends_on?: string[];
    created_at: number;
    taskType?: TaskType;
    prdUrl?: string;
  }
  let todos = $state<TodoItem[]>([]);

  // ── Message queue ──────────────────────────────────────
  interface QueuedMessage {
    id: string;
    prompt: string;        // raw user text (for display in queue UI)
    fullPrompt: string;    // expanded prompt (with context blocks, image refs)
    images: PastedImage[];
    imageDataUrls?: string[];
    mentions: Mention[];
    msgMentions?: { type: "file" | "folder"; path: string; displayName: string }[];
    planMode: boolean;
    thinkingMode: boolean;
    model: string;
    actionLabel?: string;
    hidden?: boolean;      // hide user message from chat (e.g. auto-sent TODO prompts)
  }
  const queueByWorkspace = new SvelteMap<string, QueuedMessage[]>();
  /** Set to true by Channel `done` event; checked by `agent-status: waiting` to trigger drain. */
  const pendingDrain = new SvelteMap<string, boolean>();

  let selectedWs = $derived(workspaces.find((w) => w.id === selectedWsId));
  let reviewingWsIds = $derived(
    new Set([...reviewByWorkspace.entries()].filter(([, r]) => r.status === "running").map(([id]) => id)),
  );
  let activeWorkspaces = $derived(
    [...workspaces].filter((ws) => ws.id !== stagingWsId).sort((a, b) => a.created_at - b.created_at),
  );

  // ── Kanban derived state ────────────────────────────────
  let todoItems = $derived(todos.filter((t) => t.repo_id === activeRepo?.id));
  let inProgressWs = $derived(
    activeWorkspaces.filter((ws) => {
      const pr = prStatusMap.get(ws.id);
      return !pr || pr.state === "none";
    }),
  );
  let reviewWs = $derived(
    activeWorkspaces.filter((ws) => prStatusMap.get(ws.id)?.state === "open"),
  );
  let doneWs = $derived(
    activeWorkspaces.filter((ws) => prStatusMap.get(ws.id)?.state === "merged"),
  );
  // Review alert: show completed reviews (not running ones)
  let completedReviewWs = $derived(
    reviewWs.filter((ws) => reviewByWorkspace.get(ws.id)?.status === "complete"),
  );
  let reviewAlertWs = $derived(completedReviewWs.length > 0 ? completedReviewWs[0] : null);
  let reviewAlertMore = $derived(Math.max(0, completedReviewWs.length - 1));

  // ── Lifecycle ──────────────────────────────────────────

  onMount(() => {
    let unlistenStatus: (() => void) | undefined;
    let unlistenWsUpdate: (() => void) | undefined;
    let unlistenTodos: (() => void) | undefined;
    let unlistenPhase: (() => void) | undefined;

    (async () => {
      listModels(undefined).catch(() => {}); // pre-populate model cache
      listRepos().then((r) => {
        repos = r;
        if (r.length > 0) selectRepo(r[0]);
      }).catch((e) => { addToast(String(e)); });

      // Check GitHub CLI + required tools for onboarding
      checkGhStatus();
      refreshToolsCheck();

      unlistenStatus = await onAgentStatus((event) => {
        const isReviewing = reviewByWorkspace.has(event.workspace_id);
        const ws = workspaces.find((w) => w.id === event.workspace_id);
        // Suppress "running" for reviewing workspaces; let "waiting" through
        if (ws && !(isReviewing && event.status === "running")) {
          ws.status = event.status as WorkspaceInfo["status"];
        }
        if (event.status === "waiting" && !isReviewing) {
          setSending(event.workspace_id, false);
          if (pendingDrain.get(event.workspace_id)) {
            pendingDrain.delete(event.workspace_id);
            drainQueue(event.workspace_id);
          }
          // Agent finished — check if base branch moved ahead while it was working
          refreshBaseUpdates(event.workspace_id);
        }
      });

      unlistenWsUpdate = await onWorkspaceUpdated((updated) => {
        const idx = workspaces.findIndex((w) => w.id === updated.id);
        if (idx >= 0) {
          workspaces[idx] = updated;
        }
      });

      unlistenTodos = await onTodosChanged(({ repo_id }) => {
        if (activeRepo && repo_id === activeRepo.id) {
          loadTodos(repo_id).then((raw) => {
            todos = (raw as TodoItem[]) ?? [];
          }).catch(() => {});
        }
      });

      // Workflow phase + status changes from .workflow-state.json watcher
      unlistenPhase = await listen<{ workspace_id: string; phase: string; phase_status?: string | null }>("workflow-phase-changed", (e) => {
        const idx = workspaces.findIndex((w) => w.id === e.payload.workspace_id);
        if (idx >= 0) {
          // Replace the workspace object so Svelte detects the change reactively
          // (phase + phase_status mutated together).
          workspaces[idx] = {
            ...workspaces[idx],
            phase: e.payload.phase as WorkflowPhase,
            phase_status: e.payload.phase_status ?? null,
          };
        }
      });

      // LSP server lifecycle events → status bar + toast notifications
      const lspStartToasts = new Map<string, string>();
      const unlistenLsp = await listen<{ repo_id?: string; server_id: string; status: string; message: string }>("lsp-status", (e) => {
        const { repo_id, server_id, status, message } = e.payload;
        // Update app-wide status bar
        const next = new Map(lspStatusMap);
        next.set(server_id, { status, message, repo_id: repo_id ?? "" });
        lspStatusMap = next;

        // Toast for transitions
        if (status === "starting") {
          const tid = addToast(message, "info", 60_000);
          lspStartToasts.set(server_id, tid);
        } else if (status === "ready") {
          const prev = lspStartToasts.get(server_id);
          if (prev) { removeToast(prev); lspStartToasts.delete(server_id); }
          addToast(message, "success");
        } else if (status === "error") {
          const prev = lspStartToasts.get(server_id);
          if (prev) { removeToast(prev); lspStartToasts.delete(server_id); }
          addToast(message, "error");
        } else if (status === "stopped") {
          const prev = lspStartToasts.get(server_id);
          if (prev) { removeToast(prev); lspStartToasts.delete(server_id); }
          addToast(message, "info");
        }
      });

      // Populate status bar with already-running servers (events may have fired before mount)
      lspGetStatus().then((servers) => {
        if (servers.length > 0) {
          const next = new Map(lspStatusMap);
          for (const s of servers) {
            next.set(s.server_id, { status: s.status, message: `${s.server_id} ${s.status}`, repo_id: s.repo_id ?? "" });
          }
          lspStatusMap = next;
        }
      }).catch(() => {});
    })();

    function handleKeydown(e: KeyboardEvent) {
      const mod = e.metaKey || e.ctrlKey;

      // ── Repo dropdown open: arrows, enter, number keys, escape ──
      if (titleBarRef?.isRepoDropdownOpen()) {
        if (e.key === "Escape") {
          e.preventDefault();
          titleBarRef.closeRepoDropdown();
          repoDropdownIndex = -1;
          return;
        }
        if (e.key === "ArrowDown") {
          e.preventDefault();
          repoDropdownIndex = Math.min(repoDropdownIndex + 1, repos.length);
          return;
        }
        if (e.key === "ArrowUp") {
          e.preventDefault();
          repoDropdownIndex = Math.max(repoDropdownIndex - 1, 0);
          return;
        }
        if (e.key === "Enter" && repoDropdownIndex >= 0) {
          e.preventDefault();
          if (repoDropdownIndex < repos.length) {
            selectRepo(repos[repoDropdownIndex]);
          } else {
            activeRepo = null;
          }
          titleBarRef.closeRepoDropdown();
          repoDropdownIndex = -1;
          return;
        }
        if (!mod && e.key >= "1" && e.key <= "9") {
          e.preventDefault();
          const idx = parseInt(e.key) - 1;
          if (idx < repos.length) {
            selectRepo(repos[idx]);
          }
          titleBarRef.closeRepoDropdown();
          repoDropdownIndex = -1;
          return;
        }
        if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
          e.preventDefault();
          return;
        }
      }

      if (!mod) return;

      const target = e.target as HTMLElement;
      const tag = target?.tagName;
      const inInput = tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable;

      switch (e.key) {
        case ",":
          e.preventDefault();
          if (activeRepo) showSettings = !showSettings;
          break;
        case "e":
          e.preventDefault();
          repoDropdownIndex = -1;
          titleBarRef?.toggleRepoDropdown();
          break;
        case "n":
          e.preventDefault();
          if (appMode === "plan" && planView === "kanban") {
            kanbanRef?.openNewTask();
          } else {
            handleNewWorkspace();
          }
          break;
        case "w":
          e.preventDefault();
          if (selectedWsId) handleRemove(selectedWsId);
          break;
        case "f":
          if (e.shiftKey && selectedWsId && appMode === "work") {
            e.preventDefault();
            showSearchModal = true;
          }
          break;
        case "1":
          e.preventDefault();
          if (appMode === "plan") { planView = "kanban"; }
          else { appMode = "plan"; planView = "kanban"; }
          break;
        case "2":
          e.preventDefault();
          appMode = "plan";
          planView = "files";
          break;
        case "3":
          e.preventDefault();
          appMode = "plan";
          planView = "terminal";
          tick().then(() => {
            const textarea = document.querySelector(".plan-terminal-layer.visible .xterm-helper-textarea") as HTMLTextAreaElement;
            textarea?.focus();
          });
          break;
        case "4":
          e.preventDefault();
          autopilotEnabled = !autopilotEnabled;
          if (autopilotEnabled) onAutopilotActivated();
          else onAutopilotDeactivated();
          break;
        case "r":
          if (e.shiftKey && !inInput) {
            e.preventDefault();
            if (appMode === "work") {
              wsPanelRef?.triggerRun();
            } else {
              titleBarRef?.triggerRun();
            }
          } else if (!inInput && selectedWsId && appMode === "work") {
            e.preventDefault();
            handleReview();
          }
          break;
        case "m":
          if (!inInput && selectedWsId && appMode === "work") {
            e.preventDefault();
            handlePrAction();
          }
          break;
        case "u":
          if (!inInput && selectedWsId && appMode === "work") {
            e.preventDefault();
            handleUpdateBranch();
          }
          break;
        case "`":
          if (appMode === "work") {
            e.preventDefault();
            terminalPaneVisible = !terminalPaneVisible;
          }
          break;
        case "j":
          if (appMode === "work") {
            e.preventDefault();
            chatExpanded = !chatExpanded;
            if (chatExpanded && selectedWsId) {
              tick().then(() => chatPanelApis.get(selectedWsId!)?.focusInput());
            }
          }
          break;
      }
    }

    window.addEventListener("keydown", handleKeydown);

    // Poll PR status every 5s for workspaces that have a PR open
    const prPollInterval = setInterval(async () => {
      let anyChanged = false;
      for (const [wsId, pr] of prStatusMap) {
        if (pr.state === "open") {
          const changed = await refreshPrStatus(wsId);
          if (changed) anyChanged = true;
        }
      }
      if (anyChanged && autopilotEnabled) evaluateAutopilot();
    }, 5_000);

    // Check base branch updates every 60s for the selected workspace.
    // Lighter touch than PR polling since it involves a `git fetch`.
    const basePollInterval = setInterval(() => {
      if (selectedWsId) refreshBaseUpdates(selectedWsId);
    }, 60_000);

    return () => {
      unlistenStatus?.();
      unlistenWsUpdate?.();
      unlistenTodos?.();
      unlistenPhase?.();
      clearInterval(prPollInterval);
      clearInterval(basePollInterval);
      window.removeEventListener("keydown", handleKeydown);
    };
  });

  // ── Handlers ───────────────────────────────────────────

  function selectRepo(repo: RepoDetail) {
    if (activeRepo?.id === repo.id) return;

    // Clean up plan-mode terminals for the repo we're leaving
    cleanupPlanTerminals();
    planView = "kanban";

    // Save autopilot state for the repo we're leaving
    if (activeRepo) {
      saveAutopilotForRepo(activeRepo.id);
    }

    activeRepo = repo;
    selectedWsId = null;
    appMode = "plan";
    showSettings = false;

    // Restore autopilot state for the repo we're entering
    restoreAutopilotForRepo(repo.id);

    listWorkspaces(repo.id).then((ws) => {
      workspaces = ws;
      // Hydrate PR statuses from cache immediately so cards render in correct columns
      hydratePrStatusFromCache(ws.map((w) => w.id), prStatusMap);
      ws.forEach((w) => loadPersistedMessages(w.id));
      ws.forEach((w) => {
        refreshChangeCounts(w.id);
        refreshPrStatus(w.id);
        // Load provider info per workspace (non-blocking)
        getWorkspaceProviderInfo(w.id).then((info) => {
          providerInfoByWorkspace.set(w.id, info);
        }).catch(() => {});
      });
    }).catch((e) => { addToast(String(e)); });

    // Discover workflow workspaces if this is a workflow repo
    if (repo.is_workflow_workspace) {
      discoverWorkspaces(repo.id).then((workflowWs) => {
        // Merge discovered workflow workspaces with existing ones
        for (const ws of workflowWs) {
          const existing = workspaces.find((w) => w.feature_slug === ws.feature_slug);
          if (!existing) {
            workspaces.push(ws);
            loadPersistedMessages(ws.id);
          } else {
            // Update phase from workflow state
            existing.phase = ws.phase;
            existing.task_type = ws.task_type;
            existing.prd_url = ws.prd_url;
            existing.skip_wireframe = ws.skip_wireframe;
          }
        }
      }).catch(() => {});
    }

    getRepoSettings(repo.id).then((s) => { repoSettings = s; }).catch(() => {});

    // Regenerate hot context (non-blocking, non-fatal)
    regenerateHot(repo.id).catch(() => {});

    // Load knowledge base status
    getContextMeta(repo.id).then((m) => { contextBuildStatus = m.build_status; }).catch(() => {});

    loadTodos(repo.id).then((raw) => {
      todos = (raw as TodoItem[]) ?? [];
    }).catch(() => { todos = []; });
  }

  async function handleRemoveRepo() {
    if (!activeRepo) return;
    const repoId = activeRepo.id;


    try {
      await removeRepo(repoId);
      showSettings = false;
      const removedWsIds = workspaces.map((w) => w.id);
      repos = repos.filter((r) => r.id !== repoId);
      workspaces = [];
      selectedWsId = null;
      sendingByWorkspace.clear();
      prStatusMap.clear();
      clearPrStatusCacheForRepo(removedWsIds);
      changeCounts.clear();
      baseBehindMap.clear();
      updatingBranchMap.clear();
      planModeByWorkspace.clear();
      thinkingModeByWorkspace.clear();
      modelByWorkspace.clear();
      agentTaskByWorkspace.clear();
      autopilotByRepo.delete(repoId);
      todos = [];
      activeRepo = repos.length > 0 ? repos[0] : null;
      if (activeRepo) selectRepo(activeRepo);
    } catch (e) {
      addToast(String(e));
    }
  }

  function handleNewWorkspace() {
    if (!activeRepo || creatingWsId) return;


    const tempId = `creating-${crypto.randomUUID()}`;
    const repoId = activeRepo.id;
    const placeholder: WorkspaceInfo = {
      id: tempId,
      name: "Creating...",
      branch: "",
      worktree_path: "",
      repo_id: repoId,
      gh_profile: null,
      status: "waiting",
      created_at: Date.now() / 1000,
      phase: "prd_creation",
      task_type: "feature",
      skip_wireframe: false,
      feature_slug: "",
    };
    creatingWsId = tempId;
    workspaces.push(placeholder);
    selectWorkspace(tempId);
    chatExpanded = true;
    // Handler returns here. Browser paints the placeholder.

    bindWorkspace({
      repoId,
      featureSlug: `workspace-${Date.now()}`,
      taskTitle: "New workspace",
      taskType: "feature",
      skipWireframe: false,
    }).then((ws) => {
      const idx = workspaces.findIndex((w) => w.id === tempId);
      if (idx >= 0) workspaces[idx] = ws;
      selectedWsId = ws.id;
      creatingWsId = null;
    }).catch((e) => {
      const failIdx = workspaces.findIndex((w) => w.id === tempId);
      if (failIdx >= 0) workspaces.splice(failIdx, 1);
      if (selectedWsId === tempId) selectedWsId = null;
      creatingWsId = null;
      addToast(String(e));
    });
  }

  function handleManualCheckout(data: { branchName: string; description: string }) {
    if (!activeRepo || creatingWsId) return;

    const repoId = activeRepo.id;
    const tempId = `creating-${crypto.randomUUID()}`;
    const placeholder: WorkspaceInfo = {
      id: tempId,
      name: data.branchName,
      branch: data.branchName,
      worktree_path: "",
      repo_id: repoId,
      gh_profile: null,
      status: "waiting",
      created_at: Date.now() / 1000,
      task_description: data.description || null,
      phase: "implementation",
      task_type: "feature",
      skip_wireframe: false,
      feature_slug: data.branchName,
    };
    creatingWsId = tempId;
    workspaces.push(placeholder);
    selectWorkspace(tempId);
    appMode = "work";
    chatExpanded = true;

    bindWorkspace({
      repoId,
      featureSlug: data.branchName,
      taskTitle: data.branchName,
      taskDescription: data.description || undefined,
      taskType: "feature",
      skipWireframe: false,
    })
      .then((ws) => {
        const idx = workspaces.findIndex((w) => w.id === tempId);
        if (idx >= 0) workspaces[idx] = ws;
        selectedWsId = ws.id;
        creatingWsId = null;
      })
      .catch((e) => {
        const failIdx = workspaces.findIndex((w) => w.id === tempId);
        if (failIdx >= 0) workspaces.splice(failIdx, 1);
        if (selectedWsId === tempId) selectedWsId = null;
        creatingWsId = null;
        addToast(String(e));
      });
  }

  function handlePrCheckout(prNumber: number) {
    if (!activeRepo || creatingWsId) return;

    const repoId = activeRepo.id;
    const tempId = `creating-${crypto.randomUUID()}`;
    const placeholder: WorkspaceInfo = {
      id: tempId,
      name: `PR #${prNumber}`,
      branch: "",
      worktree_path: "",
      repo_id: repoId,
      gh_profile: null,
      status: "waiting",
      created_at: Date.now() / 1000,
      task_title: `Review PR #${prNumber}`,
      phase: "implementation",
      task_type: "feature",
      skip_wireframe: false,
      feature_slug: `pr-${prNumber}`,
    };
    creatingWsId = tempId;
    workspaces.push(placeholder);
    selectWorkspace(tempId);
    appMode = "work";
    chatExpanded = true;

    createWorkspaceFromPr(repoId, prNumber)
      .then((ws) => {
        const idx = workspaces.findIndex((w) => w.id === tempId);
        if (idx >= 0) workspaces[idx] = ws;
        selectedWsId = ws.id;
        creatingWsId = null;
      })
      .catch((e) => {
        const failIdx = workspaces.findIndex((w) => w.id === tempId);
        if (failIdx >= 0) workspaces.splice(failIdx, 1);
        if (selectedWsId === tempId) selectedWsId = null;
        creatingWsId = null;
        addToast(String(e));
      });
  }

  function handleComboCheckout(prNumbers: number[]) {
    if (!activeRepo || creatingWsId) return;

    const repoId = activeRepo.id;
    const tempId = `creating-${crypto.randomUUID()}`;
    const label = prNumbers.map((n) => `#${n}`).join(" + ");
    const placeholder: WorkspaceInfo = {
      id: tempId,
      name: `Combo (${prNumbers.length} PRs)`,
      branch: "",
      worktree_path: "",
      repo_id: repoId,
      gh_profile: null,
      status: "waiting",
      created_at: Date.now() / 1000,
      task_title: `Combo: ${label}`,
      phase: "implementation",
      task_type: "feature",
      skip_wireframe: false,
      feature_slug: `combo-${prNumbers.join("-")}`,
    };
    creatingWsId = tempId;
    workspaces.push(placeholder);
    selectWorkspace(tempId);
    appMode = "work";
    chatExpanded = true;

    createComboWorkspace(repoId, prNumbers)
      .then((ws) => {
        const idx = workspaces.findIndex((w) => w.id === tempId);
        if (idx >= 0) workspaces[idx] = ws;
        selectedWsId = ws.id;
        creatingWsId = null;
      })
      .catch((e) => {
        const failIdx = workspaces.findIndex((w) => w.id === tempId);
        if (failIdx >= 0) workspaces.splice(failIdx, 1);
        if (selectedWsId === tempId) selectedWsId = null;
        creatingWsId = null;
        addToast(String(e));
      });
  }

  // ── Todo handlers ──────────────────────────────────────

  function persistTodos() {
    if (!activeRepo) return;
    saveTodos(activeRepo.id, todos).catch((e) => addToast(String(e)));
  }

  async function saveTodoImages(newImages: PastedImage[]): Promise<string[]> {
    if (!activeRepo || newImages.length === 0) return [];
    const namespace = `todo-${activeRepo.id}`;
    return Promise.all(newImages.map((img) => saveImage(namespace, img.base64, img.extension)));
  }

  async function handleNewTodo(data: { title: string; description: string; newImages: PastedImage[]; existingPaths: string[]; mentions?: Mention[]; planMode?: boolean; thinkingMode?: boolean; model?: string; taskType?: string; skipWireframe?: boolean; prdUrl?: string }): Promise<string | null> {
    if (!activeRepo) return null;
    if (!data.title.trim() && data.newImages.length === 0 && data.existingPaths.length === 0) return null;
    try {
      const savedPaths = await saveTodoImages(data.newImages);
      const allPaths = [...data.existingPaths, ...savedPaths];
      const mentionPaths = data.mentions?.map((m) => m.path) ?? [];
      const todoId = crypto.randomUUID();
      todos.push({
        id: todoId,
        repo_id: activeRepo.id,
        title: data.title.trim(),
        description: data.description.trim(),
        imagePaths: allPaths.length > 0 ? allPaths : undefined,
        mentionPaths: mentionPaths.length > 0 ? mentionPaths : undefined,
        planMode: data.planMode || undefined,
        thinkingMode: data.thinkingMode || undefined,
        model: data.model || undefined,
        created_at: Date.now() / 1000,
        taskType: (data.taskType as TaskType | undefined) ?? "feature",
        prdUrl: data.prdUrl || undefined,
      });
      persistTodos();
      if (autopilotEnabled) { await updateDependencies(); reprioritizeTodos(); }
      return todoId;
    } catch (e) {
      addToast(`Failed to save images: ${e}`);
      return null;
    }
  }

  // ── Agent spawning ─────────────────────────────────────

  /** Detect if an assistant message indicates the agent is waiting for user approval (plan mode). */
  function isApprovalPrompt(text: string): boolean {
    const t = text.toLowerCase();
    return (
      t.includes("approve") ||
      t.includes("plan mode") ||
      t.includes("exitplanmode") ||
      t.includes("plan prompt") ||
      t.includes("click approve") ||
      t.includes("waiting for approval") ||
      t.includes("user must approve") ||
      t.includes("awaiting direction") ||
      t.includes("refine plan") ||
      t.includes("plan ready") ||
      t.includes("ready for review")
    );
  }

  /** Spawn agent for a workspace with phase-appropriate instructions. */
  async function spawnAgentForWorkspace(wsId: string, prompt: string, planMode: boolean, thinkingMode: boolean, model: string) {
    // Clear approval flag when spawning a new agent turn
    needsApprovalByWorkspace.delete(wsId);
    await sendMessage(wsId, prompt, (event: AgentEvent) => {
      if (event.type === "assistant_message") {
        const toolUses = event.tool_uses.map((t) => ({
          name: t.name,
          input: t.input_preview ?? "",
          filePath: t.file_path,
          oldString: t.old_string,
          newString: t.new_string,
        }));
        addAssistantMessage(
          wsId,
          crypto.randomUUID(),
          event.text.trim(),
          toolUses,
          event.thinking,
        );
        // Detect plan-mode approval prompts:
        // 1. Authoritative signal — agent emitted ExitPlanMode tool_use (carries the plan)
        // 2. Fallback heuristic — text mentions approval (older/legacy paths)
        const exitedPlanMode = event.tool_uses.some((t) => t.name === "ExitPlanMode");
        if (exitedPlanMode || isApprovalPrompt(event.text)) {
          needsApprovalByWorkspace.add(wsId);
          const reason = exitedPlanMode ? "ExitPlanMode emitted" : event.text.slice(0, 120);
          addAutopilotEvent("auto_answer", `Workspace needs approval: ${reason}`, wsId);
          // Autopilot owns approval — fire eval immediately so user never sees
          // a stale "Needs You" hint while autopilot is mid-cycle.
          if (autopilotEnabled) evaluateAutopilot();
        }

        // AskUserQuestion handling:
        // - Autopilot on  → don't flag; the next tick will auto-answer via classifier.
        //                   `needsHuman` only gets set later if confidence is low.
        // - Autopilot off → flag now so user sees "Needs You" badge + banner with Auto Answer.
        const askedQuestion = event.tool_uses.some((t) => t.name === "AskUserQuestion");
        if (askedQuestion) {
          if (autopilotEnabled) {
            evaluateAutopilot();
          } else {
            needsHumanByWorkspace.set(wsId, "Question awaiting answer — pick an option above or auto-answer");
          }
        }
        if (event.tool_uses.length > 0) {
          diffRefreshTrigger++;
          const last = event.tool_uses[event.tool_uses.length - 1];
          agentTaskByWorkspace.set(wsId, formatToolTask(last.name, last.input_preview));
        } else if (event.text.trim()) {
          agentTaskByWorkspace.set(wsId, "Thinking...");
        }
      } else if (event.type === "usage") {
        if (event.cumulative) {
          finalizeTurnTokens(wsId, event.input_tokens, event.output_tokens);
        } else {
          addTurnTokens(wsId, event.input_tokens, event.output_tokens);
        }
      } else if (event.type === "jj_workspace_path") {
        void handleJjWorkspacePathEvent(wsId, event.path);
      } else if (event.type === "done") {
        setSending(wsId, false);
        agentTaskByWorkspace.delete(wsId);
        diffRefreshTrigger++;
        // Phase advancement is handled by the AI agent via .workflow-state.json.
        // The file watcher syncs changes to the kanban automatically.
        if (activeRepo) {
          listWorkspaces(activeRepo.id)
            .then((fresh) => {
              const freshIds = new Set(fresh.map((w) => w.id));
              for (const fw of fresh) {
                const idx = workspaces.findIndex((w) => w.id === fw.id);
                if (idx >= 0) {
                  workspaces[idx] = fw;
                } else {
                  workspaces.push(fw);
                }
              }
              for (let i = workspaces.length - 1; i >= 0; i--) {
                if (!freshIds.has(workspaces[i].id) && workspaces[i].id !== creatingWsId) {
                  workspaces.splice(i, 1);
                }
              }
            })
            .catch(() => {});
        }
      } else if (event.type === "error") {
        addToast(event.message);
        setSending(wsId, false);
        agentTaskByWorkspace.delete(wsId);
      }
    }, planMode, thinkingMode, model);
  }

  /** Build phase-appropriate prompt for a workspace. */
  function buildPhasePrompt(ws: WorkspaceInfo): string {
    const title = ws.task_title ?? ws.name;
    const desc = ws.task_description ?? "";
    const prdUrl = ws.prd_url ?? "";
    const slug = ws.feature_slug;

    switch (ws.phase) {
      case "todo":
        return `Create a new JJ workspace for this feature: "${title}".

Feature slug: ${slug}
Task type: ${ws.task_type}
${desc ? `Description: ${desc}` : ""}
${prdUrl ? `PRD URL: ${prdUrl}` : ""}

Use the JJ workflow skill to:
1. Create an isolated JJ workspace for this feature
2. Set up the workspace with the frndOS workflow instructions
3. Output the workspace path using: WORKSPACE_PATH: /path/to/jj-workspace

After creating the workspace, advance to the appropriate phase based on the task type.`;
      case "brainstorming":
        return `You are in the Brainstorming phase for feature "${title}" (slug: ${slug}).

${desc ? `Description: ${desc}` : ""}

Brainstorm and refine the feature requirements. Ask clarifying questions if needed.
Focus on understanding the feature goals, constraints, and success criteria.
When ready, advance to PRD Creation by updating .workflow-state.json.`;
      case "prd_creation":
        return `You are in the PRD Creation phase for feature "${title}" (slug: ${slug}).

${desc ? `Description: ${desc}` : ""}
${prdUrl ? `PRD URL: ${prdUrl}` : ""}

Draft a Product Requirements Document (PRD).
You can ask the user clarifying questions via AskUserQuestion.
Focus on understanding the feature, its goals, constraints, and success metrics.
Output a structured PRD with: overview, goals, user stories, technical requirements, and acceptance criteria.
When the PRD is complete, advance to PRD Splitting by updating .workflow-state.json.`;
      case "prd_splitting":
        return `You are in the PRD Splitting phase for feature "${title}" (slug: ${slug}).

Split the main PRD into per-service PRDs (api, web, ai-service, data-service).
Each service PRD should contain only the requirements relevant to that service.
When splitting is complete, advance to Implementation by updating .workflow-state.json.`;
      case "implementation":
        return `You are in the Implementation phase for feature "${title}" (slug: ${slug}).

Implement the feature according to the service PRDs.
Write code, tests, and ensure everything works.
Follow the project's coding conventions and architecture patterns.
When implementation is complete, create a PR and advance to PR Submission by updating .workflow-state.json.`;
      case "pr_submission":
        return `You are in the PR Submission phase for feature "${title}" (slug: ${slug}).

The implementation is complete and a PR has been created.
Submit the PR for review. Ensure the PR description links to the PRD and track file.
Once submitted, advance to PR Review by updating .workflow-state.json.`;
      case "pr_review":
        return `You are in the PR Review phase for feature "${title}" (slug: ${slug}).

Monitor the PR for review feedback. Address any comments or requested changes.
Once the PR is approved and merged, advance to Completion by updating .workflow-state.json.`;
      case "completion":
        return `You are in the Completion phase for feature "${title}" (slug: ${slug}).

Finalize everything. Ensure all acceptance criteria are met.
Verify tests pass and the feature is ready.
Mark the feature as complete by updating .workflow-state.json.`;
      default:
        return `Continue working on feature "${title}" (slug: ${slug}).`;
    }
  }

  async function handleNewTodoAndStart(data: { title: string; description: string; newImages: PastedImage[]; existingPaths: string[]; mentions?: Mention[]; planMode?: boolean; thinkingMode?: boolean; model?: string; taskType?: string; skipWireframe?: boolean; prdUrl?: string }) {
    // If workflow mode (taskType present), create workspace directly via bind_workspace
    if (data.taskType && activeRepo) {
      const featureSlug = data.title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40) || `task-${Date.now()}`;
      try {
        const ws = await bindWorkspace({
          repoId: activeRepo.id,
          featureSlug,
          taskTitle: data.title.trim(),
          taskDescription: data.description.trim() || undefined,
          taskType: data.taskType as "feature" | "bug" | "improvement",
          prdUrl: data.prdUrl || undefined,
          skipWireframe: data.skipWireframe ?? false,
        });
        workspaces.push(ws);
        if (data.planMode) planModeByWorkspace.set(ws.id, true);
        if (data.thinkingMode) thinkingModeByWorkspace.set(ws.id, true);
        if (data.model) modelByWorkspace.set(ws.id, data.model);

        // Spawn agent with phase-appropriate prompt
        const prompt = buildPhasePrompt(ws);
        await spawnAgentForWorkspace(ws.id, prompt, data.planMode ?? false, data.thinkingMode ?? false, data.model ?? "");

        return;
      } catch (e) {
        addToast(String(e));
        return;
      }
    }

    // Legacy: create todo then spawn
    const todoId = await handleNewTodo(data);
    if (todoId) await handleSpawnFromTodo(todoId);
  }

  async function handleEditTodo(todoId: string, data: { title: string; description: string; newImages: PastedImage[]; existingPaths: string[]; mentions?: Mention[]; planMode?: boolean; thinkingMode?: boolean; model?: string; taskType?: string; skipWireframe?: boolean; prdUrl?: string }) {
    const todo = todos.find((t) => t.id === todoId);
    if (!todo) return;
    try {
      const savedPaths = await saveTodoImages(data.newImages);
      const allPaths = [...data.existingPaths, ...savedPaths];
      const mentionPaths = data.mentions?.map((m) => m.path) ?? [];
      todo.title = data.title.trim();
      todo.description = data.description.trim();
      todo.imagePaths = allPaths.length > 0 ? allPaths : undefined;
      todo.mentionPaths = mentionPaths.length > 0 ? mentionPaths : undefined;
      todo.planMode = data.planMode || undefined;
      todo.thinkingMode = data.thinkingMode || undefined;
      todo.model = data.model || undefined;
      todo.taskType = (data.taskType as TaskType | undefined) ?? todo.taskType ?? "feature";
      todo.prdUrl = data.prdUrl || undefined;
      persistTodos();
      if (autopilotEnabled) updateDependencies();
    } catch (e) {
      addToast(`Failed to save images: ${e}`);
    }
  }

  function handleRemoveTodo(todoId: string) {
    const idx = todos.findIndex((t) => t.id === todoId);
    if (idx >= 0) {
      todos.splice(idx, 1);
      persistTodos();
    }
  }

  function handleToggleReady(todoId: string) {
    const todo = todos.find((t) => t.id === todoId);
    if (todo) {
      todo.ready = !todo.ready;
      persistTodos();
      if (todo.ready && autopilotEnabled) {
        reprioritizeTodos().then(() => evaluateAutopilot());
      }
    }
  }

  // ── Autopilot engine ──────────────────────────────────────
  function resultKind(text: string): "clean" | "failed" | "issues" {
    const t = text.trim();
    const tl = t.toLowerCase();
    if (tl.startsWith("**review failed:**")) return "failed";
    if (t.startsWith("[CLEAN]") || tl.includes("no issues found")) return "clean";
    return "issues";
  }

  let activeAgentCount = $derived(
    workspaces.filter(ws =>
      ws.repo_id === activeRepo?.id &&
      (sendingByWorkspace.get(ws.id) || reviewByWorkspace.has(ws.id) || ws.id === creatingWsId)
    ).length
  );

  async function reprioritizeTodos() {
    if (autopilotPrioritizing || !activeRepo) return;
    const readyTodos = todos.filter(t => t.ready);
    if (readyTodos.length <= 1) {
      autopilotPrioritizedIds = readyTodos.map(t => t.id);
      return;
    }
    autopilotPrioritizing = true;
    try {
      const todoData = readyTodos.map(t => ({ id: t.id, title: t.title, description: t.description, depends_on: t.depends_on ?? [] }));
      const ordered = await prioritizeTodos(JSON.stringify(todoData));
      autopilotPrioritizedIds = ordered.filter(id => readyTodos.some(t => t.id === id));
      addAutopilotEvent("prioritized", `Prioritized ${autopilotPrioritizedIds.length} tasks`);
    } catch {
      // Fallback to list order
      autopilotPrioritizedIds = readyTodos.map(t => t.id);
    } finally {
      autopilotPrioritizing = false;
    }
  }

  // ── Dependency tracking (frndOS workflow) ─────────────────
  function isDependencyResolved(depId: string): boolean {
    // Still in todo list → not even started
    if (todos.some(t => t.id === depId)) return false;
    // Find workspace spawned from this todo
    const ws = workspaces.find(w => w.source_todo_id === depId);
    if (!ws) return true; // todo deleted without spawning → treat as resolved
    // Resolved when workspace reaches completion phase
    return ws.phase === "completion";
  }

  function isTodoBlocked(todo: TodoItem): boolean {
    return todo.depends_on?.some(depId => !isDependencyResolved(depId)) ?? false;
  }

  async function updateDependencies() {
    if (!activeRepo) return;
    const allTodos = todos.filter(t => t.repo_id === activeRepo!.id);
    if (allTodos.length <= 1) return;
    try {
      const todoData = allTodos.map(t => ({ id: t.id, title: t.title, description: t.description }));
      const deps = await determineDependencies(JSON.stringify(todoData));
      for (const todo of allTodos) {
        const depList = deps[todo.id];
        todo.depends_on = depList && depList.length > 0 ? depList : undefined;
      }
      persistTodos();
    } catch {
      // Non-fatal: tasks just won't have dep info
    }
  }

  /**
   * Detect plan-approval intent from the last assistant turn(s) since the most recent
   * user message. Looks for either:
   *  - ExitPlanMode tool chunk (authoritative — Claude's built-in plan mode)
   *  - Approval-phrasing text (custom plan workflows that ask in prose)
   * Walks back from the end until a user message is hit.
   */
  /**
   * Walk messages back to last user message, return content of newest ExitPlanMode
   * tool chunk if present. Used to inline the plan into the approve prompt so a
   * fresh claude session has the plan content.
   */
  function lastExitPlanModeContent(wsId: string): string | null {
    const msgs = getMessages(wsId);
    for (let i = msgs.length - 1; i >= 0; i--) {
      const msg = msgs[i];
      if (msg.role === "user") return null;
      if (msg.role !== "assistant") continue;
      for (let j = msg.chunks.length - 1; j >= 0; j--) {
        const chunk = msg.chunks[j];
        if (chunk.type === "tool" && chunk.name === "ExitPlanMode" && chunk.input?.trim()) {
          return chunk.input.trim();
        }
      }
    }
    return null;
  }

  /** Compose the approve-plan prompt. Inlines plan content if available. */
  function buildApprovePrompt(wsId: string): string {
    const planContent = lastExitPlanModeContent(wsId);
    if (planContent) {
      return (
        `Approved. Execute the plan below now. Do not ask for confirmation, do not re-plan.\n\n` +
        `--- PLAN ---\n${planContent}\n--- END PLAN ---\n\n` +
        `Update .workflow-state.json on completion.`
      );
    }
    const lastText = getLastAssistantText(wsId);
    if (lastText) {
      const trimmed = lastText.length > 2500 ? lastText.slice(0, 2500) + "\n…[truncated]" : lastText;
      return (
        `Approved. Execute the plan you outlined in your prior message. Do not re-plan, do not ask for confirmation.\n\n` +
        `Your prior message:\n${trimmed}\n\n` +
        `Update .workflow-state.json on completion.`
      );
    }
    return `Approved. Execute the plan above. Do not ask for confirmation — just do it.`;
  }

  function lastAssistantPlanSignal(wsId: string): boolean {
    const msgs = getMessages(wsId);
    for (let i = msgs.length - 1; i >= 0; i--) {
      const msg = msgs[i];
      if (msg.role === "user") return false;
      if (msg.role !== "assistant") continue;
      for (const chunk of msg.chunks) {
        if (chunk.type === "tool" && chunk.name === "ExitPlanMode") return true;
        if (chunk.type === "text" && isApprovalPrompt(chunk.content)) return true;
      }
    }
    return false;
  }

  /** Get the last assistant text from a workspace's messages. */
  function getLastAssistantText(wsId: string, maxMessages: number = 1): string {
    const msgs = getMessages(wsId);
    const collected: string[] = [];
    for (let i = msgs.length - 1; i >= 0 && collected.length < maxMessages; i--) {
      const msg = msgs[i];
      if (msg.role !== "assistant") continue;
      for (let j = msg.chunks.length - 1; j >= 0; j--) {
        if (msg.chunks[j].type === "text") {
          const content = (msg.chunks[j] as { type: "text"; content: string }).content.trim();
          if (content) {
            collected.push(content);
            break;
          }
        }
      }
    }
    return collected.reverse().join("\n\n---\n\n");
  }

  /** Result of a phase gate review. */
  function phaseGateResult(text: string): "pass" | "fail" | "needs_fix" {
    const t = text.trim().toLowerCase();
    if (t.includes("no issues found") || t.includes("phase complete") || t.includes("approved")) return "pass";
    if (t.startsWith("**review failed:**") || t.includes("failed")) return "fail";
    return "needs_fix";
  }

  /**
   * Gate for advancing into the 'completion' phase.
   * Rule: completion is allowed only when the task is on the develop branch
   * directly, or when its PR has been merged. Anything else means the PR is
   * still open / closed-without-merge and we must NOT mark completion.
   */
  function canAdvanceToCompletion(ws: WorkspaceInfo): boolean {
    if (ws.branch === "develop") return true;
    const pr = prStatusMap.get(ws.id);
    return pr?.state === "merged";
  }

  /** Get the next phase for a workspace. */
  function getNextPhase(ws: WorkspaceInfo): WorkflowPhase | null {
    const phase = ws.phase as WorkflowPhase;
    switch (phase) {
      case "todo": return "brainstorming";
      case "brainstorming": return "prd_creation";
      case "prd_creation": return "prd_splitting";
      case "prd_splitting": return "implementation";
      case "implementation": return "pr_submission";
      case "pr_submission": return "pr_review";
      case "pr_review": return "completion";
      case "completion": return null;
    }
  }

  /** Phase-appropriate prompt for advancing to the next phase. */
  function getPhaseAdvancePrompt(ws: WorkspaceInfo, nextPhase: WorkflowPhase): string {
    const title = ws.task_title ?? ws.name;
    switch (nextPhase) {
      case "brainstorming":
        return `Begin the Brainstorming phase for "${title}". Brainstorm and refine the feature requirements. Ask clarifying questions if needed.`;
      case "prd_creation":
        return `The brainstorming is complete. Now begin the PRD Creation phase for "${title}". Draft a Product Requirements Document.`;
      case "prd_splitting":
        return `The PRD is complete. Split the main PRD into per-service PRDs (api, web, ai-service, data-service) for "${title}".`;
      case "implementation":
        return `The service PRDs are ready. Implement the feature "${title}" according to the service PRDs. Write code, tests, and ensure everything works.`;
      case "pr_submission":
        return `Implementation is complete. Create and submit a PR for "${title}". Ensure the PR description links to the PRD and track file.`;
      case "pr_review":
        return `The PR has been submitted for "${title}". Monitor for review feedback and address any comments.`;
      case "completion":
        return `The PR is merged. Finalize "${title}". Ensure all acceptance criteria are met and mark the feature as done.`;
      default:
        return `Continue working on "${title}".`;
    }
  }

  /** Hash for lastClassifiedText comparison (cheap; collisions OK — false retries only). */
  function textHash(s: string): string {
    let h = 0;
    for (let i = 0; i < s.length; i++) h = ((h << 5) - h + s.charCodeAt(i)) | 0;
    return `${s.length}:${h}`;
  }

  function clearNeedsHumanIfTextChanged(wsId: string, currentText: string) {
    const prevHash = lastClassifiedText.get(wsId);
    const currHash = textHash(currentText);
    if (prevHash !== currHash) {
      needsHumanByWorkspace.delete(wsId);
    }
  }

  /**
   * Compose a context-aware continue prompt for a workspace. Reads
   * .workflow-state.json + last assistant text. If phase looks complete
   * (either marked via JSON or Haiku-detected), produces an advance prompt;
   * otherwise a resume-from-last-turn prompt. Used by both autopilot tick
   * and the kanban Continue button so behavior is consistent.
   */
  async function buildContinuePrompt(ws: WorkspaceInfo): Promise<{ prompt: string; advancing: boolean; nextPhase: WorkflowPhase | null }> {
    const lastText = getLastAssistantText(ws.id);
    const trimmed = lastText.length > 1500 ? lastText.slice(0, 1500) + "\n…[truncated]" : lastText;

    // Try workflow state first
    let phaseStatus = "unknown";
    try {
      const wf = await getWorkflowState(ws.id);
      phaseStatus = String((wf as Record<string, unknown>)?.phase_status ?? "unknown");
    } catch {
      // Fallback — workflow file may be missing
    }

    // Haiku heuristic — only run when JSON didn't already say completed
    if (phaseStatus !== "completed" && lastText) {
      try {
        const detection = await detectPhaseCompletion(ws.phase, trimmed);
        if (detection.completed && detection.confidence === "high") {
          phaseStatus = "completed";
        }
      } catch {
        // Detector failure is non-fatal
      }
    }

    const nextPhase = getNextPhase(ws);

    if (phaseStatus === "completed" && nextPhase) {
      // Gate: completion phase requires either direct-develop branch or merged PR.
      if (nextPhase === "completion" && !canAdvanceToCompletion(ws)) {
        try { await refreshPrStatus(ws.id); } catch { /* non-fatal */ }
        if (!canAdvanceToCompletion(ws)) {
          const pr = prStatusMap.get(ws.id);
          const prInfo = pr && pr.number > 0
            ? `PR #${pr.number} state=${pr.state}${pr.url ? ` (${pr.url})` : ""}`
            : "no PR detected";
          const prompt =
            `Phase '${ws.phase}' work is done, but the workflow cannot advance to 'completion' yet — ` +
            `the PR has not been merged (${prInfo}).\n\n` +
            `Do NOT update .workflow-state.json to 'completion'. Instead, monitor the PR: ` +
            `address any new review feedback, fix failing checks, and wait for merge. ` +
            `Only after the PR is merged should the phase advance.`;
          return { prompt, advancing: false, nextPhase };
        }
      }
      const prompt =
        `The '${ws.phase}' phase is complete.\n\n` +
        (trimmed ? `Your last turn ended with:\n${trimmed}\n\n` : "") +
        `Advance the workflow now: update .workflow-state.json — set this feature's phase to '${nextPhase}' and phase_status to 'idle' (not yet started). ` +
        `Once you actually begin the '${nextPhase}' phase work, flip phase_status to 'in_progress'. ` +
        `Then begin the '${nextPhase}' phase per the system instructions. Do not redo '${ws.phase}'.`;
      return { prompt, advancing: true, nextPhase };
    }

    const prompt =
      `Resuming phase '${ws.phase}'.\n\n` +
      (trimmed
        ? `Your last turn ended with:\n${trimmed}\n\nContinue from there. `
        : "") +
      `If the deliverables for this phase are complete, update .workflow-state.json (set phase_status='completed' and advance phase) and proceed to the next phase. ` +
      `Otherwise pick up where you left off — do not restart from scratch.`;
    return { prompt, advancing: false, nextPhase };
  }

  async function handleWorkspaceTick(ws: WorkspaceInfo): Promise<void> {
    if (autopilotInflight.has(ws.id)) return;
    if (ws.repo_id !== activeRepo?.id) return;
    if (ws.status !== "waiting") return;
    if (sendingByWorkspace.get(ws.id) || reviewByWorkspace.has(ws.id)) return;
    if (ws.id === creatingWsId) return;
    if (autopilotPhaseAdvancing.has(ws.id)) return;
    // Terminal: completion phase needs no more action
    if (ws.phase === "completion") return;
    // Workspace flagged Needs You — autopilot has nothing to do until the
    // user resolves the blocker (clicks Continue, answers question, etc.)
    // and explicitly resumes via onResumeAutopilot.
    if (needsHumanByWorkspace.has(ws.id)) return;

    const settings = repoSettings;
    const autoApprovePlans = settings?.autopilot_auto_approve_plans ?? true;
    const autoMerge = settings?.autopilot_auto_merge ?? false;

    autopilotInflight.add(ws.id);
    try {
      // ── 1. Plan approval ────────────────────────────────
      if (needsApprovalByWorkspace.has(ws.id)) {
        if (!autoApprovePlans) {
          needsHumanByWorkspace.set(ws.id, "Plan needs human approval");
          addAutopilotEvent("needs_human", `Plan approval pending: ${ws.name}`, ws.id, ws.name);
          return;
        }
        addAutopilotEvent("auto_answer", `Auto-approving plan for ${ws.name}`, ws.id, ws.name);
        needsApprovalByWorkspace.delete(ws.id);
        sendPrompt(ws.id, "Approved. Go with the answer you think is best.", "Auto-approving plan");
        return;
      }

      // ── 2. Plan-mode finished ───────────────────────────
      if (planModeByWorkspace.get(ws.id) === true) {
        addAutopilotEvent("auto_answer", `Executing plan for ${ws.name}`, ws.id, ws.name);
        planModeByWorkspace.set(ws.id, false);
        sendPrompt(ws.id, "Execute the plan above. Do not ask for confirmation — just do it.", "Executing plan");
        return;
      }

      // ── 3. PR submission phase: poll PR status ──────────
      if (ws.phase === "pr_submission") {
        if (!autopilotAnnounced.has(ws.id)) {
          autopilotAnnounced.add(ws.id);
          const label = ws.task_title ?? ws.name;
          addAutopilotEvent("pr_polling", `Picked up ${label} — phase complete, monitoring PR for merge`, ws.id, ws.name);
        }
        const lastPolled = lastPrPolledAt.get(ws.id) ?? 0;
        if (Date.now() - lastPolled < PR_POLL_INTERVAL_MS) return;
        lastPrPolledAt.set(ws.id, Date.now());

        await refreshPrStatus(ws.id);
        const pr = prStatusMap.get(ws.id);
        if (!pr || pr.state === "none") {
          addAutopilotEvent("pr_polling", `${ws.name} — no PR detected yet`, ws.id, ws.name);
          return;
        }

        if (pr.state === "merged") {
          prFixAttempts.delete(ws.id);
          addAutopilotEvent("pr_merged", `PR #${pr.number} merged for ${ws.name}`, ws.id, ws.name);
          try {
            const updated = await advancePhase(ws.id, "completion");
            const idx = workspaces.findIndex(w => w.id === ws.id);
            if (idx >= 0) workspaces[idx] = updated;
            try { await clearSession(ws.id); } catch { /* non-fatal */ }
          } catch { /* non-fatal */ }
          return;
        }
        if (pr.state === "closed") {
          prFixAttempts.delete(ws.id);
          needsHumanByWorkspace.set(ws.id, "PR closed without merge");
          addAutopilotEvent("needs_human", `PR closed without merge: ${ws.name}`, ws.id, ws.name);
          return;
        }
        // open
        if (pr.review_decision === "CHANGES_REQUESTED" || pr.review_decision === "APPROVED") {
          try {
            const updated = await advancePhase(ws.id, "pr_review");
            const idx = workspaces.findIndex(w => w.id === ws.id);
            if (idx >= 0) workspaces[idx] = updated;
            try { await clearSession(ws.id); } catch { /* non-fatal */ }
            addAutopilotEvent("phase_advance", `Advanced ${ws.name} to pr_review`, ws.id, ws.name);
          } catch { /* non-fatal */ }
          return;
        }
        if (pr.checks === "failing") {
          // Pure AI classification: read agent's recent messages, decide what to do.
          // No regex shortcuts. The classifier owns the decision.
          const lastText = getLastAssistantText(ws.id, 4);
          if (lastText) {
            try {
              const verdict = await classifyAgentBlocker(lastText);
              console.log(`[classifyAgentBlocker] ${ws.name}: kind=${verdict.kind} confidence=${verdict.confidence} summary=${verdict.summary}`);
              addAutopilotEvent("pr_polling", `Classifier: ${verdict.kind} (${verdict.confidence}) — ${verdict.summary}`, ws.id, ws.name);
              if (verdict.kind === "external_blocker" || verdict.kind === "code_fix_impossible") {
                const reason = `PR #${pr.number} checks failing — ${verdict.kind === "external_blocker" ? "external blocker" : "no code fix possible"}: ${verdict.summary}`;
                needsHumanByWorkspace.set(ws.id, reason);
                addAutopilotEvent("needs_human", reason, ws.id, ws.name);
                return;
              }
              if (verdict.kind === "code_fix_attempted") {
                addAutopilotEvent("pr_polling", `${ws.name} — fix already pushed, awaiting next CI run`, ws.id, ws.name);
                return;
              }
            } catch (e) {
              console.warn(`classifyAgentBlocker failed: ${e}`);
              // Fall through to attempt-counter path
            }
          }
          const attempts = prFixAttempts.get(ws.id) ?? 0;
          if (attempts >= PR_FIX_MAX_ATTEMPTS) {
            const reason = `PR #${pr.number} checks failing — ${attempts} fix attempts already sent. Needs human`;
            needsHumanByWorkspace.set(ws.id, reason);
            addAutopilotEvent("needs_human", reason, ws.id, ws.name);
            return;
          }
          prFixAttempts.set(ws.id, attempts + 1);
          addAutopilotEvent("pr_polling", `Checks failing on ${ws.name} — fix attempt ${attempts + 1}/${PR_FIX_MAX_ATTEMPTS}`, ws.id, ws.name);
          sendPrompt(ws.id, `PR checks are failing. Investigate the failures at ${pr.url}/checks and fix them. If the failure is external (CI quota, infra outage, third-party rate limit) and not code-fixable, say so explicitly and stop — do not loop.`, "Fix failing checks");
          return;
        }
        // Checks not failing → reset counter so a fresh failure later starts over.
        if (prFixAttempts.has(ws.id)) prFixAttempts.delete(ws.id);
        addAutopilotEvent("pr_polling", `PR #${pr.number} open, awaiting merge (${ws.name})`, ws.id, ws.name);
        return;
      }

      // ── 4. PR review phase: pull comments, dispatch feedback ─
      if (ws.phase === "pr_review") {
        if (!autopilotAnnounced.has(ws.id)) {
          autopilotAnnounced.add(ws.id);
          const label = ws.task_title ?? ws.name;
          addAutopilotEvent("pr_polling", `Picked up ${label} — watching PR review activity`, ws.id, ws.name);
        }
        const lastPolled = lastPrPolledAt.get(ws.id) ?? 0;
        if (Date.now() - lastPolled < PR_POLL_INTERVAL_MS) return;
        lastPrPolledAt.set(ws.id, Date.now());

        const pr = prStatusMap.get(ws.id);
        if (!pr || pr.number === 0) {
          await refreshPrStatus(ws.id);
        }
        const prNow = prStatusMap.get(ws.id);
        if (!prNow || prNow.number === 0) {
          addAutopilotEvent("pr_polling", `${ws.name} — no PR detected yet`, ws.id, ws.name);
          return;
        }

        const since = lastPrSyncAt.get(ws.id) ?? "";
        const nowIso = new Date().toISOString();

        let activity;
        try {
          activity = await getPrReviewActivity(activeRepo!.id, prNow.number, since);
        } catch (e) {
          addAutopilotEvent("error", `PR review fetch failed for ${ws.name}: ${e}`, ws.id, ws.name);
          return;
        }
        lastPrSyncAt.set(ws.id, nowIso);

        if (activity.state === "merged") {
          addAutopilotEvent("pr_merged", `PR #${prNow.number} merged for ${ws.name}`, ws.id, ws.name);
          try {
            const updated = await advancePhase(ws.id, "completion");
            const idx = workspaces.findIndex(w => w.id === ws.id);
            if (idx >= 0) workspaces[idx] = updated;
            try { await clearSession(ws.id); } catch { /* non-fatal */ }
          } catch { /* non-fatal */ }
          return;
        }
        if (activity.state === "closed") {
          needsHumanByWorkspace.set(ws.id, "PR closed without merge");
          addAutopilotEvent("needs_human", `PR closed without merge: ${ws.name}`, ws.id, ws.name);
          return;
        }

        // Approved + green checks + mergeable — flag for user (auto-merge gated by setting; default off)
        if (
          activity.review_decision === "APPROVED" &&
          activity.checks !== "failing" &&
          activity.mergeable === "mergeable"
        ) {
          if (autoMerge) {
            // Reserved for future implementation. For now, surface as needs_human.
            needsHumanByWorkspace.set(ws.id, "PR approved + green — auto-merge enabled but not implemented");
            addAutopilotEvent("needs_human", `Approved & green: ${ws.name} — ready to merge`, ws.id, ws.name);
          } else {
            needsHumanByWorkspace.set(ws.id, "PR approved + green — ready to merge");
            addAutopilotEvent("needs_human", `Approved & green: ${ws.name} — ready to merge`, ws.id, ws.name);
          }
          return;
        }

        // New feedback to address
        const hasNewFeedback =
          activity.new_reviews.length > 0 || activity.new_comments.length > 0;
        if (hasNewFeedback && activity.review_decision === "CHANGES_REQUESTED") {
          const reviewBlock = activity.new_reviews
            .filter(r => r.body || r.state)
            .map(r => `**${r.author} (${r.state})**: ${r.body || "(no body)"}`)
            .join("\n\n");
          const commentBlock = activity.new_comments
            .map(c => {
              const loc = c.path ? `${c.path}${c.line ? `:${c.line}` : ""}` : "general";
              return `- [${loc}] ${c.author}: ${c.body}`;
            })
            .join("\n");
          const prompt =
            `PR review feedback received on PR #${prNow.number}:\n\n` +
            (reviewBlock ? `${reviewBlock}\n\n` : "") +
            (commentBlock ? `File comments:\n${commentBlock}\n\n` : "") +
            `Address each item, push the fixes, and reply on the PR when done.`;
          addAutopilotEvent("pr_feedback", `Feeding PR feedback to ${ws.name}`, ws.id, ws.name);
          sendPrompt(ws.id, prompt, "Addressing PR feedback");
          return;
        }

        addAutopilotEvent("pr_polling", `PR #${prNow.number} awaiting feedback (${ws.name})`, ws.id, ws.name);
        return;
      }

      // ── 5. Question handling for non-PR phases ───────────
      const lastText = getLastAssistantText(ws.id);
      if (lastText) {
        const hasQuestion = lastText.split("\n").some(line => line.trimEnd().endsWith("?"));
        if (hasQuestion) {
          // If text changed since last classification, retry; else respect prior needs_human flag.
          clearNeedsHumanIfTextChanged(ws.id, lastText);
          if (needsHumanByWorkspace.has(ws.id)) return;

          lastClassifiedText.set(ws.id, textHash(lastText));
          try {
            const result = await suggestReplies(lastText);
            if (result.confidence === "low" || result.replies.length === 0) {
              const reason = `Question needs human: ${lastText.slice(0, 120)}`;
              needsHumanByWorkspace.set(ws.id, reason);
              addAutopilotEvent("needs_human", reason, ws.id, ws.name);
              return;
            }
            addAutopilotEvent("auto_answer", `Auto-answering "${result.replies[0]}" for ${ws.name}`, ws.id, ws.name);
            sendPrompt(ws.id, result.replies[0]);
            return;
          } catch {
            // Classifier itself failed — don't risk a wrong auto-answer; flag as needs_human.
            needsHumanByWorkspace.set(ws.id, "Reply classifier failed — review the question");
            addAutopilotEvent("needs_human", `Classifier failed for ${ws.name}`, ws.id, ws.name);
            return;
          }
        }
      }

      // ── 6. Idle workspace mid-workflow: context-aware continue or advance ─
      if (
        ws.phase === "brainstorming" ||
        ws.phase === "prd_creation" ||
        ws.phase === "prd_splitting" ||
        ws.phase === "implementation"
      ) {
        const built = await buildContinuePrompt(ws);
        if (built.advancing) {
          // Phase advance — drop stale claude session so new phase starts fresh
          try { await clearSession(ws.id); } catch { /* non-fatal */ }
          autopilotPhaseAdvancing.add(ws.id);
          addAutopilotEvent(
            "phase_advance",
            `Advancing ${ws.name}: ${ws.phase} → ${built.nextPhase ?? "?"}`,
            ws.id,
            ws.name,
          );
        } else {
          addAutopilotEvent("continue", `Resuming ${ws.name} (${ws.phase})`, ws.id, ws.name);
        }
        sendPrompt(ws.id, built.prompt, built.advancing ? `Advance ${ws.phase}` : `Continue ${ws.phase}`);
        return;
      }
    } finally {
      autopilotInflight.delete(ws.id);
    }
  }

  async function evaluateAutopilot() {
    if (!autopilotEnabled || !activeRepo || autopilotEvaluating) return;
    autopilotEvaluating = true;
    try {
      // 1. Auto-pickup: spawn from ready TODO until concurrency budget filled
      const readyTodos = todos.filter(t => t.ready && !isTodoBlocked(t));
      if (activeAgentCount < maxConcurrentAgents && !creatingWsId && readyTodos.length > 0) {
        const nextId = autopilotPrioritizedIds.find(id => readyTodos.some(t => t.id === id))
          ?? readyTodos[0].id;
        const todo = readyTodos.find(t => t.id === nextId);
        if (todo) {
          addAutopilotEvent("spawn", `Spawning agent for "${todo.title}"`, undefined, todo.title);
          handleSpawnFromTodo(todo.id);
        }
      }

      // 2. Process every eligible workspace in parallel (each guarded by autopilotInflight)
      const repoId = activeRepo.id;
      const candidates = workspaces.filter(w => w.repo_id === repoId);
      await Promise.all(candidates.map(ws => handleWorkspaceTick(ws).catch(e => {
        addAutopilotEvent("error", `Tick failed for ${ws.name}: ${e}`, ws.id, ws.name);
      })));

      // 3. Stop condition: emit "done" once when nothing left to do
      const allCompletion = candidates.length > 0 && candidates.every(w => w.phase === "completion");
      const noTodosLeft = readyTodos.length === 0 && todos.filter(t => t.repo_id === repoId).length === 0;
      if (allCompletion && noTodosLeft) {
        const lastEvt = autopilotEvents[autopilotEvents.length - 1];
        if (!lastEvt || lastEvt.type !== "done") {
          addAutopilotEvent("done", "All workspaces completed");
        }
      }
    } finally {
      autopilotEvaluating = false;
    }
  }

  async function rebuildStaging() {
    if (!activeRepo || rebuildingStaging) return;
    if (reviewWs.length === 0) {
      if (stagingWsId) {
        const removedId = stagingWsId;
        try {
          await removeStagingWorkspace(activeRepo.id);
          workspaces = workspaces.filter(w => w.id !== removedId);
        } catch { /* ignore */ }
        if (selectedWsId === removedId) selectedWsId = null;
        stagingWsId = null;
        stagingError = null;
        stagingMergedBranches = [];
        stagingConflictingBranches = [];
      }
      return;
    }

    rebuildingStaging = true;
    const branchNames = reviewWs.map(ws => ws.branch);
    try {
      const result = await createStagingWorkspace(activeRepo.id, branchNames);
      // Remove old staging from workspaces if different id
      const oldStagingId = stagingWsId;
      if (oldStagingId && oldStagingId !== result.workspace.id) {
        workspaces = workspaces.filter(w => w.id !== oldStagingId);
        if (selectedWsId === oldStagingId) selectedWsId = result.workspace.id;
      }
      stagingWsId = result.workspace.id;
      stagingMergedBranches = result.merged_branches;
      stagingConflictingBranches = result.conflicting_branches;
      // Add/update in workspaces array
      const idx = workspaces.findIndex(w => w.id === result.workspace.id);
      if (idx >= 0) {
        workspaces[idx] = result.workspace;
      } else {
        workspaces.push(result.workspace);
      }
      stagingError = result.conflicting_branches.length > 0
        ? `Could not merge: ${result.conflicting_branches.join(", ")}`
        : null;
      addAutopilotEvent("staging_rebuild", `Staging rebuilt: ${result.merged_branches.length} merged, ${result.conflicting_branches.length} conflicting`);
    } catch (e) {
      stagingError = String(e);
      addAutopilotEvent("error", `Staging rebuild failed: ${e}`);
    } finally {
      rebuildingStaging = false;
    }
  }

  // Called when autopilot is toggled on — fetch resources, prioritize, evaluate.
  // NOT a $effect — avoids reactive loops that re-trigger on state mutations.
  async function onAutopilotActivated() {
    // Force first tick to actually poll PR status (don't inherit a stale
    // timestamp from a prior autopilot session, which would silently skip
    // every workspace and make autopilot look dead).
    if (activeRepo) {
      for (const ws of workspaces) {
        if (ws.repo_id === activeRepo.id) lastPrPolledAt.delete(ws.id);
      }
    }
    autopilotAnnounced.clear();
    getSystemResources().then(res => {
      // Claude agents are I/O-bound, not memory-hungry. Use total RAM (not available — macOS
      // reports free-minus-cache which is always tiny) and be generous with the ratio.
      maxConcurrentAgents = Math.max(2, Math.min(Math.floor(res.cpu_cores / 2), Math.floor(res.memory_gb / 4)));
    }).catch(() => { maxConcurrentAgents = 3; });
    // Dependencies + prioritization must complete before evaluation — otherwise
    // all tasks spawn unconditionally because depends_on is still empty.
    await updateDependencies();
    await reprioritizeTodos();
    evaluateAutopilot();
    // Background ticker: drives idle PR-phase workspaces and catches missed events.
    if (autopilotTickHandle) clearInterval(autopilotTickHandle);
    autopilotTickHandle = setInterval(() => {
      if (autopilotEnabled) evaluateAutopilot();
    }, AUTOPILOT_TICK_MS);
  }

  function onAutopilotDeactivated() {
    if (autopilotTickHandle) {
      clearInterval(autopilotTickHandle);
      autopilotTickHandle = null;
    }
    autopilotInflight.clear();
    autopilotAnnounced.clear();
  }

  async function handleAutopilotCommand(command: string) {
    if (!activeRepo) return;
    addAutopilotEvent("user_command", command);
    try {
      const context = JSON.stringify({
        todos: todos.map(t => ({ id: t.id, title: t.title, ready: t.ready })),
        workspaces: workspaces.filter(w => w.repo_id === activeRepo!.id).map(w => ({
          id: w.id, name: w.name, branch: w.branch, status: w.status, task_title: w.task_title,
          isSending: sendingByWorkspace.get(w.id) ?? false,
          isReviewing: reviewByWorkspace.has(w.id),
          reviewStatus: reviewByWorkspace.get(w.id)?.status ?? null,
          reviewCycles: autoReviewCount.get(w.id) ?? 0,
          changes: changeCounts.get(w.id) ?? null,
          planMode: planModeByWorkspace.get(w.id) ?? false,
        })),
        prStatuses: [...prStatusMap.entries()].map(([id, pr]) => ({
          wsId: id, state: pr.state, mergeable: pr.mergeable, checks: pr.checks,
          additions: pr.additions, deletions: pr.deletions,
        })),
        autopilotEnabled,
        activeAgentCount,
        maxConcurrentAgents,
      });
      const action = await interpretAutopilotCommand(command, context);
      addAutopilotEvent("orchestrator_response", action.response);

      switch (action.action_type) {
        case "pause":
          autopilotEnabled = false;
          break;
        case "resume":
          autopilotEnabled = true;
          break;
        case "skip_todo":
          for (const id of action.todo_ids) {
            const todo = todos.find(t => t.id === id);
            if (todo) { todo.ready = false; persistTodos(); }
          }
          break;
        case "prioritize":
          if (action.reorder.length > 0) autopilotPrioritizedIds = action.reorder;
          break;
      }
    } catch (e) {
      addAutopilotEvent("error", `Command failed: ${e}`);
    }
    // Re-evaluate after command — tasks may have finished during the AI call
    if (autopilotEnabled) evaluateAutopilot();
  }

  async function handleSpawnFromTodo(todoId: string) {
    if (!activeRepo || creatingWsId) return;
    const todo = todos.find((t) => t.id === todoId);
    if (!todo) return;

    const repoId = activeRepo.id;
    const tempId = `creating-${crypto.randomUUID()}`;
    const todoSlug = todo.title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40) || `todo-${todoId}`;
    const placeholder: WorkspaceInfo = {
      id: tempId,
      name: "Creating...",
      branch: "",
      worktree_path: "",
      repo_id: repoId,
      gh_profile: null,
      status: "waiting",
      created_at: Date.now() / 1000,
      task_title: todo.title,
      task_description: todo.description || null,
      source_todo_id: todoId,
      phase: "implementation",
      task_type: todo.taskType ?? "feature",
      skip_wireframe: false,
      feature_slug: todoSlug,
      prd_url: todo.prdUrl ?? null,
    };
    creatingWsId = tempId;
    workspaces.push(placeholder);
    selectWorkspace(tempId);

    // Optimistically remove the todo card immediately on start
    handleRemoveTodo(todoId);

    try {
      const ws = await bindWorkspace({
        repoId,
        featureSlug: todoSlug,
        taskTitle: todo.title,
        taskDescription: todo.description || undefined,
        taskType: todo.taskType ?? "feature",
        skipWireframe: false,
        prdUrl: todo.prdUrl,
      });
      const idx = workspaces.findIndex((w) => w.id === tempId);
      if (idx >= 0) workspaces[idx] = ws;
      selectedWsId = ws.id;
      creatingWsId = null;
      if (todo.planMode) planModeByWorkspace.set(ws.id, true);
      if (todo.model) modelByWorkspace.set(ws.id, todo.model);

      // Load default provider info for the new workspace
      getWorkspaceProviderInfo(ws.id).then((info) => {
        providerInfoByWorkspace.set(ws.id, info);
      }).catch(() => {});

      // Build prompt from title + description
      const promptText = todo.description
        ? `${todo.title}\n\n${todo.description}`
        : todo.title;

      // Images are already saved to disk — reference paths directly
      const todoPaths = todo.imagePaths ?? [];
      const todoMentionPaths = todo.mentionPaths ?? [];
      let fullPrompt = promptText;

      // Add mentioned file references
      if (todoMentionPaths.length > 0) {
        const mentionRefs = todoMentionPaths.map((p) => `@${p}`).join("\n");
        fullPrompt = fullPrompt
          ? `${fullPrompt}\n\nReferenced files:\n${mentionRefs}`
          : `Referenced files:\n${mentionRefs}`;
      }

      if (todoPaths.length > 0) {
        const refs = todoPaths.join("\n");
        const imageInstructions =
          todoPaths.length === 1
            ? `I've attached an image. Read it using the Read tool:\n${refs}`
            : `I've attached ${todoPaths.length} images. Read each using the Read tool:\n${refs}`;
        fullPrompt = fullPrompt
          ? `${imageInstructions}\n\n${fullPrompt}`
          : imageInstructions;
      }

      // Send the todo task as the initial prompt (hidden — user already saw it on the card)
      routeMessage(ws.id, {
        id: crypto.randomUUID(),
        prompt: promptText,
        fullPrompt,
        images: [],
        mentions: [],
        planMode: todo.planMode ?? false,
        thinkingMode: todo.thinkingMode ?? repoSettings?.default_thinking ?? false,
        model: todo.model ?? "",
        hidden: true,
      });

      // Re-evaluate so autopilot can spawn the next task if slots remain
      if (autopilotEnabled) evaluateAutopilot();
    } catch (e) {
      const failIdx = workspaces.findIndex((w) => w.id === tempId);
      if (failIdx >= 0) workspaces.splice(failIdx, 1);
      if (selectedWsId === tempId) selectedWsId = null;
      creatingWsId = null;
      // Restore the optimistically removed todo card
      todos.push(todo);
      persistTodos();
      addToast(String(e));
    }
  }

  function handleKanbanCardClick(wsId: string) {
    selectedWsId = wsId;
    appMode = "work";
    chatExpanded = true;
    refreshPrStatus(wsId);
    refreshBaseUpdates(wsId);
    // Just open the workspace chat panel — do NOT spawn a new agent.
    // The existing session (if any) is resumed via the persisted session_id.
  }

  // ── Workspace handlers ────────────────────────────────

  async function handleRemove(wsId: string) {
    const ws = workspaces.find((w) => w.id === wsId);
    const name = ws?.name ?? wsId;

    const confirmed = await confirm(
      `This will permanently remove "${name}" — its worktree, messages, and session data will be deleted.`,
      { title: "Remove workspace?", kind: "warning", okLabel: "Remove", cancelLabel: "Cancel" },
    );
    if (!confirmed) return;



    // Optimistic: remove from UI immediately
    const idx = workspaces.findIndex((w) => w.id === wsId);
    const removed = idx >= 0 ? workspaces[idx] : null;
    if (idx >= 0) workspaces.splice(idx, 1);
    if (selectedWsId === wsId) selectedWsId = null;
    if (creatingWsId === wsId) creatingWsId = null;
    clearWorkspaceData(wsId);
    sendingByWorkspace.delete(wsId);
    queueByWorkspace.delete(wsId);
    pendingDrain.delete(wsId);
    prStatusMap.delete(wsId);
    removePrStatusCacheEntry(wsId);
    changeCounts.delete(wsId);
    baseBehindMap.delete(wsId);
    updatingBranchMap.delete(wsId);
    planModeByWorkspace.delete(wsId);
    thinkingModeByWorkspace.delete(wsId);
    modelByWorkspace.delete(wsId);
    needsHumanByWorkspace.delete(wsId);
    lastClassifiedText.delete(wsId);
    lastPrSyncAt.delete(wsId);
    lastPrPolledAt.delete(wsId);
    autopilotInflight.delete(wsId);

    removeWorkspace(wsId).catch((e) => {
      // Restore on failure
      if (removed) workspaces.push(removed);
      addToast(String(e));
    });
  }

  async function syncWorkspacePhase(wsId: string) {
    const ws = workspaces.find((w) => w.id === wsId);
    if (!ws) return;
    try {
      const content = await readWorkspaceFile(wsId, ".workflow-state.json");
      const stateJson = JSON.parse(content);
      const features = stateJson.features;
      if (features && features[ws.feature_slug]) {
        const phaseStr = features[ws.feature_slug].phase || "todo";
        const newPhase = phaseStr as WorkflowPhase;
        if (newPhase !== ws.phase) {
          const updated = await advancePhase(wsId, newPhase);
          const idx = workspaces.findIndex((w) => w.id === wsId);
          if (idx >= 0) workspaces[idx] = updated;
        }
      }
    } catch {
      // File may not exist yet — ignore
    }
  }

  /**
   * Two-session JJ setup orchestrator. Triggered by `jj_workspace_path` event.
   *
   * Session 1 (setup, phase=todo, cwd=scratch) emitted WORKSPACE_PATH. Its
   * job is done — fire-and-forget. We:
   *   1. Bind the new path on the workspace (clears stale session_id).
   *   2. Force-advance phase out of `todo` to `brainstorming` (idempotent if
   *      agent already wrote .workflow-state.json).
   *   3. Sync from .workflow-state.json (in case agent advanced further).
   *   4. Kill session 1 — no trailing tool calls.
   *   5. Spawn session 2 in the new path with a phase-appropriate prompt.
   *      That session's id becomes the persistent one for the rest of the task.
   */
  async function handleJjWorkspacePathEvent(wsId: string, path: string) {
    let updatedWs: WorkspaceInfo;
    try {
      updatedWs = await updateJjWorkspacePath(wsId, path);
    } catch (e) {
      console.error("Failed to update JJ workspace path:", e);
      return;
    }
    let idx = workspaces.findIndex((w) => w.id === wsId);
    if (idx >= 0) workspaces[idx] = updatedWs;

    if (updatedWs.phase === "todo") {
      try {
        const advanced = await advancePhase(wsId, "brainstorming");
        idx = workspaces.findIndex((w) => w.id === wsId);
        if (idx >= 0) workspaces[idx] = advanced;
      } catch (e) {
        console.warn("Failed to advance phase after JJ setup:", e);
      }
    }
    await syncWorkspacePhase(wsId);

    // Session 1 is fire-and-forget. Kill before spawning session 2 so the
    // backend's session_ids slot is clear for the new session's id capture.
    try { await killSetupAgent(wsId); } catch { /* non-fatal */ }
    setSending(wsId, false);
    agentTaskByWorkspace.delete(wsId);

    // Session 2 — persistent session in the new jj path.
    const ws = workspaces.find((w) => w.id === wsId);
    if (ws && ws.jj_workspace_path && ws.phase !== "todo") {
      const phasePrompt = getPhaseAdvancePrompt(ws, ws.phase as WorkflowPhase);
      sendPrompt(wsId, phasePrompt, `Start ${ws.phase}`).catch((e) => addToast(String(e)));
    }
  }

  async function handleContinueWorkspace(wsId: string) {
    const ws = workspaces.find((w) => w.id === wsId);
    if (!ws) return;

    // Sync phase from .workflow-state.json before continuing
    await syncWorkspacePhase(wsId);

    if (needsApprovalByWorkspace.has(wsId) || planModeByWorkspace.get(wsId) === true) {
      // Agent is waiting for approval — inline plan content into prompt
      needsApprovalByWorkspace.delete(wsId);
      planModeByWorkspace.set(wsId, false);
      sendPrompt(wsId, buildApprovePrompt(wsId), "Approving plan");
      addAutopilotEvent("auto_answer", `User approved plan for workspace`, wsId);
    } else {
      // Normal continue — context-aware prompt with phase + last summary
      const built = await buildContinuePrompt(ws);
      if (
        ws.phase === "pr_review" &&
        built.nextPhase === "completion" &&
        !built.advancing &&
        !canAdvanceToCompletion(ws)
      ) {
        const pr = prStatusMap.get(wsId);
        addToast(
          pr && pr.number > 0
            ? `Cannot complete: PR #${pr.number} not merged yet.`
            : "Cannot complete: no merged PR detected.",
        );
      }
      sendPrompt(wsId, built.prompt, built.advancing ? "Advancing phase" : "Continuing work");
      addAutopilotEvent(
        built.advancing ? "phase_advance" : "auto_answer",
        built.advancing
          ? `User advanced ${ws.name} (phase complete)`
          : `User prompted workspace to continue`,
        wsId,
      );
    }
  }

  async function handleViewPrd(wsId: string) {
    const ws = workspaces.find((w) => w.id === wsId);
    if (!ws) return;
    // Try common PRD paths
    const prdPaths = [
      `docs/prd/${ws.feature_slug}.md`,
      `docs/prd/${ws.feature_slug}/prd.md`,
      `docs/${ws.feature_slug}.md`,
      `prd/${ws.feature_slug}.md`,
    ];
    for (const relPath of prdPaths) {
      try {
        const fullPath = `${ws.worktree_path}/${relPath}`;
        await openFile(fullPath);
        return;
      } catch {
        // Try next path
      }
    }
    addToast("PRD file not found. Expected at docs/prd/<feature-slug>.md");
  }

  async function handleRemoveAllDone() {
    const ids = doneWs.map((w) => w.id);
    if (ids.length === 0) return;

    const confirmed = await confirm(
      `This will permanently remove ${ids.length} completed workspace${ids.length > 1 ? "s" : ""} and all their data.`,
      { title: "Remove all done?", kind: "warning", okLabel: "Remove all", cancelLabel: "Cancel" },
    );
    if (!confirmed) return;

    for (const wsId of ids) {
      const idx = workspaces.findIndex((w) => w.id === wsId);
      if (idx >= 0) workspaces.splice(idx, 1);
      if (selectedWsId === wsId) selectedWsId = null;
      if (creatingWsId === wsId) creatingWsId = null;
      clearWorkspaceData(wsId);
      sendingByWorkspace.delete(wsId);
      queueByWorkspace.delete(wsId);
      pendingDrain.delete(wsId);
      prStatusMap.delete(wsId);
      removePrStatusCacheEntry(wsId);
      changeCounts.delete(wsId);
      planModeByWorkspace.delete(wsId);
      thinkingModeByWorkspace.delete(wsId);
      needsHumanByWorkspace.delete(wsId);
      lastClassifiedText.delete(wsId);
      lastPrSyncAt.delete(wsId);
      lastPrPolledAt.delete(wsId);
      autopilotInflight.delete(wsId);

      removeWorkspace(wsId).catch((e) => {
        addToast(String(e));
      });
    }
  }

  // ── Send pipeline ───────────────────────────────────────

  /** Core send — assumes caller has verified it's safe to send. */
  async function sendDirect(wsId: string, msg: QueuedMessage) {

    setSending(wsId, true);

    if (msg.actionLabel) {
      addActionMessage(wsId, crypto.randomUUID(), msg.actionLabel);
    } else {
      addUserMessage(wsId, crypto.randomUUID(), msg.prompt || "(images attached)", msg.imageDataUrls, msg.msgMentions, msg.planMode || undefined, msg.hidden);
    }

    try {
      await sendMessage(wsId, msg.fullPrompt, (event: AgentEvent) => {
        if (event.type === "assistant_message") {
          const toolUses = event.tool_uses.map((t) => ({
            name: t.name,
            input: t.input_preview ?? "",
            filePath: t.file_path,
            oldString: t.old_string,
            newString: t.new_string,
          }));
          addAssistantMessage(
            wsId,
            crypto.randomUUID(),
            event.text.trim(),
            toolUses,
            event.thinking,
          );
          if (event.tool_uses.length > 0) {
            diffRefreshTrigger++;
            const last = event.tool_uses[event.tool_uses.length - 1];
            agentTaskByWorkspace.set(wsId, formatToolTask(last.name, last.input_preview));
          } else if (event.text.trim()) {
            agentTaskByWorkspace.set(wsId, "Thinking...");
          }
        } else if (event.type === "usage") {
          if (event.cumulative) {
            finalizeTurnTokens(wsId, event.input_tokens, event.output_tokens);
          } else {
            addTurnTokens(wsId, event.input_tokens, event.output_tokens);
          }
        } else if (event.type === "jj_workspace_path") {
          void handleJjWorkspacePathEvent(wsId, event.path);
        } else if (event.type === "done") {
          setSending(wsId, false);
          agentTaskByWorkspace.delete(wsId);
          diffRefreshTrigger++;
          const doneRefresh = Promise.all([
            refreshChangeCounts(wsId),
            refreshPrStatus(wsId),
          ]);
          chatPanelApis.get(wsId)?.refreshSuggestions();
          if (activeRepo) {
            listWorkspaces(activeRepo.id)
              .then((fresh) => {
                const freshIds = new Set(fresh.map((w) => w.id));
                for (const fw of fresh) {
                  const idx = workspaces.findIndex((w) => w.id === fw.id);
                  if (idx >= 0) {
                    workspaces[idx] = fw;
                  } else {
                    workspaces.push(fw);
                  }
                }
                for (let i = workspaces.length - 1; i >= 0; i--) {
                  if (!freshIds.has(workspaces[i].id) && workspaces[i].id !== creatingWsId) {
                    workspaces.splice(i, 1);
                  }
                }
              })
              .catch(() => {});
          }
          pendingDrain.set(wsId, true);
          if (autopilotEnabled) {
            doneRefresh.then(() => evaluateAutopilot());
          }
        } else if (event.type === "error") {
          addToast(event.message);
          setSending(wsId, false);
          agentTaskByWorkspace.delete(wsId);
          pendingDrain.delete(wsId);
          if (autopilotEnabled) {
            autopilotErrorWs.add(wsId);
            const ws = workspaces.find(w => w.id === wsId);
            addAutopilotEvent("error", `Agent error on ${ws?.name ?? wsId}: ${event.message}`, wsId, ws?.name);
            evaluateAutopilot();
          }
        }
      }, msg.planMode, msg.thinkingMode, msg.model);
    } catch (e) {
      addToast(String(e));
      setSending(wsId, false);
      pendingDrain.delete(wsId);
    }
  }

  /** Shift next queued message and send it. */
  function drainQueue(wsId: string) {
    const queue = queueByWorkspace.get(wsId);
    if (!queue || queue.length === 0) return;
    const next = queue.shift()!;
    queueByWorkspace.set(wsId, [...queue]);
    sendDirect(wsId, next);
  }

  /** Remove a specific message from the queue. */
  function removeFromQueue(wsId: string, messageId: string) {
    const queue = queueByWorkspace.get(wsId);
    if (!queue) return;
    queueByWorkspace.set(wsId, queue.filter(q => q.id !== messageId));
  }

  /** Stop the current agent and immediately send a queued message. */
  async function handleSendQueuedNow(wsId: string, messageId: string) {
    const queue = queueByWorkspace.get(wsId);
    if (!queue) return;
    const idx = queue.findIndex(q => q.id === messageId);
    if (idx < 0) return;
    const msg = queue[idx];
    // Remove from queue
    queue.splice(idx, 1);
    queueByWorkspace.set(wsId, [...queue]);
    // Stop current agent
    try {
      await stopAgent(wsId);
      setSending(wsId, false);
    } catch (e) {
      addToast(String(e));
      return;
    }
    // Send the queued message directly
    sendDirect(wsId, msg);
  }

  /** Route a QueuedMessage: send directly, or enqueue if busy. */
  function routeMessage(wsId: string, msg: QueuedMessage) {
    if (sendingByWorkspace.get(wsId)) {
      // Agent busy → enqueue
      const queue = queueByWorkspace.get(wsId) ?? [];
      queue.push(msg);
      queueByWorkspace.set(wsId, [...queue]);
      return;
    }
    if ((queueByWorkspace.get(wsId)?.length ?? 0) > 0) {
      // Idle but queue exists (e.g. after stop) → enqueue + drain
      const queue = queueByWorkspace.get(wsId)!;
      queue.push(msg);
      queueByWorkspace.set(wsId, [...queue]);
      drainQueue(wsId);
      return;
    }
    // Idle, no queue → send directly
    sendDirect(wsId, msg);
  }

  async function sendPrompt(wsId: string, prompt: string, actionLabel?: string) {
    const thinkingMode = thinkingModeByWorkspace.get(wsId) ?? repoSettings?.default_thinking ?? false;
    const model = modelByWorkspace.get(wsId) ?? "";
    routeMessage(wsId, {
      id: crypto.randomUUID(),
      prompt,
      fullPrompt: prompt,
      images: [],
      mentions: [],
      planMode: false,
      thinkingMode,
      model,
      actionLabel,
    });
  }

  async function handleSend(prompt: string, images: PastedImage[] = [], mentions: Mention[] = [], planMode: boolean = false) {
    if (!selectedWsId || reviewByWorkspace.has(selectedWsId)) return;
    const wsId = selectedWsId;
    // User intervened — clear autopilot needs_human flag so the loop can resume.
    needsHumanByWorkspace.delete(wsId);
    lastClassifiedText.delete(wsId);
    const thinkingMode = thinkingModeByWorkspace.get(wsId) ?? repoSettings?.default_thinking ?? false;
    const model = modelByWorkspace.get(wsId) ?? "";

    // Save images to workspace dir, collect file paths
    let imagePaths: string[] = [];
    if (images.length > 0) {
      try {
        imagePaths = await Promise.all(
          images.map((img) => saveImage(wsId, img.base64, img.extension)),
        );
      } catch (e) {
        addToast(`Failed to save images: ${e}`);
        return;
      }
    }

    // Resolve mentioned files — read contents and prepend as context blocks
    let contextBlocks: string[] = [];
    for (const mention of mentions) {
      if (mention.type === "file") {
        try {
          const content = await readWorkspaceFile(wsId, mention.path);
          const lines = content.split("\n").length;
          const focusAttr = mention.lineNumber ? ` focus_line="${mention.lineNumber}"` : "";
          contextBlocks.push(`<file path="${mention.path}" lines="${lines}"${focusAttr} source="mention">\n${content}\n</file>`);
        } catch {
          contextBlocks.push(`<file path="${mention.path}" source="mention">(could not read file — use Read tool to access)</file>`);
        }
      } else if (mention.type === "folder") {
        contextBlocks.push(`<folder path="${mention.path}" />`);
      }
    }

    // Build prompt with context + image references
    let fullPrompt = prompt;
    if (contextBlocks.length > 0) {
      const contextSection = contextBlocks.join("\n\n");
      fullPrompt = `${contextSection}\n\n${fullPrompt}`;
    }
    if (imagePaths.length > 0) {
      const refs = imagePaths.map((p) => p).join("\n");
      const imageInstructions =
        imagePaths.length === 1
          ? `I've attached an image. Read it using the Read tool:\n${refs}`
          : `I've attached ${imagePaths.length} images. Read each using the Read tool:\n${refs}`;
      fullPrompt = fullPrompt
        ? `${imageInstructions}\n\n${fullPrompt}`
        : imageInstructions;
    }

    const dataUrls = images.length > 0 ? images.map((img) => img.dataUrl) : undefined;
    const msgMentions = mentions.length > 0 ? mentions.map((m) => ({ type: m.type, path: m.path, displayName: m.displayName })) : undefined;

    routeMessage(wsId, {
      id: crypto.randomUUID(),
      prompt,
      fullPrompt,
      images,
      imageDataUrls: dataUrls,
      mentions,
      msgMentions,
      planMode,
      thinkingMode,
      model,
    });
  }

  /** Send immediately, bypassing the queue. Used for AskUserQuestion answers. */
  async function handleSendImmediate(prompt: string) {
    if (!selectedWsId) return;
    const wsId = selectedWsId;
    const thinkingMode = thinkingModeByWorkspace.get(wsId) ?? repoSettings?.default_thinking ?? false;
    const model = modelByWorkspace.get(wsId) ?? "";
    sendDirect(wsId, {
      id: crypto.randomUUID(),
      prompt,
      fullPrompt: prompt,
      images: [],
      mentions: [],
      planMode: false,
      thinkingMode,
      model,
    });
  }

  async function handleRename(wsId: string, newName: string) {
    try {
      const updated = await renameBranch(wsId, newName);
      const idx = workspaces.findIndex((w) => w.id === wsId);
      if (idx >= 0) {
        workspaces[idx] = updated;
      }
    } catch (e) {
      addToast(String(e));
    }
  }

  async function triggerPrAction(wsId: string, opts?: { skipMerge?: boolean }) {
    const ws = workspaces.find(w => w.id === wsId);
    if (!ws || !activeRepo) return;
    if (gitOpInProgress.get(wsId)) return;

    const pr = prStatusMap.get(wsId);

    if (pr && pr.state === "open") {
      const cc = changeCounts.get(wsId);
      const hasLocalChanges = cc && (cc.additions !== pr.additions || cc.deletions !== pr.deletions);

      // ── Agent-delegated: conflicts & failing checks need reasoning ──
      if (pr.mergeable === "conflicting") {
        const baseBranch = activeRepo.default_branch;
        sendPrompt(wsId, `PR #${pr.number} has merge conflicts with ${baseBranch}.\n\nResolve them:\n1. Run \`git fetch origin ${baseBranch}\`\n2. Run \`git merge origin/${baseBranch}\`\n3. Resolve all conflicts\n4. Commit the merge\n5. Push\n\nIf the conflicts are complex, explain what's conflicting before resolving.`, `Resolving conflicts on PR #${pr.number}`);
        return;
      }
      if (pr.checks === "failing") {
        sendPrompt(wsId, `PR #${pr.number} has failing checks. Investigate the failures using \`gh pr checks ${pr.number}\`, fix the issues, commit, and push.`, `Fixing checks on PR #${pr.number}`);
        return;
      }

      // ── Direct CLI: commit & push ──
      if (hasLocalChanges) {
        gitOpInProgress.set(wsId, true);
        addActionMessage(wsId, crypto.randomUUID(), `Committing & pushing to PR #${pr.number}`);
        try {
          const msg = await generateCommitMessage(wsId);
          try {
            await gitCommit(wsId, msg);
          } catch (commitErr) {
            // Agent may have already committed — nothing to commit is not fatal
            if (!String(commitErr).includes("Nothing to commit")) throw commitErr;
          }
          await gitPush(wsId);
          addToast("Pushed successfully", "success");
          refreshChangeCounts(wsId);
          refreshPrStatus(wsId);
        } catch (e) {
          addToast(String(e));
          sendPrompt(wsId, `This git operation failed:\n\n\`\`\`\n${e}\n\`\`\`\n\nDiagnose the issue and fix it.`, "Fixing git error");
        } finally {
          gitOpInProgress.delete(wsId);
        }
        return;
      }

      // ── Direct CLI: push only ──
      if (pr.ahead_by > 0) {
        gitOpInProgress.set(wsId, true);
        addActionMessage(wsId, crypto.randomUUID(), `Pushing to PR #${pr.number}`);
        try {
          await gitPush(wsId);
          addToast("Pushed successfully", "success");
          refreshPrStatus(wsId);
        } catch (e) {
          addToast(String(e));
          sendPrompt(wsId, `This git operation failed:\n\n\`\`\`\n${e}\n\`\`\`\n\nDiagnose the issue and fix it.`, "Fixing git error");
        } finally {
          gitOpInProgress.delete(wsId);
        }
        return;
      }

      // ── Direct CLI: merge (skipped in autopilot) ──
      if (opts?.skipMerge) return;
      gitOpInProgress.set(wsId, true);
      addActionMessage(wsId, crypto.randomUUID(), `Merging PR #${pr.number}`);
      try {
        await ghPrMerge(wsId, pr.number);
        addToast(`PR #${pr.number} merged`, "success");
        refreshPrStatus(wsId);

        // Post-merge: refresh hot context + trigger knowledge base update
        if (activeRepo) {
          regenerateHot(activeRepo.id).catch(() => {});
          if (contextBuildStatus === "built") {
            updateContextAfterMerge(activeRepo.id, wsId, (event) => {
              if (event.type === "done") {
                addToast("Knowledge base updated after merge", "info");
                getContextMeta(activeRepo!.id).then((m) => { contextBuildStatus = m.build_status; }).catch(() => {});
              }
            }).catch(() => {});
          }
        }
      } catch (e) {
        addToast(String(e));
        sendPrompt(wsId, `This git operation failed:\n\n\`\`\`\n${e}\n\`\`\`\n\nDiagnose the issue and fix it.`, "Fixing git error");
      } finally {
        gitOpInProgress.delete(wsId);
      }
      return;
    }

    // ── No PR: commit & push directly, then agent creates PR ──
    const baseBranch = activeRepo.default_branch;
    const files = await getChangedFiles(wsId).catch(() => []);
    const template = await getPrTemplate(activeRepo.id).catch(() => "");

    gitOpInProgress.set(wsId, true);
    try {
      if (files.length > 0) {
        addActionMessage(wsId, crypto.randomUUID(), "Committing & pushing changes");
        const msg = await generateCommitMessage(wsId);
        try {
          await gitCommit(wsId, msg);
        } catch (commitErr) {
          if (!String(commitErr).includes("Nothing to commit")) throw commitErr;
        }
        await gitPush(wsId);
      } else {
        addActionMessage(wsId, crypto.randomUUID(), "Pushing to origin");
        await gitPush(wsId);
      }
    } catch (e) {
      addToast(String(e));
      sendPrompt(wsId, `This git operation failed:\n\n\`\`\`\n${e}\n\`\`\`\n\nDiagnose the issue and fix it.`, "Fixing git error");
      gitOpInProgress.delete(wsId);
      return;
    }
    gitOpInProgress.delete(wsId);

    let prompt: string;
    const customMsg = repoSettings?.pr_message?.trim();

    if (customMsg) {
      prompt = customMsg
        .replace(/\{\{branch\}\}/g, ws.branch)
        .replace(/\{\{base_branch\}\}/g, baseBranch)
        .replace(/\{\{file_count\}\}/g, String(files.length))
        .replace(/\{\{pr_template\}\}/g, template
          ? `\n## PR Description Template\n\nThis workspace has a PR template. Use it:\n\n\`\`\`markdown\n${template}\n\`\`\`\n`
          : "");
    } else {
      prompt = `The code is already committed and pushed to origin.\n\n`;
      prompt += `Create a pull request using \`gh pr create --base ${baseBranch}\`.\n`;
      prompt += `Keep the title under 80 characters. Keep the description under five sentences unless there's a template.\n`;
      prompt += `Base your PR title and description on what we've been working on in this conversation.\n`;

      if (template) {
        prompt += `\n## PR Description Template\n\nThis repo has a PR template. Use it:\n\n\`\`\`markdown\n${template}\n\`\`\`\n`;
      }
    }

    sendPrompt(wsId, prompt, "Creating pull request");
  }

  async function handlePrAction() {
    if (!selectedWs) return;
    chatExpanded = true;
    triggerPrAction(selectedWs.id);
  }

  async function handleStop() {
    if (!selectedWsId) return;
    try {
      await stopAgent(selectedWsId);
      setSending(selectedWsId, false);
    } catch (e) {
      addToast(String(e));
    }
  }

  function formatToolTask(toolName: string, inputPreview?: string): string {
    const verbs: Record<string, string> = {
      Read: "Reading",
      Grep: "Searching",
      Glob: "Finding files",
      Bash: "Running command",
      Edit: "Editing",
      Write: "Writing",
      Agent: "Delegating",
    };
    const verb = verbs[toolName] ?? `Using ${toolName}`;
    return inputPreview ? `${verb} ${inputPreview}` : `${verb}...`;
  }

  async function triggerReview(wsId: string) {
    if (!activeRepo) return;
    const ws = workspaces.find(w => w.id === wsId);
    if (!ws) return;

    if (sendingByWorkspace.get(wsId) || reviewByWorkspace.has(wsId)) return;

    // Show immediate UI feedback before any async work
    addActionMessage(wsId, crypto.randomUUID(), "Reviewing code");

    const hasContext = contextBuildStatus === "built";
    reviewByWorkspace.set(wsId, {
      status: "running",
      currentTask: hasContext ? "Checking invariants..." : "Starting review...",
      resultMarkdown: "",
    });

    // Invariant pre-check: run before review if knowledge base is built
    if (hasContext) {
      try {
        const result = await checkInvariants(wsId);
        if (!result.passed && result.violations.length > 0) {
          const violationText = result.violations
            .map(v => `- ${v.invariant_id}: ${v.description} (${v.file}:${v.line})`)
            .join("\n");
          // In autopilot: send to agent to fix
          if (autopilotEnabled) {
            reviewByWorkspace.delete(wsId);
            addActionMessage(wsId, crypto.randomUUID(), "Fixing invariant violations");
            sendPrompt(wsId, `These invariant violations were found in your changes:\n\n${violationText}\n\nFix all of them before proceeding.`, "Fixing invariant violations");
            return;
          }
          // Manual: show violations as a warning toast, proceed anyway
          addToast(`Invariant violations found:\n${violationText}`, "error");
        }
      } catch {
        // Fail-open: if check fails, proceed with review
      }
      // Update task now that invariants are done
      const review = reviewByWorkspace.get(wsId);
      if (review) {
        review.currentTask = "Starting review...";
        reviewByWorkspace.set(wsId, { ...review });
      }
    }

    const pr = prStatusMap.get(wsId);

    const baseBranch = activeRepo.default_branch;

    const customMsg = repoSettings?.review_message?.trim();
    let reviewPrompt = DEFAULT_REVIEW_PROMPT;
    if (customMsg) {
      reviewPrompt += `\n\n## Additional Instructions\n\n${customMsg}`;
    }
    reviewPrompt = reviewPrompt
      .replace(/\{\{branch\}\}/g, ws.branch)
      .replace(/\{\{base_branch\}\}/g, baseBranch)
      .replace(/\{\{pr_number\}\}/g, pr?.state === "open" ? String(pr.number) : "N/A")
      .replace(/\{\{pr_title\}\}/g, pr?.state === "open" ? (pr.title ?? "") : "N/A");

    try {
      await sendMessage(wsId, reviewPrompt, (event: AgentEvent) => {
        const review = reviewByWorkspace.get(wsId);
        if (!review) return;

        if (event.type === "assistant_message") {
          if (event.tool_uses.length > 0) {
            const last = event.tool_uses[event.tool_uses.length - 1];
            review.currentTask = formatToolTask(last.name, last.input_preview);
          }
          if (event.text.trim()) {
            review.resultMarkdown = event.text.trim();
          }
          reviewByWorkspace.set(wsId, { ...review });
        } else if (event.type === "usage") {
          if (event.cumulative) {
            finalizeTurnTokens(wsId, event.input_tokens, event.output_tokens);
          } else {
            addTurnTokens(wsId, event.input_tokens, event.output_tokens);
          }
        } else if (event.type === "jj_workspace_path") {
          updateJjWorkspacePath(wsId, event.path).catch((e) => {
            console.error("Failed to update JJ workspace path:", e);
          });
        } else if (event.type === "done") {
          review.status = "complete";
          reviewByWorkspace.set(wsId, { ...review });
          evaluateAutopilot();
        } else if (event.type === "error") {
          review.status = "complete";
          review.resultMarkdown = `**Review failed:** ${event.message}`;
          reviewByWorkspace.set(wsId, { ...review });
          evaluateAutopilot();
        }
      });
    } catch (e) {
      const review = reviewByWorkspace.get(wsId);
      if (review) {
        review.status = "complete";
        review.resultMarkdown = `**Review failed:** ${e}`;
        reviewByWorkspace.set(wsId, { ...review });
      }
    }
  }

  async function handleReview() {
    if (!selectedWsId) return;
    triggerReview(selectedWsId);
  }

  // Thin wrappers binding the reactive maps to the extracted helpers
  const refreshChangeCounts = (wsId: string) => _refreshChangeCounts(wsId, changeCounts);
  const refreshPrStatus = async (wsId: string): Promise<boolean> => {
    const changed = await _refreshPrStatus(wsId, prStatusMap);
    if (changed) {
      const pr = prStatusMap.get(wsId);
      if (pr && pr.state === "open") {
        refreshChangeCounts(wsId);
      }
    }
    return changed;
  };

  // Check if the active repo is a workflow master folder (not a git repo)
  let isWorkflowMaster = $derived(activeRepo?.is_workflow_workspace ?? false);
  const refreshBaseUpdates = (wsId: string) => _refreshBaseUpdates(wsId, baseBehindMap);

  async function handleUpdateBranch() {
    if (!selectedWs || !activeRepo) return;
    const wsId = selectedWs.id;
    if (updatingBranchMap.get(wsId)) return;

    updatingBranchMap.set(wsId, true);
    try {
      await updateFromBase(wsId);
      addToast("Branch updated from " + activeRepo.default_branch, "success");
      baseBehindMap.set(wsId, 0);
      refreshChangeCounts(wsId);
      diffRefreshTrigger++;
    } catch (e) {
      const errMsg = String(e);
      if (errMsg.includes("conflicts")) {
        addToast("Merge conflicts — delegating to agent", "info");
        const baseBranch = activeRepo.default_branch;
        sendPrompt(wsId, `Updating from ${baseBranch} caused merge conflicts. The automatic merge was aborted.\n\nPlease resolve this:\n1. Run \`git fetch origin ${baseBranch}\`\n2. Run \`git merge origin/${baseBranch}\`\n3. Resolve all conflicts\n4. Commit the merge\n\nIf the conflicts are complex, explain what's conflicting before resolving.`, `Resolving merge conflicts with ${baseBranch}`);
        chatExpanded = true;
      } else {
        addToast(errMsg);
      }
    } finally {
      updatingBranchMap.delete(wsId);
      // Re-check in case the merge resolved or changed the count
      refreshBaseUpdates(wsId);
    }
  }

  function selectWorkspace(wsId: string) {
    selectedWsId = wsId;
    // Refresh PR status in background so it's current when the user lands on the workspace
    refreshPrStatus(wsId);
    refreshBaseUpdates(wsId);
    // Start LSP servers in background (non-blocking)
    lspStartServer(wsId).catch(() => {});
  }
</script>

{#if !activeRepo}
  <div class="home-screen">
    <div class="home-center">
      <!-- Folders list / Add folder -->
      <div class="folders-block">
        {#each repos as repo (repo.id)}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="folder-row"
            onclick={() => selectRepo(repo)}
            onkeydown={(e) => { if (e.key === "Enter") selectRepo(repo); }}
            tabindex="0"
            role="button"
          >
            <div class="folder-meta">
              <span class="folder-name">{repo.display_name}</span>
              <span class="folder-path">{repo.path}</span>
            </div>
            <button
              class="folder-remove"
              title="Remove"
              onclick={(e) => { e.stopPropagation(); handleRemoveRepoFromHome(repo.id); }}
            >&times;</button>
          </div>
        {/each}

        <button
          class="add-folder-btn"
          disabled={!toolsCheck?.all_installed}
          title={toolsCheck?.all_installed ? "" : "Install all required tools first"}
          onclick={handleOpenRepoWithProfile}
        >
          + Add folder
        </button>
        {#if repos.length === 0}
          <span class="add-folder-hint">Pick a folder containing <code>.agentic-workflows</code></span>
        {/if}
      </div>

      <!-- Status checklist row -->
      <div class="status-row">
        <span class="status-item" class:status-ok={statusGhOk} class:status-bad={!statusGhOk}>
          <span class="status-mark">{statusGhOk ? "✓" : "✗"}</span> github
        </span>
        <span class="status-item" class:status-ok={statusGhCliOk} class:status-bad={!statusGhCliOk}>
          <span class="status-mark">{statusGhCliOk ? "✓" : "✗"}</span> gh
        </span>
        <span class="status-item" class:status-ok={statusLarkOk} class:status-bad={!statusLarkOk}>
          <span class="status-mark">{statusLarkOk ? "✓" : "✗"}</span> lark-cli
        </span>
        <span class="status-item" class:status-ok={statusGitOk} class:status-bad={!statusGitOk}>
          <span class="status-mark">{statusGitOk ? "✓" : "✗"}</span> git
        </span>
        <span class="status-item" class:status-ok={statusClaudeOk} class:status-bad={!statusClaudeOk}>
          <span class="status-mark">{statusClaudeOk ? "✓" : "✗"}</span> claude
        </span>
        {#if !statusGhOk && ghStatus?.installed && !ghStatus?.authenticated && !ghAuthInProgress}
          <button class="status-action" onclick={handleGhLogin}>Connect GitHub</button>
        {/if}
        {#if ghAuthInProgress}
          <span class="status-auth">
            {#if ghAuthCode}
              code <code class="device-code">{ghAuthCode}</code> in browser
            {:else}
              opening browser…
            {/if}
            <button class="status-action" onclick={async () => { await cancelGhAuthLogin(); }}>cancel</button>
          </span>
        {/if}
        <button class="status-recheck" onclick={() => { refreshToolsCheck(); checkGhStatus(); }}>Recheck</button>
      </div>
    </div>
  </div>
{:else}
  <div class="app">
    <TitleBar
      bind:this={titleBarRef}
      {repos}
      {activeRepo}
      highlightedRepoIndex={repoDropdownIndex}
      onDropdownClose={() => (repoDropdownIndex = -1)}
      inWorkspace={appMode === "work"}
      workspaceTitle={selectedWs?.task_title ?? selectedWs?.name ?? null}
      onGoToPlan={() => { appMode = "plan"; }}
      onSelectRepo={selectRepo}
      onSettings={() => (showSettings = true)}
      onGoHome={() => { cleanupPlanTerminals(); planView = "kanban"; if (activeRepo) saveAutopilotForRepo(activeRepo.id); activeRepo = null; }}
      {autopilotEnabled}
      onAutopilotToggle={() => { autopilotEnabled = !autopilotEnabled; if (autopilotEnabled) onAutopilotActivated(); else onAutopilotDeactivated(); }}
      autopilotStatus={autopilotEnabled ? `${activeAgentCount}/${maxConcurrentAgents} agents · ${todos.filter(t => t.ready).length} queued` : undefined}
      onShowDepGraph={() => { showDepGraph = !showDepGraph; }}
      {planView}
      onPlanViewChange={(v) => { planView = v; }}
      {repoSettings}
    />

    {#if reviewAlertWs}
      <ReviewAlertBar
        workspace={reviewAlertWs}
        moreCount={reviewAlertMore}
        onReviewNow={() => {
          selectedWsId = reviewAlertWs!.id;
          appMode = "work";
          activeTab = "prd";
        }}
      />
    {/if}

    <div class="mode-stack">
      <div class="mode-layer" class:mode-visible={appMode === "work"} inert={appMode !== "work"}>
        <div class="main-layout">
          <Sidebar
            {workspaces}
            {selectedWsId}
            {creatingWsId}
            {prStatusMap}
            {reviewingWsIds}
            onSelect={selectWorkspace}
            onRename={handleRename}
            onRemove={handleRemove}
            {stagingWsId}
            {stagingError}
            {rebuildingStaging}
            stagingMergedCount={stagingMergedBranches.length}
          />

          <WorkspacePanel
            bind:this={wsPanelRef}
            bind:activeTab
            bind:fileNavigatePath
            bind:fileNavigateLine
            bind:terminalPaneVisible
            {chatExpanded}
            onChatExpandedChange={(v) => { chatExpanded = v; }}
            defaultBranch={activeRepo?.default_branch ?? "main"}
            {selectedWs}
            {selectedWsId}
            {activeWorkspaces}
            {creatingWsId}
            {changeCounts}
            {planModeByWorkspace}
            {thinkingModeByWorkspace}
            {modelByWorkspace}
            {reviewByWorkspace}
            {agentTaskByWorkspace}
            {repoSettings}
            {diffRefreshTrigger}
            prStatus={selectedWsId ? prStatusMap.get(selectedWsId) : undefined}
            wsChanges={selectedWsId ? changeCounts.get(selectedWsId) : undefined}
            baseBehindBy={selectedWsId ? baseBehindMap.get(selectedWsId) ?? 0 : 0}
            updatingBranch={selectedWsId ? updatingBranchMap.get(selectedWsId) ?? false : false}
            isStaging={selectedWsId === stagingWsId}
            stagingMergedCount={stagingMergedBranches.length}
            stagingConflictingCount={stagingConflictingBranches.length}
            contextWarning={contextBuildStatus !== "built"}
            {providerInfoByWorkspace}
            onPrAction={handlePrAction}
            onUpdateBranch={handleUpdateBranch}
            onReview={handleReview}
            reviewRunning={selectedWsId ? reviewByWorkspace.get(selectedWsId)?.status === "running" : false}
            operationInProgress={selectedWsId ? gitOpInProgress.get(selectedWsId) ?? false : false}
            getQueueItems={(wsId) => (queueByWorkspace.get(wsId) ?? []).map(q => ({
              id: q.id,
              prompt: q.prompt,
              imageCount: q.images.length,
              mentionCount: q.mentions.length,
              planMode: q.planMode,
            }))}
            onSend={(prompt, images, mentions, planMode) => handleSend(prompt, images, mentions, planMode)}
            onSendImmediate={(prompt) => handleSendImmediate(prompt)}
            onStop={handleStop}
            onSendNow={(wsId, id) => handleSendQueuedNow(wsId, id)}
            onRemoveFromQueue={(wsId, id) => removeFromQueue(wsId, id)}
            onPlanModeChange={(wsId, enabled) => planModeByWorkspace.set(wsId, enabled)}
            onThinkingModeChange={(wsId, enabled) => thinkingModeByWorkspace.set(wsId, enabled)}
            onModelChange={(wsId, model) => modelByWorkspace.set(wsId, model)}
            onExecutePlan={(wsId) => {
              planModeByWorkspace.set(wsId, false);
              sendPrompt(wsId, "Execute the plan above. Do not ask for confirmation — just do it.", "Executing plan");
            }}
            onChatReady={(wsId, api) => chatPanelApis.set(wsId, api)}
            onDiffQuote={async (text) => {
              if (selectedWsId) {
                chatExpanded = true;
                await tick();
                chatPanelApis.get(selectedWsId)?.insertText(text);
              }
            }}
            onReviewCancel={(wsId) => {
              const wasRunning = reviewByWorkspace.get(wsId)?.status === "running";
              reviewByWorkspace.delete(wsId);
              if (wasRunning) stopAgent(wsId).catch((e) => { addToast(String(e)); });
            }}
            onReviewSendToChat={(wsId, markdown) => {
              reviewByWorkspace.delete(wsId);
              sendPrompt(wsId, `Address all issues from this code review:\n\n${markdown}`, "Addressing review").catch((e) => { addToast(String(e)); });
            }}
            needsHumanReason={selectedWsId ? (needsHumanByWorkspace.get(selectedWsId) ?? null) : null}
            onResumeAutopilot={() => {
              if (!selectedWsId) return;
              needsHumanByWorkspace.delete(selectedWsId);
              lastClassifiedText.delete(selectedWsId);
              if (autopilotEnabled) evaluateAutopilot();
            }}
            needsPlanApproval={(() => {
              if (!selectedWsId) return false;
              // Autopilot will auto-approve on next tick — hide the banner so
              // the user isn't prompted for something the loop already owns.
              if (autopilotEnabled && (repoSettings?.autopilot_auto_approve_plans ?? true)) return false;
              const ws = workspaces.find(w => w.id === selectedWsId);
              if (!ws || ws.status !== "waiting") return false;
              if (needsApprovalByWorkspace.has(selectedWsId)) return true;
              if (planModeByWorkspace.get(selectedWsId) === true) return true;
              // Survives app restart: derive from persisted messages
              return lastAssistantPlanSignal(selectedWsId);
            })()}
            onApprovePlan={() => {
              if (!selectedWsId) return;
              const wsId = selectedWsId;
              needsApprovalByWorkspace.delete(wsId);
              planModeByWorkspace.set(wsId, false);
              addAutopilotEvent("auto_answer", `User approved plan`, wsId);
              sendPrompt(wsId, buildApprovePrompt(wsId), "Approving plan").catch((e) => { addToast(String(e)); });
            }}
            onAutoAnswer={async () => {
              if (!selectedWsId) return;
              const wsId = selectedWsId;
              const lastText = getLastAssistantText(wsId);
              if (!lastText) {
                addToast("No agent message to answer");
                return;
              }
              try {
                const result = await suggestReplies(lastText);
                if (result.replies.length === 0) {
                  addToast("Classifier returned no suggestion — please answer manually");
                  return;
                }
                needsHumanByWorkspace.delete(wsId);
                lastClassifiedText.delete(wsId);
                sendPrompt(wsId, result.replies[0], "Auto-answering").catch((e) => { addToast(String(e)); });
              } catch (e) {
                addToast(`Auto-answer failed: ${e}`);
              }
            }}
            chatInputLocked={(() => {
              if (!autopilotEnabled || !selectedWsId) return false;
              // Allow typing only when human action is genuinely required.
              if (needsApprovalByWorkspace.has(selectedWsId)) return false;
              if (planModeByWorkspace.get(selectedWsId) === true) return false;
              if (needsHumanByWorkspace.has(selectedWsId)) return false;
              return true;
            })()}
            chatInputLockReason="Autopilot is driving this workspace. Disable autopilot or wait for plan approval / question."
          />
        </div>
      </div>

      <div class="mode-layer" class:mode-visible={appMode === "plan"} inert={appMode !== "plan"}>
        <!-- Kanban sub-view -->
        <div class="plan-sub-layer" class:plan-visible={planView === "kanban"}>
          <KanbanBoard
            bind:this={kanbanRef}
            todos={todoItems}
            workspaces={activeWorkspaces}
            {creatingWsId}
            repoId={activeRepo.id}
            repoName={activeRepo.display_name}
            defaultThinkingMode={repoSettings?.default_thinking ?? false}
            needsApprovalByWorkspace={
              autopilotEnabled && (repoSettings?.autopilot_auto_approve_plans ?? true)
                ? new Set<string>()
                : needsApprovalByWorkspace
            }
            needsHumanByWorkspace={needsHumanByWorkspace}
            needsMergeByWorkspace={needsMergeByWorkspace}
            active={appMode === "plan" && planView === "kanban"}
            onCardClick={handleKanbanCardClick}
            onSpawnAgent={handleSpawnFromTodo}
            onNewTodo={handleNewTodo}
            onAddAndStart={handleNewTodoAndStart}
            onEditTodo={handleEditTodo}
            onRemoveTodo={handleRemoveTodo}
            onToggleReady={handleToggleReady}
            onRemoveWorkspace={handleRemove}
            onContinueWorkspace={handleContinueWorkspace}
            onViewPrd={handleViewPrd}
            onManualCheckout={handleManualCheckout}
            onPrCheckout={handlePrCheckout}
            onComboCheckout={handleComboCheckout}
            {autopilotEnabled}
            {autopilotEvents}
            autopilotActiveAgents={activeAgentCount}
            autopilotMaxAgents={maxConcurrentAgents}
            autopilotTodoQueue={todos.filter(t => t.ready).length}
            autopilotPrioritizing={autopilotPrioritizing}
            autopilotRebuildingStaging={rebuildingStaging}
            onAutopilotCommand={handleAutopilotCommand}
          />
        </div>

        <!-- Files sub-view -->
        <div class="plan-sub-layer" class:plan-visible={planView === "files"}>
          <FileBrowser scope={{ type: "repo", repoId: activeRepo.id }} />
        </div>

        <!-- Terminal sub-view -->
        <div class="plan-sub-layer plan-terminal-layout" class:plan-visible={planView === "terminal"}>
          <div class="plan-terminal-tabs">
            {#each planTerminalTabs as tab (tab.id)}
              <button
                class="plan-term-tab"
                class:active={tab.id === planActiveTerminalTab}
                onclick={() => { planActiveTerminalTab = tab.id; }}
              >
                {tab.label}
                {#if planTerminalTabs.length > 1}
                  <span
                    class="tab-close"
                    role="button"
                    tabindex="-1"
                    onclick={(e) => { e.stopPropagation(); removePlanTerminalTab(tab.id); }}
                  >&times;</span>
                {/if}
              </button>
            {/each}
            <button class="plan-term-add" onclick={addPlanTerminalTab} title="New terminal">
              <Plus size={12} />
            </button>
          </div>
          <div class="plan-terminal-body">
            {#each planTerminalTabs as tab (tab.id)}
              {@const isVisible = tab.id === planActiveTerminalTab && planView === "terminal" && appMode === "plan"}
              <div class="plan-terminal-layer" class:visible={isVisible} inert={!isVisible}>
                <TerminalView
                  scope={{ type: "repo", repoId: activeRepo.id }}
                  terminalId={tab.id}
                  visible={isVisible}
                />
              </div>
            {/each}
          </div>
        </div>
      </div>
    </div>

    {#if showDepGraph}
      <DependencyGraph
        todos={todoItems}
        workspaces={activeWorkspaces}
        {prStatusMap}
        onClose={() => { showDepGraph = false; }}
      />
    {/if}

    {#if showSearchModal && selectedWsId}
      <SearchModal
        workspaceId={selectedWsId}
        onClose={() => { showSearchModal = false; }}
        onAddToContext={(path, displayName, lineNumber) => {
          showSearchModal = false;
          chatPanelApis.get(selectedWsId!)?.addMention({ type: "file", path, displayName, lineNumber });
          chatExpanded = true;
        }}
        onOpenInFiles={(path, lineNumber) => {
          showSearchModal = false;
          fileNavigatePath = path;
          fileNavigateLine = lineNumber;
          activeTab = "files";
        }}
      />
    {/if}

    {#if showSettings}
      <RepoSettingsPanel
        repoId={activeRepo.id}
        repoName={activeRepo.display_name}
        repoPath={activeRepo.path}
        {lspStatusMap}
        workspaceId={selectedWsId}
        onClose={() => {
          showSettings = false;
          if (activeRepo) {
            getRepoSettings(activeRepo.id).then((s) => { repoSettings = s; }).catch(() => {});
            listRepos().then((r) => {
              repos = r;
              const updated = r.find((x) => x.id === activeRepo!.id);
              if (updated) activeRepo = updated;
            }).catch(() => {});
          }
        }}
      />
    {/if}

    <!-- App-wide status bar -->
    <div class="app-statusbar">
      <div class="statusbar-left">
        {#each [...lspStatusMap] as [serverId, info]}
          {@const busy = info.status === "starting" || info.status === "indexing"}
          <span class="lsp-pill" class:busy class:error={info.status === "error"} class:ready={info.status === "ready"} class:stopped={info.status === "stopped"}>
            {#if busy}<span class="lsp-pill-spinner"></span>{/if}
            {serverId}
          </span>
        {/each}
      </div>
      <div class="statusbar-right"></div>
    </div>
  </div>
{/if}

<Toasts />

<style>
  /* ── Home screen ────────────────────────────────── */

  .home-screen {
    height: 100vh;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    padding: 1.5rem 2rem;
  }

  .home-center {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 1.4rem;
    width: 100%;
    max-width: 480px;
  }

  .folders-block {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 0.4rem;
    width: 100%;
  }
  .folder-row {
    display: flex;
    align-items: center;
    gap: 0.7rem;
    padding: 0.65rem 0.85rem;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 8px;
    cursor: pointer;
    transition: border-color 0.15s, background 0.15s;
  }
  .folder-row:hover { border-color: var(--border-light); }
  .folder-meta {
    display: flex;
    flex-direction: column;
    gap: 0.1rem;
    flex: 1;
    min-width: 0;
  }
  .folder-name {
    font-size: 0.85rem;
    font-weight: 600;
    color: var(--text-primary);
  }
  .folder-path {
    font-size: 0.7rem;
    color: var(--text-dim);
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .folder-remove {
    background: transparent;
    border: none;
    color: var(--text-dim);
    font-size: 1rem;
    cursor: pointer;
    padding: 0.1rem 0.4rem;
  }
  .folder-remove:hover { color: #ef4444; }
  .add-folder-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 0.3rem;
    padding: 0.65rem 1rem;
    background: transparent;
    border: 1px dashed var(--border);
    border-radius: 8px;
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 0.82rem;
    font-weight: 500;
    cursor: pointer;
    transition: border-color 0.15s, color 0.15s, background 0.15s;
  }
  .add-folder-btn:hover:not(:disabled) {
    border-color: var(--accent);
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 5%, transparent);
  }
  .add-folder-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
  .add-folder-hint {
    font-size: 0.7rem;
    color: var(--text-dim);
    text-align: center;
  }
  .add-folder-hint code {
    font-family: var(--font-mono);
    background: var(--bg-card);
    padding: 0.05rem 0.35rem;
    border-radius: 4px;
  }

  .status-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.55rem;
    font-size: 0.72rem;
    padding: 0.5rem 0.75rem;
    border-top: 1px solid var(--border);
    width: 100%;
    justify-content: center;
  }
  .status-item {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    font-family: var(--font-mono);
  }
  .status-item.status-ok { color: #10b981; }
  .status-item.status-bad { color: #ef4444; }
  .status-mark { font-weight: 700; }
  .status-action {
    background: transparent;
    border: 1px solid var(--accent);
    color: var(--accent);
    border-radius: 4px;
    padding: 0.15rem 0.5rem;
    font-size: 0.7rem;
    cursor: pointer;
  }
  .status-action:hover { background: color-mix(in srgb, var(--accent) 10%, transparent); }
  .status-recheck {
    margin-left: auto;
    background: transparent;
    border: 1px solid var(--border);
    color: var(--text-secondary);
    border-radius: 4px;
    padding: 0.15rem 0.5rem;
    font-size: 0.7rem;
    cursor: pointer;
  }
  .status-recheck:hover { color: var(--text-primary); }
  .status-auth {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    color: var(--text-secondary);
  }
  .status-auth .device-code {
    font-family: var(--font-mono);
    background: var(--bg-card);
    padding: 0.05rem 0.35rem;
    border-radius: 4px;
  }

  .home-content {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 1rem;
    width: 100%;
    max-width: 440px;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .logo-mark {
    width: 48px;
    height: 48px;
    border-radius: 12px;
    background: var(--bg-active);
    border: 1px solid var(--border-light);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 24px;
    font-weight: 700;
    color: var(--accent);
  }

  .home-content h1 {
    margin: 0;
    font-size: 1.5rem;
    color: var(--text-bright);
    font-weight: 600;
  }

  /* ── Sections ──────────────────────────────────── */

  .home-section {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    flex-shrink: 0;
  }

  .home-section.repos-section {
    flex: 1;
    min-height: 0;
    flex-shrink: 1;
  }

  .home-section-header {
    font-size: 0.7rem;
    font-weight: 600;
    color: var(--text-dim);
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }

  /* ── Required tools ────────────────────────────── */
  .tools-section-missing {
    background: color-mix(in srgb, #ef4444 8%, transparent);
    border: 1px solid color-mix(in srgb, #ef4444 25%, transparent);
    border-radius: 6px;
    padding: 0.5rem 0.7rem;
  }
  .tools-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.4rem;
    font-size: 0.75rem;
  }
  .tools-label {
    font-weight: 600;
    color: #ef4444;
    margin-right: 0.2rem;
  }
  .tool-pill {
    display: inline-flex;
    align-items: center;
    gap: 0.3rem;
    padding: 0.15rem 0.5rem;
    border-radius: 10px;
    background: var(--bg-card);
    border: 1px solid var(--border);
    font-family: var(--font-mono);
    font-size: 0.72rem;
    color: var(--text-primary);
    cursor: help;
  }
  .tool-pill .tool-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #ef4444;
  }
  .tools-recheck {
    margin-left: auto;
    background: transparent;
    border: 1px solid var(--border);
    color: var(--text-secondary);
    border-radius: 4px;
    padding: 0.15rem 0.5rem;
    font-size: 0.7rem;
    cursor: pointer;
  }
  .tools-recheck:hover { color: var(--text-primary); }

  /* ── GitHub profiles ───────────────────────────── */

  .profile-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 0.35rem;
  }

  .profile-pill {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    padding: 0.35rem 0.65rem;
    background: var(--bg-card);
    border: 1.5px solid var(--border);
    border-radius: 6px;
    color: var(--text-primary);
    cursor: pointer;
    font-family: inherit;
    font-size: 0.82rem;
    font-weight: 500;
    transition: border-color 0.15s ease;
  }

  .profile-pill:hover {
    border-color: var(--border-light);
  }

  .profile-pill.selected {
    border-color: var(--accent);
    background: var(--bg-active);
    color: var(--text-bright);
  }

  .profile-active-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
    flex-shrink: 0;
  }

  .gh-loading {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    color: var(--text-secondary);
    font-size: 0.82rem;
    padding: 0.5rem 0;
  }

  .spinner {
    width: 14px;
    height: 14px;
    border: 2px solid var(--border-light);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: spin 0.6s linear infinite;
    flex-shrink: 0;
  }

  @keyframes spin {
    to { transform: rotate(360deg); }
  }

  .gh-notice {
    display: flex;
    flex-direction: column;
    gap: 0.4rem;
    padding: 0.25rem 0;
  }

  .gh-notice.compact {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
  }

  .gh-notice span {
    color: var(--text-secondary);
    font-size: 0.82rem;
  }

  .cli-cmd {
    padding: 0.3rem 0.6rem;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 4px;
    font-family: "SF Mono", "Fira Code", monospace;
    font-size: 0.75rem;
    color: var(--text-primary);
    user-select: all;
  }

  .retry-btn {
    padding: 0.25rem 0.6rem;
    background: var(--bg-elevated);
    border: 1px solid var(--border-light);
    border-radius: 4px;
    color: var(--text-primary);
    font-family: inherit;
    font-size: 0.78rem;
    cursor: pointer;
  }

  .retry-btn:hover {
    background: var(--bg-hover);
  }

  .connect-gh-btn {
    padding: 0.5rem 1.25rem;
    background: var(--accent);
    color: var(--bg-base);
    border: none;
    border-radius: 6px;
    font-weight: 600;
    font-size: 0.85rem;
    cursor: pointer;
    font-family: inherit;
  }

  .connect-gh-btn:hover {
    filter: brightness(1.1);
  }

  .gh-auth-status {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    font-size: 0.82rem;
    color: var(--text-secondary);
  }

  .device-code {
    font-family: "SF Mono", "Fira Code", monospace;
    font-size: 0.9rem;
    font-weight: 700;
    color: var(--accent);
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 0.15rem 0.4rem;
    letter-spacing: 0.05em;
  }

  .profile-pill.add-profile {
    color: var(--text-dim);
    font-size: 1rem;
    padding: 0.35rem 0.55rem;
  }

  .profile-pill.add-profile:hover {
    color: var(--text-primary);
    border-color: var(--accent);
  }

  /* ── Repository section ────────────────────────── */

  .repo-search-bar {
    width: 100%;
  }

  .repo-search-bar input {
    width: 100%;
    padding: 0.5rem 0.75rem;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--text-primary);
    font-family: inherit;
    font-size: 0.85rem;
    outline: none;
    box-sizing: border-box;
  }

  .repo-search-bar input:focus {
    border-color: var(--accent);
  }

  .repo-list {
    width: 100%;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
  }

  .repo-row {
    width: 100%;
    text-align: left;
    padding: 0.45rem 0.65rem;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--text-primary);
    cursor: pointer;
    font-family: inherit;
    font-size: 0.85rem;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    grid-template-rows: auto auto;
    gap: 0.1rem 0.5rem;
    align-items: baseline;
    transition: border-color 0.15s ease;
    box-sizing: border-box;
  }

  .repo-row:hover:not(:disabled) {
    border-color: var(--accent);
    background: var(--bg-hover);
  }

  .repo-row:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .repo-row-name {
    font-weight: 600;
    color: var(--text-bright);
    grid-column: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }

  .repo-row-right {
    grid-column: 2;
    grid-row: 1;
    display: flex;
    align-items: center;
    gap: 0.35rem;
    justify-content: flex-end;
  }

  .repo-row-profile {
    font-size: 0.72rem;
    color: var(--text-dim);
  }

  .repo-row-remove {
    width: 18px;
    height: 18px;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-dim);
    font-size: 14px;
    line-height: 1;
    cursor: pointer;
    padding: 0;
    font-family: inherit;
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    opacity: 0;
    transition: opacity 0.1s ease;
  }

  .repo-row:hover .repo-row-remove {
    opacity: 1;
  }

  .repo-row-remove:hover {
    background: var(--bg-card);
    color: var(--text-bright);
  }

  .repo-row-path {
    font-size: 0.7rem;
    color: var(--text-dim);
    grid-column: 1 / -1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .repo-row-desc {
    font-size: 0.75rem;
    color: var(--text-secondary);
    grid-column: 1 / -1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .repo-row.gh .repo-row-name::after {
    content: "clone";
    font-size: 0.65rem;
    font-weight: 500;
    color: var(--accent);
    margin-left: 0.4rem;
    vertical-align: middle;
  }

  .repo-divider {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 0.75rem;
    margin: 0.35rem 0;
  }

  .repo-divider::before,
  .repo-divider::after {
    content: "";
    flex: 1;
    height: 1px;
    background: var(--border);
  }

  .repo-divider span {
    font-size: 0.7rem;
    color: var(--text-dim);
    text-transform: uppercase;
    letter-spacing: 0.03em;
  }

  .empty-results {
    padding: 1rem;
    text-align: center;
    color: var(--text-dim);
    font-size: 0.82rem;
  }

  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.6rem;
    padding: 2rem 1rem 1rem;
    text-align: center;
  }
  .empty-state p {
    margin: 0;
    color: var(--text-secondary);
    font-size: 0.85rem;
  }
  .empty-hint {
    font-size: 0.72rem;
    color: var(--text-dim);
    max-width: 420px;
    line-height: 1.45;
  }
  .empty-hint code {
    font-family: var(--font-mono);
    background: var(--bg-card);
    padding: 0.05rem 0.35rem;
    border-radius: 4px;
  }

  .open-repo-btn {
    margin-top: 0.25rem;
    padding: 0.5rem 1.25rem;
    background: var(--accent);
    color: var(--bg-base);
    border: none;
    border-radius: 6px;
    font-weight: 600;
    font-size: 0.85rem;
    cursor: pointer;
    font-family: inherit;
    align-self: center;
  }

  .open-repo-btn:hover:not(:disabled) {
    filter: brightness(1.1);
  }

  .open-repo-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .open-repo-btn.secondary {
    background: var(--bg-elevated);
    color: var(--text-primary);
    border: 1px solid var(--border-light);
  }

  .open-repo-btn.secondary:hover {
    background: var(--bg-hover);
  }

  .create-repo-form {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    padding: 0.75rem;
    border: 1px solid var(--border-light);
    border-radius: 8px;
    background: var(--bg-elevated);
  }

  .create-input {
    width: 100%;
    padding: 0.45rem 0.6rem;
    background: var(--bg-base);
    color: var(--text-primary);
    border: 1px solid var(--border);
    border-radius: 6px;
    font-size: 0.85rem;
    font-family: inherit;
    outline: none;
    box-sizing: border-box;
  }

  .create-input:focus {
    border-color: var(--accent);
  }

  .create-options {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
  }

  .visibility-toggle {
    display: flex;
    gap: 0;
  }

  .vis-btn {
    padding: 0.3rem 0.7rem;
    font-size: 0.78rem;
    font-family: inherit;
    font-weight: 500;
    border: 1px solid var(--border);
    background: var(--bg-base);
    color: var(--text-dim);
    cursor: pointer;
  }

  .vis-btn:first-child {
    border-radius: 5px 0 0 5px;
  }

  .vis-btn:last-child {
    border-radius: 0 5px 5px 0;
    border-left: none;
  }

  .vis-btn.selected {
    background: var(--accent);
    color: var(--bg-base);
    border-color: var(--accent);
  }

  .vis-btn.selected + .vis-btn {
    border-left: none;
  }

  .readme-check {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    font-size: 0.8rem;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .readme-check input[type="checkbox"] {
    accent-color: var(--accent);
  }

  .create-actions {
    display: flex;
    gap: 0.5rem;
    justify-content: flex-end;
  }

  /* ── App-wide status bar ────────────────────────── */

  .app-statusbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 0.6rem;
    height: 22px;
    background: var(--bg-sidebar);
    border-top: 1px solid var(--border);
    font-size: 0.64rem;
    color: var(--text-dim);
    flex-shrink: 0;
    gap: 0.5rem;
    user-select: none;
  }

  .statusbar-left, .statusbar-right {
    display: flex;
    align-items: center;
    gap: 0.35rem;
  }

  .lsp-pill {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.05rem 0.45rem;
    border-radius: 9px;
    font-size: 0.6rem;
    font-weight: 500;
    letter-spacing: 0.02em;
    background: color-mix(in srgb, var(--status-ok, #6a4) 12%, transparent);
    color: var(--status-ok, #6a4);
  }

  .lsp-pill.busy {
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    color: var(--accent);
  }

  .lsp-pill.error {
    background: color-mix(in srgb, var(--status-error) 12%, transparent);
    color: var(--status-error);
  }

  .lsp-pill.ready {
    background: color-mix(in srgb, var(--status-ok, #6a4) 12%, transparent);
    color: var(--status-ok, #6a4);
  }

  .lsp-pill.stopped {
    background: color-mix(in srgb, var(--text-dim) 12%, transparent);
    color: var(--text-dim);
  }

  .lsp-pill-spinner {
    display: inline-block;
    width: 7px;
    height: 7px;
    border: 1.5px solid currentColor;
    border-top-color: transparent;
    border-radius: 50%;
    animation: lsp-pill-spin 0.8s linear infinite;
  }

  @keyframes lsp-pill-spin {
    to { transform: rotate(360deg); }
  }

  /* ── App layout ──────────────────────────────────── */

  .app {
    height: 100vh;
    display: flex;
    flex-direction: column;
  }

  .main-layout {
    flex: 1;
    display: flex;
    min-height: 0;
  }

  .mode-stack {
    flex: 1;
    position: relative;
    min-height: 0;
  }

  .mode-layer {
    position: absolute;
    inset: 0;
    display: flex;
    visibility: hidden;
    pointer-events: none;
    background: var(--bg-base);
  }

  .mode-layer.mode-visible {
    visibility: visible;
    pointer-events: auto;
    z-index: 1;
  }

  /* ── Plan sub-views ────────────────────────────────── */

  .plan-sub-layer {
    position: absolute;
    inset: 0;
    display: none;
    flex-direction: column;
  }

  .plan-sub-layer.plan-visible {
    display: flex;
    z-index: 1;
  }

  .plan-terminal-layout {
    flex-direction: column;
  }

  .plan-terminal-tabs {
    display: flex;
    align-items: center;
    padding: 0 0.5rem;
    height: 30px;
    border-bottom: 1px solid var(--border);
    flex-shrink: 0;
    gap: 0.15rem;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: none;
  }

  .plan-terminal-tabs::-webkit-scrollbar {
    display: none;
  }

  .plan-term-tab {
    padding: 0.25rem 0.55rem;
    background: transparent;
    border: none;
    border-radius: 4px;
    color: var(--text-dim);
    cursor: pointer;
    font-family: inherit;
    font-size: 0.72rem;
    font-weight: 500;
    display: flex;
    align-items: center;
    gap: 0.35rem;
  }

  .plan-term-tab:hover {
    color: var(--text-primary);
    background: var(--bg-hover);
  }

  .plan-term-tab.active {
    color: var(--text-bright);
    background: var(--border);
  }

  .plan-term-tab .tab-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 14px;
    height: 14px;
    border-radius: 3px;
    font-size: 11px;
    line-height: 1;
    color: var(--text-dim);
    cursor: pointer;
    margin-left: 2px;
    flex-shrink: 0;
  }

  .plan-term-tab .tab-close:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .plan-term-add {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    padding: 0;
    background: transparent;
    border: none;
    border-radius: 4px;
    color: var(--text-dim);
    cursor: pointer;
    flex-shrink: 0;
  }

  .plan-term-add:hover {
    color: var(--text-primary);
    background: var(--bg-hover);
  }

  .plan-terminal-body {
    flex: 1;
    position: relative;
    min-height: 0;
  }

  .plan-terminal-layer {
    position: absolute;
    inset: 0;
    display: none;
  }

  .plan-terminal-layer.visible {
    display: flex;
    z-index: 1;
  }

</style>
