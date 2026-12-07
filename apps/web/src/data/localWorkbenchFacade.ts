import type { FixtureScenario, WorkspaceSnapshot } from '../types';
import { createBaseSnapshot, emptySnapshot, STREAM_SCRIPT } from './fixtures';

export interface LocalWorkbenchFacade {
  readonly mode: 'typed-local-fixture';
  loadSnapshot(scenario?: FixtureScenario): Promise<WorkspaceSnapshot>;
  readEvidence(evidenceId: string): Promise<string>;
  getStreamScript(): readonly string[];
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function applyScenario(snapshot: WorkspaceSnapshot, scenario: FixtureScenario): WorkspaceSnapshot {
  const next = clone(snapshot);
  const active = next.threads['T-1042'];
  const activeTask = next.tasks.find((task) => task.id === 'T-1042');
  if (!active || !activeTask) return next;

  switch (scenario) {
    case 'interactive':
      return next;
    case 'streaming': {
      active.turnStatus = 'streaming';
      active.turnId = 'turn-fixture-streaming';
      active.streamChunkIndex = 2;
      active.blocks = [
        ...active.blocks,
        {
          id: 'fixture-streaming-block',
          kind: 'agent',
          title: 'worker/frontend-p0',
          body: `${STREAM_SCRIPT[0]}${STREAM_SCRIPT[1]}`,
          meta: 'fixture streaming · partial',
          createdAt: '2026-11-26T09:45:00Z',
          status: 'streaming',
        },
      ];
      return next;
    }
    case 'rate-limited': {
      active.turnStatus = 'queued';
      active.streamError = 'OpenRouter fixture rate limit: retry in 42s or switch model';
      next.models = next.models.map((model) =>
        model.id === 'openrouter-sonnet'
          ? { ...model, healthStatus: 'rate-limited', availability: 'rate-limited', ttftMs: null }
          : model,
      );
      activeTask.status = 'blocked';
      activeTask.activity = 'Blocked on provider rate limit — retry fixture in 42s';
      activeTask.blockedReason = 'provider';
      return next;
    }
    case 'budget-exceeded': {
      active.turnStatus = 'cancelled';
      active.cancellationReason = 'budget-hard-cap';
      active.costEstimate = {
        state: 'exceeded',
        microUsd: 6200,
        tokenEstimate: 4800,
        note: 'fixture preflight exceeds hard cap; dispatch rejected before provider call',
      };
      next.budget = { ...next.budget, state: 'exceeded', spentMicroUsd: 5100 };
      activeTask.status = 'blocked';
      activeTask.blockedReason = 'budget';
      activeTask.activity = 'Blocked: hard budget cap reached; continuation requires a new turn';
      active.blocks = [
        ...active.blocks,
        {
          id: 'fixture-budget-block',
          kind: 'error',
          title: 'budget-exceeded',
          body: 'Preflight estimate exceeds the hard cap. No provider call was dispatched; continuation must be approved as a new turn.',
          meta: 'fixture budget enforcement',
          createdAt: '2026-11-26T09:46:00Z',
          status: 'failed',
        },
      ];
      return next;
    }
    case 'offline': {
      next.models = next.models.map((model) =>
        model.id === 'openrouter-sonnet'
          ? { ...model, healthStatus: 'offline', availability: 'unavailable', ttftMs: null }
          : model,
      );
      active.turnStatus = 'failed';
      active.streamError = 'Provider endpoint unreachable. Safe local actions remain available.';
      activeTask.status = 'blocked';
      activeTask.blockedReason = 'provider';
      activeTask.activity = 'Offline: provider endpoint unreachable; local review remains available';
      next.terminals = next.terminals.map((terminal) => ({ ...terminal, state: 'offline' }));
      return next;
    }
    case 'failed': {
      active.turnStatus = 'failed';
      active.streamError = 'provider stream ended with typed fixture error: transport-reset';
      activeTask.status = 'failed';
      activeTask.activity = 'Failed while streaming; partial output preserved';
      active.blocks = [
        ...active.blocks,
        {
          id: 'fixture-failed-block',
          kind: 'error',
          title: 'transport-reset',
          body: 'The provider stream failed before a final usage event. Partial output and sequence metadata are preserved; retry is a new turn.',
          meta: 'fixture failure · retryable as new turn',
          createdAt: '2026-11-26T09:47:00Z',
          status: 'failed',
        },
      ];
      return next;
    }
    case 'recovery': {
      next.attention = [
        {
          id: 'att-recovery-fixture',
          kind: 'recovery',
          severity: 'danger',
          taskId: 'T-1042',
          title: 'Core crash reconciliation required',
          detail: 'Fixture recovery projection found an orphaned worker and an interrupted stream. Unknown effects require inspection.',
          ageMinutes: 1,
          evidenceCount: 3,
          nextAction: 'Inspect recovery inbox before mutable work',
        },
        ...next.attention,
      ];
      activeTask.status = 'blocked';
      activeTask.blockedReason = 'recovery';
      activeTask.activity = 'Blocked: recovery decision required before mutable work';
      active.blocks = [
        ...active.blocks,
        {
          id: 'fixture-recovery-boundary',
          kind: 'boundary',
          title: 'core crash recovered',
          body: 'The app restarted while a worker was active. The worker is marked lost unless runtime ownership is proven; no automatic retry occurred.',
          meta: 'recovery fixture · user decision required',
          createdAt: '2026-11-26T09:48:00Z',
          status: 'partial',
        },
      ];
      return next;
    }
    case 'loading':
      return next;
    case 'empty':
      return emptySnapshot();
  }
}

const fixtureEvidenceBodies: Record<string, string> = {
  'ev-check-18': '$ cargo test --workspace\nrunning 18 tests\ntest result: ok. 18 passed; 0 failed\n\n[typed local fixture evidence — not live test output]',
  'ev-term-4': '$ npm run typecheck:web\n> @godmode/web typecheck\n> tsc --noEmit\n[typed local fixture terminal excerpt — no PTY attached, final exit state unknown]',
  'ev-patch-2': 'diff --git a/crates/orchestrator/src/worktree.rs b/crates/orchestrator/src/worktree.rs\n@@ -18,6 +18,14 @@\n-pub fn task_slug(title: &str) -> String {\n+pub fn task_slug(task_id: &str, title: &str) -> String {\n+    // typed local fixture evidence body; immutable review snapshot\n+    sanitize(task_id) + "-" + &sanitize(title)\n }\n\n[typed local fixture patch evidence — not the current worktree diff]',
};

export function fixtureEvidenceBody(evidenceId: string): string | null {
  return fixtureEvidenceBodies[evidenceId] ?? null;
}

export function createLocalWorkbenchFacade(): LocalWorkbenchFacade {
  return {
    mode: 'typed-local-fixture',
    async loadSnapshot(scenario: FixtureScenario = 'interactive') {
      return applyScenario(createBaseSnapshot(), scenario);
    },
    async readEvidence(evidenceId: string) {
      const body = fixtureEvidenceBody(evidenceId);
      if (body === null) throw new Error(`No fixture evidence body exists for ${evidenceId}`);
      return body;
    },
    getStreamScript() {
      return STREAM_SCRIPT;
    },
  };
}
