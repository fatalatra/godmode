import type { WorkbenchController } from '../hooks/useWorkbench';
import { budgetPercent, formatDuration, formatLatency, formatMicroUsd } from '../utils';
import { BudgetMeter, Chip, CostChip, SectionHeader } from './ui';

export function UsageSurface({ controller }: { controller: WorkbenchController }) {
  const { state, dispatch } = controller;
  const budgetUsed = budgetPercent(state.snapshot.budget.spentMicroUsd, state.snapshot.budget.hardCapMicroUsd);

  return (
    <section className="usage-surface product-usage" aria-label="Usage and cost">
      <div className="surface-toolbar product-surface-heading">
        <div>
          <span className="eyebrow">usage</span>
          <h2>Spend and performance</h2>
          <p>Cost, latency and provider health across active work.</p>
        </div>
        <Chip tone={state.snapshot.budget.state === 'normal' ? 'success' : state.snapshot.budget.state === 'exceeded' ? 'danger' : 'warning'}>{state.snapshot.budget.state}</Chip>
      </div>

      <div className="usage-grid">
        <section className="usage-hero">
          <SectionHeader title="Current budget" meta={state.snapshot.budget.scope} />
          <div className="budget-number numeric">{formatMicroUsd(state.snapshot.budget.spentMicroUsd, state.snapshot.budget.costStatus)}</div>
          <div className="budget-subline">hard cap {formatMicroUsd(state.snapshot.budget.hardCapMicroUsd, 'reported')} · {budgetUsed}% used</div>
          <BudgetMeter spent={state.snapshot.budget.spentMicroUsd} hardCap={state.snapshot.budget.hardCapMicroUsd} state={state.snapshot.budget.state} />
          <p>{state.snapshot.budget.unknownCostPolicy}</p>
        </section>

        <section className="usage-panel">
          <SectionHeader title="Tasks" meta={`${state.snapshot.tasks.length} active`} />
          <div className="usage-table" role="table" aria-label="Per-task cost">
            <div className="usage-row usage-head" role="row"><span>task</span><span>elapsed</span><span>latency</span><span>cost</span><span>evidence</span></div>
            {state.snapshot.tasks.map((task) => (
              <button type="button" className="usage-row" role="row" key={task.id} onClick={() => dispatch({ type: 'task/select', taskId: task.id })}>
                <span><strong>{task.id}</strong><small>{task.title}</small></span>
                <span className="numeric">{formatDuration(task.elapsedSeconds)}</span>
                <span className="numeric">{formatLatency(task.ttftMs)}</span>
                <span><CostChip microUsd={task.costMicroUsd} status={task.costStatus} /></span>
                <span className="numeric">{task.evidenceCount}</span>
              </button>
            ))}
          </div>
        </section>

        <section className="usage-panel wide">
          <SectionHeader title="Providers" meta="health and cost" />
          <div className="provider-state-grid">
            {state.snapshot.models.map((model) => (
              <article className="provider-state-card" key={model.id}>
                <div className="provider-state-top">
                  <span className={`health-dot health-${model.healthStatus}`} />
                  <strong>{model.provider} · {model.shortModel}</strong>
                  <Chip tone={model.availability === 'available' ? 'success' : model.availability === 'missing-credentials' || model.availability === 'unavailable' ? 'danger' : 'warning'}>{model.availability}</Chip>
                </div>
                <dl>
                  <div><dt>cost</dt><dd>{model.costStatus}</dd></div>
                  <div><dt>TTFT</dt><dd className="numeric">{model.ttftMs === null ? '—' : `${model.ttftMs}ms`}</dd></div>
                  <div><dt>tokens/s</dt><dd className="numeric">{model.tokensPerSecond ?? '—'}</dd></div>
                  <div><dt>context</dt><dd className="numeric">{model.contextTokens.toLocaleString()}</dd></div>
                </dl>
                <p>{model.repairAction ?? model.quotaLabel ?? 'Ready for new turns.'}</p>
                <div className="capability-row">{model.capabilities.filter((capability) => capability !== 'mock-fixture').map((capability) => <Chip key={capability} tone="neutral">{capability}</Chip>)}</div>
              </article>
            ))}
          </div>
        </section>
      </div>
    </section>
  );
}
