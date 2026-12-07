import { CircleSlash, Copy, RotateCcw, SquareTerminal } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import { formatDuration, isCancellableTurnStatus, statusLabel } from '../utils';
import { Chip, CostChip, cx, EmptyState, SectionHeader, StatusGlyph } from './ui';

export function OrchestrationSurface({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch, actions } = controller;

  if (state.snapshot.tasks.length === 0) {
    return (
      <div className="surface-fill">
        <EmptyState title="Nothing is running" detail="Workers and recovery decisions appear here when tasks exist." />
      </div>
    );
  }

  return (
    <section className="orchestration-surface" aria-label="Orchestration">
      <div className="surface-toolbar">
        <div>
          <span className="eyebrow">orchestration</span>
          <h2>Workers and recovery</h2>
        </div>
        <Chip tone="neutral">single mutable task per worktree</Chip>
      </div>

      <div className="orch-grid">
        <section className="orch-panel">
          <SectionHeader title="workers" meta={`${state.snapshot.tasks.length} task-owned rows`} />
          <div className="worker-table" role="table" aria-label="Worker execution state">
            <div className="worker-row worker-head" role="row">
              <span>task / worker</span><span>state</span><span>activity</span><span>time</span><span>cost</span><span>actions</span>
            </div>
            {state.snapshot.tasks.map((task) => {
              const thread = state.snapshot.threads[task.id];
              const cancellable = Boolean(thread && isCancellableTurnStatus(thread.turnStatus));
              return (
                <div className={cx('worker-row', task.id === state.ui.activeTaskId && 'selected')} role="row" key={task.id}>
                  <span className="worker-id">
                    <button type="button" onClick={() => dispatch({ type: 'task/select', taskId: task.id })}>{task.id}</button>
                    <small>{task.worker.label} · {task.worker.id}</small>
                  </span>
                  <span className="worker-state"><StatusGlyph status={task.status} /> {statusLabel(task.status, task.blockedReason)}</span>
                  <span className="worker-activity">{task.activity}{task.blockedBy && <Chip tone="warning">blocked by {task.blockedBy}</Chip>}</span>
                  <span className="numeric">{formatDuration(task.elapsedSeconds)}<small>hb {task.worker.heartbeatSeconds || '—'}s</small></span>
                  <span><CostChip microUsd={task.costMicroUsd} status={task.costStatus} /></span>
                  <span className="worker-actions">
                    <button type="button" className="icon-button" aria-label={`Copy worker id ${task.worker.id}`} onClick={() => void navigator.clipboard?.writeText(task.worker.id)}><Copy size={13} /></button>
                    <button type="button" className="icon-button" aria-label={`Open terminal for ${task.id}`} onClick={() => dispatch({ type: 'bottom/setTab', tab: 'terminal' })}><SquareTerminal size={13} /></button>
                    <button type="button" className="icon-button danger" aria-label={`Cancel ${task.id}`} disabled={!cancellable} onClick={() => actions.cancelTurn(task.id, 'orchestration-cancel')}><CircleSlash size={13} /></button>
                  </span>
                </div>
              );
            })}
          </div>
        </section>

        <section className="orch-panel">
          <SectionHeader title="attention queue" meta="urgency ordered" />
          {state.snapshot.attention.length === 0 ? (
            <div className="panel-empty-copy">No approvals, escalations, conflicts, crashes or budget decisions are open.</div>
          ) : state.snapshot.attention.map((item) => (
            <article className={cx('attention-card', `severity-${item.severity}`)} key={item.id}>
              <div className="attention-card-top"><Chip tone={item.severity === 'danger' ? 'danger' : item.severity === 'warning' ? 'warning' : 'neutral'}>{item.kind}</Chip><span>{item.ageMinutes}m old</span></div>
              <h3>{item.title}</h3>
              <p>{item.detail}</p>
              <div className="attention-card-actions">
                <span>{item.evidenceCount} evidence</span>
                <button type="button" className="button secondary compact" onClick={() => dispatch({ type: 'task/select', taskId: item.taskId })}>{item.nextAction}</button>
              </div>
            </article>
          ))}
        </section>

        <section className="orch-panel">
          <SectionHeader title="recovery" meta="restart reconciliation" />
          {state.snapshot.recovery.map((item) => (
            <article className="recovery-card" key={item.id}>
              <strong>{item.title}</strong>
              <p>{item.detail}</p>
              <button type="button" className="button secondary compact" onClick={() => item.taskId && dispatch({ type: 'task/select', taskId: item.taskId })}>{item.action}</button>
            </article>
          ))}
        </section>
      </div>
    </section>
  );
}
