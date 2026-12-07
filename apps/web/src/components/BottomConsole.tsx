import { useState } from 'react';
import { ChevronDown, ChevronRight, CircleSlash, Pin, RotateCcw, SquareTerminal, X } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { BottomTab } from '../types';
import { formatDuration } from '../utils';
import { Chip, cx, EmptyState, SectionHeader } from './ui';

const tabs: Array<{ id: BottomTab; label: string; disabled?: boolean }> = [
  { id: 'terminal', label: 'Terminal' },
  { id: 'checks', label: 'Checks' },
  { id: 'logs', label: 'Logs/events' },
  { id: 'problems', label: 'Problems' },
  { id: 'browser', label: 'Browser P1', disabled: true },
];

export function BottomConsole({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch } = controller;
  const [expandedCheck, setExpandedCheck] = useState<string | null>(state.snapshot.checks.find((check) => check.status === 'failed')?.id ?? null);
  const activeTerminal = state.snapshot.terminals.find((terminal) => terminal.taskId === state.ui.activeTaskId) ?? state.snapshot.terminals[0];

  if (!state.ui.bottomVisible) return null;

  return (
    <footer className="bottom-console" aria-label="Bottom console" data-region="bottom-console">
      <div className="bottom-header">
        <div className="bottom-tabs" role="tablist" aria-label="Bottom console tabs">
          {tabs.map((tab) => (
            <button
              type="button"
              role="tab"
              key={tab.id}
              aria-selected={state.ui.bottomTab === tab.id}
              aria-disabled={tab.disabled}
              className={cx(state.ui.bottomTab === tab.id && 'active', tab.disabled && 'disabled')}
              onClick={() => {
                if (tab.disabled) dispatch({ type: 'notice/set', notice: 'Browser preview is not available yet' });
                else dispatch({ type: 'bottom/setTab', tab: tab.id });
              }}
            >
              {tab.label}
            </button>
          ))}
        </div>
        <div className="bottom-header-meta">
          <Chip tone="neutral">project-wide console</Chip>
          <button type="button" className="icon-button" aria-label="Hide bottom console" onClick={() => dispatch({ type: 'pane/toggleBottom' })}><X size={14} /></button>
        </div>
      </div>

      <div className="bottom-content">
        {state.ui.bottomTab === 'terminal' && (
          !activeTerminal ? (
            <EmptyState title="No terminal session exists" detail="Terminal sessions will appear here when a task starts a process." />
          ) : (
            <section className="terminal-pane" aria-label="Terminal">
              <div className="terminal-toolbar">
                <div>
                  <strong>{activeTerminal.label}</strong>
                  <span>{activeTerminal.state} · {formatDuration(activeTerminal.elapsedSeconds)} · {activeTerminal.exitCode === null ? 'no exit code' : `exit ${activeTerminal.exitCode}`}</span>
                </div>
                <div className="toolbar-cluster">
                  <button type="button" className="button secondary compact" onClick={() => dispatch({ type: 'notice/set', notice: 'Pinning terminal output would create an evidence reference when backend exists' })}><Pin size={12} /> Pin evidence</button>
                </div>
              </div>
              <div className="terminal-output" data-terminal-input="true" tabIndex={0} aria-label="Fixture terminal output; Ctrl+C is reserved for real terminal interrupt when integrated">
                {activeTerminal.lines.map((line) => <code key={line.id} className={line.kind}>{line.text}</code>)}
                <div className="terminal-hint"><SquareTerminal size={11} /> terminal output · interactive input unavailable</div>
              </div>
            </section>
          )
        )}

        {state.ui.bottomTab === 'checks' && (
          <section className="checks-pane" aria-label="Checks">
            <div className="checks-header-row">
              <SectionHeader title="checks" meta="evidence units" />
              <div className="toolbar-cluster">
              </div>
            </div>
            {state.snapshot.checks.length === 0 ? <EmptyState title="No checks exist" detail="Check rows show command, status, duration, cache state, runner and failure output." /> : state.snapshot.checks.map((check) => (
              <article className="check-row" key={check.id}>
                <button type="button" className="check-summary" onClick={() => setExpandedCheck(expandedCheck === check.id ? null : check.id)} aria-expanded={expandedCheck === check.id}>
                  {expandedCheck === check.id ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                  <Chip tone={check.status === 'passed' ? 'success' : check.status === 'failed' ? 'danger' : check.status === 'running' ? 'accent' : 'neutral'}>{check.status}</Chip>
                  <span className="check-name"><strong>{check.name}</strong><small>{check.command}</small></span>
                  <span className="numeric">{check.durationMs === null ? 'running' : `${(check.durationMs / 1000).toFixed(1)}s`}</span>
                  <span className="muted">{check.cache} · {check.runner}</span>
                </button>
                {expandedCheck === check.id && (
                  <div className="check-output">
                    <p>{check.summary}</p>
                    <pre>{check.output}</pre>
                  </div>
                )}
              </article>
            ))}
          </section>
        )}

        {state.ui.bottomTab === 'logs' && (
          <section className="logs-pane" aria-label="Logs and events">
            {state.snapshot.logs.length === 0 ? <EmptyState title="No log events exist" detail="Domain and audit events appear here without storing secret values." /> : state.snapshot.logs.map((log) => (
              <div className={cx('log-row', `level-${log.level}`)} key={log.id}>
                <span className="numeric">{log.time}</span>
                <Chip tone={log.level === 'error' ? 'danger' : log.level === 'warning' ? 'warning' : 'neutral'}>{log.level}</Chip>
                <span className="log-source">{log.source}</span>
                <span>{log.message}</span>
                <small>{log.sensitivity}</small>
              </div>
            ))}
          </section>
        )}

        {state.ui.bottomTab === 'problems' && (
          <section className="problems-pane" aria-label="Problems and diagnostics">
            {state.snapshot.problems.length === 0 ? <EmptyState title="No diagnostics are open" detail="Problems surface actionable implementation or provider repair states." /> : state.snapshot.problems.map((problem) => (
              <div className={cx('problem-row', `severity-${problem.severity}`)} key={problem.id}>
                <Chip tone={problem.severity === 'error' ? 'danger' : problem.severity === 'warning' ? 'warning' : 'neutral'}>{problem.severity}</Chip>
                <span><strong>{problem.source}</strong>{problem.path ? ` · ${problem.path}` : ''}</span>
                <span>{problem.message}</span>
              </div>
            ))}
          </section>
        )}

        {state.ui.bottomTab === 'browser' && (
          <EmptyState title="Browser preview unavailable" detail="Browser control and evidence will appear here when the integration is connected." />
        )}
      </div>
    </footer>
  );
}
