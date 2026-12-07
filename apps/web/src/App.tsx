import { useEffect, useRef } from 'react';
import { ActivityRail, Navigator } from './components/Navigator';
import { MainSurface } from './components/MainSurface';
import { Inspector } from './components/Inspector';
import { BottomConsole } from './components/BottomConsole';
import { CommandPalette } from './components/CommandPalette';
import { useWorkbench } from './hooks/useWorkbench';
import { cx, isTextEntry } from './utils';

const regionOrder = ['command-strip', 'navigator', 'main', 'inspector', 'bottom-console'];

function focusRegion(region: string) {
  const node = document.querySelector<HTMLElement>(`[data-region="${region}"]`);
  if (!node) return;
  const target = node.querySelector<HTMLElement>('button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), [tabindex="0"]') ?? node;
  if (!target.hasAttribute('tabindex') && target === node) target.setAttribute('tabindex', '-1');
  target.focus();
}

export function App() {
  const controller = useWorkbench();
  const { state, dispatch, actions } = controller;
  const sequenceRef = useRef<{ key: string; at: number } | null>(null);

  useEffect(() => {
    document.documentElement.dataset.theme = document.documentElement.dataset.theme || 'dark';
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const mod = event.metaKey || event.ctrlKey;
      const key = event.key.toLowerCase();
      const textEntry = isTextEntry(event.target);

      if (mod && key === 'k') {
        event.preventDefault();
        dispatch({ type: 'palette/set', open: !state.ui.paletteOpen });
        return;
      }
      if (mod && event.shiftKey && key === 'p') {
        event.preventDefault();
        dispatch({ type: 'palette/set', open: true });
        return;
      }
      if (mod && event.shiftKey && key === 'm') {
        event.preventDefault();
        dispatch({ type: 'palette/set', open: true });
        return;
      }
      if (mod && key === '.') {
        event.preventDefault();
        actions.cancelTurn(state.ui.activeTaskId, 'keyboard-scope');
        return;
      }
      if (mod && event.altKey && key === ']') {
        event.preventDefault();
        dispatch({ type: 'task/cycle', direction: 1 });
        return;
      }
      if (mod && event.altKey && key === '[') {
        event.preventDefault();
        dispatch({ type: 'task/cycle', direction: -1 });
        return;
      }
      if (mod && !event.shiftKey && ['1', '2', '3', '4'].includes(key)) {
        event.preventDefault();
        dispatch({ type: 'layout/set', mode: key === '1' ? 'implement' : key === '2' ? 'review' : key === '3' ? 'orchestrate' : 'operate' });
        return;
      }
      if (mod && key === 'j') {
        event.preventDefault();
        dispatch({ type: 'pane/toggleBottom' });
        return;
      }
      if (mod && event.altKey && key === 'b') {
        event.preventDefault();
        dispatch({ type: 'pane/toggleInspector' });
        return;
      }
      if (mod && key === 'b') {
        event.preventDefault();
        dispatch({ type: 'pane/toggleNavigator' });
        return;
      }
      if (event.ctrlKey && event.key === '`') {
        event.preventDefault();
        dispatch({ type: 'bottom/setTab', tab: 'terminal' });
        focusRegion('bottom-console');
        return;
      }
      if (event.key === 'F6') {
        event.preventDefault();
        const currentRegion = (document.activeElement?.closest('[data-region]') as HTMLElement | null)?.dataset.region;
        const index = regionOrder.indexOf(currentRegion ?? '');
        const direction = event.shiftKey ? -1 : 1;
        const next = regionOrder[(index + direction + regionOrder.length) % regionOrder.length] ?? regionOrder[0];
        focusRegion(next);
        return;
      }
      if (event.key === 'Escape') {
        if (state.ui.paletteOpen) {
          event.preventDefault();
          dispatch({ type: 'palette/set', open: false });
        } else if (state.ui.notice) {
          dispatch({ type: 'notice/set', notice: null });
        }
        return;
      }

      if (textEntry || event.altKey || event.metaKey || event.ctrlKey) return;

      if (key === '/') {
        event.preventDefault();
        document.querySelector<HTMLInputElement>('.nav-search input')?.focus();
        return;
      }

      const now = performance.now();
      const previous = sequenceRef.current;
      const sequenceActive = previous && now - previous.at < 1000;
      if (sequenceActive && previous?.key === 'g') {
        const surface = key === 'h' ? 'thread' : key === 'e' ? 'editor' : key === 'd' ? 'diff' : key === 'o' ? 'orchestration' : key === 'u' ? 'usage' : key === 's' ? 'settings' : null;
        if (surface) {
          event.preventDefault();
          dispatch({ type: 'surface/set', surface });
          sequenceRef.current = null;
          return;
        }
        if (key === 'x') {
          event.preventDefault();
          dispatch({ type: 'bottom/setTab', tab: 'terminal' });
          sequenceRef.current = null;
          return;
        }
        if (key === 'c') {
          event.preventDefault();
          dispatch({ type: 'bottom/setTab', tab: 'checks' });
          sequenceRef.current = null;
          return;
        }
        if (key === 'a') {
          event.preventDefault();
          dispatch({ type: 'inspector/setTab', tab: 'evidence' });
          sequenceRef.current = null;
          return;
        }
        if (key === 't') {
          event.preventDefault();
          focusRegion('navigator');
          sequenceRef.current = null;
          return;
        }
      }
      if (sequenceActive && previous?.key === 'c' && key === 'i') {
        event.preventDefault();
        document.querySelector<HTMLTextAreaElement>('[data-composer="true"]')?.focus();
        sequenceRef.current = null;
        return;
      }
      if (key === 'g' || key === 'c') {
        sequenceRef.current = { key, at: now };
      } else {
        sequenceRef.current = null;
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [actions, dispatch, state.ui.activeTaskId, state.ui.notice, state.ui.paletteOpen]);

  return (
    <div className="app-shell">
      <div
        className={cx(
          'workspace-grid',
          state.ui.navigatorCollapsed && 'navigator-collapsed',
          !state.ui.inspectorVisible && 'inspector-hidden',
        )}
      >
        <ActivityRail controller={controller} />
        <Navigator controller={controller} />
        <MainSurface controller={controller} />
        <Inspector controller={controller} />
      </div>
      <BottomConsole controller={controller} />
      <CommandPalette controller={controller} />
      {state.ui.notice && (
        <div className="notice-toast" role="status">
          <span>{state.ui.notice}</span>
          <button type="button" aria-label="Dismiss notice" onClick={() => dispatch({ type: 'notice/set', notice: null })}>×</button>
        </div>
      )}
    </div>
  );
}
