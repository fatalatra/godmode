import { AlertTriangle, ArrowUp, Check, ChevronDown, CircleSlash, Coins, ShieldCheck } from 'lucide-react';
import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { TaskItem, ThreadState } from '../types';
import { formatMicroUsd, isActiveTurnStatus } from '../utils';
import { cx } from './ui';

export function Composer({ controller, task, thread }: { controller: WorkbenchController; task: TaskItem; thread: ThreadState }) {
  const { state, dispatch, actions } = controller;
  const [modelPickerOpen, setModelPickerOpen] = useState(false);
  const pickerRef = useRef<HTMLDivElement>(null);
  const model = state.snapshot.models.find((item) => item.id === state.snapshot.activeModelId) ?? state.snapshot.models[0];
  const isActive = isActiveTurnStatus(thread.turnStatus) && thread.turnStatus !== 'cancelling';
  const isCancelling = thread.turnStatus === 'cancelling';
  const canSend = thread.draft.trim().length > 0 && !isActive && !isCancelling;
  const costText = thread.costEstimate.microUsd === null
    ? 'cost unknown'
    : `${formatMicroUsd(thread.costEstimate.microUsd, thread.costEstimate.state === 'estimated' ? 'estimated' : 'reported')}${thread.costEstimate.state === 'estimated' ? ' est.' : ''}`;

  useEffect(() => {
    if (!modelPickerOpen) return;
    const close = (event: MouseEvent) => {
      if (!pickerRef.current?.contains(event.target as Node)) setModelPickerOpen(false);
    };
    document.addEventListener('mousedown', close);
    return () => document.removeEventListener('mousedown', close);
  }, [modelPickerOpen]);

  const send = () => {
    if (canSend) actions.sendComposer(task.id);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const mod = event.metaKey || event.ctrlKey;
    if (event.key === 'Enter' && !event.shiftKey && (thread.composerMode === 'single-line' || mod)) {
      event.preventDefault();
      send();
    }
  };

  return (
    <form className="composer synara-composer" aria-label="Task composer" onSubmit={(event) => { event.preventDefault(); send(); }}>
      {(thread.streamError || isActive || isCancelling) && (
        <div className="composer-stream-note" role="status" aria-live="polite">
          {thread.streamError ? (
            <span className="state-error"><AlertTriangle size={12} aria-hidden /> {thread.streamError}</span>
          ) : isCancelling ? (
            <span>cancelling stream; preserving partial output</span>
          ) : (
            <span>streaming · stop with ⌘.</span>
          )}
        </div>
      )}

      <div className={cx('composer-shell', isActive && 'streaming')}>
        {thread.contextAttachments.length > 0 && (
          <div className="composer-attachments" aria-label="Context attachments">
            {thread.contextAttachments.map((attachment) => (
              <span key={attachment.id} title={attachment.provenance}>{attachment.type}:{attachment.label}</span>
            ))}
          </div>
        )}
        <label className="composer-input-wrap">
          <span className="sr-only">Message for {task.id}</span>
          <textarea
            value={thread.draft}
            onChange={(event) => dispatch({ type: 'composer/draft', taskId: task.id, draft: event.target.value })}
            onKeyDown={onKeyDown}
            rows={thread.composerMode === 'expanded' ? 5 : 1}
            placeholder="Ask, steer, or attach context…"
            data-composer="true"
          />
        </label>
        <div className="composer-inline-controls">
          <div className="composer-model-picker" ref={pickerRef}>
            <button type="button" className="composer-inline-button model-button" aria-expanded={modelPickerOpen} aria-haspopup="menu" onClick={() => setModelPickerOpen((open) => !open)}>
              <span className={cx('health-dot', `health-${model?.healthStatus ?? 'offline'}`)} />
              {model?.provider ?? 'No provider'} {model?.shortModel ?? 'none'}
              <ChevronDown size={11} aria-hidden />
            </button>
            {modelPickerOpen && (
              <div className="composer-model-menu" role="menu" aria-label="Provider model picker">
                {state.snapshot.models.map((item) => {
                  const usable = item.availability === 'available';
                  return (
                    <button
                      type="button"
                      role="menuitemradio"
                      aria-checked={item.id === model?.id}
                      className={cx('composer-model-row', item.id === model?.id && 'selected', !usable && 'unavailable')}
                      key={item.id}
                      onClick={() => {
                        if (!usable) {
                          dispatch({ type: 'notice/set', notice: item.repairAction ?? `${item.provider} is not currently usable` });
                          return;
                        }
                        dispatch({ type: 'model/select', modelId: item.id });
                        setModelPickerOpen(false);
                      }}
                    >
                      <span className={cx('health-dot', `health-${item.healthStatus}`)} />
                      <span className="composer-model-copy"><strong>{item.provider} {item.shortModel}</strong><small>{usable ? 'available' : item.availability.replace(/-/g, ' ')}</small></span>
                      {item.id === model?.id && <Check size={12} aria-hidden />}
                    </button>
                  );
                })}
              </div>
            )}
          </div>
          <span className="composer-quiet-metric" title={thread.costEstimate.note}><Coins size={11} aria-hidden /> {costText}</span>
          <span className="composer-quiet-metric" title={state.snapshot.budget.unknownCostPolicy}><ShieldCheck size={11} aria-hidden /> {state.snapshot.budget.state}</span>
          <span className="composer-spacer" />
          {isActive || isCancelling ? (
            <button type="button" className="composer-send-button stop" disabled={isCancelling} aria-label={isCancelling ? 'Stopping stream' : 'Stop stream'} onClick={() => actions.cancelTurn(task.id, 'composer-stop')}>
              <CircleSlash size={14} aria-hidden />
            </button>
          ) : (
            <button type="submit" className="composer-send-button" disabled={!canSend} aria-label="Send message">
              <ArrowUp size={15} aria-hidden />
            </button>
          )}
        </div>
      </div>
    </form>
  );
}
