# Replacing a plan during stock validation

One engine serializes planning. An obsolete request can keep its replacement
waiting while it checks a recorded operation against the new incoming stock.
Check cancellation after progress, between recorded questions, clearance
verdicts and trial successors, and before processing the operation result.

An interrupted check establishes neither agreement nor a mismatch. Restore
the original trace in place without crediting a hit, charging a verification
miss or classifying it as too costly. A later request must check it anew.
A completed commit can still be retrieved by its normal key. An operation's
pending path belongs to the request's JobStock and disappears on return.
The token is monotone and request specific. A concurrent cancellation may
race a completed check. It cannot make a partial check pass.

## Reproduce

Run from the workspace root on this revision and on 5a8b962ba with only
[the example](../../crates/chipwise/examples/cancel_latency.rs) copied over.

```sh
RAYON_NUM_THREADS=2 nice -n 15 cargo run -q --locked --profile quick -p chipwise --example cancel_latency -- 2
```

Each trial primes a new default engine with the base job. Supersede a 90°
top facing edit at roughing progress or a 90° bottom facing edit at bottom
progress. Cancel synchronously at progress (0) or from a second thread
after a 25 ms sleep. Immediately submit a sibling 45° top edit with the
same revision. Progress precedes stock settlement, so the delay does not
identify the exact instruction interrupted. A missed cancellation fails the run.

Elapsed milliseconds from cancellation to old plan return, first replacement
top path callback, and replacement post decision including verification.
Ranges cover two runs per condition on a shared NixOS Ryzen 9 5950X.
Each pair shows base → candidate. Separate processes and variable contention
limit comparisons, especially the bottom control.

| Job, stage, delay (ms) | Old return | First path | Post decision |
| --- | --- | --- | --- |
| Small pocket, rough, 0 | 130–135 → <1 | 172–186 → 39–40 | 647–666 → 467–479 |
| Small pocket, rough, 25 | 76–83 → 21–23 | 120–128 → 60–83 | 551–561 → 474–518 |
| Tall block, rough, 0 | 831–1009 → <1 | 866–1045 → 24–25 | 2481–2630 → 1241–1338 |
| Tall block, rough, 25 | 655–756 → 12–15 | 679–783 → 35–40 | 1878–2052 → 1292–1337 |
| Small pocket, bottom, 25 | 48–94 → 45–47 | 97–153 → 84–86 | 635–702 → 512–525 |
| Tall block, bottom, 25 | 6–8 → 5 | 30–49 → 33 | 1303–1700 → 1253–1319 |

All replacements matched an independent fresh engine on setups, paths,
physical indexes, removed volume within the slicer client's tolerance,
finding IDs, release decisions and posted files. Sibling plan use and
prior verification were refused. These are software checks. The first
path measures provisional feedback before rendering. A surviving plan still
owes its full stock checks. Individual provider calls, stock settlement
and waiting on an already held mutex remain uninterruptible. There is no
latency bound or change to the provider interface.
