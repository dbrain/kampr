use serde_json::Value;

pub const PRESENT: &str = "ExitPlanMode";

/// The plan file as the transcript has written it.
///
/// A message that writes the file and presents it at once presents it before the write has run, so
/// its call carries no plan at all, or the one this replaces (#704). What the write said is the plan.
#[derive(Default)]
pub struct Planning {
    file: Option<String>,
    text: Option<String>,
    unpresented: bool,
    written: Option<Written>,
}

/// The newest write, and what it replaced, until its result says it happened.
struct Written {
    call: String,
    text: Option<String>,
    unpresented: bool,
}

impl Planning {
    pub fn kept_in(&mut self, file: &str) {
        self.file = Some(file.to_string());
    }

    pub fn called(&mut self, call: &str, tool: &str, input: &Value) {
        let field = |key: &str| input.get(key).and_then(Value::as_str);
        if !field("file_path").is_some_and(|path| self.holds(path)) {
            return;
        }
        let text = match tool {
            "Write" => field("content").map(str::to_string),
            "Edit" => self.edited(field("old_string"), field("new_string"), input),
            _ => return,
        };
        self.written = Some(Written {
            call: call.to_string(),
            unpresented: std::mem::replace(&mut self.unpresented, text.is_some()),
            text: std::mem::replace(&mut self.text, text),
        });
    }

    pub fn failed(&mut self, call: &str) {
        if let Some(written) = self.written.take_if(|w| w.call == call) {
            self.text = written.text;
            self.unpresented = written.unpresented;
        }
    }

    pub fn presented(&mut self, input: &Value) -> Option<String> {
        if let Some(file) = input.get("planFilePath").and_then(Value::as_str) {
            self.kept_in(file);
        }
        let carried = input
            .get("plan")
            .and_then(Value::as_str)
            .filter(|p| !p.trim().is_empty());
        if let Some(plan) = carried.filter(|_| !self.unpresented) {
            self.text = Some(plan.to_string());
        }
        self.unpresented = false;
        self.text.clone().or_else(|| carried.map(str::to_string))
    }

    pub fn approved(&mut self, result: Option<&Value>) -> Option<String> {
        let plan = result?.get("plan")?.as_str().filter(|p| !p.trim().is_empty())?;
        self.text = Some(plan.to_string());
        Some(plan.to_string())
    }

    fn holds(&self, path: &str) -> bool {
        match &self.file {
            Some(file) => file == path,
            None => path.contains("/.claude/plans/"),
        }
    }

    fn edited(&self, old: Option<&str>, new: Option<&str>, input: &Value) -> Option<String> {
        let (held, old, new) = (self.text.as_deref()?, old?, new?);
        let all = input.get("replace_all").and_then(Value::as_bool).unwrap_or(false);
        held.contains(old).then(|| match all {
            true => held.replace(old, new),
            false => held.replacen(old, new, 1),
        })
    }
}

/// What a rejection was given to say, without the harness's own words round it.
pub fn feedback(result: &str) -> Option<String> {
    let said = match result.split_once("the user said:\n") {
        Some((_, said)) => said.split("\n\nNote: ").next().unwrap_or(said),
        None if result.starts_with("The user doesn't want to proceed") => return None,
        None => result,
    };
    Some(said.trim().to_string()).filter(|s| !s.is_empty())
}
