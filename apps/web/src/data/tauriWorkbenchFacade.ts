import { invoke } from '@tauri-apps/api/core';
import { emptySnapshot } from './fixtures';
import type {
  BudgetInfo,
  CostStatus,
  DiffFile,
  EvidenceItem,
  FileNode,
  ProviderModel,
  RecoveryItem,
  TaskBlockedReason,
  TaskItem,
  TaskStatus,
  TranscriptBlock,
  TurnStatus,
  WorkerStatus,
  WorkspaceSnapshot,
} from '../types';

type Json = Record<string, any>;

const COMMAND_SCHEMA_VERSION = 1;
const ACTIVE_TURN_STATUSES = new Set(['created', 'queued', 'streaming', 'finalizing', 'cancelling']);

function asArray<T = Json>(value: unknown): T[] {
  return Array.isArray(value) ? (value as T[]) : [];
}

function asString(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback;
}

function asNumber(value: unknown, fallback = 0): number {
  return typeof value === 'number' && Number.isFinite(value) ? value : fallback;
}

function asNullableNumber(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function asBool(value: unknown): boolean {
  return value === true;
}

function taskBlockedReason(value: unknown): TaskBlockedReason | null {
  return typeof value === 'string' ? (value as TaskBlockedReason) : null;
}

function taskStatus(value: unknown): TaskStatus {
  return typeof value === 'string' ? (value as TaskStatus) : 'draft';
}

function workerStatus(value: unknown): WorkerStatus {
  return typeof value === 'string' ? (value as WorkerStatus) : 'created';
}

function turnStatus(value: unknown): TurnStatus | null {
  return typeof value === 'string' ? (value as TurnStatus) : null;
}

function costStatus(value: unknown): CostStatus {
  return value === 'reported' || value === 'estimated' || value === 'subscription' || value === 'quota' ? value : 'unknown';
}

function statusToEvidenceKind(kind: string): EvidenceItem['type'] {
  if (kind === 'patch' || kind === 'diff') return 'patch';
  if (kind === 'diagnostic') return 'diagnostic';
  if (kind === 'terminal-output' || kind === 'log') return 'terminal';
  if (kind === 'check-output') return 'check';
  if (kind === 'screenshot') return 'screenshot';
  return 'log';
}

function diffLines(patch: string): DiffFile['lines'] {
  return patch.split('\n').slice(0, 400).map((text) => ({
    type: text.startsWith('+++') || text.startsWith('---') || text.startsWith('@@') ? 'hunk' : text.startsWith('+') ? 'added' : text.startsWith('-') ? 'removed' : 'context',
    text,
  }));
}

function healthStatus(value: unknown): ProviderModel['healthStatus'] {
  return value === 'healthy' || value === 'degraded' || value === 'offline' || value === 'unauthorized' || value === 'rate-limited' ? value : 'unknown';
}

function inventoryRepair(entry: Json): string | undefined {
  const remediation = asArray<string>(entry.health?.remediation).filter((item) => typeof item === 'string');
  if (remediation.length) return remediation.join(' ');
  return asString(entry.health?.message) || undefined;
}

function availabilityFor(entry: Json): ProviderModel['availability'] {
  const status = healthStatus(entry.health?.status);
  if (status === 'healthy') return 'available';
  if (status === 'rate-limited') return 'rate-limited';
  if (status === 'unauthorized') return 'missing-credentials';
  if (status === 'degraded' || status === 'offline') return 'unavailable';
  return 'unknown-cost';
}

function modelFromInventory(entry: Json, model: Json): ProviderModel {
  const provider = asString(entry.providerId, 'unknown');
  const modelId = asString(model.modelId, asString(model.model_id, 'unknown'));
  const localZeroCost = provider === 'ollama';
  return {
    id: `${provider}/${modelId}`,
    provider,
    model: modelId,
    shortModel: asString(model.displayName, asString(model.display_name, modelId)),
    healthStatus: healthStatus(entry.health?.status),
    availability: availabilityFor(entry),
    costStatus: localZeroCost ? 'reported' : provider === 'mock' ? 'estimated' : 'unknown',
    ttftMs: null,
    tokensPerSecond: null,
    contextTokens: asNumber(model.contextWindow, asNumber(model.context_window, 0)),
    capabilities: ['streaming', 'cancellation', 'usage', provider === 'ollama' ? 'local-inference' : provider === 'mock' ? 'development-fixture' : 'provider'],
    scope: 'project',
    repairAction: availabilityFor(entry) === 'available' ? undefined : inventoryRepair(entry),
  };
}

function unavailableProviderRow(entry: Json): ProviderModel {
  const provider = asString(entry.providerId, 'unknown');
  const detail = asString(entry.discoveryDetail, 'unavailable');
  const selectedModel = asString(entry.selectedModelId);
  return {
    id: selectedModel ? `${provider}/${selectedModel}` : `${provider}/unavailable`,
    provider,
    model: selectedModel || (detail === 'no-usable-models' ? 'no usable models' : detail === 'malformed-response' ? 'invalid discovery response' : detail === 'error-response' ? 'provider error response' : 'endpoint unavailable'),
    shortModel: selectedModel || (detail === 'no-usable-models' ? 'no model' : detail === 'malformed-response' ? 'invalid response' : detail === 'error-response' ? 'provider error' : 'unavailable'),
    healthStatus: healthStatus(entry.health?.status),
    availability: availabilityFor(entry),
    costStatus: 'unknown',
    ttftMs: null,
    tokensPerSecond: null,
    contextTokens: 0,
    capabilities: [],
    scope: 'project',
    repairAction: inventoryRepair(entry),
  };
}

function missingSelectedModelRow(entry: Json, selectedModel: string): ProviderModel {
  const provider = asString(entry.providerId, 'unknown');
  return {
    id: `${provider}/${selectedModel}`,
    provider,
    model: selectedModel,
    shortModel: selectedModel,
    healthStatus: healthStatus(entry.health?.status),
    availability: 'unavailable',
    costStatus: 'unknown',
    ttftMs: null,
    tokensPerSecond: null,
    contextTokens: 0,
    capabilities: [],
    scope: 'project',
    repairAction: 'The persisted selection is absent from the freshly probed model inventory; choose a currently available model.',
  };
}

function modelsFromInventory(inventory: Json | null): ProviderModel[] {
  return asArray<Json>(inventory?.entries).flatMap((entry) => {
    const discovered = asArray<Json>(entry.models);
    if (!discovered.length) return [unavailableProviderRow(entry)];
    const rows = discovered.map((model) => modelFromInventory(entry, model));
    const selectedModel = asString(entry.selectedModelId);
    if (selectedModel && !discovered.some((model) => asString(model.modelId) === selectedModel)) {
      rows.unshift(missingSelectedModelRow(entry, selectedModel));
    }
    return rows;
  });
}

interface BackendTaskContext {
  evidence: Json[];
  inspection: Json | null;
  inputTexts: Map<string, string>;
}

export interface TauriWorkbenchFacade {
  readonly mode: 'tauri-local-backend';
  loadSnapshot(scenario?: string): Promise<WorkspaceSnapshot>;
  refreshSnapshot(): Promise<WorkspaceSnapshot>;
  createTask(title: string, instructions: string): Promise<void>;
  sendComposer(taskId: string, prompt: string, provider: string, model: string): Promise<void>;
  selectProviderModel(provider: string, model: string): Promise<void>;
  cancelTurn(turnId: string, reason: string): Promise<void>;
  readEvidence(evidenceId: string): Promise<string>;
}

export function createTauriWorkbenchFacade(): TauriWorkbenchFacade {
  let projectId: string | null = null;
  const evidenceTextCache = new Map<string, Promise<string>>();

  async function openProject(): Promise<Json> {
    const snapshot = await invoke<Json>('open_project', {
      request: { schemaVersion: COMMAND_SCHEMA_VERSION },
    });
    projectId = asString(snapshot.project?.id) || null;
    return snapshot;
  }

  async function currentProjectSnapshot(): Promise<Json> {
    if (!projectId) return openProject();
    return invoke<Json>('get_project_snapshot', { projectId });
  }

  async function loadTaskContext(taskId: string): Promise<BackendTaskContext> {
    const query = { schemaVersion: COMMAND_SCHEMA_VERSION, taskId };
    const [evidence, inspection] = await Promise.all([
      invoke<Json[]>('list_task_evidence', { request: query }).catch(() => [] as Json[]),
      invoke<Json | null>('inspect_task_worktree', { request: query }).catch(() => null),
    ]);
    const inputTexts = new Map<string, string>();
    await Promise.all(evidence
      .filter((item) => item.kind === 'transcript' && typeof item.turnId === 'string')
      .map(async (item) => {
        try {
          const text = await invoke<string>('read_evidence_text', {
            request: { schemaVersion: COMMAND_SCHEMA_VERSION, evidenceId: item.id },
          });
          inputTexts.set(asString(item.turnId), text);
        } catch {
          inputTexts.set(asString(item.turnId), '[input evidence exists but could not be read]');
        }
      }));
    return { evidence, inspection, inputTexts };
  }

  function transcriptFor(task: Json, events: Json[], context: BackendTaskContext): { blocks: TranscriptBlock[]; turnStatus: TurnStatus | null; turnId: string | null; cancellationReason: string | null; streamError: string | null } {
    const taskId = asString(task.task?.id);
    const turnEvents = events.filter((event) => asString(event.taskId) === taskId && typeof event.turnId === 'string');
    const turnIds = [...new Set(turnEvents.map((event) => asString(event.turnId)).filter(Boolean))];
    const blocks: TranscriptBlock[] = [];
    let latestTurnId: string | null = null;
    let latestStatus: TurnStatus | null = null;
    let cancellationReason: string | null = null;
    let streamError: string | null = null;

    for (const turnId of turnIds) {
      const own = turnEvents.filter((event) => asString(event.turnId) === turnId);
      const startedAt = asString(own[0]?.occurredAt, new Date().toISOString());
      const input = context.inputTexts.get(turnId);
      if (input) {
        blocks.push({
          id: `${turnId}-input`,
          kind: 'user',
          title: 'Operator',
          body: input,
          meta: `${startedAt.slice(11, 16)} · persisted input evidence`,
          createdAt: startedAt,
          status: 'completed',
          provenance: 'user input evidence',
        });
      }
      let output = '';
      let status: TurnStatus | null = null;
      let error: string | null = null;
      let providerLabel = 'provider';
      for (const event of own) {
        const type = asString(event.type);
        if (type === 'provider.stream.event') {
          const stream = (event.payload as Json)?.providerStreamEvent as Json | undefined;
          const streamType = asString(stream?.type);
          const payload = stream?.payload as Json | undefined;
          providerLabel = asString(stream?.provenance?.sourceId, asString(stream?.provenance?.source, providerLabel));
          if (streamType === 'message_delta') output += asString(payload?.text);
          if (streamType === 'error') error = asString(payload?.message, asString(payload?.detail, 'provider stream error'));
          if (streamType === 'cancelled') cancellationReason = asString(payload?.reason, 'cancelled');
        }
        if (type === 'task.turn.started') status = 'streaming';
        if (type === 'task.turn.completed') status = 'completed';
        if (type === 'task.turn.cancelled') status = 'cancelled';
        if (type === 'turn.status.changed') {
          const payload = event.payload as Json;
          status = turnStatus(payload?.status) ?? status;
        }
      }
      const active = task.activeTurn && asString(task.activeTurn.id) === turnId ? turnStatus(task.activeTurn.status) : null;
      if (active) status = active;
      if (output || status) {
        blocks.push({
          id: `${turnId}-output`,
          kind: status === 'cancelled' || error ? 'error' : 'agent',
          title: 'worker/local-p0',
          body: output || (error ?? (status === 'cancelled' ? 'Turn cancelled before visible output.' : 'Turn lifecycle recorded without assistant text.')),
          meta: `${providerLabel} provider · ${status ?? 'created'} · durable journal`,
          createdAt: startedAt,
          status: status === 'completed' ? 'completed' : status === 'streaming' || status === 'queued' || status === 'created' ? 'streaming' : 'partial',
          provenance: `${providerLabel} provider stream journal`,
          truncated: output.length >= 64 * 1024,
        });
      }
      latestTurnId = turnId;
      latestStatus = status;
      streamError = error ?? streamError;
    }
    return { blocks, turnStatus: latestStatus, turnId: latestTurnId, cancellationReason, streamError };
  }

  async function buildSnapshot(projectSnapshot: Json): Promise<WorkspaceSnapshot> {
    const inventory = projectId
      ? await invoke<Json>('provider_inventory', {
          request: { schemaVersion: COMMAND_SCHEMA_VERSION, projectId },
        }).catch(() => null)
      : null;
    const models = modelsFromInventory(inventory);
    const selectedProvider = asString(inventory?.selection?.providerId);
    const selectedModel = asString(inventory?.selection?.modelId);
    const activeModelId = selectedProvider && selectedModel ? `${selectedProvider}/${selectedModel}` : '';
    const events = await invoke<Json[]>('list_events', {
      request: { schemaVersion: COMMAND_SCHEMA_VERSION, afterSequence: 0, limit: 4096 },
    }).catch(() => [] as Json[]);
    const usageRecords = projectId
      ? await invoke<Json[]>('list_usage', {
          request: { schemaVersion: COMMAND_SCHEMA_VERSION, projectId },
        }).catch(() => [] as Json[])
      : [];
    const base = emptySnapshot();
    const backendTasks = asArray<Json>(projectSnapshot.tasks);
    const contexts = new Map<string, BackendTaskContext>();
    await Promise.all(backendTasks.map(async (task) => {
      contexts.set(asString(task.task?.id), await loadTaskContext(asString(task.task?.id)));
    }));

    const tasks: TaskItem[] = backendTasks.map((task) => {
      const inner = task.task as Json;
      const taskId = asString(inner.id);
      const context = contexts.get(taskId) ?? { evidence: [], inspection: null, inputTexts: new Map() };
      const activeTurn = task.activeTurn as Json | undefined;
      const cancellable = activeTurn && ACTIVE_TURN_STATUSES.has(asString(activeTurn.status));
      const worker = task.worker as Json | undefined;
      const usage = usageRecords.filter((record) => asString(record.taskId) === taskId);
      const costValues = usage.map((record) => asNullableNumber(record.costMicroUsd)).filter((value): value is number => value !== null);
      const entries = asArray<Json>((context.inspection?.status as Json | undefined)?.entries);
      return {
        id: taskId,
        title: asString(inner.title, 'untitled task'),
        status: taskStatus(inner.status),
        blockedReason: taskBlockedReason(inner.blockedReason),
        branch: asString(inner.worktree?.branch, 'not started'),
        worktree: asString(inner.worktree?.path, 'not provisioned'),
        worker: {
          id: asString(worker?.id, 'unassigned'),
          label: worker ? `worker/${asString(worker.agentId, 'local')}` : 'unassigned',
          runtime: 'local store-backed worker',
          status: workerStatus(worker?.status),
          heartbeatSeconds: 0,
        },
        providerModelId: activeModelId,
        activity: activeTurn ? `Turn ${asString(activeTurn.status)} through composed backend` : task.recovery ? 'Recovery decision required; no automatic retry occurred' : 'Idle; durable state available',
        elapsedSeconds: Math.max(0, Math.floor((Date.now() - Date.parse(asString(inner.createdAt, new Date().toISOString()))) / 1000)),
        costMicroUsd: costValues.length ? costValues.reduce((sum, value) => sum + value, 0) : null,
        costStatus: costStatus(usage[usage.length - 1]?.costStatus),
        ttftMs: null,
        progress: null,
        attentionCount: task.recovery ? 1 : 0,
        evidenceCount: context.evidence.length,
        dirtyFiles: entries.length,
        failingChecks: 0,
        primaryAction: cancellable ? 'cancel' : inner.status === 'review_pending' ? 'review' : 'open',
      };
    });

    const threads: WorkspaceSnapshot['threads'] = {};
    const evidence: EvidenceItem[] = [];
    const files: FileNode[] = [];
    const diffs: DiffFile[] = [];
    for (const task of backendTasks) {
      const taskId = asString(task.task?.id);
      const context = contexts.get(taskId) ?? { evidence: [], inspection: null, inputTexts: new Map() };
      const transcript = transcriptFor(task, events, context);
      const active = task.activeTurn as Json | undefined;
      threads[taskId] = {
        taskId,
        draft: '',
        composerMode: 'single-line',
        turnStatus: active ? turnStatus(active.status) : transcript.turnStatus,
        turnId: active ? asString(active.id) : transcript.turnId,
        cancellationReason: transcript.cancellationReason,
        streamChunkIndex: 0,
        streamError: transcript.streamError,
        blocks: transcript.blocks,
        contextAttachments: [],
        costEstimate: { state: 'unknown', microUsd: null, tokenEstimate: null, note: 'Cost is unknown until the provider reports usage' },
      };
      for (const item of context.evidence) {
        evidence.push({
          id: asString(item.id),
          turnId: typeof item.turnId === 'string' ? item.turnId : undefined,
          type: statusToEvidenceKind(asString(item.kind)),
          title: asString(item.title, 'untitled evidence'),
          taskId,
          status: 'passed',
          createdAt: asString(item.createdAt, new Date().toISOString()),
          sizeLabel: `${Math.round(asNumber(item.locator?.sizeBytes) / 102.4) / 10} KiB`,
          provenance: asString(item.provenance?.source, 'system'),
          summary: `${asString(item.kind)} · ${asString(item.locator?.uri)}`,
        });
      }
      const inspection = context.inspection;
      if (inspection) {
        for (const entry of asArray<Json>((inspection.status as Json)?.entries)) {
          files.push({
            id: `${taskId}:${asString(entry.path)}`,
            path: asString(entry.path),
            name: asString(entry.path).split('/').pop() ?? asString(entry.path),
            depth: asString(entry.path).split('/').length - 1,
            kind: 'file',
            change: asString(entry.kind) === 'added' || asString(entry.kind) === 'untracked' ? 'added' : asString(entry.kind) === 'deleted' ? 'deleted' : asString(entry.kind) === 'conflicted' ? 'conflicted' : 'modified',
            sizeLabel: 'worktree',
          });
        }
        const patch = asString((inspection.diff as Json)?.patchPreview);
        const changedFiles = asArray<Json>((inspection.diff as Json)?.changedFiles);
        for (const file of changedFiles) {
          diffs.push({
            path: asString(file.path),
            source: 'agent',
            additions: patch.split('\n').filter((line) => line.startsWith('+')).length,
            deletions: patch.split('\n').filter((line) => line.startsWith('-')).length,
            lines: diffLines(patch),
          });
        }
      }
    }

    const recovery = asArray<Json>(projectSnapshot.recovery_findings).map((finding): RecoveryItem => ({
      id: asString(finding.id),
      kind: asString(finding.kind).includes('worker') ? 'orphaned-worker' : 'interrupted-stream',
      title: asString(finding.kind, 'recovery finding'),
      detail: asString(finding.finding, 'startup reconciliation requires inspection'),
      taskId: typeof finding.task_id === 'string' ? finding.task_id : typeof finding.taskId === 'string' ? finding.taskId : undefined,
      action: asBool(finding.safe_retry) ? 'Inspect evidence, then retry explicitly as a new turn' : 'Inspect before mutable work; no automatic retry',
    }));

    const spent = usageRecords.map((record) => asNullableNumber(record.costMicroUsd)).filter((value): value is number => value !== null).reduce((sum, value) => sum + value, 0);
    const budget: BudgetInfo = {
      scope: 'project',
      state: usageRecords.some((record) => record.costMicroUsd == null) ? 'unknown' : 'normal',
      softCapMicroUsd: 0,
      hardCapMicroUsd: 1_000_000,
      spentMicroUsd: usageRecords.length ? spent : null,
      costStatus: usageRecords.some((record) => record.costStatus === 'unknown') ? 'unknown' : 'estimated',
      unknownCostPolicy: 'unknown/subscription/quota never render as zero dollars',
    };

    return {
      ...base,
      fixtureLabel: 'local backend · provider evidence',
      project: {
        id: asString(projectSnapshot.project?.id),
        name: asString(projectSnapshot.project?.name, 'local project'),
        root: asString(projectSnapshot.project?.root_path, asString(projectSnapshot.project?.rootPath)),
        branch: asString(projectSnapshot.project?.default_branch, asString(projectSnapshot.project?.defaultBranch, 'unknown')),
        worktreeLabel: tasks[0]?.worktree ?? 'no task worktree',
      },
      tasks,
      threads,
      models,
      activeModelId,
      budget,
      attention: recovery.map((item) => ({
        id: `attention-${item.id}`,
        kind: 'recovery',
        severity: 'danger',
        taskId: item.taskId ?? tasks[0]?.id ?? '',
        title: item.title,
        detail: item.detail,
        ageMinutes: 0,
        evidenceCount: 0,
        nextAction: item.action,
      })),
      files,
      fileContents: {},
      diffs,
      evidence,
      checks: [],
      terminals: [],
      logs: events.slice(-100).map((event) => ({
        id: asString(event.id),
        level: asString(event.type).includes('cancel') ? 'warning' : 'info',
        source: 'domain-journal',
        message: `${asString(event.type)} · ${asString(event.aggregateType)}/${asString(event.aggregateId)}`,
        time: asString(event.occurredAt),
        sensitivity: 'internal',
      })),
      problems: [],
      recovery,
    };
  }

  return {
    mode: 'tauri-local-backend',
    async loadSnapshot() {
      return buildSnapshot(await openProject());
    },
    async refreshSnapshot() {
      return buildSnapshot(await currentProjectSnapshot());
    },
    async createTask(title, instructions) {
      if (!projectId) await openProject();
      await invoke('create_task', {
        request: {
          schemaVersion: COMMAND_SCHEMA_VERSION,
          projectId,
          title,
          instructions,
          hardCapMicroUsd: 1_000_000,
        },
      });
    },
    async sendComposer(taskId, prompt, provider, model) {
      await invoke('start_turn', {
        request: {
          schemaVersion: COMMAND_SCHEMA_VERSION,
          taskId,
          prompt,
          providerId: provider,
          modelId: model,
          hardCapMicroUsd: 1_000_000,
          preflightEstimateMicroUsd: 1,
        },
      });
    },
    async selectProviderModel(provider, model) {
      if (!projectId) await openProject();
      await invoke('select_provider_model', {
        request: {
          schemaVersion: COMMAND_SCHEMA_VERSION,
          projectId,
          providerId: provider,
          modelId: model,
        },
      });
    },
    async readEvidence(evidenceId) {
      let request = evidenceTextCache.get(evidenceId);
      if (!request) {
        request = invoke<string>('read_evidence_text', {
          request: { schemaVersion: COMMAND_SCHEMA_VERSION, evidenceId },
        });
        evidenceTextCache.set(evidenceId, request);
        request.catch(() => evidenceTextCache.delete(evidenceId));
      }
      return request;
    },
    async cancelTurn(turnId, reason) {
      await invoke('cancel_turn', {
        request: {
          schemaVersion: COMMAND_SCHEMA_VERSION,
          turnId,
          reason: reason === 'budget-hard-cap' ? 'budget-hard-cap' : 'user-cancel',
        },
      });
    },
  };
}
