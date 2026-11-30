# ferroui-wizard

Reusable, validated guided workflows with optional native FerroUI controls.
The engine has no document, PDF, browser, executor, or application dependency.
The `ui` feature adds composable header, step, footer, and frame builders. The
default build depends only on Serde, so lifecycle tests do not compile a UI
backend.

## Completion is explicit

Each step chooses a completion rule:

| Rule | Evidence required before Next | Intended use |
| --- | --- | --- |
| `Acknowledge` | The user's Next command | Instructions and a review that does not assert an operation occurred |
| `Condition(key)` | A current host-supplied boolean | A document loaded, valid input, a selection, an available capability |
| `Action(key)` | A successful receipt for this step's outstanding action ticket | Editing, importing, exporting, signing, or any actual operation |

Additional `Requirement`s gate a step and the start of its action. The engine
does not execute application commands, display file pickers, or interpret UI
clicks as successful work. A successful operation may consume a prerequisite:
deleting a selection can clear that selection without blocking the next step.

```rust
use ferroui_wizard::{ActionOutcome, StepDefinition, WizardDefinition, WizardSession};

let definition = WizardDefinition::new("resize", "Resize an object", vec![
    StepDefinition::condition(
        "select", "Select an object", "Select the object on the page.", "has-selection",
    ).with_target("canvas"),
    StepDefinition::action(
        "apply", "Set the size", "Enter the size and choose Apply.", "object.resize",
    ).requires("has-selection", "Select an object before applying a size.")
     .requires("valid-size", "Enter a positive width and height.")
     .with_target("object-size-controls"),
    StepDefinition::acknowledge(
        "review", "Review the result", "Inspect the object before finishing the guide.",
    ).with_target("canvas"),
]).with_revision(1);

let mut guide = WizardSession::start(definition, "document:42")?;
guide.set_condition("has-selection", true);
guide.set_condition("valid-size", true);
guide.next()?;

// Capture the ticket when the real host operation starts.
let ticket = guide.begin_action("object.resize")?;
// await document.resize_object(...);
// Call Succeeded ONLY after that command has actually succeeded.
guide.resolve_action(ticket.token(), ActionOutcome::Succeeded)?;
guide.next()?;
# Ok::<(), ferroui_wizard::WizardError>(())
```

Definitions use stable workflow and step identities rather than titles or
indices. Startup validates nonempty identities, unique steps, nonempty copy,
bounded field lengths, requirement identities, and nonempty completion keys.
The optional target is a host semantic region/control identity, useful for
focus or contextual help. It does not claim that a control is mounted.

## Connecting asynchronous commands

Keep one authoritative session in the host's reactive state. `WizardSession`
is `Clone + Debug + PartialEq + Eq`; immutable definitions are shared through
an `Arc`. The host should update that current session when work completes,
instead of resolving a captured, outdated clone.

1. The existing command handler calls `begin_action` only if its current guide
   step expects this command. An unrelated application command has no ticket.
2. Carry `ticket.token().to_owned()` alongside that single operation, through
   any worker or browser bridge.
3. Wait for the existing command's actual result.
4. On the current session, call `resolve_action(token, outcome)`. Treat
   `StaleAction` as an obsolete receipt, not as a reason to retry the command.
5. Update native controls from the new session state. Successful work makes
   Next available; it does not automatically advance or start another action.

`ActionOutcome::Failed(message)` and `Cancelled` clear the outstanding ticket,
keep the step incomplete, expose a readable status, and allow retry. A second
action cannot start while one is pending. Back and Next are blocked during
work. The guide can still close; closing it does not cancel the host operation.
The host remains responsible for task cancellation, transactions, undo, and
rollback.

Tickets expose `token()`, `key()`, `step_id()`, and `scope()`. They implement
`Serialize`; the opaque token is a string to preserve its exact identity across
JavaScript and JSON. Tickets are correlation values, not security credentials.
Unique identities never wrap. Independent sessions and actions begun from
diverged snapshots cannot accidentally share a newly issued ticket.

Do not use a generic “last command succeeded” flag: receipts must be associated
with the exact operation that began for this step. Do not send `Succeeded` when
an operation is merely queued, when a file picker opens, or when the user
cancels a picker.

## Navigation, scope, and invalidation

- `current_step()`, `current_index()`, `total_steps()`, `status()`, and
  `completed_count()` expose progress. Indices are zero-based.
- `readiness()` distinguishes ready, unmet prerequisites, waiting for an
  action, an action in progress, and an inactive guide. `can_advance()` and
  `blocking_reasons()` are convenient control bindings.
- `next()` returns `Advance::Step { index }` or `Advance::Completed`.
  `back()` from a completed guide reopens its final step for review.
- `go_to(step_id)` allows review of reachable steps. It cannot jump over work
  that has never been completed.
- `set_condition` accepts only keys consumed by the definition and returns
  whether a value changed. Unknown keys are ignored; the session's input map
  stays bounded. Publishing an unchanged value does not require a UI update.
- `restart()` clears navigation, completed-step state, operation proof, errors,
  and pending receipts. It keeps current live inputs because the host's form
  values remain unchanged.
- `rebind_scope(new_scope)` does nothing for the same scope. A different scope
  restarts the guide and clears all live inputs as well. Use a stable document
  or task identity, not a mutable display name.
- `invalidate_from(step_id)` withdraws that step's and later steps' evidence,
  rejects outstanding receipts, and rewinds if necessary. Use it when changed
  host inputs make previous work irrelevant. Re-running an earlier action also
  invalidates its dependent later proof.
- `cancel()` closes the guide and rejects outstanding receipts.

Changing a live condition by itself does not erase historical action receipts.
A receipt proves that its operation occurred, not that every current setting
still matches that operation. Use explicit invalidation for settings changes
that require the action to run again, and scope rebinding when the document
changes. `has_action_proof(step_id)` and `step_completed(step_id)` distinguish
the operation's result from the user advancing beyond that step.

## Native UI composition

Enable `features = ["ui"]` to use:

```rust,ignore
use ferroui_wizard::ui::{wizard_frame, WizardActions, WizardUiOptions};

let actions = WizardActions::new(
    move || controller.back(),
    move || controller.next(),
    move || controller.close_guide(),
).with_help(move || controller.show_help_for_current_step());

let options = WizardUiOptions {
    name_prefix: "document-guide".into(),
    compact: viewport_width < 480.0,
    show_cancel: true,
};

// Use the existing editor pane. The guide owns no duplicate form values.
let element = wizard_frame(&guide, existing_feature_controls, &actions, &options);
```

The reusable pieces have these signatures:

```rust,ignore
wizard_header(&WizardSession, &WizardActions, &WizardUiOptions) -> Element
wizard_step(&WizardSession, &WizardUiOptions) -> Element
wizard_footer(&WizardSession, &WizardActions, &WizardUiOptions) -> Element
wizard_frame(&WizardSession, Element, &WizardActions, &WizardUiOptions) -> Element
```

The frame uses `Auto,*,Auto` grid rows: a small fixed header, a vertically
scrollable body containing instructions and real feature controls, and fixed
navigation. Its parent must provide a finite height. Alternatively, place
header/footer in the existing application shell and put `wizard_step` above
the existing controls in their bounded scroll area. This keeps a live canvas
mounted under the same visual parent when guidance opens or closes.

Controls use the native theme's colors, templates, focus indications, keyboard
activation, and disabled states. Vector icons use cached native geometries.
Every action keeps a minimum 44px target. Compact mode shortens footer labels
and insets; labels and instructions wrap rather than forcing wider panels.
Accessible names, help text, progress semantics, and polite status
announcements are included. Icon-only help has an explicit accessible name.
No global Enter key handler takes control from the host's editor fields.

The host owns Escape/F1 routing and focus restoration. On opening a guide,
focus its first relevant editor control or navigation button. When changing a
step, scroll the instructions into view and focus the target only if that does
not interrupt an active editor. On closing, restore the previous feature's
focus. `name_prefix` creates stable names such as `document-guide-next`,
`document-guide-back`, `document-guide-help`, and `document-guide-close`.

Definitions own the user-facing step titles and instructions. The supplied
navigation and status chrome uses English labels. A host that needs different
navigation wording can compose its own controls over the same session API.

## Conservative bookmarks

`checkpoint()` returns a Serde-compatible `WizardCheckpoint` with schema,
definition identity/revision/fingerprint, scope, stable cursor, and purely
instructional acknowledgements. `WizardSession::restore` validates it against
the current definition and scope.

The crate does not save or load storage itself. The embedding host decides
whether to persist checkpoints and when to offer resume.

Operation proof, pending tickets, and live conditions are never persisted.
Restore rewinds to the earliest condition or operation that needs the host's
current state. It never automatically replays work. An instruction-only guide
can retain completed status. If the application wants to continue beyond a
previous operation after a process restart, it should reconstruct that flow
from its own authoritative document/task state, not treat a UI bookmark as
evidence of success.

The definition fingerprint detects compatibility changes; it is deliberately
not a cryptographic signature. Checkpoints are navigation metadata. They are
not an authorization boundary and must not grant access to host operations.

## Validation

```sh
cargo test -p ferroui-wizard --no-default-features
cargo check -p ferroui-wizard --features ui
cargo run -p ferroui-wizard --example guided_action
```

The lifecycle tests cover operation gates, consumed prerequisites, failed and
cancelled operations, retries, stale/duplicate/unrelated receipts, divergent
snapshots, document rebinding, completion/review, reachable navigation,
dependent-proof invalidation, JSON token integrity, and conservative resume.
