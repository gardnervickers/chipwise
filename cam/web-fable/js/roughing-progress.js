const passes = { planning: 'Planning', checking: 'Checking' };
export const waitingForForce = 'Scheduling feeds and replaying the candidate paths…';

/** Progress is optional. The comparison POST remains the authority on completion or failure. */
export function watchForceProgress(run, read, paint) {
  if (run.goal !== 'force' || run.phase !== 'loading' || run.abort.signal.aborted) return;
  const requests = new AbortController();
  let timer;
  const stop = () => {
    clearTimeout(timer);
    requests.abort();
    run.abort.signal.removeEventListener('abort',stop);
  };
  const loading = () => !requests.signal.aborted && run.phase === 'loading';
  const update = (title, candidate = '') => {
    if (run.progress?.title === title && run.progress.candidate === candidate) return;
    run.progress = { title, candidate };
    paint(run.progress);
  };
  async function poll() {
    if (!loading()) return stop();
    try {
      const p = await read(requests.signal);
      if (!loading()) return stop();
      if (p === null && run.progress) {
        update('Waiting for the comparison result…');
        return stop();
      }
      if (p && Object.hasOwn(passes,p.stage) && typeof p.candidate === 'string' && p.candidate.trim() &&
          Number.isInteger(p.index) && Number.isInteger(p.total) && p.index >= 1 && p.index <= p.total) {
        update(`${passes[p.stage]} path ${p.index} of ${p.total}`, p.candidate);
      }
    } catch (error) {
      if (!loading()) return stop();
      if (error.status >= 400 && error.status < 500) return stop();
    }
    timer = setTimeout(poll,850);
  }
  run.abort.signal.addEventListener('abort',stop,{once:true});
  timer = setTimeout(poll,700);
  return stop;
}
