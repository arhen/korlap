<script lang="ts">
  import type { WorkspaceInfo, WorkflowPhase, KanbanLane } from "$lib/ipc";
  import { phaseToLane, KANBAN_LANES, LANE_LABELS } from "$lib/ipc";
  import type { PastedImage } from "$lib/chat-utils";
  import KanbanColumn from "./KanbanColumn.svelte";
  import KanbanCard from "./KanbanCard.svelte";
  import CardDetailOverlay from "./CardDetailOverlay.svelte";
  import TaskPopover, { type TaskData } from "./TaskPopover.svelte";
  import ManualCheckoutPopover, { type ManualCheckoutData } from "./ManualCheckoutPopover.svelte";
  import JiraImportPopover, { type JiraTaskData } from "./JiraImportPopover.svelte";
  import PrCheckoutPopover from "./PrCheckoutPopover.svelte";
  import ComboPrCheckoutPopover from "./ComboPrCheckoutPopover.svelte";
  import AutopilotPill, { type AutopilotEvent } from "./AutopilotPill.svelte";
  import { Plus, Ellipsis, Trash2, GitBranch, GitPullRequest, GitMerge, Download } from "lucide-svelte";
  import { tooltip } from "$lib/actions";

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
  }

  interface Props {
    todos: TodoItem[];
    workspaces: WorkspaceInfo[];
    creatingWsId: string | null;
    repoId?: string;
    repoName?: string;
    defaultThinkingMode?: boolean;
    needsApprovalByWorkspace?: Set<string>;
    needsHumanByWorkspace?: Map<string, string>;
    needsMergeByWorkspace?: Set<string>;
    onCardClick: (wsId: string) => void;
    onSpawnAgent: (todoId: string) => void;
    onNewTodo: (data: TaskData) => void;
    onAddAndStart: (data: TaskData) => void;
    onEditTodo: (todoId: string, data: TaskData) => void;
    onRemoveTodo: (todoId: string) => void;
    onToggleReady: (todoId: string) => void;
    onRemoveWorkspace: (wsId: string) => void;
    onContinueWorkspace?: (wsId: string) => void;
    onViewPrd?: (wsId: string) => void;
    onManualCheckout: (data: ManualCheckoutData) => void;
    onPrCheckout: (prNumber: number) => void;
    onComboCheckout: (prNumbers: number[]) => void;
    autopilotEnabled?: boolean;
    autopilotEvents?: AutopilotEvent[];
    autopilotActiveAgents?: number;
    autopilotMaxAgents?: number;
    autopilotTodoQueue?: number;
    autopilotPrioritizing?: boolean;
    autopilotRebuildingStaging?: boolean;
    onAutopilotCommand?: (command: string) => void;
    active?: boolean;
  }

  let {
    todos,
    workspaces,
    creatingWsId,
    repoId,
    repoName,
    defaultThinkingMode = false,
    needsApprovalByWorkspace = new Set<string>(),
    needsHumanByWorkspace = new Map<string, string>(),
    needsMergeByWorkspace = new Set<string>(),
    onCardClick,
    onSpawnAgent,
    onNewTodo,
    onAddAndStart,
    onEditTodo,
    onRemoveTodo,
    onToggleReady,
    onRemoveWorkspace,
    onContinueWorkspace,
    onViewPrd,
    onManualCheckout,
    onPrCheckout,
    onComboCheckout,
    autopilotEnabled = false,
    autopilotEvents = [],
    autopilotActiveAgents = 0,
    autopilotMaxAgents = 3,
    autopilotTodoQueue = 0,
    autopilotPrioritizing = false,
    autopilotRebuildingStaging = false,
    onAutopilotCommand,
    active = false,
  }: Props = $props();

  let showAddDialog = $state(false);
  let showManualCheckout = $state(false);
  let showPrCheckout = $state(false);
  let showComboCheckout = $state(false);
  let showJiraImport = $state(false);
  let editingTodo = $state<TodoItem | null>(null);
  let showMoreMenu = $state(false);
  let moreMenuBtnEl = $state<HTMLButtonElement | null>(null);
  let moreMenuPos = $state({ top: 0, left: 0 });
  let detailWs = $state<WorkspaceInfo | null>(null);

  export function openNewTask() {
    showAddDialog = true;
  }

  // Workspaces in todo phase — shown in the backlog column
  const todoWorkspaces = $derived(workspaces.filter((ws) => ws.phase === "todo"));

  // Setup-in-progress = session 1 (todo phase) hasn't emitted WORKSPACE_PATH
  // yet, so the chat there is a throwaway. Block opening it.
  function isSetupInProgress(ws: WorkspaceInfo): boolean {
    return ws.phase === "todo" || !ws.jj_workspace_path;
  }
  function safeCardClick(ws: WorkspaceInfo) {
    if (isSetupInProgress(ws)) return;
    onCardClick(ws.id);
  }

  // Group workspaces by lane (excluding backlog — those go in the first column with todos)
  const workspacesByLane = $derived.by(() => {
    const map = new Map<KanbanLane, WorkspaceInfo[]>();
    for (const lane of KANBAN_LANES) {
      map.set(lane, []);
    }
    for (const ws of workspaces) {
      const lane = phaseToLane(ws.phase);
      if (lane !== "backlog") {
        map.get(lane)!.push(ws);
      }
    }
    return map;
  });

  // Keyboard navigation
  let focusedCol = $state(-1);
  let focusedRow = $state(0);
  let boardEl = $state<HTMLDivElement | null>(null);

  // Column data: [backlog (todos + todo workspaces), plan, build, review, done]
  const totalCols = $derived(KANBAN_LANES.length);
  const columnItems = $derived.by(() => {
    const items: unknown[][] = [];
    // Column 0: backlog = todos + todo workspaces
    items.push([...todos, ...todoWorkspaces]);
    // Columns 1-4: plan, build, review, done
    for (let i = 1; i < KANBAN_LANES.length; i++) {
      items.push(workspacesByLane.get(KANBAN_LANES[i]) ?? []);
    }
    return items;
  });

  function colLen(col: number): number {
    return columnItems[col]?.length ?? 0;
  }

  function ensureValidFocus() {
    if (focusedCol < 0) return;
    const len = colLen(focusedCol);
    if (len === 0) {
      focusedCol = -1;
      focusedRow = 0;
    } else {
      focusedRow = Math.min(focusedRow, len - 1);
    }
  }

  function findFirstNonEmptyCol(startDir: "forward" | "backward"): number {
    if (startDir === "forward") {
      for (let i = 0; i < totalCols; i++) { if (colLen(i) > 0) return i; }
    } else {
      for (let i = totalCols - 1; i >= 0; i--) { if (colLen(i) > 0) return i; }
    }
    return -1;
  }

  function handleBoardKeydown(e: KeyboardEvent) {
    if (!active) return;
    if (e.defaultPrevented) return;
    if (showAddDialog || showManualCheckout || showPrCheckout || editingTodo || detailWs) return;

    const target = e.target as HTMLElement;
    if (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable) return;

    const key = e.key;
    if (!["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Enter", "Escape"].includes(key)) return;

    e.preventDefault();
    ensureValidFocus();

    switch (key) {
      case "ArrowDown":
      case "ArrowUp": {
        if (focusedCol === -1) {
          const col = findFirstNonEmptyCol("forward");
          if (col >= 0) {
            focusedCol = col;
            focusedRow = key === "ArrowDown" ? 0 : colLen(col) - 1;
          }
        } else {
          if (key === "ArrowDown") {
            focusedRow = Math.min(focusedRow + 1, colLen(focusedCol) - 1);
          } else {
            focusedRow = Math.max(focusedRow - 1, 0);
          }
        }
        break;
      }
      case "ArrowRight":
      case "ArrowLeft": {
        if (focusedCol === -1) {
          const col = findFirstNonEmptyCol(key === "ArrowRight" ? "forward" : "backward");
          if (col >= 0) { focusedCol = col; focusedRow = 0; }
        } else {
          const dir = key === "ArrowRight" ? 1 : -1;
          let next = focusedCol + dir;
          while (next >= 0 && next < totalCols) {
            if (colLen(next) > 0) {
              focusedCol = next;
              focusedRow = Math.min(focusedRow, colLen(next) - 1);
              break;
            }
            next += dir;
          }
        }
        break;
      }
      case "Enter": {
        if (focusedCol < 0) return;
        if (focusedCol === 0) {
          // Backlog column: todos first, then todo workspaces
          if (focusedRow < todos.length) {
            const todo = todos[focusedRow];
            if (todo) editingTodo = todo;
          } else {
            const wsIdx = focusedRow - todos.length;
            const ws = todoWorkspaces[wsIdx];
            if (ws) {
              if (e.metaKey) safeCardClick(ws);
              else detailWs = ws;
            }
          }
        } else {
          const lane = KANBAN_LANES[focusedCol];
          const wsList = workspacesByLane.get(lane);
          const ws = wsList?.[focusedRow];
          if (ws) {
            if (e.metaKey) onCardClick(ws.id);
            else detailWs = ws;
          }
        }
        break;
      }
      case "Escape": {
        focusedCol = -1;
        focusedRow = 0;
        break;
      }
    }

    if (focusedCol >= 0) {
      requestAnimationFrame(() => {
        boardEl?.querySelector(".card.focused")?.scrollIntoView({ block: "nearest", behavior: "smooth" });
      });
    }
  }

  function openMoreMenu(e: MouseEvent) {
    e.stopPropagation();
    if (moreMenuBtnEl) {
      const rect = moreMenuBtnEl.getBoundingClientRect();
      moreMenuPos = { top: rect.bottom + 4, left: rect.right };
    }
    showMoreMenu = !showMoreMenu;
  }

  function handleAddSubmit(data: TaskData) {
    onNewTodo(data);
    showAddDialog = false;
  }

  function handleAddAndStartSubmit(data: TaskData) {
    onAddAndStart(data);
    showAddDialog = false;
  }

  function handleManualCheckoutSubmit(data: ManualCheckoutData) {
    onManualCheckout(data);
    showManualCheckout = false;
  }

  function handlePrCheckoutSelect(prNumber: number) {
    showPrCheckout = false;
    onPrCheckout(prNumber);
  }

  function handleComboSubmit(prNumbers: number[]) {
    showComboCheckout = false;
    onComboCheckout(prNumbers);
  }

  function handleJiraImportSubmit(tasks: JiraTaskData[]) {
    for (const task of tasks) {
      onNewTodo(task);
    }
    showJiraImport = false;
  }

  function handleEditSubmit(data: TaskData) {
    if (editingTodo) {
      onEditTodo(editingTodo.id, data);
      editingTodo = null;
    }
  }
</script>

<svelte:window onkeydown={handleBoardKeydown} />

<div class="kanban-wrapper">
<div class="kanban-board" bind:this={boardEl}>
  <KanbanColumn title="Backlog" count={todos.length + todoWorkspaces.length} sticky>
    {#each todos as todo, i (todo.id)}
      <KanbanCard
        type="todo"
        todoId={todo.id}
        title={todo.title}
        description={todo.description}
        imagePaths={todo.imagePaths}
        planMode={todo.planMode}
        thinkingMode={todo.thinkingMode}
        model={todo.model}
        ready={todo.ready ?? false}
        focused={focusedCol === 0 && focusedRow === i}
        {repoName}
        onAction={() => onSpawnAgent(todo.id)}
        onEdit={() => { editingTodo = todo; }}
        onRemove={() => onRemoveTodo(todo.id)}
        onToggleReady={() => onToggleReady(todo.id)}
      />
    {/each}
    {#each todoWorkspaces as ws, i (ws.id)}
      <KanbanCard
        type="workspace"
        workspace={ws}
        isCreating={ws.id === creatingWsId}
        needsApproval={needsApprovalByWorkspace.has(ws.id)}
        needsHuman={needsHumanByWorkspace.get(ws.id)}
        needsMerge={needsMergeByWorkspace.has(ws.id)}
        focused={focusedCol === 0 && focusedRow === todos.length + i}
        onClick={(e) => { e.metaKey ? safeCardClick(ws) : detailWs = ws; }}
        onRemove={() => onRemoveWorkspace(ws.id)}
        onContinue={onContinueWorkspace ? () => onContinueWorkspace(ws.id) : undefined}
        {autopilotEnabled}
      />
    {/each}
    {#if todos.length === 0 && todoWorkspaces.length === 0}
      <div class="empty-hint">Add a task to get started</div>
    {/if}
    {#snippet footer()}
      <div class="footer-buttons">
        <button class="add-task-btn" onclick={() => { showAddDialog = true; }} use:tooltip={{ text: "New task", shortcut: "⌘N" }}>
          <Plus size={12} /> New task
        </button>
        <button class="more-btn" bind:this={moreMenuBtnEl} onclick={openMoreMenu} use:tooltip={{ text: "More options" }}>
          <Ellipsis size={14} />
        </button>
      </div>
    {/snippet}
  </KanbanColumn>

  {#each KANBAN_LANES as lane, colIdx}
    {@const wsList = colIdx === 0 ? [] : (workspacesByLane.get(lane) ?? [])}
    {@const colCount = colIdx === 0 ? todos.length + todoWorkspaces.length : wsList.length}
    {#if colIdx > 0}
    <KanbanColumn title={LANE_LABELS[lane]} count={colCount}>
      {#each wsList as ws, i (ws.id)}
        <KanbanCard
          type="workspace"
          workspace={ws}
          isCreating={ws.id === creatingWsId}
          needsApproval={needsApprovalByWorkspace.has(ws.id)}
          needsHuman={needsHumanByWorkspace.get(ws.id)}
          needsMerge={needsMergeByWorkspace.has(ws.id)}
          focused={focusedCol === colIdx && focusedRow === i}
          onClick={(e) => { e.metaKey ? safeCardClick(ws) : detailWs = ws; }}
          onRemove={() => onRemoveWorkspace(ws.id)}
          onContinue={onContinueWorkspace ? () => onContinueWorkspace(ws.id) : undefined}
          {autopilotEnabled}
        />
      {/each}
      {#if wsList.length === 0}
        <div class="empty-hint">No workspaces</div>
      {/if}
    </KanbanColumn>
    {/if}
  {/each}
</div>

<AutopilotPill
  enabled={autopilotEnabled}
  events={autopilotEvents}
  activeAgentCount={autopilotActiveAgents}
  maxAgents={autopilotMaxAgents}
  todoQueueLength={autopilotTodoQueue}
  prioritizing={autopilotPrioritizing}
  rebuildingStaging={autopilotRebuildingStaging}
  onSendCommand={(cmd) => onAutopilotCommand?.(cmd)}
  onCardClick={onCardClick}
/>
</div>

{#if showAddDialog}
  <TaskPopover
    {repoId}
    initialThinkingMode={defaultThinkingMode}
    workflowMode
    submitLabel="Add"
    onSubmit={handleAddSubmit}
    onSubmitAndStart={handleAddAndStartSubmit}
    onCancel={() => { showAddDialog = false; }}
  />
{/if}

{#if showManualCheckout}
  <ManualCheckoutPopover
    onSubmit={handleManualCheckoutSubmit}
    onCancel={() => { showManualCheckout = false; }}
  />
{/if}

{#if showPrCheckout && repoId}
  <PrCheckoutPopover
    {repoId}
    onSelect={handlePrCheckoutSelect}
    onCancel={() => { showPrCheckout = false; }}
  />
{/if}

{#if showComboCheckout && repoId}
  <ComboPrCheckoutPopover
    {repoId}
    onSubmit={handleComboSubmit}
    onCancel={() => { showComboCheckout = false; }}
  />
{/if}

{#if showJiraImport}
  <JiraImportPopover
    onSubmit={handleJiraImportSubmit}
    onCancel={() => { showJiraImport = false; }}
  />
{/if}

{#if editingTodo}
  <TaskPopover
    {repoId}
    initialTitle={editingTodo.title}
    initialDescription={editingTodo.description}
    initialImagePaths={editingTodo.imagePaths}
    initialMentions={editingTodo.mentionPaths?.map((p: string) => ({ type: "file" as const, path: p, displayName: p.split("/").pop() ?? p }))}
    initialPlanMode={editingTodo.planMode}
    initialThinkingMode={editingTodo.thinkingMode}
    initialModel={editingTodo.model}
    workflowMode
    submitLabel="Save"
    onSubmit={handleEditSubmit}
    onCancel={() => { editingTodo = null; }}
  />
{/if}

{#if detailWs}
  <CardDetailOverlay
    workspace={detailWs}
    isCreating={detailWs.id === creatingWsId}
    needsApproval={needsApprovalByWorkspace.has(detailWs.id)}
    needsMerge={needsMergeByWorkspace.has(detailWs.id)}
    needsHuman={needsHumanByWorkspace.get(detailWs.id) ?? null}
    {autopilotEnabled}
    onGoToWorkspace={() => { const id = detailWs!.id; detailWs = null; onCardClick(id); }}
    onContinue={() => { if (onContinueWorkspace) onContinueWorkspace(detailWs!.id); detailWs = null; }}
    onViewPrd={() => { if (onViewPrd) onViewPrd(detailWs!.id); }}
    onClose={() => { detailWs = null; }}
  />
{/if}

{#if showMoreMenu}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="dropdown-backdrop" onmousedown={() => { showMoreMenu = false; }}></div>
  <div class="dropdown-menu dropdown-menu-up" style="top: {moreMenuPos.top}px; left: {moreMenuPos.left}px;">
    <button
      class="dropdown-item"
      onclick={() => { showMoreMenu = false; showManualCheckout = true; }}
    >
      <GitBranch size={12} />
      Manual checkout
    </button>
    <button
      class="dropdown-item"
      onclick={() => { showMoreMenu = false; showPrCheckout = true; }}
    >
      <GitPullRequest size={12} />
      Review PR
    </button>
    <button
      class="dropdown-item"
      onclick={() => { showMoreMenu = false; showComboCheckout = true; }}
    >
      <GitMerge size={12} />
      Combo PRs
    </button>
    <button
      class="dropdown-item"
      onclick={() => { showMoreMenu = false; showJiraImport = true; }}
    >
      <Download size={12} />
      Import from Jira
    </button>
  </div>
{/if}

<style>
  .kanban-wrapper {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .kanban-board {
    display: flex;
    gap: 0.75rem;
    padding: 0.75rem;
    flex: 1;
    min-height: 0;
    overflow-x: auto;
    scroll-behavior: smooth;
  }

  .kanban-board::-webkit-scrollbar {
    height: 6px;
  }

  .kanban-board::-webkit-scrollbar-track {
    background: transparent;
  }

  .kanban-board::-webkit-scrollbar-thumb {
    background: var(--border);
    border-radius: 3px;
  }

  .empty-hint {
    font-size: 0.72rem;
    color: var(--text-muted);
    text-align: center;
    padding: 1.5rem 0.5rem;
  }

  .footer-buttons {
    display: flex;
    gap: 0.35rem;
  }

  .add-task-btn {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 0.3rem;
    padding: 0.45rem;
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 25%, transparent);
    border-radius: 6px;
    color: var(--accent);
    font-family: inherit;
    font-size: 0.78rem;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s;
  }

  .add-task-btn:hover {
    background: color-mix(in srgb, var(--accent) 20%, transparent);
    border-color: color-mix(in srgb, var(--accent) 40%, transparent);
  }

  .more-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    flex-shrink: 0;
    padding: 0;
    background: transparent;
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--text-dim);
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s, color 0.15s;
  }

  .more-btn:hover {
    background: var(--border);
    border-color: var(--border-light);
    color: var(--text-secondary);
  }

  .dropdown-backdrop {
    position: fixed;
    inset: 0;
    z-index: 99;
  }

  .dropdown-menu {
    position: fixed;
    min-width: 140px;
    background: var(--bg-sidebar);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 4px;
    z-index: 100;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.3);
  }

  .dropdown-menu-up {
    transform: translateY(-100%);
  }

  .dropdown-item {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    width: 100%;
    padding: 0.35rem 0.5rem;
    background: transparent;
    border: none;
    border-radius: 4px;
    color: var(--text-dim);
    font-family: inherit;
    font-size: 0.75rem;
    cursor: pointer;
    text-align: left;
  }

  .dropdown-item:hover {
    background: var(--border);
    color: var(--text);
  }
</style>
