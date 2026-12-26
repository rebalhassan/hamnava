// Included inside agent_run::tests so fixtures stay test-only.
mod safety_driver_tests {
    use super::*;
    use hamnava_platform::InputSensitivity;

    pub(super) struct ChangingProvider {
        pub inner: Arc<MockProvider>,
        pub foreground: Arc<Mutex<String>>,
    }
    #[async_trait]
    impl Provider for ChangingProvider {
        fn id(&self) -> ProviderId { self.inner.id() }
        fn capabilities(&self) -> hamnava_llm::Capabilities { self.inner.capabilities() }
        fn data_leaves_device(&self) -> bool { self.inner.data_leaves_device() }
        async fn complete(&self, request: hamnava_llm::ChatRequest) -> Result<futures_util::stream::BoxStream<'static, Result<hamnava_llm::ChatEvent, hamnava_llm::ProviderError>>, hamnava_llm::ProviderError> {
            let response = self.inner.complete(request).await?;
            // The network/model boundary is the only simulated component: real
            // classification, driver, injection adapter and encrypted ledger run.
            *self.foreground.lock().unwrap() = "privileged".into();
            Ok(response)
        }
    }

    #[tokio::test]
    async fn foreground_changed_during_model_planning_is_classified_from_fresh_context() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { change_foreground_in_plan: true, ..FocusOptions::default() }, typing("hello")).await;
        assert_eq!(events.len(), 0);
        assert_eq!(summary.rows[0].class, hamnava_agent::PolicyClass::Blocked);
        summary.verified.unwrap();
    }

    fn typing(text: &str) -> Vec<MockResponse> {
        vec![call("type_text", serde_json::json!({"text": text})), call("done", serde_json::json!({"summary":"finished"}))]
    }
    fn no_typing(events: &[String]) -> bool { !events.iter().any(|event| event.starts_with("editor:")) }

    #[tokio::test]
    async fn native_password_property_blocks_even_with_an_ordinary_title() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::Password), ..FocusOptions::default() }, typing("hello")).await;
        assert_eq!(events.len(), 0);
        assert_eq!(summary.rows[0].class, hamnava_agent::PolicyClass::Blocked);
        summary.verified.unwrap();
    }
    #[tokio::test]
    async fn unknown_native_field_cannot_be_approved_into_keyboard_execution() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::Unknown), ..FocusOptions::default() }, typing("hello")).await;
        assert_eq!(events.len(), 0);
        assert!(summary.rows[0].outcome.as_deref().unwrap().contains("Cannot verify"));
    }
    #[tokio::test]
    async fn native_timeout_fails_closed_in_the_actual_driver() {
        let (_, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::NonPassword), slow_inspection: true, ..FocusOptions::default() }, typing("hello")).await;
        assert_eq!(events.len(), 0);
    }
    #[tokio::test]
    async fn verified_native_editor_still_types_after_the_approval_card_takes_focus() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::NonPassword), ..FocusOptions::default() }, typing("hello")).await;
        assert_eq!(events, ["focus:editor", "editor:hello"]);
        summary.verified.unwrap();
    }
    #[tokio::test]
    async fn password_property_changed_during_approval_blocks_after_restoration() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::NonPassword), after_approval: Some(InputSensitivity::Password), ..FocusOptions::default() }, typing("hello")).await;
        assert!(no_typing(&events));
        assert!(summary.rows[0].outcome.as_deref().unwrap().contains("Blocked before execution"));
    }
    #[tokio::test]
    async fn sensitive_foreground_taking_over_during_approval_is_not_restored_away() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { changed_foreground: Some("password".into()), ..FocusOptions::default() }, typing("hello")).await;
        assert_eq!(events.len(), 0);
        assert!(summary.rows[0].outcome.as_deref().unwrap().contains("blocked at approval"));
    }
    #[tokio::test]
    async fn native_focused_element_change_during_final_verification_injects_nothing() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::NonPassword), change_focus_on_final_check: true, ..FocusOptions::default() }, typing("hello")).await;
        assert!(no_typing(&events));
        assert!(summary.rows[0].outcome.as_deref().unwrap().contains("changed during verification"));
    }
    #[tokio::test]
    async fn approval_cannot_authorize_typing_into_a_different_non_password_field() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::NonPassword), change_field_during_approval: true, ..FocusOptions::default() }, typing("hello")).await;
        assert!(no_typing(&events));
        assert!(summary.rows[0].outcome.as_deref().unwrap().contains("Focused input changed"));
    }
    #[tokio::test]
    async fn pointer_input_cannot_bypass_password_checks_behind_the_approval_card() {
        let responses = vec![call("click", serde_json::json!({"u":0.5,"v":0.5,"monitor":"0","button":"left","count":"1"})), call("done", serde_json::json!({"summary":"finished"}))];
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::NonPassword), after_approval: Some(InputSensitivity::Password), ..FocusOptions::default() }, responses).await;
        assert!(!events.iter().any(|event| event == "native-click"));
        assert!(summary.rows[0].outcome.as_deref().unwrap().contains("Blocked before execution"));
    }
    #[tokio::test]
    async fn zero_distance_drag_cannot_bypass_five_click_budget_in_the_actual_driver() {
        let mut responses = Vec::new();
        // Distinct spots, so the repeated-plan guard does not stop the run first.
        for i in 0..5 { responses.push(call("click", serde_json::json!({"u":0.5,"v":0.1f64.mul_add(f64::from(i), 0.1),"monitor":"0","button":"left","count":"1"}))); }
        responses.push(call("drag", serde_json::json!({"from_u":0.5,"from_v":0.5,"to_u":0.5,"to_v":0.5,"monitor":"0"})));
        responses.push(call("done", serde_json::json!({"summary":"finished"})));
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { native: Some(InputSensitivity::NonPassword), ..FocusOptions::default() }, responses).await;
        assert_eq!(events.iter().filter(|event| *event == "native-click").count(), 5);
        assert!(!events.iter().any(|event| event == "native-button-down"));
        assert_eq!(summary.rows[5].class, hamnava_agent::PolicyClass::Blocked);
        summary.verified.unwrap();
    }
    #[tokio::test]
    async fn projected_201_character_call_is_blocked_without_partial_typing() {
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions::default(), typing(&"x".repeat(201))).await;
        assert_eq!(events.len(), 0);
        assert_eq!(summary.rows[0].class, hamnava_agent::PolicyClass::Blocked);
    }
    #[tokio::test]
    async fn partial_native_failure_still_consumes_the_reserved_budget() {
        let responses = vec![
            call("type_text", serde_json::json!({"text":"x".repeat(200)})),
            call("type_text", serde_json::json!({"text":"y"})),
            call("done", serde_json::json!({"summary":"finished"})),
        ];
        let (summary, events) = drive_focus(true, true, "editor", FocusOptions { partial_failure: true, ..FocusOptions::default() }, responses).await;
        assert_eq!(events.iter().filter(|event| event.starts_with("editor:")).count(), 1);
        assert!(summary.rows[0].outcome.as_deref().unwrap().contains("partial native emission"));
        assert_eq!(summary.rows[1].class, hamnava_agent::PolicyClass::Blocked);
        summary.verified.unwrap();
    }
    #[tokio::test]
    async fn denied_calls_do_not_consume_a_later_calls_typing_budget() {
        // Both 200-character calls must reach confirmation and be rejected, not turn
        // into a rate-limit block after the first rejection.
        let responses = vec![
            call("type_text", serde_json::json!({"text":"x".repeat(200)})),
            call("type_text", serde_json::json!({"text":"y".repeat(200)})),
            call("done", serde_json::json!({"summary":"finished"})),
        ];
        let (summary, events) = drive_focus(false, true, "editor", FocusOptions::default(), responses).await;
        assert_eq!(events.len(), 0);
        assert_eq!(summary.rows[0].outcome.as_deref(), Some("rejected by user"));
        assert_eq!(summary.rows[1].outcome.as_deref(), Some("rejected by user"));
    }
}
