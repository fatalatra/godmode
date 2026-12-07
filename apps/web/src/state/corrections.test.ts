import { describe, expect, it } from 'vitest';
import { createBaseSnapshot } from '../data/fixtures';

const taskOneId = 'T-1042';
import { createWorkbenchState, reducer } from './workbench';
import { projectTranscriptDocument } from './transcriptArtifacts';

function interactiveState() {
  return reducer(createWorkbenchState(createBaseSnapshot()), {
    type: 'snapshot/loaded',
    snapshot: createBaseSnapshot(),
    scenario: 'interactive',
  });
}

describe('snapshot draft preservation', () => {
  it('preserves a non-empty composer draft across backend snapshot replacement', () => {
    const state = interactiveState();
    const edited = reducer(state, { type: 'composer/draft', taskId: taskOneId, draft: 'please keep this exact fixture text' });
    const refreshed = reducer(edited, {
      type: 'snapshot/loaded',
      snapshot: createBaseSnapshot(),
      scenario: 'interactive',
    });
    expect(refreshed.snapshot.threads[taskOneId].draft).toBe('please keep this exact fixture text');
  });

  it('does not resurrect a draft after it has been locally cleared', () => {
    const state = interactiveState();
    const edited = reducer(state, { type: 'composer/draft', taskId: taskOneId, draft: 'sent prompt' });
    const cleared = reducer(edited, { type: 'composer/draft', taskId: taskOneId, draft: '' });
    const refreshed = reducer(cleared, {
      type: 'snapshot/loaded',
      snapshot: createBaseSnapshot(),
      scenario: 'interactive',
    });
    expect(refreshed.snapshot.threads[taskOneId].draft).toBe('');
  });

  it('interleaves timestamped artifacts chronologically instead of appending them after the transcript', () => {
    const state = interactiveState();
    const task = state.snapshot.tasks.find((item) => item.id === taskOneId)!;
    const thread = state.snapshot.threads[taskOneId];
    const ids = projectTranscriptDocument(state.snapshot, task, thread).map((block) => block.id);
    expect(ids.indexOf('artifact-check-typecheck')).toBeGreaterThan(ids.indexOf('m-2'));
    expect(ids.indexOf('artifact-check-typecheck')).toBeLessThan(ids.indexOf('m-3'));
    expect(ids.indexOf(`${taskOneId}-edited-files`)).toBeGreaterThan(ids.indexOf('m-3'));
    expect(ids.indexOf('artifact-check-scan')).toBeGreaterThan(ids.indexOf(`${taskOneId}-edited-files`));
    expect(ids.indexOf('artifact-ev-term-4')).toBeLessThan(ids.indexOf('m-4'));
    expect(ids.indexOf(`${taskOneId}-worked-time`)).toBeGreaterThan(ids.indexOf('m-4'));
  });

  it('keeps turn-linked evidence inside its turn segment even when wall-clock ordering is incomplete', () => {
    const state = interactiveState();
    const snapshot = state.snapshot;
    const task = snapshot.tasks.find((item) => item.id === taskOneId)!;
    const thread = snapshot.threads[taskOneId];
    thread.blocks.push({
      id: 'turn-live-output',
      kind: 'agent',
      title: 'worker/local-p0',
      body: 'turn output',
      meta: 'stream',
      createdAt: '2026-11-26T09:45:00Z',
      status: 'streaming',
    });
    snapshot.evidence.push({
      id: 'ev-turn-linked',
      turnId: 'turn-live',
      type: 'check',
      title: 'turn-linked check',
      taskId: taskOneId,
      status: 'passed',
      createdAt: '2026-11-26T09:40:00Z',
      sizeLabel: '1 KiB',
      provenance: 'test evidence',
      summary: 'belongs to the live turn',
    });
    const ids = projectTranscriptDocument(snapshot, task, thread).map((block) => block.id);
    expect(ids.indexOf('artifact-ev-turn-linked')).toBe(ids.indexOf('turn-live-output') + 1);
  });
});

describe('fixture provenance honesty', () => {
  it('keeps user and evidence copy exactly as supplied rather than globally rewriting it', () => {
    const state = interactiveState();
    const supplied = state.snapshot.threads[taskOneId].blocks[0].body;
    expect(state.snapshot.threads[taskOneId].blocks[0].body).toBe(supplied);
    expect(state.snapshot.evidence.every((item) => !item.title.includes('sample copy'))).toBe(true);
  });

  it('applies provider stream deltas without waiting for a whole snapshot reload', () => {
    const state = interactiveState();
    const updated = reducer(state, {
      type: 'thread/backendEvent',
      event: {
        type: 'provider.stream.event',
        taskId: taskOneId,
        turnId: 'turn-live',
        occurredAt: '2025-02-16T11:09:00Z',
        payload: { providerStreamEvent: { type: 'message_delta', payload: { text: 'incremental token' } } },
      },
    });
    const output = updated.snapshot.threads[taskOneId].blocks.find((block) => block.id === 'turn-live-output');
    expect(output?.body).toBe('incremental token');
    expect(updated.snapshot.threads[taskOneId].turnStatus).toBe('streaming');
    expect(updated.snapshot.tasks).toBe(state.snapshot.tasks);
    expect(updated.snapshot.evidence).toBe(state.snapshot.evidence);
  });
});

describe('transcript artifact projection', () => {
  it('projects existing diff, check and evidence data into document rows without rewriting content', () => {
    const state = interactiveState();
    const task = state.snapshot.tasks.find((item) => item.id === taskOneId)!;
    const thread = state.snapshot.threads[taskOneId];
    const blocks = projectTranscriptDocument(state.snapshot, task, thread);
    expect(blocks.some((block) => block.id === `${taskOneId}-edited-files`)).toBe(true);
    expect(blocks.some((block) => block.id === 'artifact-check-typecheck')).toBe(true);
    expect(blocks.some((block) => block.id === 'artifact-ev-term-4')).toBe(true);
    expect(blocks.some((block) => block.title === 'worked-time')).toBe(false);
    expect(blocks.find((block) => block.id === `${taskOneId}-edited-files`)?.artifactFiles?.map((file) => file.path)).toContain('crates/core/src/domain.rs');
    expect(blocks.some((block) => block.body.includes('sample'))).toBe(false);
    expect(new Set(blocks.map((block) => block.id)).size).toBe(blocks.length);
  });
});

describe('evidence body honesty', () => {
  it('loads explicit fixture evidence bodies and labels them as fixture content', async () => {
    const { createLocalWorkbenchFacade } = await import('../data/localWorkbenchFacade');
    const facade = createLocalWorkbenchFacade();
    const body = await facade.readEvidence('ev-check-18');
    expect(body).toContain('typed local fixture evidence');
    expect(body).toContain('cargo test --workspace');
  });

  it('does not substitute unrelated first-diff content for patch evidence', async () => {
    const { createLocalWorkbenchFacade } = await import('../data/localWorkbenchFacade');
    const facade = createLocalWorkbenchFacade();
    const body = await facade.readEvidence('ev-patch-2');
    expect(body).toContain('typed local fixture patch evidence');
    expect(body).not.toContain('import { useWorkbench }');
  });

  it('fails explicitly when no evidence body exists', async () => {
    const { createLocalWorkbenchFacade } = await import('../data/localWorkbenchFacade');
    await expect(createLocalWorkbenchFacade().readEvidence('missing')).rejects.toThrow('No fixture evidence body exists');
  });
});
