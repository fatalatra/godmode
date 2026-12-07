import type { BudgetState, CostStatus, TaskBlockedReason, TaskStatus, TurnStatus } from './types';

export function cx(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(' ');
}

export function formatMicroUsd(value: number | null, status: CostStatus = 'unknown'): string {
  if (value === null) {
    if (status === 'subscription') return 'subscription';
    if (status === 'quota') return 'quota';
    return 'unknown';
  }
  if (value === 0) return '$0.000';
  const dollars = value / 1_000_000;
  return dollars < 0.01 ? `$${dollars.toFixed(4)}` : `$${dollars.toFixed(3)}`;
}

export function costLabel(status: CostStatus): string {
  switch (status) {
    case 'reported': return 'reported';
    case 'estimated': return 'est.';
    case 'unknown': return 'unknown';
    case 'subscription': return 'subscription';
    case 'quota': return 'quota';
  }
}

export function formatDuration(seconds: number): string {
  if (!seconds) return '0:00';
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  if (minutes >= 60) {
    const hours = Math.floor(minutes / 60);
    return `${hours}h ${minutes % 60}m`;
  }
  return `${minutes}:${String(rest).padStart(2, '0')}`;
}

export function formatLatency(ms: number | null): string {
  return ms === null ? 'TTFT —' : `${ms}ms TTFT`;
}

export function statusLabel(status: TaskStatus, blockedReason?: TaskBlockedReason | null): string {
  if (status === 'blocked' && blockedReason) return `blocked:${blockedReason}`;
  return status;
}

export function isActiveTurnStatus(status: TurnStatus | null | undefined): status is TurnStatus {
  return status === 'created' || status === 'queued' || status === 'streaming' || status === 'finalizing' || status === 'cancelling';
}

export function isCancellableTurnStatus(status: TurnStatus | null | undefined): status is TurnStatus {
  return status === 'created' || status === 'queued' || status === 'streaming' || status === 'finalizing';
}

export function turnLabel(status: TurnStatus | null | undefined): string {
  if (!status) return 'ready';
  return status;
}

export function budgetPercent(spent: number | null, hardCap: number): number {
  if (spent === null || hardCap <= 0) return 0;
  return Math.min(100, Math.round((spent / hardCap) * 100));
}

export function budgetTone(state: BudgetState): 'success' | 'warning' | 'danger' | 'neutral' {
  if (state === 'exceeded') return 'danger';
  if (state === 'critical' || state === 'warning') return 'warning';
  if (state === 'unknown') return 'neutral';
  return 'success';
}

export function isTextEntry(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.closest('input, textarea, select, [contenteditable="true"], [data-terminal-input="true"]') !== null;
}
