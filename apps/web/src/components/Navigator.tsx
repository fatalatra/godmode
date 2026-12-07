import { useMemo, useState } from 'react';
import {
  ArrowLeft,
  Bell,
  ChevronDown,
  CircleSlash,
  FileCode2,
  Files,
  GitBranch,
  ListChecks,
  MessageSquareText,
  Plus,
  Search,
  Settings,
  SplitSquareHorizontal,
  Gauge,
  Workflow,
} from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { MainSurface, TaskItem } from '../types';
import { formatDuration, isCancellableTurnStatus } from '../utils';
import { cx, StatusGlyph } from './ui';

const railItems: Array<{ surface: MainSurface; label: string; icon: typeof MessageSquareText }> = [
  { surface: 'thread', label: 'Thread', icon: MessageSquareText },
  { surface: 'editor', label: 'Editor', icon: FileCode2 },
  { surface: 'diff', label: 'Diff', icon: SplitSquareHorizontal },
  { surface: 'orchestration', label: 'Orchestration', icon: Workflow },
  { surface: 'usage', label: 'Usage', icon: Gauge },
  { surface: 'settings', label: 'Settings', icon: Settings },
];

export function ActivityRail({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch } = controller;
  return (
    <nav className="activity-rail" aria-label="Primary surfaces" data-region="navigator-rail">
      {railItems.map(({ surface, label, icon: Icon }) => (
        <button type="button" key={surface} className={cx('rail-button', state.ui.activeSurface === surface && 'active')} aria-label={`Open ${label}`} onClick={() => dispatch({ type: 'surface/set', surface })}><Icon size={16} /></button>
      ))}
      <div className="rail-spacer" />
      <button type="button" className={cx('rail-button', state.ui.bottomVisible && 'active')} aria-label="Toggle bottom console" onClick={() => dispatch({ type: 'pane/toggleBottom' })}><ListChecks size={16} /></button>
      <button type="button" className="rail-badge-button" aria-label={`${state.snapshot.attention.length} attention items`} onClick={() => dispatch({ type: 'inspector/setTab', tab: 'execution' })}><Bell size={15} />{state.snapshot.attention.length > 0 && <span>{state.snapshot.attention.length}</span>}</button>
    </nav>
  );
}

function taskGroup(task: TaskItem): string {
  if (task.attentionCount > 0 || task.status === 'blocked') return 'Needs attention';
  if (task.status === 'running' || task.status === 'provisioning') return 'Recent';
  if (task.status === 'queued' || task.status === 'draft') return 'Queued';
  if (task.status === 'review_pending' || task.status === 'changes_requested') return 'Review';
  return 'Done';
}

function QuietTaskRow({ task, active, controller }: { task: TaskItem; active: boolean; controller: WorkbenchController }) {
  const { dispatch, actions, state } = controller;
  const thread = state.snapshot.threads[task.id];
  const canCancel = Boolean(thread && isCancellableTurnStatus(thread.turnStatus));
  return (
    <div className={cx('quiet-task-row', active && 'selected')} role="row" aria-selected={active}>
      <button type="button" className="quiet-task-main" title={`${task.title} · ${task.branch} · ${formatDuration(task.elapsedSeconds)}`} onClick={() => dispatch({ type: 'task/select', taskId: task.id })}>
        <StatusGlyph status={task.status} />
        <span className="quiet-task-copy">
          <strong>{task.title}</strong>
          <small><span className="mono">{task.branch}</span> · {formatDuration(task.elapsedSeconds)}</small>
        </span>
        {task.attentionCount > 0 && <span className="quiet-count">{task.attentionCount}</span>}
      </button>
      {canCancel && <button type="button" className="quiet-row-action" aria-label={`Cancel ${task.id}`} onClick={() => actions.cancelTurn(task.id, 'task-row-cancel')}><CircleSlash size={12} /></button>}
    </div>
  );
}

export function Navigator({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch } = controller;
  const [filter, setFilter] = useState('');
  const filteredTasks = useMemo(() => {
    const normalized = filter.trim().toLowerCase();
    if (!normalized) return state.snapshot.tasks;
    return state.snapshot.tasks.filter((task) => `${task.id} ${task.title} ${task.activity} ${task.status} ${task.branch}`.toLowerCase().includes(normalized));
  }, [filter, state.snapshot.tasks]);

  const groups = useMemo(() => {
    const order = ['Needs attention', 'Recent', 'Queued', 'Review', 'Done'];
    return order.map((name) => [name, filteredTasks.filter((task) => taskGroup(task) === name)] as const).filter(([, tasks]) => tasks.length > 0);
  }, [filteredTasks]);

  if (state.ui.navigatorCollapsed) return null;

  return (
    <aside className="navigator quiet-sidebar" aria-label="Project navigator" data-region="navigator">
      {state.ui.activeSurface !== 'settings' && <div className="sidebar-topline">
        <button type="button" className="workspace-menu" aria-label="Workspace menu">
          <span className="workspace-mark">gm</span>
          <strong>{state.snapshot.project.name}</strong>
          <ChevronDown size={13} aria-hidden />
        </button>
        <button type="button" className="quiet-icon-button" aria-label="Open command palette" onClick={() => dispatch({ type: 'palette/set', open: true })}><Search size={14} /></button>
      </div>}

      {state.ui.activeSurface !== 'settings' && <button type="button" className="sidebar-action-row" onClick={() => dispatch({ type: 'task/createDraft' })}>
        <Plus size={14} aria-hidden /> New thread
      </button>}

      {state.ui.activeSurface === 'settings' ? (
        <div className="settings-sidebar-nav">
          <button type="button" className="sidebar-nav-row settings-back" onClick={() => dispatch({ type: 'surface/set', surface: 'thread' })}><ArrowLeft size={14} /> Back to app</button>
          <div className="sidebar-group-label">Workspace</div>
          {[
            ['appearance-settings', 'Appearance'],
            ['provider-settings', 'Providers'],
            ['budget-settings', 'Budget'],
            ['keyboard-settings', 'Keyboard'],
          ].map(([id, label]) => (
            <button type="button" className="sidebar-nav-row" key={id} onClick={() => document.getElementById(id)?.scrollIntoView({ block: 'start', behavior: 'smooth' })}>{label}</button>
          ))}
        </div>
      ) : (
        <>
          <div className="sidebar-search">
            <Search size={12} aria-hidden />
            <input value={filter} onChange={(event) => setFilter(event.target.value)} placeholder="Search" aria-label="Filter tasks" />
          </div>

        </>
      )}

      {state.ui.activeSurface !== 'settings' && <div className="sidebar-tree" aria-label="Tasks">
        {groups.length === 0 ? (
          <div className="sidebar-empty">No threads match.</div>
        ) : groups.map(([name, tasks]) => (
          <section className="sidebar-group" key={name}>
            <div className="sidebar-group-label">{name}<span>{tasks.length}</span></div>
            {tasks.map((task) => <QuietTaskRow key={task.id} task={task} active={task.id === state.ui.activeTaskId} controller={controller} />)}
          </section>
        ))}
      </div>}

      {state.ui.activeSurface === 'editor' && <div className="sidebar-files" aria-label="Files">
        <div className="sidebar-group-label">Files</div>
        {state.snapshot.files.slice(0, 8).map((file) => (
          <button
            type="button"
            key={file.id}
            className={cx('sidebar-file-row', file.kind === 'directory' && 'directory', state.ui.selectedFilePath === file.path && 'selected')}
            style={{ paddingLeft: `${8 + file.depth * 12}px` }}
            onClick={() => file.kind === 'file' && dispatch({ type: 'file/select', path: file.path })}
            disabled={file.kind === 'directory'}
            title={file.path}
          >
            {file.kind === 'directory' ? <Files size={12} /> : <FileCode2 size={12} />}
            <span>{file.name}</span>
            {file.change !== 'unchanged' && <em>{file.change[0].toUpperCase()}</em>}
          </button>
        ))}
      </div>}

      {state.ui.activeSurface !== 'settings' && <div className="sidebar-footer">
        <button type="button" className="sidebar-nav-row" onClick={() => dispatch({ type: 'surface/set', surface: 'settings' })}><Settings size={14} /> Settings</button>
        <span className="sidebar-footer-meta"><GitBranch size={11} /> {state.snapshot.project.branch}</span>
      </div>}
    </aside>
  );
}
