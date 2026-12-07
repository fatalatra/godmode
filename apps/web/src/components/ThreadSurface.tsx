import { ArrowDownToLine, CircleSlash, FileText, ShieldAlert } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { TaskItem, ThreadState, TranscriptBlock } from '../types';
import { formatDuration, formatLatency, turnLabel } from '../utils';
import { Composer } from './Composer';
import { Chip, CostChip, cx, EmptyState, StatusGlyph } from './ui';
import { useStickToBottom } from '../hooks/useStickToBottom';
import { projectTranscriptDocument } from '../state/transcriptArtifacts';

function TranscriptRow({ block, onOpenFile }: { block: TranscriptBlock; onOpenFile: (path: string) => void }) {
  const compact = block.kind === 'tool' || block.kind === 'evidence';
  return (
    <article className={cx('transcript-row', `kind-${block.kind}`, compact && 'compact-row', block.artifactFiles && 'has-artifact-files')} data-status={block.status}>
      <div className="transcript-rail" aria-hidden />
      <div className="transcript-body">
        <div className="transcript-heading">
          <strong>{block.title}</strong>
          <span>{block.meta}</span>
          {block.status && <Chip tone={block.status === 'failed' ? 'danger' : block.status === 'partial' || block.status === 'cancelled' ? 'warning' : block.status === 'passed' || block.status === 'completed' ? 'success' : 'accent'}>{block.status}</Chip>}
        </div>
        {block.body && <p className={cx(block.kind === 'tool' && 'mono-output')}>{block.body}</p>}
        {block.artifactFiles && block.artifactFiles.length > 0 && (
          <div className="artifact-file-list" aria-label="Edited files">
            {block.artifactFiles.map((file) => (
              <button type="button" key={file.path} onClick={() => onOpenFile(file.path)}>
                <FileText size={12} aria-hidden />
                <span>{file.path}</span>
                <em><strong>+{file.additions}</strong> <b>−{file.deletions}</b></em>
              </button>
            ))}
          </div>
        )}
        {block.provenance && <div className="provenance-row"><ShieldAlert size={11} aria-hidden /> {block.provenance}</div>}
        {block.fileRefs && block.fileRefs.length > 0 && (
          <div className="file-ref-row">
            {block.fileRefs.map((path) => (
              <button type="button" key={path} onClick={() => onOpenFile(path)}>
                <FileText size={11} aria-hidden /> {path}
              </button>
            ))}
          </div>
        )}
        {block.truncated && <div className="truncation-note">Output capped inline; full payload is evidence-linked.</div>}
      </div>
    </article>
  );
}

export function ThreadSurface({ controller, task, thread }: { controller: WorkbenchController; task: TaskItem; thread: ThreadState | undefined }) {
  const { dispatch, actions } = controller;
  const bodyKey = thread ? `${thread.blocks.length}:${thread.blocks[thread.blocks.length - 1]?.body.length ?? 0}:${thread.turnStatus}` : 'empty';
  const sticky = useStickToBottom<HTMLDivElement>(bodyKey);

  if (!thread) {
    return (
      <div className="surface-fill">
        <EmptyState title="No thread exists for this task" detail="This task does not have a thread yet. Start a task to create one." action="Create task" onAction={() => dispatch({ type: 'task/createDraft' })} />
      </div>
    );
  }

  const streaming = thread.turnStatus === 'streaming';
  const documentBlocks = projectTranscriptDocument(controller.state.snapshot, task, thread);
  const model = controller.state.snapshot.models.find((item) => item.id === controller.state.snapshot.activeModelId);

  return (
    <section className="thread-surface" aria-label="Active task thread">
      <div className="thread-header">
        <div className="thread-title-block">
          <div className="thread-kicker">
            <StatusGlyph status={task.status} />
            <span>{task.id}</span>
            <span>{turnLabel(thread.turnStatus)}</span>
          </div>
          <h2>{task.title}</h2>
          <p>{task.activity}</p>
        </div>
        <div className="thread-header-metrics">
          <CostChip microUsd={task.costMicroUsd} status={task.costStatus} budget={controller.state.snapshot.budget.state} />
          <Chip tone="neutral" className="numeric">{formatLatency(task.ttftMs)}</Chip>
          <Chip tone="neutral" className="numeric">{formatDuration(task.elapsedSeconds)} elapsed</Chip>
          {streaming && (
            <button type="button" className="button danger compact" onClick={() => actions.cancelTurn(task.id, 'thread-header-cancel')}>
              <CircleSlash size={12} aria-hidden /> Cancel turn
            </button>
          )}
        </div>
      </div>

      {streaming && (
        <div className="stream-status-strip" aria-live="polite">
          <span className="stream-caret" />
          <span>{model?.provider ?? 'provider'} · {model?.shortModel ?? 'model'} · streaming</span>
          <span className="numeric">{model?.tokensPerSecond ?? '—'} tok/s</span>
          <span className="numeric">{formatLatency(model?.ttftMs ?? null)}</span>
        </div>
      )}

      <div className="transcript-wrap">
        <div
          ref={sticky.ref}
          className="transcript-scroll"
          aria-label="Operational transcript"
          aria-live="polite"
          aria-relevant="additions text"
          tabIndex={0}
          onScroll={sticky.onScroll}
          onSelect={sticky.release}
          onKeyDown={(event) => {
            if (event.key === 'End') {
              event.preventDefault();
              sticky.scrollToBottom();
            }
          }}
        >
          {thread.blocks.length === 0 ? (
            <EmptyState title="This thread has no turns yet" detail="Thread output will appear here as structured operational rows with evidence attached near the work." />
          ) : documentBlocks.map((block) => (
            <TranscriptRow key={block.id} block={block} onOpenFile={(path) => dispatch({ type: 'file/select', path })} />
          ))}
        </div>
        {!sticky.stick && streaming && sticky.hasNewOutput && (
          <button type="button" className="new-output-pill" onClick={sticky.scrollToBottom}>
            <ArrowDownToLine size={12} aria-hidden /> New output
          </button>
        )}
      </div>

      <Composer controller={controller} task={task} thread={thread} />
    </section>
  );
}
