# pecunia-ledger notes

## Public API

```rust
GatewayClient::new(base_url, token)
  .query(cypher, params: Option<Value>, change: Option<&str>, commit: Option<&str>) -> QueryResult{columns, rows}
  .new_change() / .submit(change) -> SubmitResult{head, history} / .history() / .health()
GatewayError::{Transport, Unauthorized, Graph, Http, Decode}

Ledger::open(data_dir, gateway, Arc<dyn Clock>) -> Result<Ledger>
  // Err only if the gateway is unreachable. Integrity problems => Ok but ready()==false and fault()==Some(..)
Ledger::{ready, fault, health, published, latest, get(snapshot|batch_id), clock, gateway}
Ledger::publish(StagedBatch) -> Result<PublishedBatch>
Ledger::nodes(label, snapshot: Option<&str>) / edges(rel, snapshot)   // None = latest PUBLISHED snapshot
LedgerError::{IdempotencyConflict, DuplicateBatch, UnknownSnapshot, NotReady, Uncertain, Invalid, DanglingEdge, Gateway, Health, Io}

HealthJournal::restore(path, &[PublishedBatch], &dyn Clock)
  .begin(source, attempt, now) / .fail(source, attempt, now, err) / .succeed(source, attempt, &PublishedBatch, acquired_lower, now)
  .latest(source) / .all_latest() / .history(source) / .at_revision(source, rev) / .current_revision()
  .is_fresh(source, now, stale_s) / .portal_fresh(now, stale_s) / .integrity_ok()
PORTAL_SOURCE = "portal", PORTAL_STALE_AFTER_S = 900

testing::spawn_gateway() -> GatewayHandle          // doc(hidden); fresh temp dir; .client(), .stop(), kills process group on Drop
testing::spawn_gateway_in(dir) -> Result<GatewayHandle, String>   // reuse a data dir to test restart
```

Notes for callers:
- `latest` reads pin to the last manifest-published snapshot, never to graph head.
- `edges` rows are `{src, dst, src_label, dst_label, ...edge props}`; node rows are the node properties (include `key`).
- Labels, relationship types and property names are validated as identifiers (they cannot be Cypher params); values are always bound. `BatchMarker` is reserved. `Scalar::Null` props are omitted.
- Edges are MERGEd on (rel, src, dst, props["key"] if present). An endpoint absent from both the batch and graph aborts the publish (`DanglingEdge`) before submit.
- `ready()` = graph/manifest reconciled AND health journal intact. `publish` needs only the first, so recovery refreshes stay possible when health is corrupt. After corrupt/missing health, `ready()` stays false until the next durable `succeed`.
- Any submit or manifest-write failure sets the ledger not-ready (`Uncertain`), never retries; reopen reconciles.
- `Ledger::crash_before_manifest_once()` and `HealthJournal::inject_write_failure()` are `doc(hidden)` test hooks.

## Files
- `manifest.json`: `{version, batches:[PublishedBatch]}`, temp+fsync+rename+fsync dir.
- `health.jsonl`: one `HealthRevision` per line, `sync_data` per append. A damaged journal is copied to `health.jsonl.corrupt`, valid lines are rewritten, and every known source gets a durable `Unknown` revision.

## Reconcile on open (before ready)
Order: manifest -> graph reconcile -> health restore (so a recovered batch counts as in the manifest).
1. Every manifest snapshot must be in graph history and have a `BatchMarker` with the same digest and sequence.
2. Marker with no manifest entry: recovered only if it is a single orphan, complete, exactly `last sequence + 1`, graph head differs from the last snapshot, and its idempotency key is unused (snapshot = head). Otherwise fail closed (`unpublished_graph_batch_not_recoverable`).
3. Corrupt manifest => fault `manifest_corrupt`.
Health: corrupt/truncated line, REFRESHING tail, or FRESH naming a batch/snapshot not in the manifest => durable UNKNOWN.

## TuringDB surprises (probed)
- `MERGE (n:L {key:$k}) SET ...` works in a Change, also repeated against an existing node; MERGE of an edge with `{key:$ek}` dedupes. Labels/rel types cannot be parameterised.
- `RETURN n` gives an internal id; use `properties(n)` / `properties(r)` for property maps and `labels(n)`.
- Absent label: `MATCH (a:Nope)... RETURN a.key` yields one `[null]` row (also `properties(...)`); dropped here. Absent rel type with `(a)-[r:Zip]->(b)` returns `[]`.
- A MATCH inside a Change that references nodes needs a prior `COMMIT` (done after nodes, edges and marker).
- An abandoned (never submitted) Change leaves main history untouched; a later publish works (tested).
- `uv run` is a parent of python: the test helper starts it in its own process group and kills the group.

## domain.rs
No changes.

## Gateway test helper (wave 3)
- `unrecoverable_graph_state_fails_closed` flake, root cause: `spawn_gateway_in` probed a free port, released it and started uvicorn, and every spawn in a process used the same token `test-<pid>` with an unauthenticated `/v1/health` readiness check. Two parallel tests could pick the same port; the second gateway failed to bind but the check was answered by the first test's gateway with the same token, so a test silently talked to another test's graph (orphan batch markers from the other test break the "not recoverable" assertions). Also the log file `/tmp/gateway-<port>.log` was shared. Fix: unique token per spawn, readiness is an authenticated `/v1/history` call (a foreign gateway answers 401, our child exits on bind failure, and the spawn retries on another port), unique log names. Test: `parallel_spawns_never_cross_wires`. The flake itself could not be reproduced on demand; the cause is derived from the code and the fix removes the race.
- `GatewayHandle::stop_graceful(timeout)` (SIGTERM to the process group, wait, SIGKILL fallback; returns whether SIGTERM alone sufficed), `pgid()`, `group_alive()`. `Drop` is graceful; `stop()` stays an immediate SIGKILL (used to simulate a crash). Gateway is started with `--timeout-graceful-shutdown 10`.
- Second flake found while repeating the suite (`publish_and_read_back`, about 1 in 16 runs): TuringDB prints commit hashes without leading zeros, so roughly one hash in 16 had 15 hex digits and broke the fixed-width assumption (`snapshot.len() == 16`). The gateway now left-pads to 16 digits (padded form verified to work with `checkout(commit=...)`); pytest `test_commit_hashes_are_fixed_width_and_readable`. A manifest written by an older gateway with a 15-digit snapshot would no longer match the padded history: delete `.data` ledger and graph together if you have one.
