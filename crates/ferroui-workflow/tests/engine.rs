use ferroui_workflow::*;
use serde_json::{json, Value};

fn env(now_ms: u64) -> Environment {
    Environment {
        now_ms,
        ..Default::default()
    }
}
fn activity(id: &str, mode: ActivityMode) -> StepDefinition {
    let mut step = StepDefinition::activity(id, id, format!("host.{id}"));
    if let StepKind::Activity { mode: m, .. } = &mut step.operation {
        *m = mode;
    }
    step
}
fn manual(id: &str) -> StepDefinition {
    activity(id, ActivityMode::Manual)
}
fn automatic(id: &str) -> StepDefinition {
    activity(id, ActivityMode::Automatic)
}
fn machine(steps: Vec<StepDefinition>) -> WorkflowMachine {
    WorkflowMachine::new(
        WorkflowDefinition::new("test", "Test workflow", steps),
        "run-1",
        "document:revision-1",
        json!({"name":"Invoice"}),
    )
    .unwrap()
}
fn effect(transition: &Transition) -> ActivityEffect {
    transition
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Activity(effect) => Some(effect.clone()),
            _ => None,
        })
        .expect("activity effect")
}
fn start(machine: &mut WorkflowMachine, id: &str, now: u64) -> ActivityEffect {
    effect(
        &machine
            .handle(EngineCommand::Start { step_id: id.into() }, &env(now))
            .unwrap(),
    )
}
fn success(
    machine: &mut WorkflowMachine,
    effect: &ActivityEffect,
    now: u64,
    output: Value,
) -> Transition {
    machine
        .handle(
            EngineCommand::Complete {
                ticket: effect.ticket.clone(),
                outcome: ActivityOutcome::Succeeded { output },
            },
            &env(now),
        )
        .unwrap()
}
fn fail(
    machine: &mut WorkflowMachine,
    effect: &ActivityEffect,
    now: u64,
    retryable: bool,
    uncertain: bool,
) -> Transition {
    machine
        .handle(
            EngineCommand::Complete {
                ticket: effect.ticket.clone(),
                outcome: ActivityOutcome::Failed {
                    message: "Operation failed".into(),
                    retryable,
                    uncertain,
                },
            },
            &env(now),
        )
        .unwrap()
}
fn retryable(mut step: StepDefinition, attempts: u32) -> StepDefinition {
    step.retry.max_attempts = attempts;
    step.retry.initial_delay_ms = 100;
    step.retry.max_delay_ms = 1000;
    step
}
fn safe(mut step: StepDefinition) -> StepDefinition {
    if let StepKind::Activity { recovery, .. } = &mut step.operation {
        *recovery = RecoveryPolicy::RetrySafe;
    }
    step
}
fn timed(mut step: StepDefinition) -> StepDefinition {
    if let StepKind::Activity { timeout_ms, .. } = &mut step.operation {
        *timeout_ms = Some(50);
    }
    step
}

#[test]
fn facade_json_is_explicit_and_round_trips() {
    let def: WorkflowDefinition = serde_json::from_value(json!({"id":"scan","title":"Scan documents","steps":[
        {"id":"capture","title":"Capture pages","instruction":"Add pages","operation":{"kind":"activity","key":"scan.capture","mode":"manual"}},
        {"id":"review","title":"Review pages","instruction":"Check every page","dependencies":["capture"],"operation":{"kind":"review"}}
    ]})).unwrap();
    let mut run = WorkflowMachine::new(def, "run", "scope", Value::Null).unwrap();
    let command = serde_json::from_value(json!({"type":"start","step_id":"capture"})).unwrap();
    let transition = run.handle(command, &env(10)).unwrap();
    let value = serde_json::to_value(&transition).unwrap();
    assert_eq!(value["effects"][0]["kind"], "activity");
    assert_eq!(value["effects"][0]["activity"], "scan.capture");
    assert_eq!(value["snapshot"]["status"], "running");
    let checkpoint = serde_json::to_string(&run.checkpoint()).unwrap();
    assert!(checkpoint.len() < MAX_CHECKPOINT_BYTES);
    let _: WorkflowCheckpoint = serde_json::from_str(&checkpoint).unwrap();
    assert!(serde_json::from_value::<EngineCommand>(json!({"type":"poll"})).is_ok());
    assert!(serde_json::from_value::<EngineCommand>(json!({"type":"tick"})).is_ok());
}

#[test]
fn manual_actions_require_real_success_before_review() {
    let mut run = machine(vec![
        manual("capture"),
        StepDefinition::review("review", "Review").after("capture"),
    ]);
    assert!(run
        .handle(
            EngineCommand::Acknowledge {
                step_id: "capture".into(),
                output: Value::Null
            },
            &env(0)
        )
        .is_err());
    assert!(run
        .handle(
            EngineCommand::Acknowledge {
                step_id: "review".into(),
                output: Value::Null
            },
            &env(0)
        )
        .is_err());
    let activity = start(&mut run, "capture", 1);
    assert!(!run.snapshot(&env(1)).steps[1].can_acknowledge);
    let done = success(&mut run, &activity, 2, json!({"page_ids":["p1","p2"]}));
    assert!(done.snapshot.steps[1].can_acknowledge);
    let done = run
        .handle(
            EngineCommand::Acknowledge {
                step_id: "review".into(),
                output: json!({"accepted":2}),
            },
            &env(3),
        )
        .unwrap();
    assert_eq!(done.snapshot.status, RunStatus::Completed);
    assert_eq!(done.snapshot.progress, 1.0);
    assert_eq!(
        run.report(&env(3)).steps[0].output["page_ids"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn stale_duplicate_and_other_run_receipts_are_rejected() {
    let mut first = machine(vec![manual("edit")]);
    let mut second = machine(vec![manual("edit")]);
    let a = start(&mut first, "edit", 1);
    let b = start(&mut second, "edit", 1);
    assert_ne!(a.ticket, b.ticket);
    assert_eq!(
        second
            .handle(
                EngineCommand::Complete {
                    ticket: a.ticket.clone(),
                    outcome: ActivityOutcome::Succeeded {
                        output: Value::Null
                    }
                },
                &env(2)
            )
            .unwrap_err(),
        WorkflowError::StaleTicket
    );
    success(&mut first, &a, 2, Value::Null);
    assert_eq!(
        first
            .handle(
                EngineCommand::Complete {
                    ticket: a.ticket,
                    outcome: ActivityOutcome::Succeeded {
                        output: Value::Null
                    }
                },
                &env(3)
            )
            .unwrap_err(),
        WorkflowError::StaleTicket
    );
}

#[test]
fn automatic_dag_obeys_topological_dependencies() {
    let mut run = machine(vec![
        automatic("save").after("clean"),
        automatic("clean").after("scan"),
        automatic("scan"),
    ]);
    let scan = effect(&run.handle(EngineCommand::Tick, &env(1)).unwrap());
    assert_eq!(scan.step_id, "scan");
    let clean = effect(&success(&mut run, &scan, 2, Value::Null));
    assert_eq!(clean.step_id, "clean");
    let save = effect(&success(&mut run, &clean, 3, Value::Null));
    assert_eq!(save.step_id, "save");
    assert_eq!(
        success(&mut run, &save, 4, Value::Null).snapshot.status,
        RunStatus::Completed
    );
}

#[test]
fn concurrency_is_bounded_and_resource_exclusion_is_respected() {
    let mut a = automatic("a");
    a.resources = vec!["document".into()];
    let mut b = automatic("b");
    b.resources = vec!["document".into()];
    let c = automatic("c");
    let d = automatic("d");
    let mut def = WorkflowDefinition::new("parallel", "Parallel", vec![a, b, c, d]);
    def.max_parallel = 2;
    let mut run = WorkflowMachine::new(def, "run", "scope", Value::Null).unwrap();
    let first = run.handle(EngineCommand::Tick, &env(0)).unwrap();
    assert_eq!(first.effects.len(), 2);
    assert_eq!(first.snapshot.active_steps, ["a", "c"]);
    let a = effect(&first);
    let second = success(&mut run, &a, 1, Value::Null);
    assert_eq!(effect(&second).step_id, "b");
    assert_eq!(second.snapshot.active_steps, ["b", "c"]);
}

#[test]
fn manual_start_honors_capacity() {
    let mut run = machine(vec![manual("a"), manual("b")]);
    start(&mut run, "a", 0);
    assert!(matches!(
        run.handle(
            EngineCommand::Start {
                step_id: "b".into()
            },
            &env(1)
        ),
        Err(WorkflowError::Blocked(_))
    ));
    assert!(!run.snapshot(&env(1)).steps[1].can_start);
}

#[test]
fn unknown_branch_waits_and_false_branch_skips_without_executing() {
    let mut step = automatic("ocr");
    step.when = Some(Predicate::Flag {
        key: "want_ocr".into(),
    });
    let mut run = machine(vec![step, manual("save").after("ocr")]);
    assert!(run
        .handle(EngineCommand::Tick, &env(0))
        .unwrap()
        .effects
        .is_empty());
    assert_eq!(run.snapshot(&env(0)).steps[0].status, StepStatus::Pending);
    let mut live = env(1);
    live.conditions.insert("want_ocr".into(), false);
    let result = run.handle(EngineCommand::Tick, &live).unwrap();
    assert_eq!(result.snapshot.steps[0].status, StepStatus::Skipped);
    assert!(result.snapshot.steps[1].can_start);
    assert!(result.effects.is_empty());
}

#[test]
fn prerequisites_are_live_and_explain_how_to_continue() {
    let mut step = manual("scan");
    step.requirements.push(Requirement {
        condition: Predicate::Capability {
            key: "camera".into(),
        },
        message: "Connect a camera or import files.".into(),
    });
    let mut run = machine(vec![step]);
    assert_eq!(
        run.snapshot(&env(0)).steps[0].blocked,
        ["Connect a camera or import files."]
    );
    let mut live = env(1);
    live.capabilities.insert("camera".into());
    assert!(run
        .handle(
            EngineCommand::Start {
                step_id: "scan".into()
            },
            &live
        )
        .is_ok());
}

#[test]
fn condition_wait_is_completed_by_evidence() {
    let mut wait = StepDefinition::review("pages", "Add pages");
    wait.operation = StepKind::Wait {
        condition: Predicate::Flag {
            key: "has_pages".into(),
        },
    };
    wait.instruction = "Capture or import at least one page.".into();
    let mut run = machine(vec![wait, manual("organize").after("pages")]);
    assert!(!run.snapshot(&env(0)).steps[1].can_start);
    let mut live = env(1);
    live.conditions.insert("has_pages".into(), true);
    let result = run.handle(EngineCommand::Tick, &live).unwrap();
    assert_eq!(result.snapshot.steps[0].status, StepStatus::Succeeded);
    assert!(result.snapshot.steps[1].can_start);
}

#[test]
fn dynamic_inputs_bind_ancestor_outputs_and_run_input() {
    let mut save = automatic("save").after("scan");
    if let StepKind::Activity {
        input, bindings, ..
    } = &mut save.operation
    {
        *input = json!({"format":"pdf"});
        *bindings = vec![
            InputBinding {
                field: "pages".into(),
                source: DataSource::Output {
                    step_id: "scan".into(),
                    pointer: "/pages".into(),
                },
                required: true,
            },
            InputBinding {
                field: "name".into(),
                source: DataSource::Input {
                    pointer: "/name".into(),
                },
                required: true,
            },
        ];
    }
    let mut run = machine(vec![manual("scan"), save]);
    let scan = start(&mut run, "scan", 0);
    let save = effect(&success(&mut run, &scan, 1, json!({"pages":["a","b"]})));
    assert_eq!(
        save.input,
        json!({"format":"pdf","pages":["a","b"],"name":"Invoice"})
    );
}

#[test]
fn missing_required_binding_blocks_but_optional_binding_does_not() {
    let mut step = manual("save");
    if let StepKind::Activity { bindings, .. } = &mut step.operation {
        bindings.push(InputBinding {
            field: "file".into(),
            source: DataSource::Input {
                pointer: "/missing".into(),
            },
            required: true,
        });
    }
    let run = machine(vec![step.clone()]);
    assert!(!run.snapshot(&env(0)).steps[0].can_start);
    if let StepKind::Activity { bindings, .. } = &mut step.operation {
        bindings[0].required = false;
    }
    let mut run = machine(vec![step]);
    assert_eq!(start(&mut run, "save", 0).input, json!({}));
}

#[test]
fn false_output_branch_selects_only_relevant_work() {
    let mut branch = automatic("rotate").after("inspect");
    branch.when = Some(Predicate::Equals {
        source: DataSource::Output {
            step_id: "inspect".into(),
            pointer: "/rotated".into(),
        },
        value: json!(true),
    });
    let mut run = machine(vec![manual("inspect"), branch]);
    let inspect = start(&mut run, "inspect", 0);
    let result = success(&mut run, &inspect, 1, json!({"rotated":false}));
    assert!(result.effects.is_empty());
    assert_eq!(result.snapshot.status, RunStatus::Completed);
    assert_eq!(result.snapshot.steps[1].status, StepStatus::Skipped);
}

#[test]
fn pause_drains_current_work_and_resume_dispatches_successor() {
    let mut run = machine(vec![automatic("a"), automatic("b").after("a")]);
    let a = effect(&run.handle(EngineCommand::Tick, &env(0)).unwrap());
    run.handle(EngineCommand::Pause, &env(1)).unwrap();
    let paused = success(&mut run, &a, 2, Value::Null);
    assert_eq!(paused.snapshot.status, RunStatus::Paused);
    assert!(paused.effects.is_empty());
    let resumed = run.handle(EngineCommand::Resume, &env(3)).unwrap();
    assert_eq!(effect(&resumed).step_id, "b");
}

#[test]
fn cancellation_is_cooperative_and_retains_committed_results() {
    let mut run = machine(vec![automatic("a"), automatic("b").after("a")]);
    let a = effect(&run.handle(EngineCommand::Tick, &env(0)).unwrap());
    let cancel = run.handle(EngineCommand::Cancel, &env(1)).unwrap();
    assert_eq!(cancel.snapshot.status, RunStatus::Cancelling);
    assert!(matches!(cancel.effects[0], Effect::CancelActivity { .. }));
    assert_eq!(cancel.snapshot.steps[1].status, StepStatus::Cancelled);
    let settled = success(&mut run, &a, 2, json!({"committed":true}));
    assert_eq!(settled.snapshot.status, RunStatus::Cancelled);
    assert_eq!(run.report(&env(2)).steps[0].output["committed"], true);
    assert!(settled.effects.is_empty());
}

#[test]
fn cancel_without_active_work_finishes_immediately() {
    let mut run = machine(vec![manual("a")]);
    let result = run.handle(EngineCommand::Cancel, &env(0)).unwrap();
    assert_eq!(result.snapshot.status, RunStatus::Cancelled);
    assert!(result.effects.is_empty());
    assert!(run
        .handle(
            EngineCommand::Start {
                step_id: "a".into()
            },
            &env(1)
        )
        .is_err());
}

#[test]
fn dismissed_manual_picker_is_retryable_without_consuming_an_attempt() {
    let mut run = machine(vec![manual("pick")]);
    let a = start(&mut run, "pick", 0);
    let result = run
        .handle(
            EngineCommand::Complete {
                ticket: a.ticket.clone(),
                outcome: ActivityOutcome::Cancelled {
                    message: "Picker dismissed".into(),
                },
            },
            &env(1),
        )
        .unwrap();
    assert!(result.snapshot.steps[0].can_start);
    assert_eq!(result.snapshot.steps[0].attempt, 0);
    let b = start(&mut run, "pick", 2);
    assert_ne!(a.ticket, b.ticket);
    assert_eq!(a.idempotency_key, b.idempotency_key);
    assert_eq!(
        success(&mut run, &b, 3, Value::Null).snapshot.status,
        RunStatus::Completed
    );
}

#[test]
fn cancelled_automatic_activity_pauses_instead_of_restarting_itself() {
    let mut run = machine(vec![automatic("a")]);
    let a = effect(&run.handle(EngineCommand::Tick, &env(0)).unwrap());
    let result = run
        .handle(
            EngineCommand::Complete {
                ticket: a.ticket,
                outcome: ActivityOutcome::Cancelled {
                    message: String::new(),
                },
            },
            &env(1),
        )
        .unwrap();
    assert_eq!(result.snapshot.status, RunStatus::Paused);
    assert!(result.effects.is_empty());
    assert_eq!(
        effect(&run.handle(EngineCommand::Resume, &env(2)).unwrap()).attempt,
        1
    );
}

#[test]
fn bounded_exponential_retry_waits_for_host_clock() {
    let mut run = machine(vec![retryable(automatic("a"), 3)]);
    let a = effect(&run.handle(EngineCommand::Tick, &env(0)).unwrap());
    let failed = fail(&mut run, &a, 10, true, false);
    assert_eq!(failed.snapshot.steps[0].retry_at_ms, Some(110));
    assert!(failed.effects.is_empty());
    assert!(run
        .handle(EngineCommand::Tick, &env(109))
        .unwrap()
        .effects
        .is_empty());
    let b = effect(&run.handle(EngineCommand::Tick, &env(110)).unwrap());
    assert_eq!(b.attempt, 2);
    assert_eq!(
        fail(&mut run, &b, 120, true, false).snapshot.steps[0].retry_at_ms,
        Some(320)
    );
    let c = effect(&run.handle(EngineCommand::Tick, &env(320)).unwrap());
    let exhausted = fail(&mut run, &c, 330, true, false);
    assert_eq!(exhausted.snapshot.status, RunStatus::Failed);
    assert!(!exhausted.snapshot.steps[0].can_retry);
    assert_eq!(
        run.handle(
            EngineCommand::Retry {
                step_id: "a".into()
            },
            &env(331)
        )
        .unwrap_err(),
        WorkflowError::RetryLimit
    );
}

#[test]
fn manual_retry_requires_explicit_start_after_backoff() {
    let mut run = machine(vec![retryable(manual("a"), 2)]);
    let a = start(&mut run, "a", 0);
    fail(&mut run, &a, 1, true, false);
    let ready = run.handle(EngineCommand::Tick, &env(101)).unwrap();
    assert!(ready.effects.is_empty());
    assert!(ready.snapshot.steps[0].can_start);
    assert_eq!(start(&mut run, "a", 102).attempt, 2);
}

#[test]
fn unsafe_timeout_requires_reconciliation_and_rejects_late_receipt() {
    let mut run = machine(vec![retryable(timed(automatic("save")), 2)]);
    let a = effect(&run.handle(EngineCommand::Tick, &env(0)).unwrap());
    let timeout = run.handle(EngineCommand::Tick, &env(50)).unwrap();
    assert_eq!(timeout.snapshot.status, RunStatus::NeedsAttention);
    assert!(matches!(timeout.effects[0], Effect::CancelActivity { .. }));
    assert_eq!(
        run.handle(
            EngineCommand::Complete {
                ticket: a.ticket,
                outcome: ActivityOutcome::Succeeded {
                    output: Value::Null
                }
            },
            &env(51)
        )
        .unwrap_err(),
        WorkflowError::StaleTicket
    );
    assert_eq!(
        run.handle(
            EngineCommand::Retry {
                step_id: "save".into()
            },
            &env(51)
        )
        .unwrap_err(),
        WorkflowError::ReconciliationRequired
    );
    let done = run
        .handle(
            EngineCommand::Reconcile {
                step_id: "save".into(),
                outcome: Reconciliation::Succeeded {
                    output: json!({"file":"archive.pdf"}),
                },
            },
            &env(52),
        )
        .unwrap();
    assert_eq!(done.snapshot.status, RunStatus::Completed);
}

#[test]
fn retry_safe_timeout_reuses_key_but_exhaustion_remains_uncertain() {
    let mut run = machine(vec![safe(retryable(timed(automatic("save")), 2))]);
    let a = effect(&run.handle(EngineCommand::Tick, &env(0)).unwrap());
    assert_eq!(
        run.handle(EngineCommand::Tick, &env(50))
            .unwrap()
            .snapshot
            .steps[0]
            .status,
        StepStatus::WaitingRetry
    );
    let b = effect(&run.handle(EngineCommand::Tick, &env(150)).unwrap());
    assert_eq!(a.idempotency_key, b.idempotency_key);
    assert_ne!(a.ticket, b.ticket);
    assert_eq!(
        run.handle(EngineCommand::Tick, &env(200))
            .unwrap()
            .snapshot
            .status,
        RunStatus::NeedsAttention
    );
}

#[test]
fn uncertain_failure_is_not_skippable_or_retryable_without_reconciliation() {
    let mut step = retryable(manual("save"), 2);
    step.skippable = true;
    let mut run = machine(vec![step]);
    let a = start(&mut run, "save", 0);
    fail(&mut run, &a, 1, true, true);
    assert_eq!(
        run.handle(
            EngineCommand::Skip {
                step_id: "save".into(),
                reason: "Skip".into()
            },
            &env(2)
        )
        .unwrap_err(),
        WorkflowError::ReconciliationRequired
    );
    assert!(
        run.handle(
            EngineCommand::Reconcile {
                step_id: "save".into(),
                outcome: Reconciliation::Retry
            },
            &env(3)
        )
        .unwrap()
        .snapshot
        .steps[0]
            .can_start
    );
}

#[test]
fn restored_completed_steps_are_not_repeated() {
    let mut run = machine(vec![manual("scan"), manual("save").after("scan")]);
    let a = start(&mut run, "scan", 0);
    success(&mut run, &a, 1, json!({"pages":20}));
    let mut restored = WorkflowMachine::restore(
        run.definition().clone(),
        run.checkpoint(),
        "document:revision-1",
    )
    .unwrap();
    assert_eq!(restored.snapshot(&env(2)).status, RunStatus::Paused);
    assert_eq!(restored.report(&env(2)).steps[0].output["pages"], 20);
    let resumed = restored.handle(EngineCommand::Resume, &env(2)).unwrap();
    assert!(!resumed.snapshot.steps[0].can_start);
    assert!(resumed.snapshot.steps[1].can_start);
}

#[test]
fn restore_interrupted_unsafe_activity_requires_reconciliation() {
    let mut run = machine(vec![retryable(manual("save"), 2)]);
    let a = start(&mut run, "save", 10);
    let mut restored = WorkflowMachine::restore(
        run.definition().clone(),
        run.checkpoint(),
        "document:revision-1",
    )
    .unwrap();
    assert_eq!(
        restored.snapshot(&env(10)).steps[0].status,
        StepStatus::NeedsAttention
    );
    assert_eq!(
        restored
            .handle(
                EngineCommand::Complete {
                    ticket: a.ticket,
                    outcome: ActivityOutcome::Succeeded {
                        output: Value::Null
                    }
                },
                &env(11)
            )
            .unwrap_err(),
        WorkflowError::StaleTicket
    );
    restored
        .handle(
            EngineCommand::Reconcile {
                step_id: "save".into(),
                outcome: Reconciliation::Retry,
            },
            &env(11),
        )
        .unwrap();
    restored.handle(EngineCommand::Resume, &env(12)).unwrap();
    assert_eq!(start(&mut restored, "save", 13).attempt, 2);
}

#[test]
fn restore_retry_safe_interruption_invalidates_ticket_and_retains_operation_key() {
    let mut run = machine(vec![safe(retryable(automatic("read"), 2))]);
    let a = effect(&run.handle(EngineCommand::Tick, &env(10)).unwrap());
    let mut restored = WorkflowMachine::restore(
        run.definition().clone(),
        run.checkpoint(),
        "document:revision-1",
    )
    .unwrap();
    assert_eq!(
        restored.snapshot(&env(10)).steps[0].status,
        StepStatus::Ready
    );
    let b = effect(&restored.handle(EngineCommand::Resume, &env(11)).unwrap());
    assert_ne!(a.ticket, b.ticket);
    assert_eq!(a.idempotency_key, b.idempotency_key);
    assert_eq!(b.attempt, 2);
}

#[test]
fn restore_rejects_other_document_revision_or_definition() {
    let run = machine(vec![manual("a")]);
    assert_eq!(
        WorkflowMachine::restore(run.definition().clone(), run.checkpoint(), "different")
            .unwrap_err(),
        WorkflowError::IncompatibleCheckpoint
    );
    let mut def = run.definition().clone();
    def.steps[0].instruction = "Different action".into();
    assert_eq!(
        WorkflowMachine::restore(def, run.checkpoint(), "document:revision-1").unwrap_err(),
        WorkflowError::IncompatibleCheckpoint
    );
}

#[test]
fn restore_rejects_impossible_dependency_evidence_and_foreign_keys() {
    let run = machine(vec![manual("a"), manual("b").after("a")]);
    let mut checkpoint = run.checkpoint();
    checkpoint.steps[1].status = StepStatus::Succeeded;
    assert!(matches!(
        WorkflowMachine::restore(run.definition().clone(), checkpoint, "document:revision-1"),
        Err(WorkflowError::InvalidCheckpoint(_))
    ));
    let mut checkpoint = run.checkpoint();
    checkpoint.steps[0].idempotency_key = "foreign".into();
    assert!(
        WorkflowMachine::restore(run.definition().clone(), checkpoint, "document:revision-1")
            .is_err()
    );
}

#[test]
fn restore_cancelled_inflight_work_requires_result_check() {
    let mut run = machine(vec![safe(retryable(manual("a"), 2))]);
    start(&mut run, "a", 0);
    run.handle(EngineCommand::Cancel, &env(1)).unwrap();
    let mut restored = WorkflowMachine::restore(
        run.definition().clone(),
        run.checkpoint(),
        "document:revision-1",
    )
    .unwrap();
    assert_eq!(restored.snapshot(&env(1)).status, RunStatus::Cancelling);
    assert_eq!(
        restored.snapshot(&env(1)).steps[0].status,
        StepStatus::NeedsAttention
    );
    let done = restored
        .handle(
            EngineCommand::Reconcile {
                step_id: "a".into(),
                outcome: Reconciliation::Cancelled {
                    message: "Confirmed no write".into(),
                },
            },
            &env(2),
        )
        .unwrap();
    assert_eq!(done.snapshot.status, RunStatus::Cancelled);
}

#[test]
fn progress_is_monotonic_validated_and_weighted() {
    let mut a = manual("a");
    a.weight = 3;
    let mut run = machine(vec![a, manual("b").after("a")]);
    let a = start(&mut run, "a", 0);
    let result = run
        .handle(
            EngineCommand::Progress {
                ticket: a.ticket.clone(),
                completed: 5,
                total: Some(10),
                message: "5 pages".into(),
            },
            &env(1),
        )
        .unwrap();
    assert!((result.snapshot.progress - 0.375).abs() < 1e-12);
    let before = run.checkpoint();
    assert!(run
        .handle(
            EngineCommand::Progress {
                ticket: a.ticket.clone(),
                completed: 4,
                total: Some(10),
                message: String::new()
            },
            &env(2)
        )
        .is_err());
    assert_eq!(run.checkpoint(), before);
    assert!(run
        .handle(
            EngineCommand::Progress {
                ticket: a.ticket.clone(),
                completed: 6,
                total: Some(11),
                message: String::new()
            },
            &env(2)
        )
        .is_err());
    assert_eq!(
        success(&mut run, &a, 3, Value::Null).snapshot.progress,
        0.75
    );
}

#[test]
fn progress_heartbeats_do_not_grow_event_history() {
    let mut run = machine(vec![manual("a")]);
    let a = start(&mut run, "a", 0);
    for i in 1..=1000 {
        run.handle(
            EngineCommand::Progress {
                ticket: a.ticket.clone(),
                completed: i,
                total: Some(1000),
                message: format!("{i} pages"),
            },
            &env(i),
        )
        .unwrap();
    }
    assert_eq!(run.checkpoint().events.len(), 3);
    assert_eq!(
        run.checkpoint().events.last().unwrap().message,
        "1000 pages"
    );
}

#[test]
fn event_ring_is_bounded_and_restorable() {
    let steps = (0..300)
        .map(|i| StepDefinition::review(format!("r{i}"), "Review"))
        .collect();
    let mut run = machine(steps);
    for i in 0..300 {
        run.handle(
            EngineCommand::Acknowledge {
                step_id: format!("r{i}"),
                output: Value::Null,
            },
            &env(i),
        )
        .unwrap();
    }
    let checkpoint = run.checkpoint();
    assert_eq!(checkpoint.events.len(), MAX_EVENTS);
    let restored =
        WorkflowMachine::restore(run.definition().clone(), checkpoint, "document:revision-1")
            .unwrap();
    assert_eq!(restored.snapshot(&env(300)).status, RunStatus::Completed);
}

#[test]
fn malformed_definitions_are_rejected_before_execution() {
    let mut def = WorkflowDefinition::new("test", "Test", vec![manual("a"), manual("a")]);
    assert!(def.validate().is_err());
    def.steps = vec![manual("a").after("b"), manual("b").after("a")];
    assert!(def.validate().is_err());
    def.steps = vec![manual("a").after("missing")];
    assert!(def.validate().is_err());
    def.steps = vec![manual("a")];
    def.max_parallel = MAX_PARALLEL + 1;
    assert!(def.validate().is_err());
    def.max_parallel = 1;
    def.steps[0].retry.max_attempts = 0;
    assert!(def.validate().is_err());
}

#[test]
fn future_and_unrelated_output_bindings_are_rejected() {
    let mut a = manual("a");
    if let StepKind::Activity { bindings, .. } = &mut a.operation {
        bindings.push(InputBinding {
            field: "future".into(),
            source: DataSource::Output {
                step_id: "b".into(),
                pointer: String::new(),
            },
            required: true,
        });
    }
    assert!(
        WorkflowDefinition::new("test", "Test", vec![a, manual("b")])
            .validate()
            .is_err()
    );
}

#[test]
fn invalid_pointer_and_deep_predicates_are_rejected() {
    let mut a = manual("a");
    a.when = Some(Predicate::Exists {
        source: DataSource::Input {
            pointer: "/bad~2escape".into(),
        },
    });
    assert!(WorkflowDefinition::new("test", "Test", vec![a.clone()])
        .validate()
        .is_err());
    let mut p = Predicate::Always;
    for _ in 0..20 {
        p = Predicate::Not {
            predicate: Box::new(p),
        };
    }
    a.when = Some(p);
    assert!(WorkflowDefinition::new("test", "Test", vec![a])
        .validate()
        .is_err());
}

#[test]
fn oversize_payload_is_rejected_without_consuming_receipt() {
    let mut run = machine(vec![manual("a")]);
    let a = start(&mut run, "a", 0);
    let before = run.checkpoint();
    let result = run.handle(
        EngineCommand::Complete {
            ticket: a.ticket.clone(),
            outcome: ActivityOutcome::Succeeded {
                output: json!("x".repeat(MAX_PAYLOAD_BYTES)),
            },
        },
        &env(1),
    );
    assert!(matches!(result, Err(WorkflowError::InvalidPayload(_))));
    assert_eq!(run.checkpoint(), before);
    assert_eq!(
        success(&mut run, &a, 2, Value::Null).snapshot.status,
        RunStatus::Completed
    );
}

#[test]
fn auto_input_failure_preserves_effects_already_scheduled_in_transition() {
    let mut too_big = automatic("b");
    if let StepKind::Activity {
        input, bindings, ..
    } = &mut too_big.operation
    {
        *input = json!({"large":"x".repeat(150_000)});
        bindings.push(InputBinding {
            field: "other".into(),
            source: DataSource::Input {
                pointer: String::new(),
            },
            required: true,
        });
    }
    let mut def = WorkflowDefinition::new("test", "Test", vec![automatic("a"), too_big]);
    def.max_parallel = 2;
    let mut run = WorkflowMachine::new(def, "run", "scope", json!("y".repeat(150_000))).unwrap();
    let result = run.handle(EngineCommand::Tick, &env(1)).unwrap();
    assert_eq!(effect(&result).step_id, "a");
    assert_eq!(result.effects.len(), 1);
    assert_eq!(result.snapshot.steps[1].status, StepStatus::Failed);
    success(&mut run, &effect(&result), 2, Value::Null);
}

#[test]
fn backwards_clock_and_unsafe_integers_are_rejected_without_mutation() {
    let mut run = machine(vec![manual("a")]);
    run.handle(EngineCommand::Tick, &env(100)).unwrap();
    let before = run.checkpoint();
    assert!(run.handle(EngineCommand::Tick, &env(99)).is_err());
    assert_eq!(run.checkpoint(), before);
    assert!(run.handle(EngineCommand::Tick, &env(u64::MAX)).is_err());
    assert_eq!(run.checkpoint(), before);
}

#[test]
fn skip_requires_policy_and_a_reason() {
    let mut optional = manual("optional");
    optional.skippable = true;
    let mut run = machine(vec![manual("required"), optional]);
    assert!(run
        .handle(
            EngineCommand::Skip {
                step_id: "required".into(),
                reason: "Unneeded".into()
            },
            &env(0)
        )
        .is_err());
    assert!(run
        .handle(
            EngineCommand::Skip {
                step_id: "optional".into(),
                reason: String::new()
            },
            &env(0)
        )
        .is_err());
    assert_eq!(
        run.handle(
            EngineCommand::Skip {
                step_id: "optional".into(),
                reason: "No OCR needed".into()
            },
            &env(0)
        )
        .unwrap()
        .snapshot
        .steps[1]
            .status,
        StepStatus::Skipped
    );
}

#[test]
fn composed_three_valued_predicates_do_not_mistake_missing_facts_for_false() {
    let mut step = manual("a");
    step.when = Some(Predicate::Any {
        items: vec![
            Predicate::Flag {
                key: "unknown".into(),
            },
            Predicate::Flag { key: "yes".into() },
        ],
    });
    let mut run = machine(vec![step]);
    let mut e = env(1);
    e.conditions.insert("yes".into(), true);
    assert!(run.handle(EngineCommand::Tick, &e).unwrap().snapshot.steps[0].can_start);
}

#[test]
fn skipping_cannot_bypass_an_unfinished_transitive_dependency() {
    let mut optional = manual("optional").after("required");
    optional.skippable = true;
    let mut run = machine(vec![
        manual("required"),
        optional,
        automatic("save").after("optional"),
    ]);
    assert!(!run.snapshot(&env(0)).steps[1].can_skip);
    assert!(matches!(
        run.handle(
            EngineCommand::Skip {
                step_id: "optional".into(),
                reason: "Unneeded".into()
            },
            &env(0)
        ),
        Err(WorkflowError::Blocked(_))
    ));
    assert!(run
        .handle(EngineCommand::Tick, &env(1))
        .unwrap()
        .effects
        .is_empty());
}

#[test]
fn reconciled_failed_operation_settles_a_cancelled_run() {
    let mut run = machine(vec![manual("save")]);
    let a = start(&mut run, "save", 0);
    fail(&mut run, &a, 1, false, true);
    run.handle(EngineCommand::Cancel, &env(2)).unwrap();
    let result = run
        .handle(
            EngineCommand::Reconcile {
                step_id: "save".into(),
                outcome: Reconciliation::Failed {
                    message: "Verified no output was committed".into(),
                },
            },
            &env(3),
        )
        .unwrap();
    assert_eq!(result.snapshot.status, RunStatus::Cancelled);
}

#[test]
fn a_thousand_condition_steps_complete_in_one_bounded_transition() {
    let mut steps = vec![];
    for i in 0..MAX_STEPS {
        let mut step = StepDefinition::review(format!("step-{i}"), "Check");
        step.operation = StepKind::Wait {
            condition: Predicate::Always,
        };
        if i > 0 {
            step.dependencies.push(format!("step-{}", i - 1));
        }
        steps.push(step);
    }
    let mut run = machine(steps);
    let result = run.handle(EngineCommand::Tick, &env(1)).unwrap();
    assert_eq!(result.snapshot.completed_steps, MAX_STEPS);
    assert_eq!(result.snapshot.status, RunStatus::Completed);
    assert!(result.effects.is_empty());
    assert_eq!(result.snapshot.events.len(), MAX_EVENTS);
    let checkpoint = run.checkpoint();
    assert!(serde_json::to_vec(&checkpoint).unwrap().len() < MAX_CHECKPOINT_BYTES);
    assert!(
        WorkflowMachine::restore(run.definition().clone(), checkpoint, "document:revision-1")
            .is_ok()
    );
}
