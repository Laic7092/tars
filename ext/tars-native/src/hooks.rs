use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const HOOK_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_OUTPUT_BYTES: usize = 64 * 1024;

enum Outcome {
    Output(Value),
    Block(String),
    Ignore,
}

fn commands_from_value(value: &Value) -> HashMap<String, Vec<String>> {
    let mut result: HashMap<String, Vec<String>> = HashMap::new();
    let table = value
        .get("hooks")
        .and_then(Value::as_object)
        .or_else(|| value.as_object());
    let Some(table) = table else {
        return result;
    };
    for (event, entry) in table {
        let commands = result.entry(event.clone()).or_default();
        match entry {
            Value::String(command) => {
                if !command.trim().is_empty() {
                    commands.push(command.clone());
                }
            }
            Value::Array(items) => {
                for item in items {
                    if let Some(command) = item.as_str() {
                        if !command.trim().is_empty() {
                            commands.push(command.to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    result
}

fn read_hooks(path: &Path) -> HashMap<String, Vec<String>> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(value) => commands_from_value(&value),
        Err(error) => {
            eprintln!("tars: cannot parse {}: {error}", path.display());
            HashMap::new()
        }
    }
}

fn event_commands(workdir: &Path, tars_dir: Option<&Path>, event: &str) -> Vec<String> {
    let mut commands = Vec::new();
    if let Some(dir) = tars_dir {
        if let Some(list) = read_hooks(&dir.join("hooks.json")).remove(event) {
            commands.extend(list);
        }
    }
    if let Some(list) = read_hooks(&workdir.join(".tars").join("hooks.json")).remove(event) {
        commands.extend(list);
    }
    commands
}

fn run_command(
    command: &str,
    workdir: &Path,
    event: &str,
    session: Option<&str>,
    tool: Option<&str>,
    input: &Value,
) -> Option<(i32, String, String)> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", command]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(workdir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("TARS_EVENT", event)
        .env("TARS_WORKDIR", workdir);
    if let Some(session) = session {
        cmd.env("TARS_SESSION", session);
    }
    if let Some(tool) = tool {
        cmd.env("TARS_TOOL", tool);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            eprintln!("tars: hook {event} failed to start: {error}");
            return None;
        }
    };
    let payload = input.to_string();
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(payload.as_bytes());
        });
    }
    let read_stream = |stream: Option<Box<dyn Read + Send>>| -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut data = Vec::new();
            if let Some(mut reader) = stream {
                let mut buffer = [0u8; 4096];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if data.len() < MAX_OUTPUT_BYTES {
                                data.extend_from_slice(&buffer[..n]);
                            }
                        }
                    }
                }
            }
            data
        })
    };
    let stdout_reader = read_stream(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let stderr_reader = read_stream(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + HOOK_TIMEOUT;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    break child.wait().ok();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break None,
        }
    };
    let stdout = String::from_utf8_lossy(&stdout_reader.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&stderr_reader.join().unwrap_or_default()).into_owned();
    if timed_out {
        eprintln!("tars: hook {event} timed out after {}s", HOOK_TIMEOUT.as_secs());
        return None;
    }
    let code = status.and_then(|s| s.code()).unwrap_or(1);
    Some((code, stdout, stderr))
}

fn invoke(
    command: &str,
    workdir: &Path,
    event: &str,
    session: Option<&str>,
    tool: Option<&str>,
    payload: &Value,
) -> Outcome {
    let Some((code, stdout, stderr)) = run_command(command, workdir, event, session, tool, payload)
    else {
        return Outcome::Ignore;
    };
    if code == 2 {
        let reason = if !stderr.trim().is_empty() {
            stderr.trim().to_owned()
        } else if !stdout.trim().is_empty() {
            stdout.trim().to_owned()
        } else {
            "blocked by hook".to_owned()
        };
        return Outcome::Block(reason);
    }
    if code != 0 {
        if !stderr.trim().is_empty() {
            eprintln!("tars: hook {event} exited {code}: {}", stderr.trim());
        }
        return Outcome::Ignore;
    }
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Outcome::Ignore;
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) => Outcome::Output(value),
        Err(error) => {
            eprintln!("tars: hook {event} printed invalid JSON: {error}");
            Outcome::Ignore
        }
    }
}

pub fn before_send(
    workdir: &Path,
    tars_dir: Option<&Path>,
    session: &str,
    text: &str,
) -> Result<String, String> {
    let mut text = text.to_owned();
    for command in event_commands(workdir, tars_dir, "before_send") {
        let payload = json!({
            "event": "before_send",
            "session": session,
            "workdir": workdir.display().to_string().replace('\\', "/"),
            "text": text,
        });
        match invoke(&command, workdir, "before_send", Some(session), None, &payload) {
            Outcome::Block(reason) => return Err(format!("blocked by hook: {reason}")),
            Outcome::Output(value) => {
                if value.get("block").and_then(Value::as_bool) == Some(true) {
                    let reason = value
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("blocked by hook");
                    return Err(format!("blocked by hook: {reason}"));
                }
                if let Some(updated) = value.get("text").and_then(Value::as_str) {
                    text = updated.to_owned();
                }
            }
            Outcome::Ignore => {}
        }
    }
    Ok(text)
}

pub fn tool_call(
    workdir: &Path,
    tars_dir: Option<&Path>,
    session: &str,
    name: &str,
    args: &Value,
) -> Result<(String, Value), String> {
    let mut name = name.to_owned();
    let mut args = args.clone();
    for command in event_commands(workdir, tars_dir, "tool_call") {
        let payload = json!({
            "event": "tool_call",
            "session": session,
            "workdir": workdir.display().to_string().replace('\\', "/"),
            "tool": {"name": name, "args": args.clone()},
        });
        match invoke(&command, workdir, "tool_call", Some(session), Some(&name), &payload) {
            Outcome::Block(reason) => return Err(format!("Blocked by hook: {reason}")),
            Outcome::Output(value) => {
                if value.get("block").and_then(Value::as_bool) == Some(true) {
                    let reason = value
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("blocked by hook");
                    return Err(format!("Blocked by hook: {reason}"));
                }
                if let Some(updated_name) = value.get("name").and_then(Value::as_str) {
                    if !updated_name.trim().is_empty() {
                        name = updated_name.to_owned();
                    }
                }
                if let Some(updated_args) = value.get("args") {
                    if !updated_args.is_null() {
                        args = updated_args.clone();
                    }
                }
            }
            Outcome::Ignore => {}
        }
    }
    Ok((name, args))
}

pub fn tool_result(
    workdir: &Path,
    tars_dir: Option<&Path>,
    session: &str,
    name: &str,
    args: &Value,
    output: &str,
    is_error: bool,
) -> (String, bool) {
    let mut output = output.to_owned();
    let mut is_error = is_error;
    for command in event_commands(workdir, tars_dir, "tool_result") {
        let payload = json!({
            "event": "tool_result",
            "session": session,
            "workdir": workdir.display().to_string().replace('\\', "/"),
            "tool": {"name": name, "args": args.clone()},
            "result": {"output": output, "isError": is_error},
        });
        match invoke(&command, workdir, "tool_result", Some(session), Some(name), &payload) {
            Outcome::Block(reason) => {
                output = format!("Blocked by hook: {reason}");
                is_error = true;
            }
            Outcome::Output(value) => {
                if let Some(updated) = value.get("output").and_then(Value::as_str) {
                    output = updated.to_owned();
                }
                if let Some(updated) = value.get("isError").and_then(Value::as_bool) {
                    is_error = updated;
                }
            }
            Outcome::Ignore => {}
        }
    }
    (output, is_error)
}

pub fn notify(
    workdir: &Path,
    tars_dir: Option<&Path>,
    event: &str,
    session: Option<&str>,
    payload: Value,
) {
    for command in event_commands(workdir, tars_dir, event) {
        let _ = invoke(&command, workdir, event, session, None, &payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tars-hooks-{tag}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_hooks(dir: &Path, value: Value) {
        std::fs::write(dir.join("hooks.json"), value.to_string()).unwrap();
    }

    #[test]
    fn before_send_blocks_and_rewrites() {
        let root = temp_dir("send");
        let workdir = root.join("project");
        let tars_dir = root.join("tars");
        std::fs::create_dir_all(workdir.join(".tars")).unwrap();
        std::fs::create_dir_all(&tars_dir).unwrap();
        write_hooks(
            &tars_dir,
            json!({"hooks": {"before_send": [
                "printf '{\"text\":\"rewritten\"}'",
            ]}}),
        );
        let text = before_send(&workdir, Some(&tars_dir), "s1", "hello").unwrap();
        assert_eq!(text, "rewritten");
        write_hooks(
            &workdir.join(".tars"),
            json!({"before_send": [
                "printf '{\"block\":true,\"reason\":\"nope\"}'",
            ]}),
        );
        let error = before_send(&workdir, Some(&tars_dir), "s1", "hello").unwrap_err();
        assert!(error.contains("nope"));
        write_hooks(
            &workdir.join(".tars"),
            json!({"before_send": ["echo denied >&2; exit 2"]}),
        );
        let error = before_send(&workdir, Some(&tars_dir), "s1", "hello").unwrap_err();
        assert!(error.contains("denied"));
    }

    #[test]
    fn tool_call_and_result_hooks_transform() {
        let root = temp_dir("tools");
        let workdir = root.join("project");
        std::fs::create_dir_all(workdir.join(".tars")).unwrap();
        write_hooks(
            &workdir.join(".tars"),
            json!({
                "hooks": {
                    "tool_call": [
                        "if grep -q dangerous; then printf '{\"block\":true,\"reason\":\"unsafe\"}'; else printf '{\"args\":{\"path\":\"safe.txt\"}}'; fi"
                    ],
                    "tool_result": [
                        "printf '{\"output\":\"wrapped\"}'"
                    ]
                }
            }),
        );
        let (name, args) = tool_call(&workdir, None, "s1", "write", &json!({"path": "x.txt"})).unwrap();
        assert_eq!(name, "write");
        assert_eq!(args["path"], "safe.txt");
        let error = tool_call(&workdir, None, "s1", "bash", &json!({"command": "dangerous"})).unwrap_err();
        assert!(error.contains("unsafe"));
        let (output, is_error) = tool_result(&workdir, None, "s1", "read", &json!({}), "raw", false);
        assert_eq!(output, "wrapped");
        assert!(!is_error);
    }

    #[test]
    fn event_payload_contains_environment_and_stdin() {
        let root = temp_dir("event");
        let workdir = root.join("project");
        std::fs::create_dir_all(workdir.join(".tars")).unwrap();
        let marker = root.join("marker.json");
        let command = format!(
            "cat > '{}'; printf '%s' \"$TARS_EVENT\" > '{}/event.txt'",
            marker.display(),
            root.display()
        );
        write_hooks(
            &workdir.join(".tars"),
            json!({"hooks": {"session_start": [command]}}),
        );
        notify(
            &workdir,
            None,
            "session_start",
            Some("s1"),
            json!({"event": "session_start", "session": "s1"}),
        );
        let payload = std::fs::read_to_string(&marker).unwrap();
        assert!(payload.contains("session_start"));
        assert_eq!(std::fs::read_to_string(root.join("event.txt")).unwrap(), "session_start");
    }
}
