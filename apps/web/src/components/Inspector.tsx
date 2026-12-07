import { useEffect, useState } from 'react';
import { AlertTriangle, CheckCircle2, Copy, ExternalLink, FileText, SquareTerminal, X } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { InspectorTab } from '../types';
import { formatDuration, formatLatency, isCancellableTurnStatus } from '../utils';
import { Chip, CostChip, cx, EmptyState, SectionHeader, StatusGlyph } from './ui';

const tabs: Array<{ id: InspectorTab; label: string }> = [
  { id: 'execution', label: 'exec' },
  { id: 'files', label: 'files' },
  { id: 'diff', label: 'diff' },
  { id: 'terminal', label: 'term' },
  { id: 'evidence', label: 'evidence' },
];

export function Inspector({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch, actions } = controller;
  const task = state.snapshot.tasks.find((item) => item.id === state.ui.activeTaskId);
  const thread = task ? state.snapshot.threads[task.id] : undefined;
  const model = state.snapshot.models.find((item) => item.id === state.snapshot.activeModelId);
  const attention = state.snapshot.attention.filter((item) => !task || item.taskId === task.id || item.kind === 'recovery');
  const evidence = state.snapshot.evidence.filter((item) => !task || item.taskId === task.id);
  const activeTerminal = state.snapshot.terminals.find((terminal) => terminal.taskId === task?.id) ?? state.snapshot.terminals[0];
  const [selectedEvidenceId, setSelectedEvidenceId] = useState<string | null>(null);
  const [selectedDiffPath, setSelectedDiffPath] = useState<string | null>(null);
  const [evidenceBodies, setEvidenceBodies] = useState<Record<string, { status: 'loading' | 'loaded' | 'error'; text: string }>>({});
  const selectedEvidence = evidence.find((item) => item.id === selectedEvidenceId) ?? evidence[0];

  useEffect(() => {
    if (state.ui.inspectorTab !== 'evidence' || !selectedEvidence || evidenceBodies[selectedEvidence.id]) return;
    let active = true;
    const evidenceId = selectedEvidence.id;
    setEvidenceBodies((current) => ({ ...current, [evidenceId]: { status: 'loading', text: 'Loading evidence body…' } }));
    void controller.facade.readEvidence(evidenceId)
      .then((text) => {
        if (active) setEvidenceBodies((current) => ({ ...current, [evidenceId]: { status: 'loaded', text } }));
      })
      .catch((error) => {
        const message = error instanceof Error ? error.message : String(error);
        if (active) setEvidenceBodies((current) => ({ ...current, [evidenceId]: { status: 'error', text: `Unable to read evidence body: ${message}` } }));
      });
    return () => {
      active = false;
    };
  }, [controller.facade, evidenceBodies, selectedEvidence, state.ui.inspectorTab]);

  if (!state.ui.inspectorVisible) return null;

  return (
    <aside className="inspector" aria-label="Contextual inspector" data-region="inspector">
      <div className="pane-header inspector-header">
        <div>
          <span className="eyebrow">inspector</span>
          <h2>{task ? task.id : 'No task'}</h2>
        </div>
        <button type="button" className="icon-button" aria-label="Hide inspector" onClick={() => dispatch({ type: 'pane/toggleInspector' })}><X size={14} /></button>
      </div>
      <div className="inspector-tabs" role="tablist" aria-label="Inspector panels">
        {tabs.map((tab) => (
          <button
            type="button"
            role="tab"
            aria-selected={state.ui.inspectorTab === tab.id}
            className={cx(state.ui.inspectorTab === tab.id && 'active')}
            key={tab.id}
            onClick={() => dispatch({ type: 'inspector/setTab', tab: tab.id })}
          >
            {tab.label}
          </button>
        ))}
      </div>

      <div className="inspector-content">
        {!task ? (
          <EmptyState title="No task selected" detail="Execution, provider, evidence and delivery metadata will appear here when a task exists." />
        ) : state.ui.inspectorTab === 'execution' ? (
          <>
            <section className="inspector-section-block">
              <SectionHeader title="execution" meta={task.worker.status} />
              <div className="execution-card">
                <div className="execution-top">
                  <StatusGlyph status={task.status} />
                  <strong>{task.worker.label}</strong>
                  <span className="numeric">{formatDuration(task.elapsedSeconds)}</span>
                </div>
                <dl className="metadata-grid">
                  <div><dt>worker</dt><dd>{task.worker.id}</dd></div>
                  <div><dt>runtime</dt><dd>{task.worker.runtime}</dd></div>
                  <div><dt>heartbeat</dt><dd className="numeric">{task.worker.heartbeatSeconds || '—'}s</dd></div>
                  <div><dt>worktree</dt><dd>{task.worktree}</dd></div>
                </dl>
                <div className="inspector-action-row">
                  <button type="button" className="button secondary compact" onClick={() => void navigator.clipboard?.writeText(task.worker.id)}><Copy size={12} /> Copy id</button>
                  <button type="button" className="button secondary compact" onClick={() => dispatch({ type: 'bottom/setTab', tab: 'terminal' })}><SquareTerminal size={12} /> Terminal</button>
                  <button type="button" className="button danger compact" disabled={!thread || !isCancellableTurnStatus(thread.turnStatus)} onClick={() => actions.cancelTurn(task.id, 'inspector-cancel')}>Cancel</button>
                </div>
              </div>
            </section>

            <section className="inspector-section-block">
              <SectionHeader title="attention" meta={`${attention.length} for task`} />
              {attention.length === 0 ? <div className="panel-empty-copy">No decision is required for this task.</div> : attention.map((item) => (
                <article className={cx('approval-card', `severity-${item.severity}`)} key={item.id}>
                  <div className="approval-top"><Chip tone={item.severity === 'danger' ? 'danger' : 'warning'}>{item.kind}</Chip><span>{item.ageMinutes}m</span></div>
                  <h3>{item.title}</h3>
                  <p>{item.detail}</p>
                  <div className="scope-chip-row">
                    <Chip tone="neutral">paths: generated output</Chip>
                    <Chip tone="neutral">capability: fs.read</Chip>
                    <Chip tone="warning">data may enter provider context</Chip>
                  </div>
                  <div className="approval-actions">
                    <button type="button" className="button secondary compact" onClick={() => dispatch({ type: 'notice/set', notice: 'Approval decision is not connected to policy enforcement yet' })}>allow once</button>
                    <button type="button" className="button secondary compact" onClick={() => dispatch({ type: 'notice/set', notice: 'Session approval is not connected to policy enforcement yet' })}>session</button>
                    <button type="button" className="button danger compact" onClick={() => dispatch({ type: 'notice/set', notice: 'Denial is not connected to policy enforcement yet' })}>deny</button>
                  </div>
                </article>
              ))}
            </section>

            <section className="inspector-section-block">
              <SectionHeader title="provider" meta={model?.availability ?? 'none'} />
              <div className="provider-inspector-card">
                <div className="execution-top"><span className={`health-dot health-${model?.healthStatus ?? 'offline'}`} /><strong>{model?.provider} · {model?.shortModel}</strong><span className="numeric">{formatLatency(model?.ttftMs ?? null)}</span></div>
                <div className="provider-card-meta">
                  <CostChip microUsd={task.costMicroUsd} status={task.costStatus} budget={state.snapshot.budget.state} />
                  <Chip tone="neutral">scope {model?.scope ?? 'unknown'}</Chip>
                  <Chip tone="warning">budget {state.snapshot.budget.state}</Chip>
                </div>
                <p>{model?.repairAction ?? model?.quotaLabel ?? 'No repair action needed.'}</p>
              </div>
            </section>

            <section className="inspector-section-block">
              <SectionHeader title="delivery" meta="not implemented" />
              <div className="delivery-card">
                <CheckCircle2 size={14} aria-hidden />
                <p>Merge and delivery actions will appear here when connected.</p>
              </div>
            </section>
          </>
        ) : state.ui.inspectorTab === 'files' ? (
          <section className="inspector-section-block">
            <SectionHeader title="files" meta="changed/worktree" />
            {state.snapshot.files.filter((file) => file.kind === 'file').map((file) => (
              <button type="button" className="inspector-file-row" key={file.id} onClick={() => dispatch({ type: 'file/select', path: file.path })}>
                <FileText size={12} />
                <span><strong>{file.path}</strong><small>{file.change} · {file.sizeLabel}{file.ignored ? ' · ignored/generated' : ''}</small></span>
                <ExternalLink size={11} />
              </button>
            ))}
          </section>
        ) : state.ui.inspectorTab === 'diff' ? (
          <section className="inspector-section-block split-workspace" aria-label="Diff preview">
            {state.snapshot.diffs.length === 0 ? <div className="panel-empty-copy">No diff is available for this task.</div> : (() => {
              const selected = state.snapshot.diffs.find((file) => file.path === selectedDiffPath) ?? state.snapshot.diffs[0];
              return (
                <>
                  <div className="split-file-switcher">
                    {state.snapshot.diffs.map((file) => <button type="button" className={selected?.path === file.path ? 'selected' : ''} key={file.path} onClick={() => setSelectedDiffPath(file.path)}>{file.path}</button>)}
                  </div>
                  {selected && (
                    <article className="split-document">
                      <header><strong>{selected.path}</strong><span>+{selected.additions} −{selected.deletions}</span></header>
                      <pre className="split-diff-view">{selected.lines.map((line, index) => <code className={line.type} key={`${line.text}-${index}`}>{line.type === 'added' ? '+ ' : line.type === 'removed' ? '- ' : '  '}{line.text}</code>)}</pre>
                    </article>
                  )}
                </>
              );
            })()}
          </section>
        ) : state.ui.inspectorTab === 'terminal' ? (
          <section className="inspector-section-block">
            <SectionHeader title="terminal" meta={activeTerminal?.state ?? 'none'} />
            {!activeTerminal ? <div className="panel-empty-copy">No terminal session exists for this task.</div> : (
              <div className="mini-terminal">
                <div className="mini-terminal-header">
                  <span>{activeTerminal.label}</span>
                  <span className="numeric">{activeTerminal.exitCode === null ? `${formatDuration(activeTerminal.elapsedSeconds)} running` : `exit ${activeTerminal.exitCode}`}</span>
                </div>
                {activeTerminal.lines.map((line) => <code key={line.id} className={line.kind}>{line.text}</code>)}
              </div>
            )}
          </section>
        ) : (
          <section className="inspector-section-block split-workspace" aria-label="Evidence preview">
            {evidence.length === 0 ? <div className="panel-empty-copy">No evidence is linked to this task.</div> : selectedEvidence && (() => {
              const selected = selectedEvidence;
              const bodyState = evidenceBodies[selected.id];
              const body = bodyState?.text ?? 'Loading evidence body…';
              return (
                <>
                  <div className="split-file-switcher">
                    {evidence.map((item) => <button type="button" className={selected.id === item.id ? 'selected' : ''} key={item.id} onClick={() => setSelectedEvidenceId(item.id)}>{item.title}</button>)}
                  </div>
                  <article className="split-document">
                    <header><strong>{selected.title}</strong><span>{selected.type} · {selected.sizeLabel}</span></header>
                    <footer>
                      {controller.facade.mode === 'typed-local-fixture' ? 'fixture evidence content · ' : ''}{selected.provenance}
                    </footer>
                    <pre className={cx('split-evidence-view', bodyState?.status === 'error' && 'state-error')}>{body}</pre>
                  </article>
                </>
              );
            })()}
          </section>
        )}
      </div>
    </aside>
  );
}
