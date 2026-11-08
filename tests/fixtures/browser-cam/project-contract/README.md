# Bounded JS/Rust project contract regressions

Run `nix develop -c node scripts/check-project-contract.mjs`. After reviewing a
changed source candidate, run with `--write-fixtures` to freeze its explicit
input documents and source hashes again. This flag does not replace expected
outputs with observed behavior: acceptance requirements stay in the harness.

Ten cases cover the canonical high-jaw sample, edited and reopened manual
hole/nominal vise intent, explicit null precedence, reset and regeneration,
stale source references, v0 migration, malformed/unknown source bindings, and
unknown derived operations. The canonical sample remains intentionally unsafe;
project readiness does not establish collision clearance.

The native JSON-lines example invokes the production `chipwise-project` API.
Both languages normalize and reopen each document independently. Comparisons
require exact JSON values, null presence, array order, fingerprints, readiness
issues and resolved plans. JSON key order and number spelling are normalized;
language-specific error wording is recorded separately. Source hashes are
checked before and after the run, and the report includes every bounded result.

JavaScript owns editing transactions, history and revision advancement. Rust
consumes the resulting versioned intent, so this test does not invent a Rust
editor lifecycle. Generated mesh/toolpath data and UI behavior are outside this
check.
