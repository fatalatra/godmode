import { Plus, SquareSplitHorizontal } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { MainSurface as MainSurfaceType } from '../types';
import { cx, SkeletonRows } from './ui';
import { ThreadSurface } from './ThreadSurface';
import { EditorSurface } from './EditorSurface';
import { DiffSurface } from './DiffSurface';
import { OrchestrationSurface } from './OrchestrationSurface';
import { UsageSurface } from './UsageSurface';
import { SettingsSurface } from './SettingsSurface';

const tabs: Array<{ id: MainSurfaceType; label: string; binding: string }> = [
  { id: 'thread', label: 'Thread', binding: 'g h' },
  { id: 'editor', label: 'Editor', binding: 'g e' },
  { id: 'diff', label: 'Diff', binding: 'g d' },
  { id: 'orchestration', label: 'Orchestration', binding: 'g o' },
  { id: 'usage', label: 'Usage', binding: 'g u' },
  { id: 'settings', label: 'Settings', binding: 'g s' },
];

export function MainSurface({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch } = controller;
  const task = state.snapshot.tasks.find((item) => item.id === state.ui.activeTaskId);

  return (
    <main className="main-surface" aria-label="Primary surface" data-region="main">
      <div className="main-tab-strip" role="tablist" aria-label="Primary surface tabs">
        {tabs.map((tab) => (
          <button
            type="button"
            role="tab"
            aria-selected={state.ui.activeSurface === tab.id}
            className={cx(state.ui.activeSurface === tab.id && 'active')}
            key={tab.id}
            onClick={() => dispatch({ type: 'surface/set', surface: tab.id })}
            title={`${tab.label} · ${tab.binding}`}
          >
            {tab.label}
          </button>
        ))}
        <div className="main-tab-spacer" />
        <button type="button" className="surface-jump" onClick={() => dispatch({ type: 'bottom/setTab', tab: 'checks' })}>Checks → bottom</button>
        <button type="button" className="surface-jump" onClick={() => dispatch({ type: 'inspector/setTab', tab: 'evidence' })}>Evidence → inspector</button>
        <button type="button" className="surface-jump disabled" aria-disabled="true" onClick={() => dispatch({ type: 'notice/set', notice: 'Browser preview is not available yet' })}>Browser unavailable</button>
      </div>

      <div className="window-titlebar" aria-hidden="false">
        <span className="window-titlebar-title">{(state.ui.activeSurface === 'settings' ? 'Settings' : task?.title ?? 'Workspace')}</span>
        <div className="window-titlebar-actions">
          <button type="button" aria-label="New thread" onClick={() => dispatch({ type: 'task/createDraft' })}><Plus size={13} /></button>
          <button type="button" aria-label="Open evidence split" onClick={() => {
            if (!state.ui.inspectorVisible) dispatch({ type: 'pane/toggleInspector' });
            dispatch({ type: 'inspector/setTab', tab: 'evidence' });
          }}><SquareSplitHorizontal size={13} /></button>
        </div>
      </div>

      {controller.facade.mode === 'typed-local-fixture' && (
        <div className="fixture-provenance-strip" role="note">Browser preview — local fixture data, no backend</div>
      )}

      {state.ui.scenario === 'loading' ? (
        <div className="surface-fill loading-fixture">
          <div className="surface-toolbar">
            <div>
              <span className="eyebrow">loading</span>
              <h2>Loading project state</h2>
            </div>
          </div>
          <SkeletonRows rows={9} />
          <p className="loading-note">Loading workspace state…</p>
        </div>
      ) : !task && state.ui.activeSurface !== 'settings' ? (
        <div className="surface-fill">
          <div className="empty-state large-empty">
            <strong>No task is open</strong>
            <p>Create a task to start a thread, track evidence and review changes.</p>
            <button type="button" className="button primary" onClick={() => dispatch({ type: 'task/createDraft' })}>Create task</button>
          </div>
        </div>
      ) : state.ui.activeSurface === 'thread' && task ? (
        <ThreadSurface controller={controller} task={task} thread={state.snapshot.threads[task.id]} />
      ) : state.ui.activeSurface === 'editor' ? (
        <EditorSurface controller={controller} />
      ) : state.ui.activeSurface === 'diff' ? (
        <DiffSurface controller={controller} />
      ) : state.ui.activeSurface === 'orchestration' ? (
        <OrchestrationSurface controller={controller} />
      ) : state.ui.activeSurface === 'usage' ? (
        <UsageSurface controller={controller} />
      ) : (
        <SettingsSurface controller={controller} />
      )}
    </main>
  );
}
