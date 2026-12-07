import { useCallback, useEffect, useMemo, useReducer, useRef } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { createLocalWorkbenchFacade, type LocalWorkbenchFacade } from '../data/localWorkbenchFacade';
import { createTauriWorkbenchFacade, type TauriWorkbenchFacade } from '../data/tauriWorkbenchFacade';
import { createBaseSnapshot } from '../data/fixtures';
import { createWorkbenchState, reducer, type WorkbenchAction } from '../state/workbench';
import type { FixtureScenario } from '../types';

type Facade = LocalWorkbenchFacade | TauriWorkbenchFacade;

function isBackendFacade(facade: Facade): facade is TauriWorkbenchFacade {
  return facade.mode === 'tauri-local-backend';
}

export function useWorkbench() {
  const facadeRef = useRef<Facade>(
    isTauri() ? createTauriWorkbenchFacade() : createLocalWorkbenchFacade(),
  );
  const [state, baseDispatch] = useReducer(reducer, undefined, () => createWorkbenchState(createBaseSnapshot()));
  const facade = facadeRef.current;
  const backend = isBackendFacade(facade);

  const refreshBackend = useCallback(async () => {
    if (!isBackendFacade(facadeRef.current)) return;
    try {
      const snapshot = await facadeRef.current.refreshSnapshot();
      baseDispatch({ type: 'snapshot/loaded', snapshot, scenario: 'interactive' });
    } catch (error) {
      baseDispatch({ type: 'notice/set', notice: error instanceof Error ? error.message : String(error) });
    }
  }, []);

  useEffect(() => {
    const surface = window.location.hash.replace('#', '');
    if (['thread', 'editor', 'diff', 'orchestration', 'usage', 'settings'].includes(surface)) {
      baseDispatch({ type: 'surface/set', surface: surface as never });
    }
  }, []);

  useEffect(() => {
    let disposed = false;
    void facadeRef.current.loadSnapshot('interactive').then((snapshot) => {
      if (!disposed) baseDispatch({ type: 'snapshot/loaded', snapshot, scenario: 'interactive' });
    }).catch((error) => {
      if (!disposed) baseDispatch({ type: 'notice/set', notice: error instanceof Error ? error.message : String(error) });
    });
    return () => {
      disposed = true;
    };
  }, []);

  useEffect(() => {
    if (!backend) return;
    let disposed = false;
    let timer: number | null = null;
    let unlisten: (() => void) | null = null;
    const scheduleRefresh = () => {
      if (timer !== null) window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        timer = null;
        void refreshBackend();
      }, 120);
    };
    const onDomainEvent = (event: { payload?: Record<string, any> }) => {
      const payload = event.payload;
      if (!payload) return;
      baseDispatch({ type: 'thread/backendEvent', event: payload });
      const stream = payload.type === 'provider.stream.event'
        ? (payload.payload?.providerStreamEvent ?? payload.payload?.provider_stream_event)
        : null;
      const isTokenDelta = stream?.type === 'message_delta';
      if (!isTokenDelta) scheduleRefresh();
    };
    void listen<Record<string, any>>('godmode-domain-event', onDomainEvent).then((cleanup) => {
      if (disposed) cleanup();
      else unlisten = cleanup;
    });
    return () => {
      disposed = true;
      if (timer !== null) window.clearTimeout(timer);
      unlisten?.();
    };
  }, [backend, refreshBackend]);

  const activeThread = state.snapshot.threads[state.ui.activeTaskId];
  const turnStatus = activeThread?.turnStatus;

  useEffect(() => {
    if (backend || turnStatus !== 'streaming') return;
    const timer = window.setInterval(() => {
      baseDispatch({ type: 'stream/tick', taskId: state.ui.activeTaskId });
    }, 360);
    return () => window.clearInterval(timer);
  }, [backend, state.ui.activeTaskId, turnStatus]);

  useEffect(() => {
    if (backend || turnStatus !== 'cancelling') return;
    const timer = window.setTimeout(() => {
      baseDispatch({ type: 'turn/cancelSettled', taskId: state.ui.activeTaskId });
    }, 720);
    return () => window.clearTimeout(timer);
  }, [backend, state.ui.activeTaskId, turnStatus]);

  const loadScenario = useCallback(async (scenario: FixtureScenario) => {
    if (isBackendFacade(facadeRef.current)) {
      const snapshot = await facadeRef.current.refreshSnapshot();
      baseDispatch({ type: 'snapshot/loaded', snapshot, scenario: 'interactive' });
      baseDispatch({ type: 'notice/set', notice: 'Development scenarios are disabled while the real local backend is connected' });
      return;
    }
    const snapshot = await facadeRef.current.loadSnapshot(scenario);
    baseDispatch({ type: 'snapshot/loaded', snapshot, scenario });
  }, []);

  const actions = useMemo(() => ({
    loadScenario,
    refresh() {
      if (!isBackendFacade(facadeRef.current)) {
        baseDispatch({ type: 'notice/set', notice: 'Local preview state is already current' });
        return;
      }
      return refreshBackend();
    },
    sendComposer(taskId: string) {
      const currentFacade = facadeRef.current;
      if (!isBackendFacade(currentFacade)) {
        baseDispatch({ type: 'composer/send', taskId, now: new Date().toISOString() });
        return;
      }
      const thread = state.snapshot.threads[taskId];
      const prompt = thread?.draft.trim();
      if (!prompt) {
        baseDispatch({ type: 'notice/set', notice: 'Composer is empty' });
        return;
      }
      if (thread?.turnStatus && ACTIVE_STATUSES.has(thread.turnStatus)) {
        baseDispatch({ type: 'notice/set', notice: 'A turn is already active in this task' });
        return;
      }
      const selected = state.snapshot.models.find((model) => model.id === state.snapshot.activeModelId);
      if (!selected) {
        baseDispatch({ type: 'notice/set', notice: 'Select a usable provider model in settings before sending' });
        return;
      }
      if (selected.availability !== 'available') {
        baseDispatch({ type: 'notice/set', notice: selected.repairAction ?? 'Selected provider is not currently usable' });
        return;
      }
      baseDispatch({ type: 'composer/draft', taskId, draft: '' });
      void currentFacade.sendComposer(taskId, prompt, selected.provider, selected.model)
        .then(refreshBackend)
        .catch((error) => baseDispatch({ type: 'notice/set', notice: error instanceof Error ? error.message : String(error) }));
    },
    cancelTurn(taskId: string, reason?: string) {
      const currentFacade = facadeRef.current;
      if (!isBackendFacade(currentFacade)) {
        baseDispatch({ type: 'turn/cancel', taskId, reason });
        return;
      }
      const turnId = state.snapshot.threads[taskId]?.turnId;
      if (!turnId) {
        baseDispatch({ type: 'notice/set', notice: 'No backend turn id is available for cancellation' });
        return;
      }
      void currentFacade.cancelTurn(turnId, reason ?? 'user-cancel')
        .then(refreshBackend)
        .catch((error) => baseDispatch({ type: 'notice/set', notice: error instanceof Error ? error.message : String(error) }));
    },
  }), [loadScenario, refreshBackend, state.snapshot]);

  const dispatch = useCallback((action: WorkbenchAction) => {
    const currentFacade = facadeRef.current;
    if (isBackendFacade(currentFacade) && action.type === 'model/select') {
      const selected = state.snapshot.models.find((model) => model.id === action.modelId);
      if (!selected) return;
      if (selected.availability !== 'available') {
        baseDispatch({ type: 'notice/set', notice: selected.repairAction ?? 'Selected provider is not currently usable' });
        return;
      }
      void currentFacade.selectProviderModel(selected.provider, selected.model)
        .then(refreshBackend)
        .catch((error) => baseDispatch({ type: 'notice/set', notice: error instanceof Error ? error.message : String(error) }));
      return;
    }
    if (isBackendFacade(currentFacade) && action.type === 'task/createDraft') {
      const title = `Local task ${new Date().toLocaleString()}`;
      void currentFacade.createTask(title, 'Created from the workbench composer')
        .then(refreshBackend)
        .catch((error) => baseDispatch({ type: 'notice/set', notice: error instanceof Error ? error.message : String(error) }));
      return;
    }
    baseDispatch(action);
  }, [refreshBackend, state.snapshot.models]);

  return { state, dispatch, actions, facade: facadeRef.current };
}

const ACTIVE_STATUSES = new Set(['created', 'queued', 'streaming', 'finalizing', 'cancelling']);

export type WorkbenchController = ReturnType<typeof useWorkbench>;
