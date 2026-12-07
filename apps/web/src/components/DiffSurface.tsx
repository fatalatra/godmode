import { useState } from 'react';
import { Check, FileDiff, MessageSquareWarning } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { DiffFile } from '../types';
import { Chip, cx, EmptyState } from './ui';

export function DiffSurface({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch } = controller;
  const [selectedPath, setSelectedPath] = useState(state.snapshot.diffs[0]?.path ?? '');
  const selected: DiffFile | undefined = state.snapshot.diffs.find((file) => file.path === selectedPath) ?? state.snapshot.diffs[0];

  if (state.snapshot.diffs.length === 0) {
    return (
      <div className="surface-fill">
        <EmptyState title="No diff is available" detail="Changed files will appear here when a task produces a diff." />
      </div>
    );
  }

  return (
    <section className="diff-surface" aria-label="Diff review">
      <div className="surface-toolbar">
        <div>
          <span className="eyebrow">diff review</span>
          <h2>{selected?.path ?? 'No file selected'}</h2>
        </div>
        <div className="toolbar-cluster">
          <Chip tone="warning">review required</Chip>
        </div>
      </div>
      <div className="diff-layout">
        <aside className="diff-file-list" aria-label="Changed files">
          {state.snapshot.diffs.map((file) => (
            <button type="button" key={file.path} className={cx('diff-file-row', selected?.path === file.path && 'selected')} onClick={() => setSelectedPath(file.path)}>
              <FileDiff size={13} aria-hidden />
              <span>
                <strong>{file.path}</strong>
                <small>{file.source} · +{file.additions} −{file.deletions}</small>
              </span>
            </button>
          ))}
        </aside>
        <div className="diff-content">
          <div className="diff-meta-row">
            <span>source: {selected?.source}</span>
            <span>hunks collapsed context-first</span>
            <span>comments persist when review sync is connected</span>
          </div>
          <pre className="diff-view" aria-label={`Diff for ${selected?.path}`}>
            {selected?.lines.map((line, index) => (
              <code className={line.type} key={`${line.text}-${index}`}>
                {line.type === 'added' ? '+ ' : line.type === 'removed' ? '- ' : '  '}{line.text}
              </code>
            ))}
          </pre>
        </div>
      </div>
    </section>
  );
}
