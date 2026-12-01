# ferroui-workflow

Deterministic, resumable workflow orchestration for FerroUI applications. The
crate supplies execution state, dependency scheduling, real-operation receipts,
review gates, retry/recovery policy, durable checkpoint contracts and a reactive
presentation snapshot. It depends only on `serde` and `serde_json`; it does not
own UI controls, an async runtime, file storage, a camera or a PDF engine.

Pdf Studio uses this engine through the compiled FerroUI browser runtime. Its
host adapters execute the same operations as the manual editor. A guided
workflow therefore has actual outcomes rather than a sequence of instructions
that advance without evidence.

## Model

A `WorkflowDefinition` has an immutable identity/revision, title, summary,
concurrency limit and a directed acyclic graph of `StepDefinition`s. Steps can be:

| Kind | Completion evidence |
| --- | --- |
| `Activity` | A scoped receipt from the actual host operation. Automatic mode dispatches when ready; manual mode waits for Start or the equivalent ordinary tool action. |
| `Review` | Explicit user acknowledgement, optionally with a small review result. |
| `Wait` | A current predicate supplied by the host or derived from run/ancestor output data. |

Dependencies must complete or be explicitly skipped before a successor can run.
A skip cannot bypass unfinished transitive dependencies. Optional steps require a
reason when manually skipped. A false `when` predicate skips a branch; an unknown
predicate waits instead of treating missing facts as false.

Predicates support host flags/capabilities, JSON-pointer existence/equality,
`all`, `any` and `not`. Required prerequisites carry actionable user messages.
Activity input can bind top-level fields to run input or an ancestor's output.
Output references to unrelated/future steps are rejected during validation.

Activity resource keys are exclusive within a run. Two edits using `document`
cannot overlap even if independent read/analysis activities use other resources.
The host remains responsible for coordinating resources across separate runs.

## Rust API

```rust
use ferroui_workflow::*;
use serde_json::{json, Value};

let mut scan = StepDefinition::activity("scan", "Capture pages", "capture.pages")
    .instruction("Add the pages of the first document, then finish capture.");
if let StepKind::Activity { mode, .. } = &mut scan.operation {
    *mode = ActivityMode::Manual;
}
scan.retry.max_attempts = 3;
scan.resources.push("document".into());

let review = StepDefinition::review("review", "Review page order")
    .after("scan")
    .instruction("Check orientation, crop and document boundaries.");
let definition = WorkflowDefinition::new("scan-documents", "Scan documents", vec![scan, review]);
let mut run = WorkflowMachine::new(definition, "host-generated-unique-run-id", "document:revision", json!({}))?;
let environment = Environment { now_ms: 100, ..Default::default() };
let transition = run.handle(EngineCommand::Start { step_id: "scan".into() }, &environment)?;

// Atomically persist run.checkpoint() BEFORE dispatching transition.effects.
// This example stands in for the real capture operation and its result.
let activity = transition.effects.iter().find_map(|effect| match effect {
    Effect::Activity(activity) => Some(activity),
    _ => None,
}).unwrap();
let result = run.handle(EngineCommand::Complete {
    ticket: activity.ticket.clone(),
    outcome: ActivityOutcome::Succeeded { output: json!({"page_ids":["p1", "p2"]}) },
}, &Environment { now_ms: 200, ..Default::default() })?;
assert!(result.snapshot.steps[1].can_acknowledge);
// Persist again before dispatching any successor effects returned by result.
# Ok::<(), WorkflowError>(())
```

`WorkflowMachine` is also exported as `WorkflowRun`.

- `new(definition, run_id, scope, input)` validates and creates a run.
- `handle(command, &environment)` returns `Transition { effects, snapshot }`.
- `snapshot(&environment)` exposes titles, instructions, targets, blockers,
  status, progress, permitted actions and the next retry/deadline wake time.
- `checkpoint()` returns serializable execution state, without live tickets.
- `restore(definition, checkpoint, expected_scope)` validates compatibility and
  recovers an interrupted run conservatively.
- `report(&environment)` returns results and a bounded recent-event history.

The host supplies time explicitly; the engine owns no timer or thread. Call Poll
when `next_wake_ms` arrives. Host time must not move backwards and must remain in
JavaScript's exact integer range. A host should use a monotonic/clamped clock when
wall-clock synchronization can move backwards.

## JSON facade

`EngineCommand` uses the `type` discriminator. Operations, predicates, outcomes
and effects use `kind`. Public fields use snake_case.

```json
{"type":"start","step_id":"scan"}
```

```json
{"type":"complete","ticket":"opaque ticket returned by the engine","outcome":{"kind":"succeeded","output":{"page_ids":["p1","p2"]}}}
```

```json
{"type":"progress","ticket":"opaque ticket","completed":25,"total":100,"message":"Processed 25 of 100 pages"}
```

Commands include `poll` (`tick` is accepted as an alias), `start`, `acknowledge`,
`complete`, `progress`, `pause`, `resume`, `cancel`, `retry`, `skip` and `reconcile`.
The live environment is `{ "now_ms": 100, "capabilities": [], "conditions": {} }`.

An activity effect contains the activity key/input, run/scope/step identity,
attempt number, stable idempotency key, scoped ticket and optional deadline.
`cancel_activity` asks the adapter to stop the corresponding activity. Tickets
are correlation identifiers, not authorization tokens. Normal host permission,
capability and revision checks remain authoritative.

## Durability and side effects

The engine itself performs no storage or I/O. Use this order:

1. Apply a command.
2. Atomically persist the resulting checkpoint.
3. Dispatch the returned effects through the host's activity registry.
4. Return a success/failure/cancellation receipt, retaining its exact ticket.
5. Persist the new checkpoint before dispatching successor effects.

Each activity has a stable, injectively encoded idempotency key based on run,
scope, definition fingerprint and step identity. Tickets additionally include
execution generation, process-local instance and attempt sequence. Retries reuse
the operation key while rejecting receipts from old attempts. The host must
assign a unique run ID and enforce one authoritative runner per run.

There is necessarily a crash window between an external side effect and durable
receipt storage. This crate **does not claim exactly-once external I/O**. The host
must either deduplicate using the operation key or reconcile the actual result.

`RecoveryPolicy::Reconcile` is the default. Restoring an interrupted activity
marks it `needs_attention`; it cannot be retried or skipped until the host checks
whether its effect happened. Reconciliation can verify success with output,
confirm safe replay, record failure or confirm cancellation. Completed results
are retained without replay. Definition identity, revision, full compatibility
fingerprint and expected scope must match.

`RecoveryPolicy::RetrySafe` is an explicit host promise that replay is safe, such
as an idempotent read or a write adapter with durable deduplication. Restored
interrupted work can then become ready, subject to its total-attempt limit.
Restored active runs start paused so the host can restore assets and refresh
capabilities before resuming. In-flight tickets are never restored.

Checkpoints are trusted application data, not a cryptographic proof that work
happened. Keep revision-bound scope identifiers, validate the restored host
workspace and store checkpoints using the host's ordinary integrity controls.
Do not put document bytes, pixel arrays, passwords or provider credentials in
workflow input/output. Store durable references in the normal document store.

## Failure, retry, pause and cancellation

A known failure may be retryable. Retries use bounded exponential backoff and an
explicit total attempt limit, with no jitter or hidden timer. Manual activities
become ready when their delay passes; they still require Start. Automatic ones
are dispatched by Poll. An uncertain failure is never replayed unless the
adapter explicitly promised retry safety and the retry budget remains available.
An uncertain exhausted operation requires reconciliation.

Pause stops scheduling new work and accepts current operation receipts. It does
not promise to stop a camera, network request or document transaction already in
progress. Resume rechecks live prerequisites.

Cancel issues cooperative cancellation effects and cancels unstarted work. The
run stays `cancelling` until its active operations settle or are reconciled.
Success received during cancellation is retained because that side effect really
happened. Cancelling a workflow does not roll back completed document edits.

A receipt of `cancelled` means the adapter confirmed that no effect was committed
by that attempt. A dismissed manual file picker becomes ready and consumes no
retry attempt. Cancelling an automatic activity pauses the run, preventing an
immediate redispatch loop. If cancellation leaves an uncertain or partial write,
report `failed` with `uncertain:true` instead and reconcile the actual result.

## Bounded work and reports

| Resource | Bound |
| --- | ---: |
| Steps | 1,024 |
| Simultaneous activities per run | 32 |
| Total attempts per activity | 64 |
| Requirements per step | 64 |
| Resource keys per step | 32 |
| Predicate depth / nodes | 16 / 256 |
| Input or individual output payload | 256 KiB |
| Combined step output payloads | 512 KiB |
| Checkpoint / definition serialized size | 4 MiB each |
| Recent events | 256 |

Validation rejects cyclic graphs, duplicate identifiers, invalid references,
unsupported JSON pointers, impossible retry policies and inconsistent saved
execution states. The scheduler uses stable topological order; resource
availability checks visit only active tickets. Source definitions are immutable
and shared. Snapshots contain presentation state, not activity output payloads.

Progress counters are monotonic within an attempt. A known total cannot change;
unknown totals contribute no fractional completion. Weighted progress counts
successful and explicitly skipped steps. Consecutive progress events are
coalesced. The event ring is a bounded diagnostic history, **not an event-sourcing
log**; persist transitions separately if a complete audit trail is required.

## Research basis

The separation of deterministic orchestration from external activities follows
established durable workflow models. Temporal's documentation describes activity
receipts, cancellation, retry policy and persisted workflow history; XState's
persistence documentation explains restoration and compatibility constraints.
This crate uses a compact checkpoint state machine suitable for native and Wasm
UI applications, without depending on either runtime or reproducing their server
architecture.

- [Temporal: Activities](https://docs.temporal.io/activities)
- [Temporal: Tasks and activity retries](https://docs.temporal.io/tasks)
- [XState: Persistence](https://stately.ai/docs/persistence)

## Verification

```sh
cargo test --locked -p ferroui-workflow
cargo run --locked -p ferroui-workflow --example scan_documents
```

The lifecycle tests exercise scoped receipts, manual gates, dependency and
resource scheduling, branch conditions, dynamic bindings, pause/cancel races,
bounded retries, timeout ambiguity, reconciliation, checkpoint compatibility,
invalid saved state, progress/event bounds and a 1,024-step condition chain.
