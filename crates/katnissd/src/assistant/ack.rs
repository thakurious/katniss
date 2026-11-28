//! The acknowledgement she says at once, built locally with no model (A17.11 part 3): "On it." / "Checking Slack." /
//! "Looking for Robin's messages." The verb comes from the app or thing the request names, and the first name of a person
//! the cleanup found. The fast path skips it and just does the thing.

/// What she says straight away for `text` (the cleaned request). `people` are the names she knows; `n` varies the
/// plain answer from turn to turn so she doesn't sound like a recording.
pub fn ack(text: &str, people: &[String], n: usize) -> String {
    let t = format!(" {} ", text.to_lowercase());
    let has = |words: &[&str]| words.iter().any(|w| t.contains(&format!(" {w}")));
    let person = people.iter().find_map(|p| {
        let first = p.split_whitespace().next()?;
        (first.chars().count() >= 3 && t.contains(&format!(" {} ", first.to_lowercase())))
            .then(|| first.to_string())
    });
    if has(&["slack", "message", "dm", "messages"]) {
        return match person {
            Some(p)
                if has(&["send", "tell", "message", "dm", "ask"])
                    && !has(&["messages", "did", "what"]) =>
            {
                format!("Okay, a message for {p}.")
            }
            Some(p) => format!("Looking for {p}'s messages."),
            None => "Checking Slack.".into(),
        };
    }
    if has(&["jira", "ticket", "sprint", "issue", "issues", "story"]) {
        return "Looking at Jira.".into();
    }
    if has(&["mail", "email", "inbox"]) {
        return "Checking your mail.".into();
    }
    if has(&["meeting", "call", "standup"]) {
        return "Looking at your meetings.".into();
    }
    if has(&["daybook", "yesterday", "today's"]) && !has(&["task", "todo"]) {
        return "Checking your day.".into();
    }
    if has(&["todo", "todos", "task", "tasks", "plate"]) {
        return "Checking your todos.".into();
    }
    if let Some(p) = person {
        return format!("Looking for {p}.");
    }
    ["On it.", "One moment.", "Let me check."][n % 3].into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn she_names_what_she_is_about_to_look_at() {
        let people = vec!["Jazer Ross".to_string(), "Robin Stone".to_string()];
        assert_eq!(
            ack(
                "send a message to Jazer on Slack with today's Daybook",
                &people,
                0
            ),
            "Okay, a message for Jazer."
        );
        assert_eq!(
            ack("did Robin send me anything on Slack today", &people, 0),
            "Looking for Robin's messages."
        );
        assert_eq!(ack("what's in the sprint", &people, 0), "Looking at Jira.");
        assert_eq!(
            ack(
                "mark the task for the authentication feature done",
                &people,
                0
            ),
            "Checking your todos."
        );
        assert_eq!(
            ack("what's on my plate today?", &people, 0),
            "Checking your todos."
        );
        assert_eq!(ack("is anything stuck", &people, 1), "One moment.");
    }
}
