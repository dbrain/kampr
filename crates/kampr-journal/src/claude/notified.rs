use super::running::tagged;

const OPEN: &str = "<task-notification>";

/// The tasks a prompt Claude submitted to itself says are over (#656), and whether each ended well.
/// A prompt that only quotes a notification is the operator's and says nothing.
pub fn over(prompt: &str) -> Vec<(String, bool)> {
    if !prompt.trim_start().starts_with(OPEN) {
        return Vec::new();
    }
    prompt
        .split(OPEN)
        .filter_map(|one| {
            let ok = ended_well(&tagged(one, "status")?)?;
            Some((tagged(one, "task-id")?, ok))
        })
        .collect()
}

/// `None` for a status that is not an end.
pub fn ended_well(status: &str) -> Option<bool> {
    match status {
        "completed" => Some(true),
        "failed" | "killed" | "stopped" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::over;

    #[test]
    fn a_prompt_that_is_notifications_names_each_task_that_ended() {
        let one = |id: &str, status: &str| {
            format!(
                "<task-notification>\n<task-id>{id}</task-id>\n<status>{status}</status>\n</task-notification>\n"
            )
        };
        let cases = [
            (one("b1", "completed"), vec![("b1".to_string(), true)]),
            (one("b1", "killed"), vec![("b1".to_string(), false)]),
            (one("b1", "running"), vec![]),
            (
                one("b1", "completed") + &one("b2", "failed"),
                vec![("b1".to_string(), true), ("b2".to_string(), false)],
            ),
            (format!("why {}", one("b1", "completed")), vec![]),
        ];
        for (prompt, want) in cases {
            assert_eq!(over(&prompt), want, "{prompt}");
        }
    }
}
