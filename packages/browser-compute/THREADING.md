# Optional intra-operation threading

`runThreadedJob(input, options)` is an explicit opt-in API. Ordinary
`createComputeClient` remains the single-WASM-worker/independent-setup default.
The optional camlib patch parallelizes ordered roughing preflight work; it does
not run dependent stock mutations concurrently or make every strategy threaded.
This first opt-in job API retires its group after generation and explicitly
refuses retained-simulation options. Use a live `createComputeClient` session for
stock replay. Combining both optional lifetimes is not enabled by this proof.

MAIN first acquires one atomic admission lease for one dedicated caller plus
every Rayon child. This lease shares the same FIFO budget as ordinary setup
workers. The budget bounds admitted usable application contexts in this JS realm;
it is not a claim about OS threads, browser compiler threads, RSS or instantaneous
physical termination.

The loader fetches and hashes every emitted bundle file, including nested Rayon
helpers, against the immutable build manifest and aggregate bundle SHA256. It
imports only Blob code made from those captured bytes and compiles the exact
verified WASM bytes. The generated static helper import is rewritten to the
verified helper Blob. Unrecognized import graphs fail closed. The caller checks
compiled engine identity after initialization. Cache entries are not activated.

Each new caller initializes its own fresh WebAssembly.Memory. MAIN never accepts
or passes a previous caller's memory, SharedArrayBuffer, instantiated exports or
mutable runtime. Its helper shares only this new memory with the children MAIN
creates and owns through a dedicated MessagePort broker.

## Correctness and retirement semantics

Assume trusted application code and the browser's worker API. The broker owns
every actual caller/child handle, including handles returned late by asynchronous
factories. Authoring input is captured before waiting for admission. Exact engine
task/result stamps are checked; ProjectStore remains the final generation gate.

Retirement seals the epoch and child creation before awaiting anything. Late RPC,
spawn and result messages cannot regain authority. MAIN requests termination of
every acquired handle, settles all pending factories and disposes its control
ports and loaded graph. Only the reviewed context-retirement predicate allows
MAIN to release admission or start a fresh baseline pipeline. Unknown handles,
termination exceptions, pending factories or a failed retirement deadline retain
admission and prevent fallback.

`Worker.terminate()` returns void and provides no browser exit/join event.
`actualExitConfirmed:false` is therefore explicit in the receipt. Zero retained
broker handles is bookkeeping, not a fabricated measurement of live OS threads.
The model follows the [HTML worker termination contract](https://html.spec.whatwg.org/multipage/workers.html#terminate-a-worker).
Discarded shared memory is never passed to a replacement, so delayed host cleanup
does not let an old context authorize new work.

The caller-local facade can report child-helper shutdown diagnostics. It cannot
retire itself, release the real MAIN lease or run fallback. Hard cancellation
uses MAIN's independently owned caller and child handles; a JavaScript message
to a blocked synchronous WASM caller cannot interrupt it.

## Availability and evidence

Unavailable optional capabilities, startup failure or a WASM trap may use a fresh
ordinary one-worker pipeline after successful MAIN retirement. It re-prepares
the original authoring input under the baseline engine's identity; threaded
descriptors, instances and memory are never relabelled or reused. User cancellation
rejects the request and does not silently start fallback.

Native preflight counters remain separate from the unchanged signed result.
Actual activation requires a browser proof with shared memory, multiple real
Rayon worker indices and overlapping active native jobs, exact NC comparison
against the same-source plain peer, bounded admission, hard cancellation,
complete owned-context retirement and a fresh baseline replacement. A build,
worker count or SharedArrayBuffer alone does not establish that work ran in
parallel. Timing from such a functional proof is not a benchmark speedup claim.
