//! Where on its own host a forward sends the browser (docs/31 §3).

/// A `Location` of `//host` or `/\host` names another origin. `/.//host` is the same path on this one.
pub fn on_this_host(path: &str) -> String {
    match path.starts_with("//") || path.starts_with("/\\") {
        true => format!("/.{path}"),
        false => path.to_string(),
    }
}

/// The path, query and fragment a link named. What it had encoded stays as it was, and only what a
/// header cannot carry is encoded here. None for anything that is not a path.
pub fn landing(asked: &str) -> Option<String> {
    if !asked.starts_with('/') || asked.chars().any(char::is_control) {
        return None;
    }
    let mut path = String::with_capacity(asked.len());
    for byte in asked.bytes() {
        match byte.is_ascii_graphic() {
            true => path.push(byte.into()),
            false => path.push_str(&format!("%{byte:02X}")),
        }
    }
    Some(on_this_host(&path))
}
