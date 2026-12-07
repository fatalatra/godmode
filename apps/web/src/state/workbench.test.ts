import { describe, expect, it } from 'vitest';
import { createBaseSnapshot, STREAM_SCRIPT } from '../data/fixtures';
import { createLocalWorkbenchFacade } from '../data/localWorkbenchFacade';
import { createWorkbenchState, reducer, type WorkbenchState } from './workbench';

function stateWithDraft(draft = 'Continue the control-plane implementation'): WorkbenchState {
  const state = createWorkbenchState(createBaseSnapshot());
  return reducer(state, { type: 'composer/draft', taskId: 'T-1042', draft });
}

describe('workbench reducer state transitions', () => {

  it('base fixtures use canonical task, worker, and turn vocabulary with null for no active turn', () => {
    const state = createWorkbenchState(createBaseSnapshot());
    const byId = new Map(state.snapshot.tasks.map((task) => [task.id, task]));

    expect(byId.get('T-1041')?.status).toBe('review_pending');
    expect(byId.get('T-1041')?.worker.status).toBe('completed');
    expect(byId.get('T-1035')?.status).toBe('blocked');
    expect(byId.get('T-1035')?.blockedReason).toBe('approval');
    expect(byId.get('T-1038')?.worker.status).toBe('created');
    expect(state.snapshot.threads['T-1042'].turnStatus).toBeNull();
    expect(state.snapshot.threads['T-1041'].turnStatus).toBe('completed');
  });

  it('scenario fixtures map waiting semantics to blocked plus canonical reason', async () => {
    const facade = createLocalWorkbenchFacade();
    const rateLimited = await facade.loadSnapshot('rate-limited');
    const budgetExceeded = await facade.loadSnapshot('budget-exceeded');
    const recovery = await facade.loadSnapshot('recovery');
    const taskFor = (snapshot: typeof rateLimited) => snapshot.tasks.find((task) => task.id === 'T-1042');

    expect(taskFor(rateLimited)?.status).toBe('blocked');
    expect(taskFor(rateLimited)?.blockedReason).toBe('provider');
    expect(taskFor(budgetExceeded)?.status).toBe('blocked');
    expect(taskFor(budgetExceeded)?.blockedReason).toBe('budget');
    expect(taskFor(recovery)?.status).toBe('blocked');
    expect(taskFor(recovery)?.blockedReason).toBe('recovery');
  });
  it('send appends user and streaming blocks, clears the draft, and preserves provider scope', () => {
    const sent = reducer(stateWithDraft(), { type: 'composer/send', taskId: 'T-1042', now: '2026-11-26T10:00:00Z' });
    const thread = sent.snapshot.threads['T-1042'];

    expect(thread.turnStatus).toBe('streaming');
    expect(thread.draft).toBe('');
    expect(thread.blocks[thread.blocks.length - 2]?.kind).toBe('user');
    expect(thread.blocks[thread.blocks.length - 1]?.kind).toBe('agent');
    expect(thread.blocks[thread.blocks.length - 1]?.status).toBe('streaming');
    expect(thread.turnId).toMatch(/^turn-local-/);
  });

  it('stream ticks append deterministic chunks and complete without fabricating evidence', () => {
    let state = reducer(stateWithDraft(), { type: 'composer/send', taskId: 'T-1042', now: '2026-11-26T10:00:00Z' });
    for (let index = 0; index < STREAM_SCRIPT.length; index += 1) {
      state = reducer(state, { type: 'stream/tick', taskId: 'T-1042' });
    }
    const thread = state.snapshot.threads['T-1042'];
    const agent = thread.blocks[thread.blocks.length - 1];

    expect(thread.turnStatus).toBe('completed');
    expect(agent?.status).toBe('completed');
    expect(agent?.body).toContain('unavailable provider detail stays unavailable');
    expect(agent?.meta).toContain('local state');
  });

  it('cancel moves through cancelling and settle preserves partial output with a boundary', () => {
    let state = reducer(stateWithDraft(), { type: 'composer/send', taskId: 'T-1042', now: '2026-11-26T10:00:00Z' });
    state = reducer(state, { type: 'turn/cancel', taskId: 'T-1042', reason: 'test-cancel' });
    expect(state.snapshot.threads['T-1042'].turnStatus).toBe('cancelling');
    expect(state.snapshot.tasks.find((task) => task.id === 'T-1042')?.worker.status).toBe('stopping');

    state = reducer(state, { type: 'turn/cancelSettled', taskId: 'T-1042' });
    const thread = state.snapshot.threads['T-1042'];
    const streamingBlock = thread.blocks.find((block) => block.kind === 'agent' && block.status === 'partial');
    const boundary = thread.blocks[thread.blocks.length - 1];

    expect(thread.turnStatus).toBe('cancelled');
    expect(streamingBlock?.body.length).toBeGreaterThan(0);
    expect(streamingBlock?.meta).toContain('partial output preserved');
    expect(boundary?.kind).toBe('boundary');
    expect(boundary?.body).toContain('test-cancel');
  });

  it('budget-exceeded preflight rejects before dispatch', () => {
    const base = stateWithDraft();
    base.snapshot.threads['T-1042'].costEstimate = {
      state: 'exceeded',
      microUsd: 7000,
      tokenEstimate: 5000,
      note: 'test cap exceeded',
    };
    const state = reducer(base, { type: 'composer/send', taskId: 'T-1042', now: '2026-11-26T10:00:00Z' });
    const thread = state.snapshot.threads['T-1042'];

    expect(thread.turnStatus).toBe('failed');
    expect(thread.streamError).toContain('budget-exceeded');
    expect(thread.blocks[thread.blocks.length - 1]?.title).toBe('budget-exceeded');
    expect(thread.blocks[thread.blocks.length - 1]?.body).toContain('rejected before dispatch');
  });

  it('missing credentials produce a repair error instead of a fake stream', () => {
    let state = stateWithDraft();
    state = reducer(state, { type: 'model/select', modelId: 'openai-missing' });
    state = reducer(state, { type: 'composer/send', taskId: 'T-1042', now: '2026-11-26T10:00:00Z' });
    const thread = state.snapshot.threads['T-1042'];

    expect(thread.turnStatus).toBe('failed');
    expect(thread.streamError).toContain('Add key');
    expect(thread.blocks[thread.blocks.length - 1]?.title).toBe('provider unavailable');
  });

  it('selecting a file opens the editor and fixture save only updates local memory', () => {
    let state = createWorkbenchState(createBaseSnapshot());
    state = reducer(state, { type: 'file/select', path: 'apps/web/src/App.tsx' });
    expect(state.ui.activeSurface).toBe('editor');

    state = reducer(state, { type: 'buffer/update', path: 'apps/web/src/App.tsx', value: 'changed local fixture' });
    expect(state.ui.dirtyBuffers['apps/web/src/App.tsx']).toBe('changed local fixture');

    state = reducer(state, { type: 'buffer/save', path: 'apps/web/src/App.tsx' });
    expect(state.ui.dirtyBuffers['apps/web/src/App.tsx']).toBeUndefined();
    expect(state.snapshot.fileContents['apps/web/src/App.tsx']).toBe('changed local fixture');
    expect(state.ui.notice).toContain('no filesystem write');
  });
});
