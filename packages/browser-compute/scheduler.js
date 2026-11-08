import { abortError, ComputeError } from './protocol.js';

function failed(result) {
  return Boolean(result?.error) || ['failed', 'failure', 'error', 'blocked', 'refused'].includes(result?.status);
}

// Results always occupy input order, regardless of worker completion order. A
// task without an explicit independent stock declaration is serialized. Stock
// evolution within a setup belongs to the engine's ordered operation manifest.
export async function runTaskGraph(tasks, run, { concurrency = 1, signal, onProgress } = {}) {
  if (!Array.isArray(tasks)) throw new ComputeError('Engine returned no task list', 'INVALID_TASK_GRAPH');
  const byId = new Map();
  const dependencies = new Map();
  tasks.forEach((task, index) => {
    if (typeof task?.id !== 'string' || !task.id || byId.has(task.id)) {
      throw new ComputeError('Task identifiers must be unique nonempty strings', 'INVALID_TASK_GRAPH');
    }
    byId.set(task.id, index);
  });
  tasks.forEach((task, index) => {
    const deps = new Set(task.dependsOn ?? []);
    if (task.independentStock !== true && index > 0) deps.add(tasks[index - 1].id);
    if ([...deps].some((id) => !byId.has(id) || id === task.id)) {
      throw new ComputeError(`Invalid dependencies for ${task.id}`, 'INVALID_TASK_GRAPH');
    }
    dependencies.set(task.id, deps);
  });
  const outcomes = new Array(tasks.length);
  const remaining = new Set(tasks.map((t) => t.id));
  const active = new Map();
  let completed = 0;
  const limit = Math.max(1, Math.floor(concurrency) || 1);
  while (remaining.size || active.size) {
    if (signal?.aborted) throw abortError();
    for (const id of [...remaining]) {
      if (active.size >= limit) break;
      const deps = [...dependencies.get(id)];
      if (deps.some((dep) => remaining.has(dep) || active.has(dep))) continue;
      const index = byId.get(id);
      const predecessors = deps.map((dep) => outcomes[byId.get(dep)]);
      remaining.delete(id);
      if (predecessors.some(failed)) {
        outcomes[index] = { id, setup: tasks[index].setup, stamp: tasks[index].stamp,
          status: 'blocked', error: 'A predecessor did not produce valid stock',
          operationOutcomes: [], log: [] };
        completed++;
        onProgress?.({ completed, total: tasks.length, taskId: id, status: 'blocked' });
        continue;
      }
      const promise = Promise.resolve().then(() => run(tasks[index], predecessors))
        .then((value) => ({ id, index, value }));
      // Attach rejection immediately so a concurrently failing task is observed
      // even while another completion wins Promise.race.
      promise.catch(() => {});
      active.set(id, promise);
    }
    if (!active.size) {
      if (remaining.size) throw new ComputeError('Task dependencies contain a cycle', 'INVALID_TASK_GRAPH');
      break;
    }
    const { id, index, value } = await Promise.race(active.values());
    active.delete(id);
    if (signal?.aborted) throw abortError();
    if (value?.id !== id) throw new ComputeError('Engine task identity mismatch', 'RESULT_MISMATCH');
    outcomes[index] = value;
    completed++;
    onProgress?.({ completed, total: tasks.length, taskId: id, status: value.status });
  }
  return outcomes;
}
