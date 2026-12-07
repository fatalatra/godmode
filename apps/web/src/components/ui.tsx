import type { ReactNode } from 'react';
import { AlertTriangle, CheckCircle2, Circle, CircleDot, Clock3, Hexagon, OctagonAlert, Square, TriangleAlert } from 'lucide-react';
import type { BudgetState, CostStatus, TaskStatus } from '../types';
import { budgetPercent, costLabel, formatMicroUsd } from '../utils';

export function cx(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(' ');
}

export function StatusGlyph({ status }: { status: TaskStatus | 'streaming' | 'cancelling' }) {
  const className = `status-glyph status-${status}`;
  if (status === 'running' || status === 'streaming') return <CircleDot aria-hidden className={className} size={11} />;
  if (status === 'review_pending' || status === 'changes_requested') return <Hexagon aria-hidden className={className} size={11} />;
  if (status === 'blocked') return <TriangleAlert aria-hidden className={className} size={11} />;
  if (status === 'failed') return <OctagonAlert aria-hidden className={className} size={11} />;
  if (status === 'completed') return <CheckCircle2 aria-hidden className={className} size={11} />;
  if (status === 'cancelled') return <Square aria-hidden className={className} size={11} />;
  if (status === 'queued' || status === 'provisioning' || status === 'draft') return <Circle aria-hidden className={className} size={11} />;
  return <Clock3 aria-hidden className={className} size={11} />;
}

export function Chip({ children, tone = 'neutral', title, className }: { children: ReactNode; tone?: 'neutral' | 'accent' | 'success' | 'warning' | 'danger' | 'info'; title?: string; className?: string }) {
  return <span className={cx('chip', `chip-${tone}`, className)} title={title}>{children}</span>;
}

export function CostChip({ microUsd, status, budget }: { microUsd: number | null; status: CostStatus; budget?: BudgetState }) {
  const tone = budget === 'exceeded' ? 'danger' : budget === 'critical' || budget === 'warning' ? 'warning' : status === 'unknown' ? 'neutral' : 'accent';
  return (
    <Chip tone={tone} className="numeric" title={`cost status: ${costLabel(status)}`}>
      {formatMicroUsd(microUsd, status)} <span className="chip-muted">{costLabel(status)}</span>
    </Chip>
  );
}

export function Meter({ value, tone = 'accent', label }: { value: number; tone?: 'accent' | 'success' | 'warning' | 'danger'; label: string }) {
  return (
    <span className={cx('meter', `meter-${tone}`)} role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={value}>
      <span style={{ width: `${Math.max(0, Math.min(100, value))}%` }} />
    </span>
  );
}

export function BudgetMeter({ spent, hardCap, state }: { spent: number | null; hardCap: number; state: BudgetState }) {
  const percent = budgetPercent(spent, hardCap);
  const tone = state === 'exceeded' ? 'danger' : state === 'critical' || state === 'warning' ? 'warning' : 'success';
  return <Meter value={percent} tone={tone} label={`budget ${percent}% of hard cap`} />;
}

export function EmptyState({ title, detail, action, onAction }: { title: string; detail: string; action?: string; onAction?: () => void }) {
  return (
    <div className="empty-state">
      <AlertTriangle aria-hidden size={16} />
      <strong>{title}</strong>
      <p>{detail}</p>
      {action && <button type="button" className="button secondary" onClick={onAction}>{action}</button>}
    </div>
  );
}

export function SkeletonRows({ rows = 5 }: { rows?: number }) {
  return (
    <div className="skeleton-rows" aria-label="Loading rows">
      {Array.from({ length: rows }, (_, index) => <span key={index} style={{ width: `${88 - index * 8}%` }} />)}
    </div>
  );
}

export function SectionHeader({ title, meta, action }: { title: string; meta?: ReactNode; action?: ReactNode }) {
  return (
    <div className="section-header">
      <div>
        <span className="eyebrow">{title}</span>
        {meta && <span className="section-meta">{meta}</span>}
      </div>
      {action}
    </div>
  );
}
