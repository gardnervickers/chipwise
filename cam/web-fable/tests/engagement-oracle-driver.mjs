// Hand-built geometry oracles exercise the public JSON protocol and native library together.
import { spawnSync } from 'node:child_process';
import { engagementCommand } from '../engagement-bridge.mjs';

export class EngagementModel {
  constructor(stock, moves, settings) {
    this.program = { stock, moves, settings };
  }

  sample(index, fraction) {
    const { command, args, cwd } = engagementCommand();
    const run = spawnSync(command, args, {
      cwd, encoding: 'utf8', input: JSON.stringify({ ...this.program, samples: [{ index, fraction }] }) + '\n',
    });
    if (run.error) throw run.error;
    if (run.status !== 0) throw new Error(run.stderr || `Engagement utility exited with ${run.status}`);
    const result = JSON.parse(run.stdout);
    if (result.error) throw new Error(result.error);
    return result.results[0];
  }
}
