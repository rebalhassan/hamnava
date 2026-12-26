use std::collections::VecDeque;

const MAX_MESSAGES: usize = 10;

#[derive(Default)]
pub struct ConversationHistory {
    messages: VecDeque<String>,
}

impl ConversationHistory {
    pub(crate) fn push_exchange(&mut self, mut user: String, mut assistant: String) {
        user.insert_str(0, "User: ");
        assistant.insert_str(0, "Assistant: ");
        self.messages.push_back(user);
        self.messages.push_back(assistant);
        while self.messages.len() > MAX_MESSAGES {
            self.messages.pop_front();
        }
    }

    pub(crate) fn prompt_with(&self, current_user: &str) -> String {
        let mut prompt = self.messages.iter().cloned().collect::<Vec<_>>().join("\n");
        if !prompt.is_empty() {
            prompt.push('\n');
        }
        prompt.push_str("User: ");
        prompt.push_str(current_user);
        prompt
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.messages.len()
    }
}

#[cfg(test)]
mod tests {
    use super::ConversationHistory;

    #[test]
    fn formats_prior_turns_and_retains_only_the_latest_ten_messages() {
        let mut history = ConversationHistory::default();
        for index in 0..6 {
            history.push_exchange(format!("user {index}"), format!("assistant {index}"));
        }

        let prompt = history.prompt_with("current user");
        assert!(!prompt.contains("user 0"));
        assert!(!prompt.contains("assistant 0"));
        assert!(prompt.contains("User: user 1"));
        assert!(prompt.contains("Assistant: assistant 5"));
        assert!(prompt.ends_with("User: current user"));
        assert_eq!(history.len(), 10);
    }
}
