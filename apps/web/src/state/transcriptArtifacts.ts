import type { TaskItem, ThreadState, TranscriptBlock, WorkspaceSnapshot } from '../types';

interface ArtifactCandidate {
  block: TranscriptBlock;
  turnId?: string;
  fallbackOrder: number;
}

function artifactBlock(partial: Omit<TranscriptBlock, 'kind'>, kind: TranscriptBlock['kind'] = 'evidence'): TranscriptBlock {
  return { ...partial, kind, provenance: partial.provenance ?? '' };
}

function timestamp(value: string | undefined): number | null {
  if (!value || !value.includes('T')) return null;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : null;
}

function turnIdForBlock(block: TranscriptBlock): string | null {
  const match = /^(turn-.+?)-(input|output)$/.exec(block.id) ?? /^(.+?)-(input|output)$/.exec(block.id);
  return match?.[1] ?? null;
}

function statusForEvidence(status: string): TranscriptBlock['status'] {
  if (status === 'passed') return 'passed';
  if (status === 'failed') return 'failed';
  if (status === 'running') return 'running';
  return 'partial';
}

function statusForCheck(status: string): TranscriptBlock['status'] {
  if (status === 'passed') return 'passed';
  if (status === 'failed') return 'failed';
  if (status === 'running' || status === 'queued') return 'running';
  return 'cancelled';
}

function insertionIndex(result: TranscriptBlock[], candidate: ArtifactCandidate): number {
  if (candidate.turnId) {
    for (let index = result.length - 1; index >= 0; index -= 1) {
      if (turnIdForBlock(result[index]) === candidate.turnId) return index + 1;
    }
  }

  const candidateTime = timestamp(candidate.block.createdAt);
  if (candidateTime !== null) {
    let insertAt = 0;
    for (let index = 0; index < result.length; index += 1) {
      const blockTime = timestamp(result[index].createdAt);
      if (blockTime !== null && blockTime <= candidateTime) insertAt = index + 1;
    }
    return insertAt;
  }

  return result.length;
}

/** Project already-assembled workspace artifacts into the chronological document.
 * Rows with real timestamps are interleaved by time; rows with turn identity are kept in
 * that turn's segment. Rows with neither remain in a stable end-of-document fallback and
 * their metadata says that ordering was not recorded rather than inventing chronology.
 */
export function projectTranscriptDocument(snapshot: WorkspaceSnapshot, task: TaskItem, thread: ThreadState): TranscriptBlock[] {
  const candidates: ArtifactCandidate[] = [];
  const taskEvidence = snapshot.evidence.filter((item) => item.taskId === task.id);
  const taskRecovery = snapshot.recovery.filter((item) => item.taskId === task.id);
  const taskDiffs = snapshot.diffs.filter((file) => !file.taskId || file.taskId === task.id);
  const existingEvidenceRefs = new Set(thread.blocks.map((block) => block.evidenceRef).filter(Boolean));
  const existingText = thread.blocks.map((block) => `${block.title}\n${block.body}`).join('\n');
  let fallbackOrder = 0;

  for (const item of taskEvidence) {
    if (existingEvidenceRefs.has(item.id)) continue;
    candidates.push({
      turnId: item.turnId,
      fallbackOrder: fallbackOrder += 1,
      block: artifactBlock({
        id: `artifact-${item.id}`,
        title: item.title,
        body: item.summary,
        meta: `${item.type} evidence · ${item.sizeLabel}`,
        createdAt: item.createdAt,
        status: statusForEvidence(item.status),
        evidenceRef: item.id,
      }),
    });
  }

  for (const check of snapshot.checks.filter((item) => !item.taskId || item.taskId === task.id)) {
    // Checks already represented by durable transcript/evidence rows are not repeated.
    if (existingText.includes(check.command) || existingEvidenceRefs.has(check.id)) continue;
    candidates.push({
      fallbackOrder: fallbackOrder += 1,
      block: artifactBlock({
        id: `artifact-${check.id}`,
        title: check.name,
        body: check.summary,
        meta: `check · ${check.status}${check.durationMs === null ? '' : ` · ${check.durationMs}ms`}`,
        createdAt: check.createdAt ?? '',
        status: statusForCheck(check.status),
      }, 'tool'),
    });
  }

  if (taskDiffs.length > 0) {
    const additions = taskDiffs.reduce((sum, file) => sum + file.additions, 0);
    const deletions = taskDiffs.reduce((sum, file) => sum + file.deletions, 0);
    const timestamps = taskDiffs.map((file) => file.createdAt).filter((value): value is string => Boolean(value));
    candidates.push({
      fallbackOrder: fallbackOrder += 1,
      block: artifactBlock({
        id: `${task.id}-edited-files`,
        title: `Edited ${taskDiffs.length} file${taskDiffs.length === 1 ? '' : 's'}`,
        body: '',
        meta: timestamps.length === taskDiffs.length ? `diff · +${additions} −${deletions}` : `diff snapshot · +${additions} −${deletions} · ordering not recorded`,
        artifactFiles: taskDiffs.map((file) => ({ path: file.path, additions: file.additions, deletions: file.deletions })),
        createdAt: timestamps.length === taskDiffs.length ? timestamps.sort()[timestamps.length - 1] : '',
      }),
    });
  }

  if (task.elapsedSeconds > 0) {
    const minutes = Math.max(1, Math.round(task.elapsedSeconds / 60));
    candidates.push({
      fallbackOrder: fallbackOrder += 1,
      block: artifactBlock({
        id: `${task.id}-worked-time`,
        title: `Worked for ${minutes}m`,
        body: '',
        meta: '',
        createdAt: '',
      }, 'boundary'),
    });
  }

  if ((thread.cancellationReason || thread.turnStatus === 'cancelled') && !thread.blocks.some((block) => block.kind === 'boundary' && block.title.includes('cancelled'))) {
    candidates.push({
      fallbackOrder: fallbackOrder += 1,
      block: artifactBlock({
        id: `${task.id}-cancellation-boundary`,
        title: 'stream cancelled',
        body: `Cancellation reason: ${thread.cancellationReason ?? 'cancelled'}. Partial output is preserved exactly as recorded.`,
        meta: 'cancellation boundary · ordering not recorded',
        createdAt: '',
        status: 'cancelled',
      }, 'boundary'),
    });
  }

  for (const item of taskRecovery) {
    const alreadyRepresented = item.kind === 'interrupted-stream' && thread.blocks.some((block) => block.kind === 'boundary' && /interrupted|recovery/i.test(`${block.title}\n${block.body}`));
    if (alreadyRepresented) continue;
    candidates.push({
      fallbackOrder: fallbackOrder += 1,
      block: artifactBlock({
        id: `artifact-${item.id}`,
        title: item.title,
        body: `${item.detail}\n${item.action}`,
        meta: item.createdAt ? 'recovery boundary' : 'recovery boundary · ordering not recorded',
        createdAt: item.createdAt ?? '',
      }, 'boundary'),
    });
  }

  if (candidates.length === 0) return thread.blocks;
  const existingIds = new Set(thread.blocks.map((block) => block.id));
  const unique = candidates.filter((candidate, index) => !existingIds.has(candidate.block.id) && candidates.findIndex((other) => other.block.id === candidate.block.id) === index);
  const ordered = [...unique].sort((a, b) => {
    const at = timestamp(a.block.createdAt);
    const bt = timestamp(b.block.createdAt);
    if (at !== null && bt !== null && at !== bt) return at - bt;
    if (at !== null && bt === null) return -1;
    if (at === null && bt !== null) return 1;
    return a.fallbackOrder - b.fallbackOrder;
  });

  const result = [...thread.blocks];
  for (const candidate of ordered) {
    result.splice(insertionIndex(result, candidate), 0, candidate.block);
  }
  return result;
}
