# Canceling a queued plan

One engine has one planner. A caller waiting for it used to check its
token only before and after acquiring the lock. A superseded caller
could retain its document, callbacks and thread until another plan
finished. The cancellation did not need any evidence from that plan.

[Engine::plan](../../crates/chipwise/src/plan.rs) now takes the planner
out of a slot for the duration of the call. The slot mutex guards only
the transfer. Request cleanup runs before the planner goes back, even
on callback unwind. Returning the planner wakes all waiters because any
one of them might have been canceled. A waiting call checks its own token
after every wake and before taking the slot. The token is an atomic flag
without notifications, so waits time out after 4 ms to poll again. This
adds periodic wakeups for contended engines. The operating system may
delay a wake. There is no FIFO guarantee or hard time bound. The caller
running the planner still has exclusive access. A callback must never
call or wait for a plan on the same engine.

## Measurement

Apple M4 Max, two Rayon threads, quick profile, four alternating pairs
against 1870ea4a3. A fresh engine primes the base job and then runs an
uninterrupted side index edit. On its first side draft a second thread
signals immediately before calling plan on the original job. After an
8 ms requested delay, cancel that second call alone and immediately
request a 45 degree top edit. Report elapsed ms from cancellation.
Columns give baseline / candidate medians. Release includes verification
and post evaluation. No render or machining was measured.

| Part | Canceled return | Replacement preview | Replacement release |
| --- | ---: | ---: | ---: |
| Small pocket | 380.8 / 3.0 | 402.1 / 399.0 | 615.0 / 611.7 |
| Tall block | 1088 / 4.6 | 1103 / 1098 | 1802 / 1794 |

The slowest candidate cancellation was 6.008 ms. The paired comparison
classified both returns as faster and both replacement metrics as neutral
at 5%. An active plan still ran for at least 375 ms on each candidate
request. A descheduled caller could also see cancellation before entry.
The unit test separately synchronizes two callers after both observe
the occupied slot. It requires the canceled one to return before the
owner releases the planner, and checks the survivor's planner identity.
The example requires the waiting request to emit no progress, the active
request to succeed, the replacement to agree with a fresh engine and
stale verification and post evidence to be refused.

## Repeat

Use the [index interruption example](../../crates/chipwise/examples/index_interrupt.rs)
from the candidate on both revisions. The measured temporary driver used the
same sequence, logged the owner's remaining time and labeled the stage
side. The checked-in queued mode labels it queued and checks the owner
was still active. Build each revision separately. Run one round per
process, alternating order by pair. Concatenate each side's CSV with
round set to the pair number. Repeat the comparison for preview_ms and
release_ms.

```sh
cargo build --locked --offline --profile quick -p chipwise --example index_interrupt
RAYON_NUM_THREADS=2 nice -n 15 target/quick/examples/index_interrupt 1 --queued
python3 scripts/bench_compare.py base.csv candidate.csv --key job,stage,delay_ms --metric canceled_ms --round round --repeats 4
cargo test --profile quick -p chipwise --lib queued_cancel
cargo test --profile quick -p chipwise --test plan_preview
```

## Recheck on the merged contour implementation

With the same change on 1beecdb23, the slot test, nine preview tests
and the queued example on both parts passed on M4 and NixOS. One NixOS
round returned the canceled calls in 0.070 and 0.041 ms. First replacement
paths took 699 and 1954 ms. Those observations demonstrate how much work
the active caller can have left, without establishing a latency bound.
On M4 the eight ordinary supersessions and both interactive edit tests
also passed, including the dense changed-history case through two setups.
