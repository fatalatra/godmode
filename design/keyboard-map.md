# godmode keyboard map

Version: 0.2
Scope: default desktop keybindings for the P0 implementation. Context and conflict rules are normative.

## Notation and platform mapping

- `Mod` means `Cmd` on macOS and `Ctrl` on Windows/Linux.
- `Alt` means `Option` on macOS.
- Key sequences written as `g` then `t` are pressed in order within 1 second.
- Keys shown as single letters are active only in navigation/review contexts, never while typing in an input, editor, terminal, or composer.
- Every binding must be visible in the command palette and remappable in user settings.

## Priority and conflict rules

1. Text input, Monaco editor, and terminal keep their native editing behavior first.
2. `Esc` closes the innermost transient layer first: menu/popover, palette, approval sheet, panel focus mode, then selection.
3. Terminal `Ctrl+C` always sends interrupt when terminal focus is active. It is never hijacked for copy.
4. Global bindings win only outside text-entry contexts unless explicitly marked global.
5. Dangerous actions require either a visible confirmation sheet or a two-step command-palette confirmation. Keyboard speed must not make destructive action accidental.
6. If the user remaps a key into a conflict, show both commands and require explicit resolution.
7. A binding is active only when its command's `when` expression evaluates true in the focused context. If multiple commands remain active, the more specific context wins; exact ties are command-palette errors, not silent guesses. Repeated default keys are allowed only across mutually exclusive focus contexts or when one row is an explicit reference alias.

## `when` expression grammar

`when` is a deterministic context expression, not JavaScript. Supported grammar:

```text
expr       = orExpr
orExpr     = andExpr ("||" andExpr)*
andExpr    = unary ("&&" unary)*
unary      = "!" unary | "(" expr ")" | comparison | truthy
comparison = identifier operator literal
truthy     = identifier
operator   = "==" | "!=" | "in" | "not-in" | "matches"
literal    = string | number | boolean | array
```

Examples:

```text
workspace.open == true
focus.region == "approval-card" && approval.requiresDecision == true
task.status in ["queued", "running", "blocked"]
editor.dirty == true && editor.readonly != true
```

Identifiers come from a versioned command-context schema. Unknown identifiers evaluate false. There are no function calls, arbitrary property traversal or side effects.

## Global application shell

| Binding | Action | Notes |
|---|---|---|
| `Mod+K` | Open command palette | Primary command entry |
| `Mod+Shift+P` | Open command palette | Compatibility alias |
| `Mod+P` | Quick open file | Scoped to active task worktree, then project |
| `Mod+Shift+F` | Global search | Searches thread, files, logs, artifacts |
| `Mod+,` | Open settings | Opens user settings; project settings available as tab |
| `Mod+N` | New task | Opens task creation sheet in current project |
| `Mod+Shift+N` | Add/open project | Does not destroy current project state |
| `Mod+W` | Close current editor/browser/terminal tab | Confirms only for unsaved user edits or live process |
| `F6` | Focus next major region | Strip → navigator → main → inspector → bottom |
| `Shift+F6` | Focus previous major region | Reverse order |
| `Mod+B` | Toggle left navigator | Remembers width |
| `Mod+J` | Toggle bottom console | Remembers height and selected tab |
| `Mod+Alt+B` | Toggle right inspector | Remembers width |
| `Mod+0` | Reset current workspace layout | Restores default panel sizes without losing content |
| `Mod+1` | Implement layout | Thread/editor-forward |
| `Mod+2` | Review layout | Diff/checks-forward |
| `Mod+3` | Orchestrate layout | Task graph/workers-forward |
| `Mod+4` | Operate layout | Terminal/provider metrics-forward |
| `Mod+.` | Cancel current turn/worker/task | Uses current focus scope; see cancellation |
| `Mod+Shift+.` | Cancel all running work in project | Requires confirmation sheet |
| `Ctrl+Backtick` | Focus/toggle terminal | Backtick; terminal receives focus when open |
| `Mod+Shift+U` | Open usage/cost | Project usage surface |
| `Mod+Alt+T` | Open theme picker | No restart or stream loss |
| `Mod+Alt+]` | Next active task | Cycles running/waiting/review tasks in most-recent activity order |
| `Mod+Alt+[` | Previous active task | Reverse order |

## Surface navigation sequences

These sequences work when focus is in the shell but not inside text input. They are intended as fast spatial navigation.

| Sequence | Surface |
|---|---|
| `g` `p` | Projects |
| `g` `t` | Task list |
| `g` `h` | Active thread |
| `g` `f` | Files |
| `g` `e` | Editor |
| `g` `d` | Diffs/review |
| `g` `x` | Terminal |
| `g` `c` | Checks |
| `g` `a` | Artifacts/evidence inspector |
| `g` `u` | Usage/cost |
| `g` `o` | Orchestration view |
| `g` `s` | Settings |

### List and tree navigation

| Binding | Action |
|---|---|
| `Up` / `Down` | Move selection |
| `Left` / `Right` | Collapse/expand tree node or move nested level |
| `Home` / `End` | First/last row |
| `PageUp` / `PageDown` | Move one viewport |
| `Enter` | Open selected item |
| `Space` | Expand/collapse selected worker, turn, check, or artifact row |
| `Mod+Enter` | Perform primary action on selected item | Lowest-precedence use; see precedence rules below |
| `Shift+Up/Down` | Extend selection |
| `Mod+A` | Select all rows in focused list when selection is meaningful |
| `/` | Focus filter field for current list |

## Task and orchestration control

| Binding | Action | Notes |
|---|---|---|
| `t` `n` | New task | When task list/orchestration focused |
| `t` `d` | Duplicate task as draft | Copies prompt/context, not results |
| `t` `r` | Rename selected task | Inline rename |
| `t` `p` | Pin/unpin task | Pinned tasks remain at top of running group |
| `t` `c` | Cancel selected task | Enters `cancelling`; no modal for ordinary cancellation |
| `t` `f` | Force stop selected task | Only visible after cancellation timeout; confirms |
| `t` `o` | Open selected task | Same as `Enter` |
| `t` `w` | Focus worker tree | In task detail |
| `t` `e` | Focus evidence section | In inspector |
| `t` `m` | Open merge/delivery section | Only when review/approved |
| `d` `n` | Add dependency to selected task | Opens dependency picker |
| `d` `r` | Remove focused dependency | Requires confirmation if already satisfied |
| `d` `o` | Open blocking task | From blocked chip/dependency list |

### Attention, approval, and escalation

| Binding | Action | Notes |
|---|---|---|
| `a` `n` | Next attention item | Cycles approvals, escalations, conflicts, crashes |
| `a` `p` | Previous attention item | Reverse |
| `Mod+Enter` | Approve focused gate | Only when approval card/gate has focus |
| `Mod+Alt+Shift+R` | Request changes on focused review | Opens required note field |
| `Mod+Shift+D` | Deny focused approval | Requires confirmation for destructive operations |
| `e` `r` | Reply to focused escalation | Focuses reply field |
| `e` `a` | Assign/reassign escalated worker | Opens worker/runtime picker |
| `e` `s` | Open escalation evidence | Logs, files, artifacts related to blocker |

Approval buttons must still show the exact action being approved. A shortcut never approves an unseen or off-screen operation.

`Mod+Enter` precedence is explicit:

1. focused approval card/gate;
2. focused composer;
3. focused review surface approval action;
4. selected row primary action.

If none of those contexts has focus, `Mod+Enter` does nothing rather than guessing.

## Thread, streaming, and composer

| Binding | Action | Notes |
|---|---|---|
| `Enter` | Send composer message | Default for single-line composer |
| `Shift+Enter` | Insert newline | Always available |
| `Mod+Enter` | Send composer message | Expanded composer mode; yields to a focused approval card |
| `Mod+.` | Cancel active stream/turn | Immediate transition to `cancelling` |
| `Mod+Up` | Edit/resend last user instruction | Creates new turn; does not rewrite history |
| `Mod+Shift+C` | Copy latest agent response | In thread focus, outside terminal |
| `Mod+Shift+E` | Expand/collapse all tool events in current turn | Repeated press toggles |
| `c` `f` | Add focused file to composer context | From files/editor context |
| `c` `d` | Add diff summary to composer context | Shows estimated token impact where available |
| `c` `l` | Add selected terminal/log excerpt | Preserves provenance |

## Provider and model control

| Binding | Action | Notes |
|---|---|---|
| `Mod+Shift+M` | Open provider/model quick switcher | Keyboard-first ranked list |
| `Mod+Alt+1` … `Mod+Alt+5` | Select pinned model slot 1–5 | Applies to next turn by default |
| `m` `p` | Pin/unpin focused model | In model switcher/settings |
| `m` `i` | Inspect provider session | Health, latency, auth, rate-limit state |
| `m` `c` | Compare models | P1/reserved; disabled in P0 because model comparison is outside the vertical slice |
| `m` `b` | Edit budget caps | Scoped budget picker |
| `m` `h` | Prepare handoff to selected model | Shows handoff package before applying |
| `m` `s` | Set selection scope | Turn / worker / task / project / user |

Model switching never silently restarts a stream. If a stream is active, the picker asks whether the change applies to the next turn, starts a replacement turn, or prepares a handoff.

## Files, editor, and search

| Binding | Action | Notes |
|---|---|---|
| `Mod+P` | Quick open file | Global shell binding repeated here for clarity |
| `Mod+F` | Find in editor/file | Monaco owns behavior when editor focused |
| `Mod+Shift+F` | Search across project/worktree | Outside editor-local find |
| `Mod+S` | Save active editor buffer | Does not stage or commit |
| `Mod+Alt+S` | Save all dirty buffers | Shows count before executing if generated files included |
| `F2` | Rename focused file/symbol where supported | File tree first; editor language support later |
| `Delete` / `Mod+Backspace` | Delete selected file | Always confirms; exact path shown |
| `Alt+Enter` | Open file to side/split | P1/reserved; no split main/editor surface in P0 |
| `Mod+Shift+O` | Symbol outline in editor | Later when language index exists |
| `F12` | Go to definition | Delegated to Monaco/language integration |

## Diff and review

| Binding | Action | Notes |
|---|---|---|
| `j` / `k` | Next/previous diff hunk | In diff surface |
| `n` / `p` | Next/previous changed file | In diff file list |
| `x` | Toggle hunk expansion/context | Does not alter file contents |
| `c` | Add line comment/annotation | Opens inline input |
| `v` | View file at this hunk in editor | Preserves review position |
| `r` `f` | Rerun failed checks | In review surface |
| `r` `a` | Rerun all checks | Explicit action |
| `r` `o` | Open full check output | Focuses relevant failure |
| `r` `c` | Open conflict resolver | Only in merge conflict state |
| `Mod+Enter` | Approve review | Diff/review surface focused; enabled only when required evidence policy passes or user explicitly overrides |

Single-letter review keys are inactive while a comment input or approval note field has focus.

## Cancellation target resolution

`Mod+.` never guesses across ambiguous scopes. Resolution order:

1. terminal foreground process when a terminal session has focus;
2. active stream/turn when composer or thread has focus;
3. selected worker/task when a task/worker row has focus;
4. focused check/process/browser operation when its surface has focus;
5. otherwise, if the active task has exactly one cancellable operation, target that operation;
6. if multiple operations are cancellable, open a small cancellation picker listing exact targets.

The command palette exposes separate commands (`turn.cancel`, `worker.cancel`, `task.cancel`, `process.cancel`) so users can always choose explicitly. `Mod+Shift+.` remains project-wide cancellation and requires confirmation.

## Terminal

| Binding | Action | Notes |
|---|---|---|
| `Ctrl+Backtick` | Focus/toggle terminal | Global shell binding |
| `Mod+Alt+N` | New terminal session for active task | Inherits task worktree |
| `Mod+Alt+W` | Close focused terminal session | Confirms if process running |
| `Mod+Alt+R` | Restart last command | Shows command in header first |
| `Ctrl+C` | Interrupt foreground process | Native terminal behavior |
| `Ctrl+D` | EOF/logout shell | Native terminal behavior |
| `Ctrl+Shift+K` | Clear terminal scrollback | Only when terminal focused; avoids conflict with the global command palette |
| `Mod+Shift+V` | Paste multiline with warning | Warns before executing newline-terminated commands |
| `Mod+Shift+X` | Pin selected output as evidence | Captures provenance |

The global `Mod+K` command palette remains available even when terminal focus is active. Clear-scrollback therefore uses a terminal-specific binding instead of overloading the palette shortcut.

## Browser preview (P1)

Browser is not a working P0 surface; these bindings are reserved for the P1 verification surface and must not conflict with editor/shell bindings.

| Binding | Action | Notes |
|---|---|---|
| `g` `b` | Focus browser surface | Sequence |
| `Mod+L` | Focus URL field | When browser focused |
| `Mod+R` | Reload preview | Does not reset app state unless page itself does |
| `Mod+Shift+R` | Hard reload | Bypass cache where supported |
| `Mod+Shift+S` | Capture screenshot evidence | P1 browser surface only; does not conflict with Save All |
| `Alt+Left` / `Alt+Right` | History back/forward | Browser surface only |
| `b` `c` | Toggle console drawer | Browser surface only |
| `b` `n` | Toggle network drawer | Browser surface only |
| `b` `v` | Cycle viewport preset | Desktop/tablet/mobile/custom |

## Accessibility and focus recovery

| Binding | Action |
|---|---|
| `Tab` / `Shift+Tab` | Move within focused region |
| `F6` / `Shift+F6` | Move between major regions |
| `Esc` | Close transient layer or leave current focused mode |
| `Mod+Alt+F` | Reveal current focus location and region |
| `Mod+Alt+/` | Open shortcut reference filtered to current context |
| `Mod+Alt+M` | Toggle reduced motion preference for UI preview/testing |

## Required customization metadata

Every command must expose this metadata to the keybinding editor:

```text
id: task.cancel
title: Cancel selected task
defaultBinding: t then c
scope: taskList
when: task.status in ["queued", "running", "blocked", "provisioning"]
danger: normal
```

Required fields are `id`, `title`, `defaultBinding`, `scope`, `when`, `danger` and `cancellationTarget` where applicable. Commands without a valid `when` expression are hidden/disabled in the palette with an explanation.

The command palette is the source of truth for command IDs. Menus, buttons, and keybindings all invoke the same command handlers.
