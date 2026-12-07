import { useEffect, useMemo, useRef, useState } from 'react';
import { AlertTriangle, Command, Search } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { FixtureScenario } from '../types';
import { isCancellableTurnStatus } from '../utils';
import { cx } from './ui';
import { fixtureHarnessEnabled, fixtureHarnessVisible, setFixtureHarnessEnabled } from '../devHarness';

interface PaletteCommand {
  id: string;
  title: string;
  group: 'Navigate' | 'Task' | 'Layout' | 'Provider' | 'Fixture states';
  binding?: string;
  danger?: 'normal' | 'destructive';
  enabled: boolean;
  disabledReason?: string;
  run: () => void;
}

export function CommandPalette({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch, actions } = controller;
  const [query, setQuery] = useState('');
  const [selectedIndex, setSelectedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const activeThread = state.snapshot.threads[state.ui.activeTaskId];
  const canCancel = Boolean(activeThread && isCancellableTurnStatus(activeThread.turnStatus));

  useEffect(() => {
    if (state.ui.paletteOpen) {
      setQuery('');
      setSelectedIndex(0);
      window.setTimeout(() => inputRef.current?.focus(), 0);
    }
  }, [state.ui.paletteOpen]);

  const commands = useMemo<PaletteCommand[]>(() => {
    if (!state.ui.paletteOpen) return [];
    const surfaceCommand = (surface: 'thread' | 'editor' | 'diff' | 'orchestration' | 'usage' | 'settings', title: string, binding: string): PaletteCommand => ({
      id: `surface.${surface}`,
      title,
      group: 'Navigate',
      binding,
      enabled: true,
      run: () => dispatch({ type: 'surface/set', surface }),
    });
    const base: PaletteCommand[] = [
      surfaceCommand('thread', 'Open active thread', 'g h'),
      surfaceCommand('editor', 'Open editor', 'g e'),
      surfaceCommand('diff', 'Open diff review', 'g d'),
      surfaceCommand('orchestration', 'Open orchestration', 'g o'),
      surfaceCommand('usage', 'Open usage/cost', 'g u'),
      surfaceCommand('settings', 'Open settings', 'g s'),
      {
        id: 'composer.focus',
        title: 'Focus composer',
        group: 'Task',
        binding: 'c then i',
        enabled: Boolean(activeThread),
        disabledReason: 'No active thread exists',
        run: () => document.querySelector<HTMLTextAreaElement>('[data-composer="true"]')?.focus(),
      },
      {
        id: 'turn.cancel',
        title: 'Cancel active stream/turn',
        group: 'Task',
        binding: '⌘.',
        danger: 'normal',
        enabled: canCancel,
        disabledReason: 'Current task has no cancellable stream',
        run: () => actions.cancelTurn(state.ui.activeTaskId, 'command-palette'),
      },
      {
        id: 'task.next',
        title: 'Next active task',
        group: 'Task',
        binding: '⌥⌘]',
        enabled: state.snapshot.tasks.length > 0,
        disabledReason: 'No tasks exist',
        run: () => dispatch({ type: 'task/cycle', direction: 1 }),
      },
      {
        id: 'task.previous',
        title: 'Previous active task',
        group: 'Task',
        binding: '⌥⌘[',
        enabled: state.snapshot.tasks.length > 0,
        disabledReason: 'No tasks exist',
        run: () => dispatch({ type: 'task/cycle', direction: -1 }),
      },
      {
        id: 'navigator.toggle',
        title: 'Toggle navigator',
        group: 'Layout',
        binding: '⌘B',
        enabled: true,
        run: () => dispatch({ type: 'pane/toggleNavigator' }),
      },
      {
        id: 'inspector.toggle',
        title: 'Toggle inspector',
        group: 'Layout',
        binding: '⌥⌘B',
        enabled: true,
        run: () => dispatch({ type: 'pane/toggleInspector' }),
      },
      {
        id: 'bottom.toggle',
        title: 'Toggle bottom console',
        group: 'Layout',
        binding: '⌘J',
        enabled: true,
        run: () => dispatch({ type: 'pane/toggleBottom' }),
      },
    ];

    const modelCommands: PaletteCommand[] = state.snapshot.models.map((model) => ({
      id: `model.select.${model.id}`,
      title: `Use ${model.provider} · ${model.shortModel} next turn`,
      group: 'Provider',
      binding: '⌘⇧M',
      enabled: model.availability !== 'missing-credentials' && model.availability !== 'unavailable',
      disabledReason: model.repairAction ?? 'Provider unavailable',
      run: () => dispatch({ type: 'model/select', modelId: model.id }),
    }));

    const harnessToggle: PaletteCommand[] = (import.meta as ImportMeta & { env?: { DEV?: boolean } }).env?.DEV ? [{
      id: 'developer.fixtureHarness.toggle',
      title: fixtureHarnessEnabled() ? 'Developer: hide fixture harness' : 'Developer: show fixture harness',
      group: 'Fixture states',
      enabled: true,
      run: () => {
        const next = !fixtureHarnessEnabled();
        setFixtureHarnessEnabled(next);
        dispatch({ type: 'notice/set', notice: next ? 'Fixture harness enabled for this browser' : 'Fixture harness hidden' });
      },
    }] : [];

    const fixtureCommands: PaletteCommand[] = !fixtureHarnessVisible(controller.facade.mode) ? [] : (['interactive', 'streaming', 'rate-limited', 'budget-exceeded', 'offline', 'failed', 'recovery', 'loading', 'empty'] as FixtureScenario[]).map((scenario) => ({
      id: `fixture.load.${scenario}`,
      title: `Load fixture state: ${scenario}`,
      group: 'Fixture states',
      enabled: true,
      run: () => void actions.loadScenario(scenario),
    }));

    return [...base, ...modelCommands, ...harnessToggle, ...fixtureCommands];
  }, [actions, activeThread, canCancel, dispatch, state.snapshot.models, state.snapshot.tasks.length, state.ui.activeTaskId, state.ui.paletteOpen, controller.facade.mode]);

  const filtered = useMemo(() => {
    const normalized = query.trim().toLowerCase();
    if (!normalized) return commands;
    return commands.filter((command) => `${command.title} ${command.id} ${command.group}`.toLowerCase().includes(normalized));
  }, [commands, query]);

  useEffect(() => {
    setSelectedIndex(0);
  }, [query]);

  if (!state.ui.paletteOpen) return null;

  const execute = (command: PaletteCommand | undefined) => {
    if (!command || !command.enabled) return;
    dispatch({ type: 'palette/set', open: false });
    command.run();
  };

  const grouped = filtered.reduce<Record<string, PaletteCommand[]>>((acc, command) => {
    acc[command.group] = acc[command.group] ?? [];
    acc[command.group].push(command);
    return acc;
  }, {});
  let flatIndex = -1;

  return (
    <div className="palette-backdrop" role="presentation" onMouseDown={(event) => {
      if (event.target === event.currentTarget) dispatch({ type: 'palette/set', open: false });
    }}>
      <div className="command-palette" role="dialog" aria-modal="true" aria-label="Command palette">
        <div className="palette-search">
          <Search size={14} aria-hidden />
          <input
            ref={inputRef}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'ArrowDown') {
                event.preventDefault();
                setSelectedIndex((index) => Math.min(filtered.length - 1, index + 1));
              } else if (event.key === 'ArrowUp') {
                event.preventDefault();
                setSelectedIndex((index) => Math.max(0, index - 1));
              } else if (event.key === 'Enter') {
                event.preventDefault();
                execute(filtered[selectedIndex]);
              } else if (event.key === 'Escape') {
                event.preventDefault();
                dispatch({ type: 'palette/set', open: false });
              }
            }}
            placeholder="Type a command"
            aria-label="Command search"
          />
          <span className="numeric">{filtered.length} results</span>
        </div>
        <div className="palette-results" role="listbox" aria-label="Commands">
          {Object.entries(grouped).map(([group, rows]) => (
            <section key={group}>
              <div className="palette-group-label">{group}</div>
              {rows.map((command) => {
                flatIndex += 1;
                const index = flatIndex;
                return (
                  <button
                    type="button"
                    role="option"
                    aria-selected={selectedIndex === index}
                    className={cx('palette-command', selectedIndex === index && 'selected', !command.enabled && 'disabled')}
                    key={command.id}
                    onClick={() => execute(command)}
                  >
                    <span className="palette-command-icon"><Command size={12} /></span>
                    <span className="palette-command-copy">
                      <strong>{command.title}</strong>
                      {!command.enabled && <small><AlertTriangle size={10} /> {command.disabledReason ?? 'Unavailable in current context'}</small>}
                    </span>
                    {command.danger === 'destructive' && <span className="danger-marker">destructive</span>}
                    {command.binding && <kbd>{command.binding}</kbd>}
                  </button>
                );
              })}
            </section>
          ))}
          {filtered.length === 0 && <div className="palette-empty">No commands match. Disabled dangerous or context-bound commands explain their missing context here rather than vanishing.</div>}
        </div>
      </div>
    </div>
  );
}
