use serde_json::Value;

/// What a tool's permission is about: the one field that names it, or the whole input where none
/// does.
pub fn subject(input: &Value) -> Option<String> {
    let named = ["command", "file_path", "notebook_path", "url", "query"]
        .iter()
        .find_map(|field| input[*field].as_str());
    match named {
        Some(text) => Some(text.to_string()),
        None if input.as_object().is_none_or(|o| o.is_empty()) => None,
        None => Some(input.to_string()),
    }
}

/// The model's own words for the call where it gave some, else the tool it wants.
pub fn question(tool: &str, input: &Value) -> String {
    input["description"]
        .as_str()
        .filter(|d| !d.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Allow {tool}?"))
}
