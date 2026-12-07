const FIXTURE_HARNESS_KEY = 'godmode:dev-fixture-harness';

export function fixtureHarnessEnabled(): boolean {
  if (!(import.meta as ImportMeta & { env?: { DEV?: boolean } }).env?.DEV || typeof window === 'undefined') return false;
  return window.localStorage.getItem(FIXTURE_HARNESS_KEY) === '1';
}

export function setFixtureHarnessEnabled(enabled: boolean) {
  if (typeof window === 'undefined') return;
  if (enabled) window.localStorage.setItem(FIXTURE_HARNESS_KEY, '1');
  else window.localStorage.removeItem(FIXTURE_HARNESS_KEY);
}

export function fixtureHarnessVisible(facadeMode?: string): boolean {
  return fixtureHarnessEnabled() && facadeMode !== 'tauri-local-backend';
}
