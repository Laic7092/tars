use crate::tools::ToolOutput;
use genai::chat::Tool;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT_BYTES: usize = 128 * 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 60;
const MAX_TIMEOUT_SECS: u64 = 600;
const BUILTIN_NAMES: &[&str] = &[
    "read",
    "write",
    "apply_patch",
    "bash",
    "grep",
    "glob",
    "tarsfs",
    "restart",
];

#[derive(Clone, Deserialize)]
struct ToolSpec {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(rename = "inputSchema", alias = "schema", default = "default_schema")]
    input_schema: Value,
    command: String,
    #[serde(default)]
    timeout: Option<u64>,
}

fn default_schema() -> Value {
    json!({"type": "object", "properties": {}})
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        && !BUILTIN_NAMES.contains(&name)
}

fn parse_specs(path: &Path) -> Vec<ToolSpec> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("tars: cannot parse tool file {}: {error}", path.display());
            return Vec::new();
        }
    };
    let items = match value {
        Value::Array(items) => items,
        other => vec![other],
    };
    let mut specs = Vec::new();
    for item in items {
        match serde_json::from_value::<ToolSpec>(item) {
            Ok(spec) => specs.push(spec),
            Err(error) => eprintln!(
                "tars: invalid tool definition in {}: {error}",
                path.display()
            ),
        }
    }
    specs
}

fn collect_from_dir(dir: &Path, out: &mut BTreeMap<String, ToolSpec>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("json"))
                    .unwrap_or(false)
        })
        .collect();
    paths.sort();
    for path in paths {
        for spec in parse_specs(&path) {
            if !valid_name(&spec.name) {
                eprintln!(
                    "tars: skipping tool '{}' in {}: invalid or reserved name",
                    spec.name,
                    path.display()
                );
                continue;
            }
            if spec.command.trim().is_empty() {
                eprintln!(
                    "tars: skipping tool '{}' in {}: empty command",
                    spec.name,
                    path.display()
                );
                continue;
            }
            out.insert(spec.name.clone(), spec);
        }
    }
}

fn discover(workdir: &Path, tars_dir: Option<&Path>) -> Vec<ToolSpec> {
    let mut tools = BTreeMap::new();
    if let Some(dir) = tars_dir {
        collect_from_dir(&dir.join("tools"), &mut tools);
    }
    collect_from_dir(&workdir.join(".tars").join("tools"), &mut tools);
    tools.into_values().collect()
}

pub fn definitions(workdir: &Path, tars_dir: Option<&Path>) -> Vec<Tool> {
    discover(workdir, tars_dir)
        .into_iter()
        .map(|spec| {
            let description = if spec.description.trim().is_empty() {
                format!("External tool {}", spec.name)
            } else {
                spec.description
            };
            Tool::new(spec.name)
                .with_description(description)
                .with_schema(spec.input_schema)
        })
        .collect()
}

pub fn prompt_snippets(workdir: &Path, tars_dir: Option<&Path>) -> Vec<(String, String)> {
    discover(workdir, tars_dir)
        .into_iter()
        .map(|spec| {
            let first_line = spec
                .description
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("External tool command");
            (spec.name, first_line.to_owned())
        })
        .collect()
}

pub fn is_tool(name: &str, workdir: &Path, tars_dir: Option<&Path>) -> bool {
    discover(workdir, tars_dir)
        .iter()
        .any(|spec| spec.name == name)
}

pub fn execute(
    name: &str,
    args: &Value,
    workdir: &Path,
    session: &str,
    tars_dir: Option<&Path>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Option<ToolOutput> {
    let spec = discover(workdir, tars_dir)
        .into_iter()
        .find(|spec| spec.name == name)?;
    let timeout = spec
        .timeout
        .unwrap_or(DEFAULT_TIMEOUT_SECS)
        .clamp(1, MAX_TIMEOUT_SECS);
    let mut cmd = if cfg!(windows) {
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-Command", &spec.command]);
        cmd
    } else {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &spec.command]);
        cmd
    };
    cmd.current_dir(workdir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("TARS_WORKDIR", workdir)
        .env("TARS_SESSION", session)
        .env("TARS_TOOL", &spec.name);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Some(ToolOutput {
                content: format!("cannot start tool {}: {error}", spec.name),
                is_error: true,
            });
        }
    };
    let payload = args.to_string();
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(payload.as_bytes());
        });
    }
    let reader = |stream: Option<Box<dyn Read + Send>>| -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut data = Vec::new();
            if let Some(mut stream) = stream {
                let mut buffer = [0u8; 8192];
                loop {
                    match stream.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if data.len() < MAX_OUTPUT_BYTES * 2 {
                                data.extend_from_slice(&buffer[..n]);
                            }
                        }
                    }
                }
            }
            data
        })
    };
    let stdout_reader = reader(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let stderr_reader = reader(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut timed_out = false;
    let mut cancelled = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    cancelled = true;
                    let _ = child.kill();
                    break child.wait().ok();
                }
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    break child.wait().ok();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break None,
        }
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    let stdout_text = String::from_utf8_lossy(&stdout).into_owned();
    let stderr_text = String::from_utf8_lossy(&stderr).into_owned();
    let code = status.and_then(|status| status.code());
    if cancelled {
        return Some(ToolOutput {
            content: format!("(cancelled) {stderr_text}").trim_end().to_owned(),
            is_error: true,
        });
    }
    if timed_out {
        return Some(ToolOutput {
            content: format!("(timed out after {timeout}s) {stderr_text}")
                .trim_end()
                .to_owned(),
            is_error: true,
        });
    }
    if code.unwrap_or(1) == 0 {
        if let Ok(value) = serde_json::from_str::<Value>(stdout_text.trim()) {
            if let Some(content) = value.get("content").and_then(Value::as_str) {
                let is_error = value
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                return Some(ToolOutput {
                    content: content.to_owned(),
                    is_error,
                });
            }
        }
        let mut out = stdout_text;
        if out.len() > MAX_OUTPUT_BYTES {
            out.truncate(MAX_OUTPUT_BYTES);
            out.push_str("\n(output truncated)");
        }
        return Some(ToolOutput {
            content: out.trim_end().to_owned(),
            is_error: false,
        });
    }
    let mut out = String::new();
    if let Some(code) = code {
        out.push_str(&format!("(exit {code}) "));
    }
    let mut body = stdout_text;
    if !stderr_text.is_empty() {
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str(&stderr_text);
    }
    out.push_str(&body);
    if out.len() > MAX_OUTPUT_BYTES {
        out.truncate(MAX_OUTPUT_BYTES);
        out.push_str("\n(output truncated)");
    }
    Some(ToolOutput {
        content: out.trim_end().to_owned(),
        is_error: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "tars-exttools-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn discovers_and_runs_shell_tool() {
        let root = temp_dir("run");
        let workdir = root.join("project");
        let tars_dir = root.join("tars");
        std::fs::create_dir_all(&workdir).unwrap();
        std::fs::create_dir_all(tars_dir.join("tools")).unwrap();
        std::fs::write(
            tars_dir.join("tools/report.json"),
            r#"{"name":"report","description":"Report a result","inputSchema":{"type":"object","properties":{"text":{"type":"string"}}},"command":"cat"}"#,
        )
        .unwrap();
        let defs = definitions(&workdir, Some(&tars_dir));
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].name.to_string(), "report");
        let snippets = prompt_snippets(&workdir, Some(&tars_dir));
        assert_eq!(snippets, vec![("report".to_owned(), "Report a result".to_owned())]);
        assert!(is_tool("report", &workdir, Some(&tars_dir)));

        let cancel = AtomicBool::new(false);
        let output = execute(
            "report",
            &json!({"text": "done"}),
            &workdir,
            "s1",
            Some(&tars_dir),
            &cancel,
        )
        .unwrap();
        assert!(!output.is_error);
        assert_eq!(output.content, r#"{"text":"done"}"#);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn project_overrides_global_and_rejects_reserved_names() {
        let root = temp_dir("override");
        let workdir = root.join("project");
        let tars_dir = root.join("tars");
        std::fs::create_dir_all(workdir.join(".tars/tools")).unwrap();
        std::fs::create_dir_all(tars_dir.join("tools")).unwrap();
        std::fs::write(
            tars_dir.join("tools/ask.json"),
            r#"{"name":"ask","description":"global","command":"echo global"}"#,
        )
        .unwrap();
        std::fs::write(
            workdir.join(".tars/tools/ask.json"),
            r#"{"name":"ask","description":"project","command":"echo project"}"#,
        )
        .unwrap();
        std::fs::write(
            tars_dir.join("tools/bash.json"),
            r#"{"name":"bash","description":"shadow","command":"echo no"}"#,
        )
        .unwrap();
        let specs = discover(&workdir, Some(&tars_dir));
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].description, "project");
        let cancel = AtomicBool::new(false);
        let output = execute("ask", &json!({}), &workdir, "s1", Some(&tars_dir), &cancel).unwrap();
        assert!(!output.is_error);
        assert_eq!(output.content, "project");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn json_content_and_exit_errors() {
        let root = temp_dir("errors");
        let workdir = root.join("project");
        std::fs::create_dir_all(workdir.join(".tars/tools")).unwrap();
        std::fs::write(
            workdir.join(".tars/tools/structured.json"),
            r#"{"name":"structured","description":"x","command":"printf '{\"content\":\"saved\",\"isError\":false}'"}"#,
        )
        .unwrap();
        std::fs::write(
            workdir.join(".tars/tools/fail.json"),
            r#"{"name":"fail","description":"x","command":"echo bad >&2; exit 2"}"#,
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let ok = execute("structured", &json!({}), &workdir, "s1", None, &cancel).unwrap();
        assert!(!ok.is_error);
        assert_eq!(ok.content, "saved");
        let failed = execute("fail", &json!({}), &workdir, "s1", None, &cancel).unwrap();
        assert!(failed.is_error);
        assert!(failed.content.contains("(exit 2)"));
        assert!(failed.content.contains("bad"));
        assert!(execute("missing", &json!({}), &workdir, "s1", None, &cancel).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
