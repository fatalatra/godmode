import { Check, FlaskConical, Moon } from 'lucide-react';
import type { WorkbenchController } from '../hooks/useWorkbench';
import type { FixtureScenario, ProviderModel } from '../types';
import { formatMicroUsd } from '../utils';
import { cx } from './ui';
import { fixtureHarnessVisible } from '../devHarness';

const scenarios: FixtureScenario[] = ['interactive', 'streaming', 'rate-limited', 'budget-exceeded', 'offline', 'failed', 'recovery', 'loading', 'empty'];

const shortcuts = [
  ['⌘K', 'Command palette'],
  ['⌘.', 'Stop active turn'],
  ['⌥⌘] / ⌥⌘[', 'Next / previous task'],
  ['g h / g e / g d', 'Thread / editor / diff'],
  ['g o / g u / g s', 'Orchestration / usage / settings'],
  ['⌘J / ⌘B / ⌥⌘B', 'Console / navigator / inspector'],
];

function providerStatus(model: ProviderModel, fixturePreview: boolean): string {
  if (fixturePreview) {
    if (model.availability === 'missing-credentials') return 'Fixture · credentials absent';
    if (model.availability === 'available') return 'Fixture preview · unverified';
    return `Fixture · ${model.availability.replace(/-/g, ' ')}`;
  }
  if (model.availability === 'missing-credentials') return 'Add credentials';
  if (model.availability === 'available') return 'Connected';
  if (model.healthStatus === 'offline') return 'Endpoint unreachable';
  if (model.model === 'no usable models') return 'No usable models';
  if (model.model === 'invalid discovery response') return 'Malformed response';
  if (model.model === 'provider error response') return 'Provider error response';
  if (model.healthStatus === 'degraded') return 'Provider degraded';
  return model.availability.replace(/-/g, ' ');
}

export function SettingsSurface({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch, actions } = controller;
  const showFixtureHarness = fixtureHarnessVisible(controller.facade.mode);
  const budget = state.snapshot.budget;
  const activeTheme = document.documentElement.dataset.theme === 'light' ? 'light' : 'dark';

  return (
    <section className="settings-surface synara-settings" aria-label="Settings">
      <div className="settings-document">
        <header className="settings-document-header">
          <div>
            <h2>Settings</h2>
            <p>Providers, budget, appearance and keyboard control.</p>
          </div>
        </header>

        <section className="settings-section-block" id="appearance-settings">
          <h3>Appearance</h3>
          <div className="appearance-choice-row" role="radiogroup" aria-label="Theme">
            <button type="button" className={cx('appearance-choice', activeTheme === 'dark' && 'selected')} onClick={() => { document.documentElement.dataset.theme = 'dark'; dispatch({ type: 'notice/set', notice: 'Dark theme applied' }); }}>
              <span className="appearance-preview dark"><Moon size={13} /></span>
              <span>Dark</span>
              {activeTheme === 'dark' && <Check size={12} />}
            </button>
          </div>
          <p className="settings-note">Light theme is not available in this build.</p>
          <div className="settings-row"><span>UI font</span><strong>System</strong></div>
          <div className="settings-row"><span>Code font</span><strong>JetBrains Mono</strong></div>
          <div className="settings-row"><span>Accent</span><strong className="accent-swatch">#0169CC</strong></div>
        </section>

        <section className="settings-section-block" id="provider-settings">
          <h3>Providers</h3>
          {state.snapshot.models.map((model) => (
            <div className={cx('settings-row provider-row', model.id === state.snapshot.activeModelId && 'selected')} key={model.id}>
              <span>
                <strong>{model.provider}</strong>
                <small>{model.model}</small>
                {model.repairAction && <small className="provider-repair">{model.repairAction}</small>}
              </span>
              <span className="settings-row-control">
                <em>{providerStatus(model, controller.facade.mode === 'typed-local-fixture')}</em>
                <button type="button" disabled={model.availability !== 'available'} title={model.repairAction} onClick={() => dispatch({ type: 'model/select', modelId: model.id })}>{model.id === state.snapshot.activeModelId ? 'Default' : 'Use'}</button>
              </span>
            </div>
          ))}
          <div className="settings-row action-row"><span>Inventory</span><button type="button" onClick={() => void actions.refresh()}>Refresh</button></div>
          <p className="settings-note">Model inventory is probed live when refreshed. Ollama is local-first and needs no credential; unavailable rows explain the exact repair action.</p>
        </section>

        <section className="settings-section-block" id="budget-settings">
          <h3>Budget</h3>
          <div className="settings-row"><span>Soft cap</span><strong>{formatMicroUsd(budget.softCapMicroUsd, 'reported')}</strong></div>
          <div className="settings-row"><span>Hard cap</span><strong>{formatMicroUsd(budget.hardCapMicroUsd, 'reported')}</strong></div>
          <div className="settings-row"><span>Current spend</span><strong>{formatMicroUsd(budget.spentMicroUsd, budget.costStatus)}</strong></div>
          <div className="settings-row"><span>Unknown-cost policy</span><strong>{budget.unknownCostPolicy}</strong></div>
        </section>

        {showFixtureHarness && (
          <section className="settings-section-block">
            <h3>Fixture harness</h3>
            <div className="fixture-grid">
              {scenarios.map((scenario) => (
                <button type="button" key={scenario} className={cx('fixture-card', state.ui.scenario === scenario && 'selected')} onClick={() => void actions.loadScenario(scenario)}>
                  <FlaskConical size={13} aria-hidden />
                  <strong>{scenario}</strong>
                </button>
              ))}
            </div>
          </section>
        )}

        <section className="settings-section-block" id="keyboard-settings">
          <h3>Keyboard</h3>
          {shortcuts.map(([keys, label]) => <div className="settings-row keyboard-row" key={keys}><span>{label}</span><kbd>{keys}</kbd></div>)}
        </section>
      </div>
    </section>
  );
}
