//! One test for each check that keeps an action off the wrong control or
//! window, and for each that keeps a result true.
use super::*;

fn find(query: &str) -> (&'static str, serde_json::Value) {
    ("find_control", json!({"query": query}))
}

fn click_on(description: &str) -> (&'static str, serde_json::Value) {
    (
        "click_on",
        json!({"description": description, "button": "left", "count": "1"}),
    )
}

fn has_text(target: &str, text: &str) -> (&'static str, serde_json::Value) {
    (
        "wait_for",
        json!({"target": target, "state": "has_text", "text": text, "timeout_ms": 200}),
    )
}

fn renamed(name: &str) -> Vec<ControlNode> {
    with(app(), |nodes| nodes[1].name = name.into())
}

/// The editor fills the screen.
fn wide() -> Vec<ControlNode> {
    with(app(), |nodes| {
        nodes[0].bounds = MonitorBounds {
            x: 0,
            y: 0,
            width: 1000,
            height: 1000,
        };
    })
}

/// A press of something that only the vision model finds, at the middle.
async fn by_sight(fake: FakeControls) -> Run {
    seen(fake, use_control("Round knob", "press")).await
}

async fn seen(fake: FakeControls, step: (&'static str, serde_json::Value)) -> Run {
    let script = vec![
        batch(vec![step]),
        MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: r#"{"found":true,"u":0.5,"v":0.5}"#.into(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]),
        call("done", json!({"summary": "finished"})),
    ];
    let options = FocusOptions {
        controls: Some(fake.clone()),
        always_allow_input: true,
        ..capturing()
    };
    let run = drive_desktop(true, true, "editor", options, script).await;
    Run { fake, run }
}

/// The same run with the user switching to `to` after one look more each
/// time. Only a switch after the very last look cannot be noticed.
async fn switching(
    make: impl Fn() -> FakeControls,
    to: &str,
    front: &'static str,
    calls: &[(&'static str, serde_json::Value)],
) -> Vec<Run> {
    switching_on(FocusOptions::default(), make, to, front, calls).await
}

async fn switching_on(
    options: FocusOptions,
    make: impl Fn() -> FakeControls,
    to: &str,
    front: &'static str,
    calls: &[(&'static str, serde_json::Value)],
) -> Vec<Run> {
    let mut runs = tokio::task::JoinSet::new();
    for look in 1..=36 {
        let mut fake = make();
        fake.front_after_look = Some((look, to.into()));
        let calls = calls.to_vec();
        runs.spawn(run_batches(fake, options.clone(), front, vec![calls]));
    }
    runs.join_all().await
}

fn misuses(runs: &[Run]) -> usize {
    let misused = |run: &&Run| !run.fake.logged("misuse").is_empty();
    let log = |run: &Run| run.fake.log.lock().unwrap().join(" ");
    for run in runs.iter().filter(misused) {
        println!("misuse: {}", log(run));
    }
    runs.iter().filter(misused).count()
}

fn with_mail() -> FakeControls {
    FakeControls::of(app())
        .then("mail", app())
        .with_window("mail", "mail")
}

// The control the agent or the card was shown.

#[tokio::test]
async fn a_number_whose_control_was_renamed_is_not_pressed() {
    let fake = FakeControls::of(app()).then("editor", renamed("Delete account"));
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "editor",
        vec![vec![find("save")], vec![use_control("#2", "press")]],
    )
    .await;
    assert_eq!(run.acts(), [] as [String; 0]);
    assert!(run.outcome(1).contains("Nothing was done"));
    assert!(!run.outcome(1).contains("Delete account"));
    assert!(run.prompt().contains("#2 button \"Delete account\""));
}

#[tokio::test]
async fn a_control_renamed_while_the_card_is_open_is_not_pressed() {
    let mut fake = FakeControls::of(app());
    fake.after_card = Some(renamed("Delete account"));
    let options = FocusOptions {
        controls: Some(fake.clone()),
        ..FocusOptions::default()
    };
    let script = vec![
        batch(vec![find("save")]),
        batch(vec![use_control("#2", "press")]),
        call("done", json!({"summary": "finished"})),
    ];
    let run = drive_desktop(true, true, "editor", options, script).await;
    let asked = run.msgs.iter().any(|msg| {
        matches!(msg, RunMsg::Event(CoreEvent::ConfirmRequested { steps, .. })
            if steps.as_ref() == ["Press “Save button”"])
    });
    assert!(asked);
    assert_eq!(fake.logged("act:"), [] as [String; 0]);
}

#[tokio::test]
async fn a_rename_read_within_a_plan_was_not_seen_by_the_agent() {
    // The second plan reads the new name, but was made with the old one.
    let fake = FakeControls::of(app()).then("editor", renamed("Delete account"));
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "editor",
        vec![
            vec![find("save")],
            vec![wait_for("#2", "appears", 100), use_control("#2", "press")],
            vec![use_control("#2", "press")],
        ],
    )
    .await;
    assert!(run.outcome(1).contains("#2 is there"));
    assert!(
        run.outcome(2).contains("Nothing was done"),
        "{}",
        run.outcome(2)
    );
    // The plan after it was made with the new one.
    assert_eq!(run.acts(), ["act:editor:Press:Delete account:None"]);
}

#[tokio::test]
async fn a_number_that_was_never_shown_is_not_pressed() {
    let run = steps(FakeControls::of(app()), vec![use_control("#2", "press")]).await;
    assert_eq!(run.acts(), [] as [String; 0]);
    assert!(run.prompt().contains("#2 button \"Save\""));
}

// The window.

#[tokio::test]
async fn after_minimize_the_next_window_is_looked_at_first() {
    let run = steps(
        with_mail(),
        vec![system("minimize", None), use_control("Save", "press")],
    )
    .await;
    assert_eq!(run.fake.logged("system:").len(), 1);
    assert_eq!(run.acts(), [] as [String; 0]);
    let run = run_batches(
        with_mail(),
        FocusOptions::default(),
        "editor",
        vec![
            vec![system("minimize", None)],
            vec![use_control("Save", "press")],
        ],
    )
    .await;
    assert_eq!(run.acts().len(), 1, "it was shown in between");
}

#[tokio::test]
async fn waiting_in_a_window_nobody_saw_does_not_make_it_the_planned_one() {
    let run = steps(
        with_mail(),
        vec![
            system("minimize", None),
            wait_for("Save", "appears", 200),
            use_control("Save", "press"),
        ],
    )
    .await;
    assert!(run.outcome(1).contains("is there"));
    assert_eq!(run.acts(), [] as [String; 0]);
}

#[tokio::test]
async fn after_focus_window_only_that_window_is_used() {
    let make = || {
        with_mail()
            .then("notes", app())
            .with_window("notes", "notes")
    };
    let focus = ("focus_window", json!({"window_id": "notes"}));
    let runs = switching(
        make,
        "mail",
        "editor",
        &[focus, use_control("Save", "press")],
    )
    .await;
    let acts: Vec<String> = runs.iter().flat_map(Run::acts).collect();
    assert_ne!(acts.len(), 0);
    assert!(
        acts.iter().all(|act| act.starts_with("act:notes:")),
        "{acts:?}"
    );
}

#[tokio::test]
async fn after_opening_a_program_only_that_program_is_used() {
    let settings = if cfg!(target_os = "macos") {
        "System Settings"
    } else {
        "SystemSettings"
    };
    for (id, app_name, uses) in [("mail", "mail", 0), ("settings", settings, 1)] {
        let mut fake = FakeControls::of(app())
            .then(id, app())
            .with_window(id, app_name);
        fake.front_after_act = Some(id.into());
        let run = steps(
            fake,
            vec![
                system("open_settings", Some("display")),
                use_control("Save", "press"),
            ],
        )
        .await;
        assert_eq!(run.acts().len(), uses, "{id}");
    }
}

#[tokio::test]
async fn a_change_in_the_window_behind_is_no_proof_of_gone() {
    let mut dialog = app();
    dialog[1].name = "Replace".into();
    dialog[0].role = ControlRole::Dialog;
    let mut fake = FakeControls::of(app()).then("dialog", dialog);
    fake.front_after_act = Some("dialog".into());
    fake.opens = Some("dialog".into());
    let run = steps(
        fake,
        vec![use_control("Save", "press"), wait_for("Save", "gone", 200)],
    )
    .await;
    assert!(run.outcome(1).contains("still there"), "{}", run.outcome(1));
}

#[tokio::test]
async fn the_first_step_is_meant_for_the_window_in_front_before_the_card() {
    let fake = with_mail();
    let options = FocusOptions {
        controls: Some(fake.clone()),
        changed_foreground: Some("mail".into()),
        ..FocusOptions::default()
    };
    let script = vec![
        batch(vec![use_control("Save", "press")]),
        call("done", json!({"summary": "finished"})),
    ];
    drive_desktop(true, true, "editor", options, script).await;
    assert_eq!(fake.logged("act:"), [] as [String; 0]);
}

#[tokio::test]
async fn the_focus_is_not_given_to_a_lock_screen_under_hamnava() {
    let mut fake = FakeControls::of(app()).with_window("lock", "LockApp");
    fake.windows_first = true;
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "panel",
        vec![vec![use_control("Save", "press")]],
    )
    .await;
    assert_eq!(run.run.events, [] as [String; 0]);
}

#[tokio::test]
async fn the_focus_is_not_given_to_another_window_than_the_planned_one() {
    let mut fake = with_mail();
    fake.windows_first = true;
    fake.front_after_act = Some("panel".into());
    let run = steps(
        fake,
        vec![use_control("Save", "press"), use_control("Cancel", "press")],
    )
    .await;
    assert_eq!(run.acts().len(), 1);
    assert_eq!(run.run.events, [] as [String; 0]);
}

#[tokio::test]
async fn a_window_that_comes_up_instead_of_the_focused_one_is_left_alone() {
    let press = [use_control("Save", "press")];
    let runs = switching(with_mail, "mail", "panel", &press).await;
    assert!(misuses(&runs) <= 1);
    for run in &runs {
        let was_focused = !run.run.events.is_empty();
        assert!(!(was_focused && run.outcome(0).contains("than the one this was planned for")));
    }
    assert!(runs
        .iter()
        .any(|run| !run.run.events.is_empty() && run.outcome(0).contains("No window of another")));
}

#[tokio::test]
async fn every_way_to_use_a_window_looks_at_the_front_last() {
    let unsupported = || with_mail().acting(Ok(ActOutcome::Unsupported));
    let press = [use_control("Save", "press")];
    assert!(misuses(&switching(with_mail, "mail", "editor", &press).await) <= 1);
    // Here there are two last looks: before the action and before the click.
    assert!(misuses(&switching(unsupported, "mail", "editor", &press).await) <= 2);
    let maximize = [system("maximize", None)];
    assert!(misuses(&switching(with_mail, "mail", "editor", &maximize).await) <= 1);
    let mute = [system("mute", None)];
    let runs = switching_on(native(), with_mail, "privileged", "editor", &mute).await;
    assert!(misuses(&runs) <= 1);
}

#[tokio::test]
async fn a_click_by_sight_checks_the_front_before_the_pointer_moves() {
    let mut fake = FakeControls::of(wide())
        .then("mail", app())
        .with_window("mail", "mail");
    fake.front_after_hit = Some("mail".into());
    let run = by_sight(fake).await;
    assert_eq!(run.fake.logged("move"), [] as [String; 0]);
    assert!(run.outcome(0).contains("Another window came to the front"));
}

#[tokio::test]
async fn a_click_by_sight_is_not_made_on_something_larger_than_the_window() {
    let mut fake = FakeControls::of(wide());
    fake.hit = Some(MonitorBounds {
        x: -50,
        y: 0,
        width: 900,
        height: 900,
    });
    let run = by_sight(fake).await;
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn click_on_reads_only_the_window_it_was_meant_for() {
    let two = || {
        let two = with(app(), |nodes| nodes[1].name = "Cancel".into());
        FakeControls::of(app())
            .then("mail", two)
            .with_window("mail", "mail")
    };
    for run in switching(two, "mail", "editor", &[click_on("Cancel button")]).await {
        let meant_the_editor = run.run.events.iter().any(|event| event == "focus:editor");
        assert!(!(meant_the_editor && run.outcome(0).contains("Several controls")));
    }
}

#[tokio::test]
async fn click_on_with_equal_names_asks_which_one() {
    // The system itself would find a "Save button".
    let two = with(app(), |nodes| nodes[2].name = "Save".into());
    let run = steps(FakeControls::of(two), vec![click_on("Save button")]).await;
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn click_on_leaves_a_covered_control_to_the_other_ways() {
    let elsewhere = MonitorBounds {
        x: 0,
        y: 0,
        width: 900,
        height: 900,
    };
    // Where the system must say what is there, no answer is no either.
    for (hit, options) in [(Some(elsewhere), FocusOptions::default()), (None, native())] {
        let mut fake = FakeControls::of(app());
        fake.hit = hit;
        let run = run_batches(fake, options, "editor", vec![vec![click_on("Save button")]]).await;
        assert!(
            run.outcome(0).contains("clicked at u=0.500"),
            "{}",
            run.outcome(0)
        );
    }
}

// The click itself.

#[tokio::test]
async fn no_click_is_made_that_another_app_would_get() {
    for answer in [Ok(false), Err("the window is gone")] {
        let covered = |mut fake: FakeControls| {
            fake.takes_click = Some(answer);
            fake
        };
        let press = || covered(FakeControls::of(app()).acting(Ok(ActOutcome::Unsupported)));
        let runs = [
            steps(press(), vec![use_control("Save", "press")]).await,
            steps(press(), vec![fill("File name", "a")]).await,
            steps(covered(game()), vec![use_control("Play now", "press")]).await,
            steps(covered(FakeControls::of(app())), vec![click_on("Cancel")]).await,
            by_sight(covered(FakeControls::of(wide()))).await,
        ];
        for (way, run) in runs.iter().enumerate() {
            assert_eq!(run.clicks(), 0, "{answer:?} {way}");
            assert!(!run.outcome(0).starts_with("executed"));
        }
    }
}

#[tokio::test]
async fn click_on_by_sight_reaches_the_taskbar_and_other_programs() {
    let knob = |own| {
        let mut fake = FakeControls::of(wide());
        // The program in front would not get it.
        fake.takes_click = Some(Ok(false));
        fake.hamnava_takes_click = own;
        seen(fake, click_on("Round knob"))
    };
    let run = knob(None).await;
    assert_eq!(run.clicks(), 1, "{}", run.outcome(0));
    let log = run.fake.log.lock().unwrap().clone();
    let at = log.iter().position(|line| line == "click").unwrap();
    assert_eq!(log[at - 2..=at], ["move", "hamnava_takes_click", "click"]);
    // Only Hamnava itself is never clicked, nor when that is not certain.
    for own in [Ok(true), Err("Hamnava could not check its own windows")] {
        let run = knob(Some(own)).await;
        assert_eq!(run.clicks(), 0);
        let outcome = run.outcome(0);
        assert!(
            outcome.contains("Look again") && outcome.contains("click with u, v"),
            "{outcome}"
        );
    }
}

#[tokio::test]
async fn a_control_of_the_window_keeps_the_strict_rule() {
    // The map has no "Save button" here; the system finds it in the window.
    let mut fake = FakeControls::of(with(app(), |nodes| nodes[1].name = "Store".into()));
    fake.takes_click = Some(Ok(false));
    let run = steps(fake, vec![click_on("Save button")]).await;
    assert_eq!(run.fake.logged("takes_click").len(), 1);
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn what_cannot_be_selected_directly_is_clicked() {
    for (role, click) in [
        (ControlRole::ListItem, Ok(true)),
        (ControlRole::Tab, Ok(true)),
        (ControlRole::Radio, Ok(false)),
    ] {
        let row = with(app(), |nodes| nodes[1].role = role);
        let mut fake = FakeControls::of(row).acting(Ok(ActOutcome::Unsupported));
        fake.takes_click = Some(click);
        let run = steps(fake, vec![use_control("Save", "select")]).await;
        assert_eq!(run.acts(), ["act:editor:Select:Save:None"]);
        assert_eq!(run.clicks(), usize::from(click == Ok(true)));
        if click == Ok(true) {
            assert_eq!(run.outcome(0), "executed: sent: clicked #2");
        }
    }
}

#[tokio::test]
async fn a_list_that_keeps_changing_is_tried_once() {
    let changed = "the list has changed there; read the window again";
    let fake = (0..5).fold(FakeControls::of(app()), |fake, _| {
        fake.acting(Err(changed.into()))
    });
    let run = steps(fake, vec![use_control("Save", "select")]).await;
    assert_eq!(run.acts().len(), 1);
    assert_eq!(run.clicks(), 0);
    let outcome = run.outcome(0);
    assert!(
        outcome.contains(changed) && outcome.contains("Nothing was done"),
        "{outcome}"
    );
}

#[tokio::test]
async fn the_last_question_before_a_click_is_who_gets_it() {
    for calls in [use_control("Save", "press"), click_on("Cancel")] {
        let fake = FakeControls::of(app()).acting(Ok(ActOutcome::Unsupported));
        let run = steps(fake, vec![calls]).await;
        let log = run.fake.log.lock().unwrap().clone();
        let at = log.iter().position(|line| line == "click").unwrap();
        assert_eq!(log[at - 2..=at], ["move", "takes_click:editor", "click"]);
    }
}

#[tokio::test]
async fn a_window_that_comes_up_under_the_pointer_gets_no_click() {
    // Its program would even take the click.
    for call in [use_control("Save", "press"), click_on("Cancel")] {
        let mut fake = with_mail().acting(Ok(ActOutcome::Unsupported));
        fake.front_after_move = Some("mail".into());
        let run = steps(fake, vec![call]).await;
        assert_eq!(run.fake.logged("move").len(), 1);
        assert_eq!(run.clicks(), 0);
    }
}

#[tokio::test]
async fn a_pet_that_turns_solid_under_the_pointer_gets_no_click() {
    for calls in [use_control("Save", "press"), click_on("Cancel")] {
        let mut fake = FakeControls::of(app()).acting(Ok(ActOutcome::Unsupported));
        fake.pet = true;
        let run = steps(fake, vec![calls]).await;
        assert_eq!(run.clicks(), 0);
    }
}

#[tokio::test]
async fn taking_the_mouse_stops_a_press_that_was_waiting() {
    let mut fake = FakeControls::of(app());
    fake.hand = Some(Arc::new(Mutex::new((10.0, 10.0))));
    fake.grab_at_read = Some(1);
    let run = steps(
        fake,
        vec![use_control("Save", "press"), use_control("Cancel", "press")],
    )
    .await;
    assert_eq!(run.acts(), [] as [String; 0]);
    assert!(
        !matches!(run.run.summary.end, RunEnd::Completed(_)),
        "the run stops"
    );
}

#[tokio::test]
async fn taking_the_mouse_early_in_a_wait_is_noticed_too() {
    // Right after the first step nothing is known about the pointer yet.
    let mut fake = FakeControls::of(app());
    fake.hand = Some(Arc::new(Mutex::new((10.0, 10.0))));
    fake.hand_is_new = true;
    fake.grab_at_read = Some(3);
    let run = steps(
        fake,
        vec![use_control("Save", "press"), use_control("Cancel", "press")],
    )
    .await;
    assert_eq!(run.fake.logged("grab").len(), 1);
    assert_eq!(run.acts(), ["act:editor:Press:Save:None"]);
}

#[tokio::test]
async fn taking_the_mouse_at_the_very_end_of_a_wait_is_noticed_too() {
    let mut fake = FakeControls::of(app());
    fake.hand = Some(Arc::new(Mutex::new((10.0, 10.0))));
    fake.grab_at_read = Some(1);
    // Over before the mouse is looked at again, which is every 50 ms.
    fake.ends_with_grab = true;
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert_eq!(run.acts(), [] as [String; 0]);
}

#[tokio::test]
async fn taking_the_mouse_stops_a_click_that_is_looked_for_or_shown() {
    let mut fake = FakeControls::of(app());
    fake.hand = Some(Arc::new(Mutex::new((10.0, 10.0))));
    fake.hand_is_new = true;
    fake.grab_at_read = Some(3);
    let run = steps(fake, vec![use_control("Save", "press"), click_on("Cancel")]).await;
    assert_eq!(run.fake.logged("grab").len(), 1);
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn taking_the_mouse_while_an_action_is_tried_stops_what_follows() {
    for call in [use_control("Save", "press"), fill("File name", "a.txt")] {
        let mut fake = typed_field(Ok(ActOutcome::Confirmed));
        fake.hand = Some(Arc::new(Mutex::new((10.0, 10.0))));
        fake.grab_at_act = true;
        let run = steps(fake, vec![call]).await;
        assert_eq!(run.acts().len(), 1);
        assert_eq!(run.fake.logged("move"), [] as [String; 0]);
        assert_eq!(run.run.events, [] as [String; 0]);
    }
}

#[tokio::test]
async fn taking_the_mouse_during_an_action_that_works_stops_the_next_one() {
    let mut fake = FakeControls::of(app());
    fake.hand = Some(Arc::new(Mutex::new((10.0, 10.0))));
    fake.grab_at_act = true;
    let run = steps(
        fake,
        vec![use_control("Save", "press"), use_control("Cancel", "press")],
    )
    .await;
    // What was done is still told as it is.
    assert_eq!(run.outcome(0), "executed: sent: pressed #2");
    assert_eq!(run.acts(), ["act:editor:Press:Save:None"]);
}

fn wait(ms: u32) -> (&'static str, serde_json::Value) {
    ("wait", json!({"ms": ms}))
}

/// Runs the plans while the user takes the mouse, `after` the first `start`.
async fn grabbed(
    mut fake: FakeControls,
    (start, after): (&str, u64),
    plans: Vec<Vec<(&str, serde_json::Value)>>,
) -> Run {
    let hand = Arc::new(Mutex::new((10.0, 10.0)));
    fake.hand = Some(Arc::clone(&hand));
    let grab = async {
        while fake.logged(start).is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(after)).await;
        *hand.lock().unwrap() = (900.0, 900.0);
    };
    let run = run_batches(fake.clone(), FocusOptions::default(), "editor", plans);
    let in_time = Duration::from_secs(60);
    let both = async { tokio::join!(run, grab).0 };
    tokio::time::timeout(in_time, both).await.unwrap()
}

#[tokio::test]
async fn taking_the_mouse_during_a_wait_stops_a_plan_that_drives() {
    // Both waits, after a press and as the first step of the plan.
    for long in [wait(3_000), wait_for("Help", "gone", 3_000)] {
        let later = vec![
            use_control("Cancel", "press"),
            long,
            use_control("Save", "press"),
        ];
        let run = grabbed(FakeControls::of(app()), ("act:", 1_200), vec![later]).await;
        assert_eq!(run.acts(), ["act:editor:Press:Cancel:None"]);
    }
    // The run may not know yet that a press follows.
    let first = vec![
        wait_for("Save", "appears", 100),
        wait(1_500),
        wait(200),
        use_control("Save", "press"),
    ];
    let run = grabbed(FakeControls::of(app()), ("read:", 500), vec![first]).await;
    assert_eq!(run.run.summary.rows.len(), 2, "the rest of the plan ran");
    assert_eq!(run.acts(), [] as [String; 0]);
}

#[tokio::test]
async fn a_plan_that_only_waits_and_reads_leaves_the_mouse_to_the_user() {
    for long in [wait_for("Nowhere", "appears", 1_500), wait(1_500)] {
        let plan = vec![wait_for("Save", "appears", 100), long];
        let plans = vec![plan, vec![use_control("Save", "press")]];
        let run = grabbed(FakeControls::of(app()), ("read:", 600), plans).await;
        assert_eq!(run.acts(), ["act:editor:Press:Save:None"]);
    }
}

fn with_hand(mut fake: FakeControls) -> FakeControls {
    fake.hand = Some(Arc::new(Mutex::new((10.0, 10.0))));
    fake
}

#[tokio::test]
async fn taking_the_mouse_stops_a_window_command() {
    let maximize = || vec![system("maximize", None)];
    let calm = steps(FakeControls::of(app()), maximize()).await;
    let lists = calm.fake.lists.lock().unwrap().clone();
    // While the window to change is looked for; two more looks follow.
    let mut fake = with_hand(FakeControls::of(app()));
    fake.grab_at_look = lists.iter().rev().nth(2).copied();
    let run = steps(fake, maximize()).await;
    assert_eq!(run.fake.logged("grab").len(), 1);
    assert_eq!(run.fake.logged("system:"), [] as [String; 0]);
}

#[tokio::test]
async fn taking_the_mouse_during_a_window_command_stops_the_next_step() {
    let mut fake = with_hand(FakeControls::of(app()));
    fake.grab_at_act = true;
    let run = steps(
        fake,
        vec![system("maximize", None), use_control("Save", "press")],
    )
    .await;
    assert_eq!(run.fake.logged("system:").len(), 1);
    assert_eq!(run.acts(), [] as [String; 0]);
}

#[tokio::test]
async fn taking_the_mouse_right_before_the_pointer_moves_stops_that() {
    // It takes two reads to find it, so the place of the pointer is known.
    let later = with(app(), |nodes| nodes.retain(|node| node.name != "Save"));
    let mut fake = FakeControls::of(later).then("editor", app());
    fake = with_hand(fake.acting(Ok(ActOutcome::Unsupported)));
    fake.grab_at_hit = true;
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert_ne!(run.fake.logged("grab"), [] as [String; 0]);
    assert_eq!(run.fake.logged("move"), [] as [String; 0]);
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn nothing_is_typed_after_a_last_moment_change() {
    // Both happen with the read that finds the keyboard in the field.
    let focused = || typed_field(Ok(ActOutcome::Confirmed)).with_window("mail", "mail");
    let mut other_window = focused();
    other_window.front_after_read = Some((2, "mail".into()));
    let mut grabbed = with_hand(focused());
    grabbed.grab_at_read = Some(2);
    for fake in [other_window, grabbed] {
        let run = steps(fake, vec![fill("File name", "a.txt")]).await;
        assert_eq!(run.acts().len(), 2);
        assert_eq!(run.run.events, [] as [String; 0]);
    }
}

// What a result says.

#[tokio::test]
async fn a_name_that_only_has_the_words_did_not_appear() {
    let longer = with(app(), |nodes| {
        nodes[1].name = "Save as".into();
        nodes[2].name = "Save all".into();
    });
    for (target, state) in [
        ("Save", "appears"),
        ("Save", "enabled"),
        ("Save as file", "appears"),
        ("as", "appears"),
        ("as", "enabled"),
    ] {
        let run = steps(
            FakeControls::of(longer.clone()),
            vec![wait_for(target, state, 200)],
        )
        .await;
        assert!(
            run.outcome(0).contains("Waited 200 ms"),
            "{}",
            run.outcome(0)
        );
    }
    let run = steps(
        FakeControls::of(longer),
        vec![wait_for("Save", "appears", 200)],
    )
    .await;
    assert!(run.prompt().contains("#2 button \"Save as\""));
}

fn truncated(nodes: Vec<ControlNode>) -> WindowControls {
    let mut read = window("editor", nodes);
    read.truncated = true;
    read
}

#[tokio::test]
async fn an_incomplete_read_proves_nothing_gone() {
    let fake = FakeControls::default().then_read("editor", Ok(truncated(app())));
    let run = steps(fake, vec![wait_for("Nowhere", "gone", 200)]).await;
    assert!(!run.outcome(0).contains("confirmed"), "{}", run.outcome(0));
    // The same for a number that only such a read left out.
    let fewer = with(app(), |nodes| nodes.retain(|node| node.name != "Save"));
    let fake = FakeControls::of(app()).then_read("editor", Ok(truncated(fewer)));
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "editor",
        vec![vec![find("save")], vec![wait_for("#2", "gone", 200)]],
    )
    .await;
    assert!(!run.outcome(1).contains("confirmed"), "{}", run.outcome(1));
}

#[tokio::test]
async fn an_incomplete_read_of_the_window_behind_proves_nothing_gone() {
    let mut dialog = app();
    dialog[1].name = "Replace".into();
    dialog[0].role = ControlRole::Dialog;
    let fewer = with(app(), |nodes| nodes.retain(|node| node.name != "Save"));
    let mut fake = FakeControls::of(app())
        .then_read("editor", Ok(truncated(fewer)))
        .then("dialog", dialog);
    fake.front_after_act = Some("dialog".into());
    fake.opens = Some("dialog".into());
    let run = steps(
        fake,
        vec![use_control("Save", "press"), wait_for("Save", "gone", 200)],
    )
    .await;
    assert!(!run.outcome(1).contains("confirmed"), "{}", run.outcome(1));
}

#[tokio::test]
async fn a_number_lost_in_an_incomplete_read_is_not_gone() {
    let mut dialog = app();
    dialog[0].role = ControlRole::Dialog;
    let fewer = with(app(), |nodes| nodes.retain(|node| node.name != "Save"));
    let mut fake = FakeControls::of(app())
        .then_read("editor", Ok(truncated(fewer)))
        .then("dialog", dialog);
    fake.front_after_act = Some("dialog".into());
    fake.opens = Some("dialog".into());
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "editor",
        vec![
            vec![find("save")],
            vec![use_control("Cancel", "press"), wait_for("#2", "gone", 200)],
        ],
    )
    .await;
    assert_eq!(run.acts().len(), 1);
    assert!(!run.outcome(2).contains("confirmed"), "{}", run.outcome(2));
}

/// A window with a menu bar, whose read missed the menu entries in `without`.
fn with_menus(without: &[&str]) -> WindowControls {
    let nodes = with(app(), |nodes| {
        nodes.retain(|node| !without.contains(&node.name.as_str()));
        // Without the menus there is still enough to read.
        nodes.push(node(19, Some(0), ControlRole::Button, "More"));
        let bar = nodes.len();
        nodes.push(node(20, Some(0), ControlRole::MenuBar, ""));
        nodes.push(node(21, Some(bar), ControlRole::MenuItem, "File > Export"));
        if !without.contains(&"File > New") {
            nodes.push(node(22, Some(bar), ControlRole::MenuItem, "File > New"));
        }
    });
    let mut read = window("editor", nodes);
    read.menus_cut = !without.is_empty();
    read
}

#[tokio::test]
async fn a_menu_entry_lost_in_cut_menus_is_not_gone() {
    let gone = |cut: WindowControls, find_it: &'static str, target: String| async move {
        let fake = FakeControls::default()
            .then_read("editor", Ok(with_menus(&[])))
            .then_read("editor", Ok(cut));
        let run = run_batches(
            fake,
            FocusOptions::default(),
            "editor",
            vec![vec![find(find_it)], vec![wait_for(&target, "gone", 200)]],
        )
        .await;
        run.outcome(1).to_owned()
    };
    let entry = format!("#{}", app().len() + 4);
    for target in [entry.as_str(), "File > New", "New"] {
        let outcome = gone(with_menus(&["File > New"]), "new", target.into()).await;
        assert!(!outcome.contains("confirmed"), "{target}: {outcome}");
        assert!(outcome.contains("menus"), "{target}: {outcome}");
    }
    // A control of the window itself was there to be read.
    let outcome = gone(with_menus(&["File > New", "Save"]), "save", "#2".into()).await;
    assert!(outcome.contains("confirmed"), "{outcome}");
}

/// What `wait_for` gone says when the window is read like this, one read
/// after the other, after these steps.
async fn gone_after(
    reads: Vec<WindowControls>,
    first: Vec<Vec<(&str, serde_json::Value)>>,
    target: &str,
) -> String {
    let fake = reads
        .into_iter()
        .fold(FakeControls::default(), |fake, read| {
            fake.then_read("editor", Ok(read))
        });
    let steps = first.iter().map(Vec::len).sum();
    let mut batches = first;
    batches.push(vec![wait_for(target, "gone", 400)]);
    let run = run_batches(fake, FocusOptions::default(), "editor", batches).await;
    run.outcome(steps).to_owned()
}

#[tokio::test]
async fn a_named_control_of_the_window_is_gone_though_menus_are_cut() {
    let all = || with_menus(&[]);
    let cut = || with_menus(&["File > New", "Save"]);
    for (reads, first) in [
        // Found earlier in this wait, in the map, and by an earlier step.
        (vec![all(), cut()], vec![]),
        (vec![all(), cut()], vec![vec![find("help")]]),
        (
            vec![all(), all(), cut()],
            vec![vec![use_control("Save", "press")], vec![find("help")]],
        ),
    ] {
        let outcome = gone_after(reads, first, "Save").await;
        assert!(
            outcome.contains("confirmed: #2, which had that name"),
            "{outcome}"
        );
    }
    // Nothing says that this was ever in the window itself.
    let outcome = gone_after(vec![cut()], vec![], "Save").await;
    assert!(!outcome.contains("confirmed"), "{outcome}");
}

#[tokio::test]
async fn a_menu_entry_that_went_once_is_not_gone_when_menus_are_cut() {
    // It went in a complete read and can have come back since.
    let mut without = with_menus(&["File > New"]);
    without.menus_cut = false;
    let reads = vec![
        with_menus(&[]),
        without.clone(),
        without,
        with_menus(&["File > New"]),
    ];
    let first = vec![vec![use_control("File > New", "press")]];
    let outcome = gone_after(reads, first, "File > New").await;
    assert!(!outcome.contains("confirmed"), "{outcome}");
}

#[tokio::test]
async fn a_control_that_went_in_another_window_says_nothing_about_this_one() {
    let mut without = with_menus(&["Save"]);
    without.menus_cut = false;
    let fake = FakeControls::default()
        .then_read("editor", Ok(with_menus(&[])))
        .then_read("editor", Ok(without));
    let mut cut = with_menus(&["Save"]);
    cut.window_id = "mail".into();
    let fake = fake.then_read("mail", Ok(cut)).with_window("mail", "mail");
    let batches = vec![
        vec![use_control("Save", "press")],
        vec![
            ("focus_window", json!({"window_id": "mail"})),
            wait_for("Save", "gone", 200),
        ],
    ];
    let run = run_batches(fake, FocusOptions::default(), "editor", batches).await;
    assert!(run.outcome(0).contains("pressed #2"));
    let outcome = run.outcome(2);
    assert!(outcome.contains("menus"), "{outcome}");
}

#[tokio::test]
async fn a_name_that_a_menu_entry_has_by_now_is_not_gone_with_the_menus() {
    let named = |with_button: bool, without: &[&str]| {
        let mut read = with_menus(without);
        if with_button {
            read.nodes[1].name = "New".into();
        }
        read
    };
    let reads = vec![
        named(true, &["File > New"]),
        named(false, &["Save"]),
        named(false, &["File > New", "Save"]),
    ];
    let first = vec![vec![find("help")], vec![find("help")]];
    let outcome = gone_after(reads, first, "New").await;
    assert!(!outcome.contains("confirmed"), "{outcome}");
    assert!(outcome.contains("menus"), "{outcome}");
}

#[tokio::test]
async fn any_more_is_only_said_of_what_was_seen() {
    let run = steps(
        FakeControls::of(app()),
        vec![wait_for("Nowhere", "gone", 200)],
    )
    .await;
    assert_eq!(run.outcome(0), "executed: confirmed: it is not there");
    let more = with(app(), |nodes| {
        nodes.push(node(9, Some(0), ControlRole::Button, "More"));
    });
    let fewer = with(more.clone(), |nodes| {
        nodes.retain(|node| node.name != "Save");
    });
    let fake = FakeControls::of(more).then("editor", fewer);
    let run = steps(fake, vec![wait_for("Save", "gone", 900)]).await;
    assert_eq!(
        run.outcome(0),
        "executed: confirmed: it is not there any more"
    );
}

#[tokio::test]
async fn gone_needs_controls_and_not_only_a_picture() {
    let mut fake = game();
    fake.reads = Arc::default();
    let fake = fake.then_read("editor", Err("busy".into()));
    let run = steps(fake, vec![wait_for("Nowhere", "gone", 200)]).await;
    assert!(run.outcome(0).contains("could not be read"));
}

#[tokio::test]
async fn successful_results_hold_no_names() {
    let fake = FakeControls::of(app())
        .acting(Ok(ActOutcome::Confirmed))
        .acting(Ok(ActOutcome::Unsupported));
    let run = steps(
        fake,
        vec![
            fill("File name", "a.txt"),
            use_control("Save", "press"),
            wait_for("Cancel", "appears", 200),
            wait_for("Cancel", "enabled", 200),
            click_on("Help"),
        ],
    )
    .await;
    assert_eq!(run.outcome(0), "executed: confirmed: filled #6");
    assert_eq!(run.outcome(1), "executed: sent: clicked #2");
    assert_eq!(run.outcome(2), "executed: confirmed: #3 is there");
    assert_eq!(run.outcome(3), "executed: confirmed: #3 can be used");
    for row in &run.run.summary.rows {
        let outcome = row.outcome.as_deref().unwrap();
        for name in ["File name", "Save", "Cancel", "Help"] {
            assert!(!outcome.contains(name), "{outcome}");
        }
    }
    // The model still gets them.
    assert!(run.prompt().contains("#6 edit \"File name\""));
}

#[tokio::test]
async fn a_word_in_an_error_does_not_decide_what_happened() {
    let error = "that control is unknown to the app";
    let fake = FakeControls::of(app()).acting(Err(error.into()));
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert!(
        run.outcome(0).contains("Nothing was done"),
        "{}",
        run.outcome(0)
    );
}

#[tokio::test]
async fn nothing_is_typed_into_a_field_that_turned_into_a_password() {
    let secret = with(app(), |nodes| {
        nodes[5].focused = true;
        nodes[5].password = true;
    });
    let fake = FakeControls::of(app())
        .then("editor", secret)
        .acting(Ok(ActOutcome::Unsupported))
        .acting(Ok(ActOutcome::Confirmed));
    let run = steps(fake, vec![fill("File name", "a.txt")]).await;
    assert_eq!(run.acts().len(), 2);
    assert_eq!(run.run.events, [] as [String; 0]);
}

#[tokio::test]
async fn the_text_of_a_password_field_is_never_confirmed() {
    let secret = with(app(), |nodes| {
        nodes[5].password = true;
        nodes[5].value = Some("draft".into());
    });
    let run = steps(
        FakeControls::of(secret),
        vec![has_text("File name", "draft")],
    )
    .await;
    assert!(run.outcome(0).contains("never read"));
}

#[tokio::test]
async fn a_value_from_before_the_typing_confirms_nothing() {
    let field = |value: Option<&str>| {
        with(app(), |nodes| {
            nodes[5].focused = true;
            nodes[5].value = value.map(Into::into);
        })
    };
    let fake = FakeControls::of(field(Some("a.txt")))
        .then("editor", field(None))
        .acting(Ok(ActOutcome::Unsupported))
        .acting(Ok(ActOutcome::Confirmed));
    let run = steps(fake, vec![fill("File name", "a.txt")]).await;
    assert!(run
        .outcome(0)
        .starts_with("executed: sent: typed, not confirmed"));
}

#[tokio::test]
async fn a_control_without_a_height_is_not_clicked() {
    let flat = with(app(), |nodes| nodes[1].bounds.height = 0);
    let fake = FakeControls::of(flat).acting(Ok(ActOutcome::Unsupported));
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn an_answer_about_another_window_is_not_used() {
    let fake = FakeControls::default().then_read("editor", Ok(window("mail", app())));
    let run = steps(fake, vec![find("save")]).await;
    assert!(run.outcome(0).contains("another window was read"));
}

#[tokio::test]
async fn a_turn_no_user_started_starts_no_controls() {
    let fake = FakeControls::of(app());
    let options = FocusOptions {
        unattended: true,
        ..FocusOptions::default()
    };
    let run = run_batches(fake, options, "editor", vec![vec![find("save")]]).await;
    // Only asked whether the tools can be offered.
    assert_eq!(run.fake.starts.load(Ordering::SeqCst), 1);
    assert_eq!(run.fake.log.lock().unwrap().len(), 0);
}

// The last check before a direct use.

fn guarded() -> crate::agent_safety::LiveSafety {
    let options = FocusOptions {
        controls: Some(FakeControls::of(app())),
        always_allow_input: true,
        ..FocusOptions::default()
    };
    let desktop = FocusDesktop::new(true, "editor", options);
    crate::agent_safety::LiveSafety::new(Arc::new(desktop)).unwrap()
}

fn filling(text: &str) -> ToolCall {
    ToolCall::UseControl {
        target: "#6".into(),
        action: hamnava_agent::ControlAction::Fill,
        text: Some(text.into()),
    }
}

#[tokio::test]
async fn a_secret_is_not_filled_in() {
    let safety = guarded();
    let secret = filling("sk-ant-api03-abcdefghijklmnop");
    let refused = safety
        .guard_control(&secret, Some("editor"))
        .await
        .unwrap_err();
    assert!(refused.starts_with("Blocked"), "{refused}");
    safety
        .guard_control(&filling("a"), Some("editor"))
        .await
        .unwrap();
}

#[tokio::test]
async fn direct_uses_count_against_the_rate_limit() {
    let safety = guarded();
    let mut made = 0;
    while made < 20
        && safety
            .guard_control(&filling("a"), Some("editor"))
            .await
            .is_ok()
    {
        made += 1;
    }
    assert!((1..20).contains(&made), "{made}");
}

// Filling a field that only takes typing.

fn field(change: impl Fn(&mut ControlNode)) -> Vec<ControlNode> {
    with(app(), |nodes| {
        nodes[5].focused = true;
        change(&mut nodes[5]);
    })
}

/// A field that cannot be filled directly and answers `focus` to a focus.
fn typed_field(focus: Result<ActOutcome, String>) -> FakeControls {
    FakeControls::of(field(|_| {}))
        .acting(Ok(ActOutcome::Unsupported))
        .acting(focus)
}

fn keys(run: &Run) -> Vec<&String> {
    let all = run.run.events.iter();
    all.filter(|event| event.starts_with("editor:")).collect()
}

#[tokio::test]
async fn a_field_gets_the_keyboard_from_the_platform_before_typing() {
    let run = steps(
        typed_field(Ok(ActOutcome::Confirmed)),
        vec![fill("File name", "a.txt")],
    )
    .await;
    assert_eq!(
        run.acts(),
        [
            "act:editor:Fill:File name:Some(\"a.txt\")",
            "act:editor:Focus:File name:None"
        ]
    );
    assert_eq!(keys(&run), [&typed_over(), "editor:a.txt"]);
    // The pointer is not needed.
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn nothing_is_typed_without_a_confirmed_focus() {
    for focus in [
        Ok(ActOutcome::Sent),
        Ok(ActOutcome::Unsupported),
        Err("that control is not there any more".into()),
        Err(UNKNOWN.into()),
    ] {
        // The read says that the field is focused; that is not enough.
        let run = steps(typed_field(focus), vec![fill("File name", "a.txt")]).await;
        assert_eq!(keys(&run), [] as [&String; 0]);
        assert_eq!(run.clicks(), 0);
        assert!(
            run.outcome(0).contains("Nothing was typed"),
            "{}",
            run.outcome(0)
        );
    }
}

#[tokio::test]
async fn a_field_behind_another_window_does_not_get_the_keyboard() {
    for front in ["mail", "privileged"] {
        let mut fake = with_mail()
            .acting(Ok(ActOutcome::Unsupported))
            .acting(Ok(ActOutcome::Confirmed));
        fake.front_after_act = Some(front.into());
        let run = steps(fake, vec![fill("File name", "a.txt")]).await;
        // The direct way was tried, and nothing after it.
        assert_eq!(run.acts().len(), 1, "{:?}", run.acts());
        assert_eq!(run.run.events, [] as [String; 0]);
    }
}

/// A list with a button and a field in each row. The system keeps the
/// elements when it uses the rows for other entries.
fn rows(names: [&str; 2]) -> Vec<ControlNode> {
    let mut nodes = app();
    nodes.truncate(1);
    nodes.push(node(10, Some(0), ControlRole::List, "People"));
    for (key, name) in [20, 30].into_iter().zip(names) {
        let row = nodes.len();
        nodes.push(node(key, Some(1), ControlRole::ListItem, name));
        nodes.push(node(key + 1, Some(row), ControlRole::Button, "Delete"));
        nodes.push(node(key + 2, Some(row), ControlRole::Edit, "Note"));
        nodes[row + 2].focused = key == 20;
    }
    nodes
}

/// A use of the button or field in the first row, which is another entry by
/// the time the direct way has failed.
async fn in_a_recycled_row(what: &str, step: (&str, Option<&str>)) -> Run {
    let fake = FakeControls::of(rows(["Anna", "Bob"]))
        .then("editor", rows(["Anna", "Bob"]))
        .then("editor", rows(["Carl", "Dora"]))
        .acting(Ok(ActOutcome::Unsupported))
        .acting(Ok(ActOutcome::Confirmed));
    // The first row's controls come first.
    let id = if what == "Delete" { "#4" } else { "#5" };
    let call = json!({"target": id, "action": step.0, "text": step.1});
    run_batches(
        fake,
        FocusOptions::default(),
        "editor",
        vec![vec![find(what)], vec![("use_control", call)]],
    )
    .await
}

#[tokio::test]
async fn a_recycled_row_gets_no_click_and_no_text() {
    let run = in_a_recycled_row("Delete", ("press", None)).await;
    assert_eq!(run.acts(), ["act:editor:Press:Delete:None"]);
    assert_eq!(run.fake.logged("move"), [] as [String; 0]);
    assert_eq!(run.clicks(), 0);
    let run = in_a_recycled_row("Note", ("fill", Some("a.txt"))).await;
    assert_eq!(run.acts().len(), 2, "{}", run.outcome(1));
    assert_eq!(keys(&run), [] as [&String; 0]);
}

#[tokio::test]
async fn nothing_is_typed_into_a_field_that_was_renamed() {
    let now = field(|field| field.name = "Password hint".into());
    let fake = typed_field(Ok(ActOutcome::Confirmed)).then("editor", now);
    let run = steps(fake, vec![fill("File name", "a.txt")]).await;
    assert_eq!(run.acts().len(), 2);
    assert_eq!(keys(&run), [] as [&String; 0]);
}

#[tokio::test]
async fn typing_is_confirmed_only_by_the_field_itself() {
    let typed = field(|field| field.value = Some("a.txt".into()));
    // An editor shows its text in a control inside it.
    let mut inside = field(|_| {});
    let mut line = inside[5].clone();
    line.key = ControlKey(vec![70]);
    line.parent = Some(5);
    line.role = ControlRole::Text;
    line.name = "a.txt".into();
    line.focused = false;
    inside.push(line);
    for (after, result) in [
        (typed, "executed: confirmed: filled #6"),
        (inside, "executed: sent: typed, not confirmed: #6"),
        (field(|_| {}), "executed: sent: typed, not confirmed: #6"),
    ] {
        let fake = typed_field(Ok(ActOutcome::Confirmed))
            .then("editor", field(|_| {}))
            .then("editor", after);
        let run = steps(fake, vec![fill("File name", "a.txt")]).await;
        assert_eq!(keys(&run).len(), 2);
        assert_eq!(run.outcome(0), result);
    }
}

#[tokio::test]
async fn a_control_that_changed_before_the_click_gets_none() {
    let renamed = with(app(), |nodes| nodes[1].name = "Delete account".into());
    let disabled = with(app(), |nodes| nodes[1].enabled = false);
    for now in [renamed, disabled] {
        // By its number and by its name; all are at the same place.
        for target in ["#2", "Save"] {
            let fake = FakeControls::of(app())
                .then("editor", app())
                .then("editor", now.clone())
                .acting(Ok(ActOutcome::Unsupported));
            let run = run_batches(
                fake,
                FocusOptions::default(),
                "editor",
                vec![vec![find("save")], vec![use_control(target, "press")]],
            )
            .await;
            assert_eq!(run.acts(), ["act:editor:Press:Save:None"]);
            assert_eq!(run.fake.logged("move"), [] as [String; 0]);
            assert_eq!(run.clicks(), 0);
        }
    }
}

/// A window whose menu bar has most of what can be used in it.
fn classic(without: &[&str]) -> WindowControls {
    let mut nodes = vec![
        node(1, None, ControlRole::Window, "Notes"),
        node(2, Some(0), ControlRole::Edit, "Note"),
        node(3, Some(0), ControlRole::Button, "Minimise"),
        node(4, Some(0), ControlRole::Button, "Maximise"),
        node(5, Some(0), ControlRole::Button, "Close"),
        node(6, Some(0), ControlRole::MenuBar, ""),
        node(7, Some(5), ControlRole::MenuItem, "File > Save"),
        node(8, Some(5), ControlRole::MenuItem, "File > Print"),
    ];
    nodes.retain(|node| !without.contains(&node.name.as_str()));
    window("editor", nodes)
}

/// What the window draws itself, as a picture of it shows.
fn drawn(line: &str) -> Vec<ControlNode> {
    let mut line = node(1, None, ControlRole::Text, line);
    line.origin = hamnava_platform::ControlOrigin::RecognisedText;
    vec![line]
}

async fn classic_wait(
    text: Option<Vec<ControlNode>>,
    reads: Vec<WindowControls>,
    target: &str,
) -> Run {
    let mut fake = reads
        .into_iter()
        .fold(FakeControls::default(), |fake, read| {
            fake.then_read("editor", Ok(read))
        });
    fake.text = text;
    let batches = vec![vec![wait_for(target, "gone", 400)]];
    run_batches(fake, FocusOptions::default(), "editor", batches).await
}

#[tokio::test]
async fn without_a_picture_a_complete_read_says_what_is_gone() {
    // This one was there, and its window was read whole.
    let run = classic_wait(
        None,
        vec![classic(&[]), classic(&["File > Print"])],
        "File > Print",
    )
    .await;
    let gone = "confirmed: it is not there any more";
    assert!(run.outcome(0).contains(gone), "{}", run.outcome(0));
    // This one may be drawn by the window, which nobody could look at.
    let run = classic_wait(None, vec![classic(&[])], "Loading").await;
    let outcome = run.outcome(0);
    assert!(
        outcome.contains("executed: no such control is there"),
        "{outcome}"
    );
    assert!(!outcome.contains("confirmed"), "{outcome}");
}

#[tokio::test]
async fn without_a_picture_an_incomplete_read_says_nothing() {
    for is_cut in [false, true] {
        let mut last = classic(&["Close"]);
        last.truncated = is_cut;
        last.menus_cut = !is_cut;
        let run = classic_wait(None, vec![last], "Loading").await;
        let outcome = run.outcome(0);
        assert!(outcome.contains("failed"), "{outcome}");
    }
    // Too little of this window can be read to say anything without a picture.
    let run = classic_wait(
        None,
        vec![classic(&["File > Save", "File > Print"])],
        "Loading",
    )
    .await;
    let outcome = run.outcome(0);
    assert!(outcome.contains("could not be read"), "{outcome}");
}

#[tokio::test]
async fn what_a_window_draws_is_looked_for_in_its_picture() {
    let run = classic_wait(Some(drawn("Loading")), vec![classic(&[])], "Loading").await;
    assert!(run.outcome(0).contains("still there"), "{}", run.outcome(0));
    let run = classic_wait(Some(Vec::new()), vec![classic(&[])], "Loading").await;
    let outcome = run.outcome(0);
    assert!(outcome.contains("not seen in the window"), "{outcome}");
}

#[tokio::test]
async fn what_was_seen_in_a_picture_is_not_gone_when_there_is_none() {
    let mut fake = FakeControls::default().then_read("editor", Ok(classic(&[])));
    fake.text = Some(drawn("Loading"));
    fake.one_picture = true;
    let batches = vec![vec![wait_for("Loading", "gone", 400)]];
    let run = run_batches(fake, FocusOptions::default(), "editor", batches).await;
    let outcome = run.outcome(0);
    assert!(run.fake.logged("text:").len() > 1);
    assert!(outcome.contains("could not be read"), "{outcome}");
}

#[tokio::test]
async fn a_classic_window_is_used_by_name_and_seen_in_words_and_in_a_picture() {
    let fake = FakeControls::default()
        .then_read("editor", Ok(classic(&[])))
        .then_read("editor", Ok(classic(&[])))
        .then_read("editor", Ok(classic(&["File > Save"])));
    let run = run_batches(
        fake,
        capturing(),
        "editor",
        vec![
            vec![find("save")],
            vec![
                use_control("File > Save", "press"),
                wait_for("File > Save", "gone", 400),
            ],
        ],
    )
    .await;
    assert_eq!(run.acts(), ["act:editor:Press:File > Save:None"]);
    assert_eq!(run.clicks(), 0);
    assert!(run.outcome(1).contains("sent: pressed #7"));
    let gone = "confirmed: it is not there any more";
    assert!(run.outcome(2).contains(gone), "{}", run.outcome(2));
    let prompt = run.prompt();
    let (_, view) = prompt.split_once("Screen now:").expect("a view");
    assert!(
        view.contains("#8 menu item") && view.contains("\"Note\""),
        "{view}"
    );
    assert!(run.run.mock.last_request().unwrap().image.is_some());
}

#[tokio::test]
async fn looking_keeps_the_controls_of_a_classic_window_with_its_picture() {
    let fake = FakeControls::default().then_read("editor", Ok(classic(&[])));
    let run = run_batches(fake, capturing(), "editor", vec![vec![find("save")]]).await;
    assert!(run.prompt().contains("Screen now:"));
    // The controls alone would look like all there is.
    assert!(run.run.mock.last_request().unwrap().image.is_some());
}

/// Opens a program that shows `id`, a window of `app_name`.
async fn launching(
    app_id: &str,
    app_name: &str,
    later: Vec<Vec<(&'static str, serde_json::Value)>>,
) -> Run {
    let mut fake = FakeControls::of(app())
        .then("new", app())
        .with_window("new", app_name);
    fake.front_after_launch = Some("new".into());
    let open = ("open_application", json!({"app_id": app_id}));
    let mut batches = later;
    batches[0].insert(0, open);
    run_batches(fake, native(), "editor", batches).await
}

#[tokio::test]
async fn a_program_with_another_name_is_looked_at_and_then_used() {
    for (id, name) in [
        ("calc", "ApplicationFrameHost"),
        ("wt", "WindowsTerminal"),
        ("com.google.Chrome", "Google Chrome"),
        ("com.apple.systempreferences", "System Settings"),
    ] {
        // It can be waited for, which does not make it the one to use.
        let run = launching(
            id,
            name,
            vec![
                vec![
                    wait_for("Save", "appears", 2_500),
                    use_control("Save", "press"),
                ],
                vec![use_control("Save", "press")],
            ],
        )
        .await;
        let outcome = run.outcome(1);
        assert!(outcome.contains("confirmed"), "{id}: {outcome}");
        let outcome = run.outcome(2);
        assert!(outcome.contains("look at it first"), "{id}: {outcome}");
        assert_eq!(run.acts(), ["act:new:Press:Save:None"], "{id}");
    }
}

#[tokio::test]
async fn a_program_that_did_not_come_up_is_never_waited_for_in_the_old_window() {
    let mut fake = FakeControls::of(app());
    fake.front_after_launch = None;
    let run = run_batches(
        fake,
        native(),
        "editor",
        vec![
            vec![
                ("open_application", json!({"app_id": "calc"})),
                wait_for("Save", "appears", 200),
            ],
            vec![use_control("Save", "press")],
        ],
    )
    .await;
    let outcome = run.outcome(1);
    assert!(outcome.contains("has not come to the front"), "{outcome}");
    assert!(!outcome.contains("wait_for"), "{outcome}");
    // It was in front all along, perhaps. Once seen, it can be used.
    assert_eq!(run.acts(), ["act:editor:Press:Save:None"]);
}
