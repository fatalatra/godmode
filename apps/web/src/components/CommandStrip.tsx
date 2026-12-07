import { useEffect, useRef, useState } from 'react';
import { Bell, ChevronDown, CircleSlash, Command, FlaskConical, Radio, Settings2 } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { FixtureScenario } from '../types';
import { formatLatency, formatMicroUsd, isCancellableTurnStatus, turnLabel } from '../utils';
import { Chip, CostChip, cx, StatusGlyph } from './ui';
import { fixtureHarnessVisible } from '../devHarness';

const scenarios: FixtureScenario[] = ['interactive', 'streaming', 'rate-limited', 'budget-exceeded', 'offline', 'failed', 'recovery', 'loading', 'empty'];

export function CommandStrip({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch, actions } = controller;
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const activeTask = state.snapshot.tasks.find((task) => task.id === state.ui.activeTaskId);
  const model = state.snapshot.models.find((item) => item.id === state.snapshot.activeModelId) ?? state.snapshot.models[0];
  const thread = activeTask ? state.snapshot.threads[activeTask.id] : undefined;
  const runningCount = state.snapshot.tasks.filter((task) => task.status === 'running').length;
  const showFixtureHarness = fixtureHarnessVisible(controller.facade.mode);
  const attentionCount = state.snapshot.attention.length;

  useEffect(() => {
    if (!modelMenuOpen) return;
    const close = (event: MouseEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) setModelMenuOpen(false);
    };
    document.addEventListener('mousedown', close);
    return () => document.removeEventListener('mousedown', close);
  }, [modelMenuOpen]);

  return (
    <header className="command-strip" data-region="command-strip">
      <div className="brand-lockup" aria-label="godmode field console">
        <span className="brand-mark">gm</span>
        <div className="brand-copy">
          <strong>{state.snapshot.project.name}</strong>
          <span>{state.snapshot.project.branch} · {state.snapshot.project.worktreeLabel}</span>
        </div>
      </div>

      <div className="strip-task" title={activeTask?.title ?? 'No active task'}>
        {activeTask ? <StatusGlyph status={activeTask.status} /> : null}
        <span>{activeTask ? `${activeTask.id} · ${activeTask.title}` : 'No active task'}</span>
      </div>

      <div className="provider-chip-wrap" ref={menuRef}>
        <button
          type="button"
          className={cx('provider-chip', model?.availability !== 'available' && 'provider-chip-warning')}
          onClick={() => setModelMenuOpen((open) => !open)}
          aria-expanded={modelMenuOpen}
          aria-haspopup="menu"
        >
          <span className={cx('health-dot', `health-${model?.healthStatus ?? 'offline'}`)} />
          <span>{model?.provider ?? 'No provider'} · {model?.shortModel ?? 'none'}</span>
          <span className="numeric muted">{formatLatency(model?.ttftMs ?? null)}</span>
          <ChevronDown size={13} aria-hidden />
        </button>
        {modelMenuOpen && (
          <div className="model-menu" role="menu" aria-label="Provider and model picker">
            <div className="menu-heading">
              <span>Provider/model for next turn</span>
              <span className="shortcut">⌘⇧M</span>
            </div>
            {state.snapshot.models.map((item) => (
              <button
                type="button"
                role="menuitemradio"
                aria-checked={item.id === state.snapshot.activeModelId}
                className={cx('model-menu-row', item.id === state.snapshot.activeModelId && 'selected', item.availability !== 'available' && 'degraded')}
                key={item.id}
                onClick={() => {
                  dispatch({ type: 'model/select', modelId: item.id });
                  setModelMenuOpen(false);
                }}
              >
                <span className={cx('health-dot', `health-${item.healthStatus}`)} />
                <span className="model-main">
                  <strong>{item.provider} · {item.shortModel}</strong>
                  <small>{item.availability} · {item.costStatus}{item.quotaLabel ? ` · ${item.quotaLabel}` : ''}</small>
                </span>
                <span className="numeric">{item.ttftMs === null ? '—' : `${item.ttftMs}ms`}</span>
              </button>
            ))}
            <div className="menu-note">Fixture picker: selection applies to the next turn; no secrets are stored or tested.</div>
          </div>
        )}
      </div>

      <div className="strip-metrics">
        {activeTask && <CostChip microUsd={activeTask.costMicroUsd} status={activeTask.costStatus} budget={state.snapshot.budget.state} />}
        <Chip tone={runningCount ? 'accent' : 'neutral'}><Radio size={11} aria-hidden /> {runningCount} running</Chip>
        <button type="button" className={cx('chip-button', attentionCount > 0 && 'attention')} onClick={() => dispatch({ type: 'inspector/setTab', tab: 'execution' })}>
          <Bell size={12} aria-hidden /> {attentionCount} attention
        </button>
        <Chip tone={thread?.turnStatus === 'failed' ? 'danger' : thread?.turnStatus === 'cancelling' ? 'warning' : 'neutral'}>
          {thread ? turnLabel(thread.turnStatus) : 'no thread'}
        </Chip>
      </div>

      <div className="strip-actions">
        {showFixtureHarness && <label className="fixture-select-label" title="Development fixture harness">
          <FlaskConical size={12} aria-hidden />
          <span>fixture</span>
          <select
            aria-label="Load fixture scenario"
            value={state.ui.scenario}
            onChange={(event) => void actions.loadScenario(event.target.value as FixtureScenario)}
          >
            {scenarios.map((scenario) => <option key={scenario} value={scenario}>{scenario}</option>)}
          </select>
        </label>}
        {thread && isCancellableTurnStatus(thread.turnStatus) && (
          <button type="button" className="button danger compact" onClick={() => actions.cancelTurn(state.ui.activeTaskId, 'user-request')}>
            <CircleSlash size={13} aria-hidden /> Stop
          </button>
        )}
        <button type="button" className="icon-button" aria-label="Open settings" onClick={() => dispatch({ type: 'surface/set', surface: 'settings' })}>
          <Settings2 size={15} />
        </button>
        <button type="button" className="button secondary compact" onClick={() => dispatch({ type: 'palette/set', open: true })}>
          <Command size={13} aria-hidden /><kbd>⌘K</kbd>
        </button>
      </div>
      {showFixtureHarness && <div className="fixture-truth-banner" title={`${state.snapshot.fixtureLabel} · spend ${formatMicroUsd(state.snapshot.budget.spentMicroUsd, state.snapshot.budget.costStatus)}`}>fixture harness</div>}
    </header>
  );
}
