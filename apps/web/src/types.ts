export type TaskStatus =
  | 'draft'
  | 'queued'
  | 'provisioning'
  | 'running'
  | 'blocked'
  | 'review_pending'
  | 'changes_requested'
  | 'completed'
  | 'failed'
  | 'cancelled';

export type TaskBlockedReason =
  | 'input-needed'
  | 'permission-needed'
  | 'dependency'
  | 'provider'
  | 'approval'
  | 'budget'
  | 'conflict'
  | 'recovery';

export type WorkerStatus =
  | 'created'
  | 'starting'
  | 'running'
  | 'waiting_input'
  | 'completing'
  | 'stopping'
  | 'cancelled'
  | 'lost'
  | 'failed'
  | 'completed';

export type TurnStatus =
  | 'created'
  | 'queued'
  | 'streaming'
  | 'finalizing'
  | 'cancelling'
  | 'completed'
  | 'failed'
  | 'cancelled';

export type CostStatus = 'reported' | 'estimated' | 'unknown' | 'subscription' | 'quota';
export type BudgetState = 'normal' | 'warning' | 'critical' | 'exceeded' | 'unknown';
export type ProviderHealthStatus =
  | 'healthy'
  | 'degraded'
  | 'offline'
  | 'unauthorized'
  | 'rate-limited'
  | 'unknown';
export type CostEstimateState = 'estimated' | 'reported' | 'unknown' | 'exceeded';
export type FixtureScenario =
  | 'interactive'
  | 'streaming'
  | 'rate-limited'
  | 'budget-exceeded'
  | 'offline'
  | 'failed'
  | 'recovery'
  | 'loading'
  | 'empty';

export type MainSurface = 'thread' | 'editor' | 'diff' | 'orchestration' | 'usage' | 'settings';
export type BottomTab = 'terminal' | 'checks' | 'logs' | 'problems' | 'browser';
export type InspectorTab = 'execution' | 'files' | 'diff' | 'terminal' | 'evidence';
export type LayoutMode = 'implement' | 'review' | 'orchestrate' | 'operate';

export interface ProviderModel {
  id: string;
  provider: string;
  model: string;
  shortModel: string;
  healthStatus: ProviderHealthStatus;
  availability: 'available' | 'missing-credentials' | 'unavailable' | 'rate-limited' | 'subscription' | 'quota' | 'unknown-cost';
  costStatus: CostStatus;
  ttftMs: number | null;
  tokensPerSecond: number | null;
  contextTokens: number;
  capabilities: string[];
  scope: 'turn' | 'worker' | 'task' | 'project' | 'user';
  repairAction?: string;
  quotaLabel?: string;
}

export interface BudgetInfo {
  scope: 'task' | 'project' | 'user';
  state: BudgetState;
  softCapMicroUsd: number;
  hardCapMicroUsd: number;
  spentMicroUsd: number | null;
  costStatus: CostStatus;
  unknownCostPolicy: string;
}

export interface AttentionItem {
  id: string;
  kind: 'approval' | 'escalation' | 'conflict' | 'crash' | 'budget' | 'recovery';
  severity: 'info' | 'warning' | 'danger';
  taskId: string;
  title: string;
  detail: string;
  ageMinutes: number;
  evidenceCount: number;
  nextAction: string;
}

export interface TaskItem {
  id: string;
  title: string;
  status: TaskStatus;
  blockedReason: TaskBlockedReason | null;
  branch: string;
  worktree: string;
  worker: {
    id: string;
    label: string;
    runtime: string;
    status: WorkerStatus;
    heartbeatSeconds: number;
  };
  providerModelId: string;
  activity: string;
  elapsedSeconds: number;
  costMicroUsd: number | null;
  costStatus: CostStatus;
  ttftMs: number | null;
  progress: number | null;
  attentionCount: number;
  evidenceCount: number;
  dirtyFiles: number;
  failingChecks: number;
  blockedBy?: string;
  primaryAction: 'open' | 'cancel' | 'review' | 'inspect' | 'start';
}

export type TranscriptBlockKind = 'user' | 'agent' | 'tool' | 'evidence' | 'boundary' | 'error';

export interface TranscriptBlock {
  id: string;
  kind: TranscriptBlockKind;
  title: string;
  body: string;
  meta: string;
  createdAt: string;
  status?: 'partial' | 'streaming' | 'completed' | 'failed' | 'cancelled' | 'running' | 'passed';
  provenance?: string;
  fileRefs?: string[];
  artifactFiles?: Array<{ path: string; additions: number; deletions: number }>;
  truncated?: boolean;
  evidenceRef?: string;
}

export interface ThreadState {
  taskId: string;
  draft: string;
  composerMode: 'single-line' | 'expanded';
  turnStatus: TurnStatus | null;
  turnId: string | null;
  cancellationReason: string | null;
  streamChunkIndex: number;
  streamError: string | null;
  blocks: TranscriptBlock[];
  contextAttachments: ContextAttachment[];
  costEstimate: {
    state: CostEstimateState;
    microUsd: number | null;
    tokenEstimate: number | null;
    note: string;
  };
}

export interface ContextAttachment {
  id: string;
  type: 'file' | 'diff' | 'terminal' | 'log';
  label: string;
  path?: string;
  tokenEstimate: number | null;
  provenance: string;
}

export interface FileNode {
  id: string;
  path: string;
  name: string;
  depth: number;
  kind: 'file' | 'directory';
  change: 'added' | 'modified' | 'deleted' | 'conflicted' | 'unchanged';
  sizeLabel: string;
  generated?: boolean;
  ignored?: boolean;
}

export interface DiffLine {
  type: 'added' | 'removed' | 'context' | 'hunk';
  text: string;
}

export interface DiffFile {
  path: string;
  taskId?: string;
  createdAt?: string;
  source: 'agent' | 'user' | 'generated' | 'conflicted';
  additions: number;
  deletions: number;
  lines: DiffLine[];
}

export interface EvidenceItem {
  id: string;
  turnId?: string;
  type: 'check' | 'terminal' | 'log' | 'patch' | 'screenshot' | 'diagnostic';
  title: string;
  taskId: string;
  status: 'running' | 'passed' | 'failed' | 'partial' | 'unknown';
  createdAt: string;
  sizeLabel: string;
  provenance: string;
  summary: string;
}

export interface CheckItem {
  id: string;
  taskId?: string;
  createdAt?: string;
  name: string;
  command: string;
  status: 'queued' | 'running' | 'passed' | 'failed' | 'cancelled';
  durationMs: number | null;
  cache: 'hit' | 'miss' | 'none';
  runner: string;
  summary: string;
  output: string;
}

export interface TerminalLine {
  id: string;
  kind: 'input' | 'output' | 'success' | 'error' | 'system';
  text: string;
}

export interface TerminalSession {
  id: string;
  label: string;
  taskId: string;
  state: 'running' | 'exited' | 'offline';
  elapsedSeconds: number;
  exitCode: number | null;
  lines: TerminalLine[];
}

export interface LogEvent {
  id: string;
  level: 'info' | 'warning' | 'error';
  source: string;
  message: string;
  time: string;
  sensitivity: 'internal' | 'confidential' | 'untrusted-target';
}

export interface ProblemItem {
  id: string;
  severity: 'info' | 'warning' | 'error';
  source: string;
  message: string;
  path?: string;
}

export interface ProjectInfo {
  id: string;
  name: string;
  root: string;
  branch: string;
  worktreeLabel: string;
}

export interface RecoveryItem {
  id: string;
  createdAt?: string;
  kind: 'clean-restart' | 'core-crash' | 'orphaned-worker' | 'interrupted-stream' | 'unknown-effect' | 'checkpoint-restore';
  title: string;
  detail: string;
  taskId?: string;
  action: string;
}

export interface WorkspaceSnapshot {
  fixtureLabel: string;
  project: ProjectInfo;
  tasks: TaskItem[];
  threads: Record<string, ThreadState>;
  models: ProviderModel[];
  activeModelId: string;
  budget: BudgetInfo;
  attention: AttentionItem[];
  files: FileNode[];
  fileContents: Record<string, string>;
  diffs: DiffFile[];
  evidence: EvidenceItem[];
  checks: CheckItem[];
  terminals: TerminalSession[];
  logs: LogEvent[];
  problems: ProblemItem[];
  recovery: RecoveryItem[];
}

export interface WorkbenchUiState {
  activeTaskId: string;
  activeSurface: MainSurface;
  bottomTab: BottomTab;
  inspectorTab: InspectorTab;
  selectedFilePath: string | null;
  dirtyBuffers: Record<string, string>;
  navigatorCollapsed: boolean;
  inspectorVisible: boolean;
  bottomVisible: boolean;
  paletteOpen: boolean;
  layoutMode: LayoutMode;
  scenario: FixtureScenario;
  notice: string | null;
}
