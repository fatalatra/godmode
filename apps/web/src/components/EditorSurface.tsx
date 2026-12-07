import { Save, TriangleAlert } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import { Chip, EmptyState } from './ui';

export function EditorSurface({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch } = controller;
  const path = state.ui.selectedFilePath;
  const original = path ? state.snapshot.fileContents[path] : undefined;
  const dirtyValue = path ? state.ui.dirtyBuffers[path] : undefined;
  const value = dirtyValue ?? original ?? '';
  const dirty = dirtyValue !== undefined && dirtyValue !== original;
  const file = state.snapshot.files.find((item) => item.path === path);

  if (!path || original === undefined) {
    return (
      <div className="surface-fill">
        <EmptyState title="No file is open" detail="Select a file in the navigator to edit it here." />
      </div>
    );
  }

  return (
    <section className="editor-surface" aria-label="Editor">
      <div className="surface-toolbar">
        <div>
          <span className="eyebrow">editor</span>
          <h2>{path}</h2>
        </div>
        <div className="toolbar-cluster">
          {dirty && <Chip tone="warning">dirty local buffer</Chip>}
          {file?.generated && <Chip tone="neutral">generated</Chip>}
          {file?.ignored && <Chip tone="neutral">ignored</Chip>}
          <button type="button" className="button secondary compact" disabled={!dirty} onClick={() => dispatch({ type: 'buffer/save', path })}>
            <Save size={13} aria-hidden /> Save
          </button>
        </div>
      </div>
      <div className="editor-warning">
        <TriangleAlert size={12} aria-hidden />
        Editing is local to this workspace until filesystem integration is connected. Changes remain visible as unsaved buffers.
      </div>
      <div className="editor-shell">
        <div className="editor-gutter" aria-hidden>
          {value.split('\n').map((_, index) => <span key={index}>{index + 1}</span>)}
        </div>
        <textarea
          aria-label={`Edit ${path}`}
          value={value}
          spellCheck={false}
          onChange={(event) => dispatch({ type: 'buffer/update', path, value: event.target.value })}
        />
      </div>
    </section>
  );
}
