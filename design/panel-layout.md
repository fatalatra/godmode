# godmode panel layout specification

Version: 0.2
Purpose: implementation-ready shell geometry and behavior for React + CSS layout work. P0 follows `docs/P0-SPEC-ADDENDUM.md`: one primary surface with tabs; no split main surface until P1.

## 1. Layout principles

- The shell is stable; panels do not appear and disappear in ways that move the user's mental model.
- The active task remains addressable even when the user inspects another surface.
- Review and attention surfaces can preempt space, but never steal keyboard focus while the user is typing.
- Panel resizing is direct manipulation with no animation lag.
- Dense layout is achieved through consistent row heights, tabs, and collapsible sections — not through tiny type.

## 2. Root grid

Default window at 1440×900:

```text
┌────────────────────────────────────────────────────────────────────────────┐
│ commandStrip                                                       40px h  │
├──────────────272px───────────┬─────────────────────── flexible ────────────┬────────344px───────┤
│ navigator                    │ mainSurface                                  │ inspector          │
│                              │                                              │                    │
│                              │                                              │                    │
├──────────────────────────────┴──────────────────────────────────────────────┴────────────────────┤
│ bottomConsole                                                     224px h, collapsible           │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
```

The command strip spans the full width. The bottom console spans the full width below all vertical panes. This ordering keeps terminal/check logs visually connected to the whole project rather than only the center pane.

## 3. Dimensions

| Region | Default | Minimum | Maximum | Collapsed |
|---|---:|---:|---:|---:|
| Command strip height | 40px | 36px compact | 48px comfortable | never hidden |
| Navigator width | 272px | 224px | 360px | 48px rail or hidden |
| Inspector width | 344px | 300px | 480px | hidden |
| Bottom console height | 224px | 144px | 480px or 60% window height, whichever is smaller | 28px tab bar or hidden |
| Resize handle visual | 1px | — | — | — |
| Resize handle hit target | 6px | 6px | — | — |

Spacing values come from `design/tokens.json`. Use token-backed dimensions rather than literals in components.

## 4. Regions and contents

### 4.1 Command strip

Full-width, fixed height.

Content zones:

```text
[project/worktree] [active task]        [provider/model · latency · cost] [running] [attention] [status] [commands]
```

Behavior:

- Left section truncates before center/right operational controls.
- Attention count uses semantic warning/danger only when nonzero.
- Clicking running count opens Orchestrate layout.
- Clicking attention count focuses next attention item.
- Provider chip opens model switcher on primary click and provider status on secondary affordance.
- Cancellation state appears here only if the focused task is cancelling; detailed controls remain in context.

### 4.2 Navigator

Sections in order:

1. Project switcher/header;
2. Attention inbox;
3. Tasks;
4. Project resources (files at project scope, settings, plugins/skills/MCP).

Behavior:

- Attention inbox is above tasks because it is action-driving.
- Task grouping follows `Needs attention`, `Running`, `Waiting`, `Review`, `Done/Cancelled`.
- The tree/list is virtualized after approximately 100 rows.
- Collapsed rail mode shows project icon/text initial, attention badge, running count, and pinned task markers.
- Navigator width and collapsed state are per-project user preferences.

### 4.3 Main surface

The main surface is a tabbed or mode-controlled content area. It owns the current primary object but does not duplicate persistent orchestration state.

Supported P0 primary main tabs:

- Thread;
- Editor;
- Diff/review;
- Orchestration graph/list;
- Usage/cost;
- Settings.

Browser preview is a disabled P1 placeholder, not a working P0 main tab. Files is not a main tab: it is a navigator tree, and selecting a file opens/focuses the Editor tab.

Rules:

- Exactly one primary surface is visible at a time in P0.
- Main-surface splitting is P1. In P0 the Editor has one tab group and no editor split requirement.
- Surface tabs are ordered by user recency but can be pinned.
- Content must preserve scroll and selection state when switching surfaces.
- Plugin panel manifests may target navigator metadata, inspector or bottom-console as schema-validated contributions in P0; executable custom panel rendering is a post-P0 controlled proof. Plugin main-tab contributions are P1.

### 4.4 Inspector

The inspector is contextual and section-based. It never becomes a second unrelated main window.

Default sections for a task:

1. Execution — workers/subagents, dependencies, cancellation;
2. Attention — approvals, escalations, conflicts;
3. Provider — model, latency, cost, budget;
4. Evidence — checks, artifacts, screenshots, logs;
5. Delivery — merge state, summary, final report.

Behavior:

- Sections are collapsible and remember state per surface type.
- Attention section auto-expands when a new item appears for the currently open task, but does not steal focus.
- Empty sections collapse by default except Execution, which always shows worker state.
- Inspector can be hidden for narrow windows without losing access; its contents move into a bottom or overlay panel.

### 4.5 Bottom console

Tabs:

1. Terminal;
2. Checks;
3. Logs/events;
4. Problems/diagnostics;
5. Provider metrics when in Operate layout.

Behavior:

- The selected tab is per-project and per-layout preference.
- Terminal sessions are scoped by project/task/worker and visually labelled.
- Checks can be filtered to active task or project.
- Bottom console can be hidden, but running process state remains visible in row badges/status strip.

## 5. Layout modes

### Implement

```text
navigator | thread/editor main | execution+provider inspector
bottom: terminal
```

Use when a task is running or the user is composing instructions. Thread or Editor occupies the single main tab; simultaneous thread/editor splitting is P1.

### Review

```text
navigator | diff main | attention+evidence+delivery inspector
bottom: checks
```

Use when review gates, merge state, or diff inspection are primary. P0 keeps Thread as a separate surface tab rather than a narrow simultaneous column.

### Orchestrate

```text
navigator | task graph/list main | execution inspector
bottom: aggregate logs/events
```

Use for parallel supervision. The center must prioritize scanning over visual spectacle. A compact dependency graph is secondary to rows when tasks are numerous.

### Operate

```text
navigator | terminal/log main | provider inspector
bottom: metrics/logs
```

Use for provider/runtime debugging. Metrics should be real and update at controlled frequency. Browser remains a disabled P1 placeholder rather than a working Operate main tab in P0.

## 6. Responsive behavior

Desktop window widths:

| Width | Behavior |
|---:|---|
| `< 760px` | Below supported minimum: keep command strip, cancellation/attention access and one visible region; hide nonessential panes rather than compressing them into unusable strips |
| `760–899px` | Compact shell: navigator collapsed to rail; inspector hidden by default and opened as overlay/bottom sheet; bottom console becomes a 28px strip unless opened as overlay |
| `900–1199px` | Navigator default or user width; inspector hidden unless explicitly opened; bottom console visible |
| `1200–1599px` | Standard three-region shell |
| `>= 1600px` | Wide shell; extra width goes to the single main surface. Main splitting remains P1 |

Main surface minimum visible width is 420px. If navigator + inspector + main minimum cannot fit, collapse navigator to the 48px rail first, then hide inspector, then collapse bottom console. Resize operations must not make the visible main surface narrower than 420px; they collapse competing regions instead.

P0 minimum useful window is 760×480 CSS px. Below that, the app remains usable for stopping work and reading attention state but may hide nonessential panes. godmode is desktop-first. Do not redesign around mobile breakpoints in P0; compact widths exist for small laptop windows and side-by-side window management.

## 7. Splitting and resizing

“Splitting” here means resizing persistent shell regions. Splitting the main surface into simultaneous content panes is not in P0.

- Dragging a resize handle updates layout immediately with no transition.
- Double-clicking a handle resets that region to default size.
- `Alt` while dragging can collapse to minimum or snap to preset sizes if implemented.
- Do not animate width continuously during drag; paint directly.
- Persist sizes locally per project and per layout mode.
- Content inside panes must use container queries or width-aware layout rather than global window width only.

## 8. Layering and overlays

Z-order from `tokens.json`:

1. base panes;
2. sticky pane headers;
3. dropdowns/menus;
4. overlays/popovers;
5. command palette;
6. approval sheets;
7. toasts;
8. dev tools.

Rules:

- Approval sheets appear above command palette only when immediate destructive approval is required.
- Ordinary review gates remain inline/inspector cards and do not overlay the whole app.
- Menus/popovers close on `Esc` before any panel state changes.
- Toasts never cover approval, cancellation, or composer controls.

## 9. Visual composition rules

- Pane borders use `color.border.subtle`; active pane can use a slightly stronger top/side indicator rather than heavy outlines.
- Pane headers are 32px high in default density.
- Main content uses 12px padding in dense operational surfaces and 16px in reading/review surfaces.
- Tables and lists should align to a 32px row rhythm.
- Numeric columns align right and use tabular figures.
- Section titles are 11–12px uppercase or small caps sparingly; avoid shouting everywhere.
- Use subtle background separation (`color.bg.base`, `color.bg.raised`, `color.bg.inset`) instead of stacking card borders.

## 10. Focus behavior

- Each pane has a visible focus-within indicator when keyboard focus is inside it.
- `F6` cycles regions in the order defined in `docs/UX-BLUEPRINT.md`.
- Collapsing a pane that contains focus moves focus to the next logical region, not to the document root.
- Opening the command palette remembers the invoking focus location and returns there on close.
- Streaming output never steals focus.

## 11. Persistence model

Persist per user:

- theme and density;
- keybinding remaps;
- pinned models;
- preferred layout mode ordering.

Persist per project:

- navigator/inspector/bottom console sizes;
- selected bottom tab;
- collapsed inspector sections;
- task filters;
- surface tab arrangement.

Do not persist transient provider status, live stream position, or process liveness as if it were durable truth. Restore from core state on launch.

## 12. Implementation notes

- Implement shell with CSS grid for root regions and flexbox inside panes.
- Use semantic CSS variables generated from `design/tokens.json`.
- Keep layout state in a dedicated UI store; core orchestration/provider state should not depend on panel visibility.
- Hidden panes may suspend expensive rendering, but terminal/process state must continue in the core layer.
- Virtualize long task, log, artifact, and file lists.
- Measure render cost of streaming text; throttle nonessential visual metrics to 2–4Hz.
