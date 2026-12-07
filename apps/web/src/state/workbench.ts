import type {
  BottomTab,
  FixtureScenario,
  InspectorTab,
  LayoutMode,
  MainSurface,
  TranscriptBlock,
  WorkbenchUiState,
  WorkspaceSnapshot,
} from '../types';
import { STREAM_SCRIPT } from '../data/fixtures';

export interface WorkbenchState {
  snapshot: WorkspaceSnapshot;
  ui: WorkbenchUiState;
}

export type WorkbenchAction =
  | { type: 'snapshot/loaded'; snapshot: WorkspaceSnapshot; scenario: FixtureScenario }
  | { type: 'task/select'; taskId: string }
  | { type: 'task/createDraft' }
  | { type: 'task/cycle'; direction: 1 | -1 }
  | { type: 'surface/set'; surface: MainSurface }
  | { type: 'bottom/setTab'; tab: BottomTab }
  | { type: 'inspector/setTab'; tab: InspectorTab }
  | { type: 'file/select'; path: string }
  | { type: 'composer/draft'; taskId: string; draft: string }
  | { type: 'composer/send'; taskId: string; now: string }
  | { type: 'stream/tick'; taskId: string }
  | { type: 'turn/cancel'; taskId: string; reason?: string }
  | { type: 'turn/cancelSettled'; taskId: string }
  | { type: 'model/select'; modelId: string }
  | { type: 'layout/set'; mode: LayoutMode }
  | { type: 'pane/toggleNavigator' }
  | { type: 'pane/toggleInspector' }
  | { type: 'pane/toggleBottom' }
  | { type: 'palette/set'; open: boolean }
  | { type: 'buffer/update'; path: string; value: string }
  | { type: 'buffer/save'; path: string }
  | { type: 'thread/backendEvent'; event: Record<string, any> }
  | { type: 'notice/set'; notice: string | null };

const activeStatuses = new Set(['running', 'provisioning', 'queued', 'blocked', 'review_pending', 'changes_requested']);

export function createInitialUi(snapshot: WorkspaceSnapshot): WorkbenchUiState {
  return {
    activeTaskId: snapshot.tasks[0]?.id ?? '',
    activeSurface: 'thread',
    bottomTab: 'terminal',
    inspectorTab: 'execution',
    selectedFilePath: snapshot.files.find((file) => file.kind === 'file')?.path ?? null,
    dirtyBuffers: {},
    navigatorCollapsed: false,
    inspectorVisible: false,
    bottomVisible: false,
    paletteOpen: false,
    layoutMode: 'implement',
    scenario: 'interactive',
    notice: null,
  };
}

export function createWorkbenchState(snapshot: WorkspaceSnapshot): WorkbenchState {
  return { snapshot, ui: createInitialUi(snapshot) };
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function updateThread(state: WorkbenchState, taskId: string, updater: (thread: WorkbenchState['snapshot']['threads'][string]) => void): WorkbenchState {
  const current = state.snapshot.threads[taskId];
  if (!current) return state;
  const thread = clone(current);
  updater(thread);
  const snapshot = { ...state.snapshot, threads: { ...state.snapshot.threads, [taskId]: thread } };
  return { ...state, snapshot };
}

function updateTask(state: WorkbenchState, taskId: string, updater: (task: WorkbenchState['snapshot']['tasks'][number]) => void): WorkbenchState {
  const snapshot = clone(state.snapshot);
  const task = snapshot.tasks.find((item) => item.id === taskId);
  if (!task) return state;
  updater(task);
  return { ...state, snapshot };
}

function appendBlock(blocks: TranscriptBlock[], block: TranscriptBlock) {
  blocks.push(block);
  if (blocks.length > 10000) {
    blocks.splice(0, blocks.length - 10000);
  }
}

function activeModel(state: WorkbenchState) {
  return state.snapshot.models.find((model) => model.id === state.snapshot.activeModelId) ?? state.snapshot.models[0];
}

function makeUserBlock(taskId: string, body: string, now: string, sequence: number): TranscriptBlock {
  return {
    id: `${taskId}-user-${sequence}`,
    kind: 'user',
    title: 'Operator',
    body,
    meta: `${now.slice(11, 16)} · local draft`,
    createdAt: now,
    status: 'completed',
  };
}

function makeStreamingBlock(taskId: string, now: string, sequence: number): TranscriptBlock {
  return {
    id: `${taskId}-agent-${sequence}`,
    kind: 'agent',
    title: 'worker/local-fixture',
    body: STREAM_SCRIPT[0],
    meta: 'streaming · partial',
    createdAt: now,
    status: 'streaming',
  };
}

function finishStreamingBlock(thread: WorkbenchState['snapshot']['threads'][string], status: 'completed' | 'cancelled' | 'failed') {
  const block = [...thread.blocks].reverse().find((item) => item.status === 'streaming' || item.status === 'partial');
  if (!block) return;
  block.status = status === 'completed' ? 'completed' : 'partial';
  block.meta = status === 'completed' ? 'completed · local state' : `fixture ${status} · partial output preserved`;
  if (block.body.length > 64 * 1024) {
    block.body = `${block.body.slice(0, 64 * 1024)}\n… output capped at 64KiB; full output would be evidence-linked`;
    block.truncated = true;
  }
}

export function reducer(state: WorkbenchState, action: WorkbenchAction): WorkbenchState {
  switch (action.type) {
    case 'snapshot/loaded': {
      const previousUi = state.ui;
      const activeTaskExists = action.snapshot.tasks.some((task) => task.id === previousUi.activeTaskId);
      const snapshot = clone(action.snapshot);
      if (action.scenario === 'interactive') {
        for (const [taskId, previousThread] of Object.entries(state.snapshot.threads)) {
          const incoming = snapshot.threads[taskId];
          if (incoming && previousThread.draft) {
            incoming.draft = previousThread.draft;
            incoming.composerMode = previousThread.composerMode;
          }
        }
      }
      return {
        snapshot,
        ui: {
          ...previousUi,
          activeTaskId: activeTaskExists ? previousUi.activeTaskId : snapshot.tasks[0]?.id ?? '',
          selectedFilePath: snapshot.files.some((file) => file.path === previousUi.selectedFilePath)
            ? previousUi.selectedFilePath
            : snapshot.files.find((file) => file.kind === 'file')?.path ?? null,
          scenario: action.scenario,
          dirtyBuffers: {},
          notice: action.scenario === 'interactive' ? null : `Fixture scenario loaded: ${action.scenario}`,
        },
      };
    }
    case 'task/select':
      if (!state.snapshot.tasks.some((task) => task.id === action.taskId)) return state;
      return { ...state, ui: { ...state.ui, activeTaskId: action.taskId, activeSurface: 'thread' } };
    case 'task/createDraft': {
      const snapshot = clone(state.snapshot);
      const sequence = snapshot.tasks.length + 1;
      const id = `T-local-${sequence}`;
      snapshot.tasks.unshift({
        id,
        title: 'Untitled local draft',
        status: 'draft',
        blockedReason: null,
        branch: 'not started',
        worktree: 'not provisioned',
        worker: { id: 'unassigned', label: 'unassigned', runtime: 'no runtime', status: 'created', heartbeatSeconds: 0 },
        providerModelId: snapshot.activeModelId,
        activity: 'Local UI draft only; backend task creation is not connected',
        elapsedSeconds: 0,
        costMicroUsd: null,
        costStatus: 'unknown',
        ttftMs: null,
        progress: null,
        attentionCount: 0,
        evidenceCount: 0,
        dirtyFiles: 0,
        failingChecks: 0,
        primaryAction: 'open',
      });
      snapshot.threads[id] = {
        taskId: id,
        draft: '',
        composerMode: 'single-line',
        turnStatus: null,
        turnId: null,
        cancellationReason: null,
        streamChunkIndex: 0,
        streamError: null,
        contextAttachments: [],
        costEstimate: { state: 'unknown', microUsd: null, tokenEstimate: null, note: 'draft task has no preflight estimate' },
        blocks: [],
      };
      return { snapshot, ui: { ...state.ui, activeTaskId: id, activeSurface: 'thread', notice: 'Created a local draft' } };
    }
    case 'task/cycle': {
      const candidates = state.snapshot.tasks.filter((task) => activeStatuses.has(task.status));
      if (candidates.length === 0) return { ...state, ui: { ...state.ui, notice: 'No running, queued, blocked or review-pending tasks to cycle' } };
      const index = candidates.findIndex((task) => task.id === state.ui.activeTaskId);
      const next = candidates[(index + action.direction + candidates.length) % candidates.length] ?? candidates[0];
      return { ...state, ui: { ...state.ui, activeTaskId: next.id, notice: `Focused ${next.id}` } };
    }
    case 'surface/set':
      return { ...state, ui: { ...state.ui, activeSurface: action.surface } };
    case 'bottom/setTab':
      return { ...state, ui: { ...state.ui, bottomTab: action.tab, bottomVisible: true } };
    case 'inspector/setTab':
      return { ...state, ui: { ...state.ui, inspectorTab: action.tab, inspectorVisible: true } };
    case 'file/select':
      return {
        ...state,
        ui: { ...state.ui, selectedFilePath: action.path, activeSurface: 'editor' },
      };
    case 'composer/draft':
      return updateThread(state, action.taskId, (thread) => {
        thread.draft = action.draft;
        thread.composerMode = action.draft.includes('\n') || action.draft.length > 140 ? 'expanded' : 'single-line';
      });
    case 'composer/send': {
      const thread = state.snapshot.threads[action.taskId];
      const body = thread?.draft.trim();
      if (!thread || !body) return { ...state, ui: { ...state.ui, notice: 'Composer is empty' } };
      if (thread.turnStatus === 'created' || thread.turnStatus === 'queued' || thread.turnStatus === 'streaming' || thread.turnStatus === 'finalizing' || thread.turnStatus === 'cancelling') {
        return { ...state, ui: { ...state.ui, notice: 'A turn is already active in this task' } };
      }
      if (thread.costEstimate.state === 'exceeded') {
        return updateThread(state, action.taskId, (draftThread) => {
          appendBlock(draftThread.blocks, {
            id: `${action.taskId}-budget-${draftThread.blocks.length + 1}`,
            kind: 'error',
            title: 'budget-exceeded',
            body: 'Preflight estimate exceeds the hard cap. The provider call was rejected before dispatch; raising the cap or switching model requires a new turn.',
            meta: 'fixture preflight rejection',
            createdAt: action.now,
            status: 'failed',
          });
          draftThread.streamError = 'budget-exceeded before dispatch';
          draftThread.turnStatus = 'failed';
        });
      }
      const model = activeModel(state);
      if (!model || model.availability === 'missing-credentials' || model.availability === 'unavailable') {
        return updateThread(state, action.taskId, (draftThread) => {
          draftThread.turnStatus = 'failed';
          draftThread.streamError = model?.repairAction ?? 'selected provider is unavailable';
          appendBlock(draftThread.blocks, {
            id: `${action.taskId}-provider-${draftThread.blocks.length + 1}`,
            kind: 'error',
            title: 'provider unavailable',
            body: model?.repairAction ?? 'The selected provider cannot accept a turn in its current state.',
            meta: 'fixture provider repair state',
            createdAt: action.now,
            status: 'failed',
          });
        });
      }
      return updateThread(state, action.taskId, (draftThread) => {
        const sequence = draftThread.blocks.length + 1;
        appendBlock(draftThread.blocks, makeUserBlock(action.taskId, body, action.now, sequence));
        appendBlock(draftThread.blocks, makeStreamingBlock(action.taskId, action.now, sequence + 1));
        draftThread.draft = '';
        draftThread.composerMode = 'single-line';
        draftThread.turnStatus = 'streaming';
        draftThread.turnId = `turn-local-${sequence}`;
        draftThread.cancellationReason = null;
        draftThread.streamChunkIndex = 1;
        draftThread.streamError = null;
      });
    }
    case 'stream/tick': {
      const thread = state.snapshot.threads[action.taskId];
      if (!thread || thread.turnStatus !== 'streaming') return state;
      const nextIndex = thread.streamChunkIndex + 1;
      const withChunk = updateThread(state, action.taskId, (draftThread) => {
        const block = [...draftThread.blocks].reverse().find((item) => item.status === 'streaming');
        if (!block) return;
        const chunk = STREAM_SCRIPT[Math.min(nextIndex - 1, STREAM_SCRIPT.length - 1)];
        if (!block.body.endsWith(chunk)) block.body += chunk;
        draftThread.streamChunkIndex = nextIndex;
      });
      if (nextIndex >= STREAM_SCRIPT.length) {
        const finished = updateThread(withChunk, action.taskId, (draftThread) => {
          finishStreamingBlock(draftThread, 'completed');
          draftThread.turnStatus = 'completed';
        });
        return updateTask(finished, action.taskId, (task) => {
          if (task.costMicroUsd !== null) task.costMicroUsd += 310;
          task.activity = 'Fixture stream completed; evidence rows updated';
        });
      }
      return withChunk;
    }
    case 'turn/cancel': {
      const thread = state.snapshot.threads[action.taskId];
      if (!thread) return state;
      if (!thread.turnStatus || !['created', 'queued', 'streaming', 'finalizing'].includes(thread.turnStatus)) {
        return { ...state, ui: { ...state.ui, notice: 'No cancellable stream in the current task scope' } };
      }
      const updated = updateThread(state, action.taskId, (draftThread) => {
        draftThread.turnStatus = 'cancelling';
        draftThread.cancellationReason = action.reason ?? 'user-request';
        const streaming = [...draftThread.blocks].reverse().find((item) => item.status === 'streaming');
        if (streaming) streaming.meta = 'cancelling · preserving partial output';
      });
      return updateTask(updated, action.taskId, (task) => {
        task.activity = 'Cancelling active stream; partial output will be preserved';
        task.worker.status = 'stopping';
      });
    }
    case 'turn/cancelSettled': {
      const thread = state.snapshot.threads[action.taskId];
      if (!thread || thread.turnStatus !== 'cancelling') return state;
      const updated = updateThread(state, action.taskId, (draftThread) => {
        finishStreamingBlock(draftThread, 'cancelled');
        draftThread.turnStatus = 'cancelled';
        appendBlock(draftThread.blocks, {
          id: `${action.taskId}-cancel-${draftThread.blocks.length + 1}`,
          kind: 'boundary',
          title: 'stream cancelled',
          body: `Cancellation reason: ${draftThread.cancellationReason ?? 'user-request'}. Partial output is preserved and no missing deltas were fabricated.`,
          meta: 'fixture cancellation boundary',
          createdAt: new Date().toISOString(),
          status: 'partial',
        });
      });
      return updateTask(updated, action.taskId, (task) => {
        task.status = 'running';
        task.activity = 'Stream cancelled; ready for a new turn';
        task.worker.status = 'running';
      });
    }
    case 'thread/backendEvent': {
      const event = action.event;
      const taskId = typeof event.taskId === 'string' ? event.taskId : typeof event.task_id === 'string' ? event.task_id : '';
      const turnId = typeof event.turnId === 'string' ? event.turnId : typeof event.turn_id === 'string' ? event.turn_id : '';
      if (!taskId || !state.snapshot.threads[taskId]) return state;
      return updateThread(state, taskId, (thread) => {
        const type = typeof event.type === 'string' ? event.type : '';
        if (type === 'provider.stream.event') {
          const stream = event.payload?.providerStreamEvent ?? event.payload?.provider_stream_event ?? {};
          const streamType = typeof stream.type === 'string' ? stream.type : '';
          const payload = stream.payload ?? {};
          if (turnId) thread.turnId = turnId;
          if (streamType === 'message_delta') {
            const text = typeof payload.text === 'string' ? payload.text : '';
            if (!text) return;
            const outputId = `${turnId || thread.turnId || 'active'}-output`;
            let block = thread.blocks.find((item) => item.id === outputId);
            if (!block) {
              block = {
                id: outputId,
                kind: 'agent',
                title: 'worker/local-p0',
                body: '',
                meta: 'provider stream · durable journal',
                createdAt: typeof event.occurredAt === 'string' ? event.occurredAt : new Date().toISOString(),
                status: 'streaming',
                provenance: 'provider stream journal',
              };
              appendBlock(thread.blocks, block);
            }
            block.body += text;
            block.status = 'streaming';
            thread.turnStatus = 'streaming';
          } else if (streamType === 'error') {
            thread.streamError = typeof payload.message === 'string' ? payload.message : typeof payload.detail === 'string' ? payload.detail : 'provider stream error';
            thread.turnStatus = 'failed';
          } else if (streamType === 'cancelled') {
            thread.cancellationReason = typeof payload.reason === 'string' ? payload.reason : 'cancelled';
            thread.turnStatus = 'cancelled';
          }
          return;
        }
        if (type === 'task.turn.started') {
          thread.turnStatus = 'streaming';
          if (turnId) thread.turnId = turnId;
          return;
        }
        if (type === 'task.turn.completed') {
          thread.turnStatus = 'completed';
          return;
        }
        if (type === 'task.turn.cancelled') {
          thread.turnStatus = 'cancelled';
          return;
        }
        if (type === 'turn.status.changed') {
          const status = event.payload?.status;
          if (typeof status === 'string') thread.turnStatus = status as typeof thread.turnStatus;
        }
      });
    }
    case 'model/select':
      if (!state.snapshot.models.some((model) => model.id === action.modelId)) return state;
      return {
        ...state,
        snapshot: { ...state.snapshot, activeModelId: action.modelId },
        ui: { ...state.ui, notice: 'Model selection applies to the next turn only' },
      };
    case 'layout/set': {
      const surface: MainSurface = action.mode === 'review' ? 'diff' : action.mode === 'orchestrate' ? 'orchestration' : action.mode === 'operate' ? 'usage' : 'thread';
      const bottomTab: BottomTab = action.mode === 'review' ? 'checks' : action.mode === 'operate' ? 'logs' : 'terminal';
      return {
        ...state,
        ui: { ...state.ui, layoutMode: action.mode, activeSurface: surface, bottomTab, bottomVisible: true },
      };
    }
    case 'pane/toggleNavigator':
      return { ...state, ui: { ...state.ui, navigatorCollapsed: !state.ui.navigatorCollapsed } };
    case 'pane/toggleInspector':
      return { ...state, ui: { ...state.ui, inspectorVisible: !state.ui.inspectorVisible } };
    case 'pane/toggleBottom':
      return { ...state, ui: { ...state.ui, bottomVisible: !state.ui.bottomVisible } };
    case 'palette/set':
      return { ...state, ui: { ...state.ui, paletteOpen: action.open } };
    case 'buffer/update':
      return {
        ...state,
        ui: {
          ...state.ui,
          dirtyBuffers: { ...state.ui.dirtyBuffers, [action.path]: action.value },
        },
      };
    case 'buffer/save': {
      if (!(action.path in state.ui.dirtyBuffers)) return state;
      const snapshot = clone(state.snapshot);
      snapshot.fileContents[action.path] = state.ui.dirtyBuffers[action.path];
      const dirtyBuffers = { ...state.ui.dirtyBuffers };
      delete dirtyBuffers[action.path];
      return {
        snapshot,
        ui: { ...state.ui, dirtyBuffers, notice: 'Fixture buffer saved locally; no filesystem write occurred' },
      };
    }
    case 'notice/set':
      return { ...state, ui: { ...state.ui, notice: action.notice } };
    default:
      return state;
  }
}
