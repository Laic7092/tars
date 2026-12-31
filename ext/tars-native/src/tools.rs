use genai::chat::Tool;
use globset::Glob;
use ignore::WalkBuilder;
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::apply_patch;

pub struct ToolContext {
    pub workdir: std::path::PathBuf,
    pub cancel: Arc<AtomicBool>,
}

pub fn execute_with_ext(
    name: &str,
    args: &Value,
    ctx: &ToolContext,
    session: &str,
    tars_dir: Option<&Path>,
) -> ToolOutput {
    if let Some(result) = crate::exttools::execute(
        name,
        args,
        &ctx.workdir,
        session,
        tars_dir,
        &ctx.cancel,
    ) {
        return result;
    }
    execute(name, args, ctx)
}

pub fn replay_safe(name: &str, args: &Value) -> bool {
    match name {
        "read" | "grep" | "glob" | "write" => true,
        "tarsfs" => matches!(
            args.get("action").and_then(Value::as_str),
            Some("status" | "diff" | "log" | "branches")
        ),
        _ => false,
    }
}

pub struct ToolOutput {
    pub content: String,
    pub is_error: bool,
}

impl ToolOutput {
    fn ok(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
        }
    }
    fn err(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
        }
    }
}

const MAX_READ_LINES: usize = 2000;
const MAX_READ_BYTES: usize = 128 * 1024;
const MAX_BASH_BYTES: usize = 128 * 1024;
const MAX_MATCHES: usize = 200;

pub fn definitions() -> Vec<Tool> {
    vec![
        Tool::new("read")
            .with_description("Read a text file with line numbers. Use offset and limit for large files.")
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Path relative to the workspace"},
                    "offset": {"type": "integer", "description": "1-based first line to read"},
                    "limit": {"type": "integer", "description": "Maximum number of lines to read (default 400)"}
                },
                "required": ["path"]
            })),
        Tool::new("write")
            .with_description("Create or overwrite a text file with the given content, creating parent directories.")
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Path relative to the workspace"},
                    "content": {"type": "string", "description": "Complete file content"}
                },
                "required": ["path", "content"]
            })),
        Tool::new("apply_patch")
            .with_description(
                "Edit files with a patch. Format:\n*** Begin Patch\n*** Update File: path\n@@ context\n unchanged\n-removed\n+added\n*** Add File: path\n+content\n*** Delete File: path\n*** End Patch",
            )
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "input": {"type": "string", "description": "The full patch starting with *** Begin Patch"}
                },
                "required": ["input"]
            })),
        Tool::new("bash")
            .with_description("Run a shell command in the workspace and return its combined output.")
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "Shell command to run"},
                    "timeout": {"type": "integer", "description": "Timeout in seconds (default 120)"}
                },
                "required": ["command"]
            })),
        Tool::new("grep")
            .with_description("Search file contents with a regular expression, respecting .gitignore.")
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Regular expression to search for"},
                    "path": {"type": "string", "description": "Directory or file to search (default workspace root)"},
                    "include": {"type": "string", "description": "Glob filter for file paths, e.g. **/*.rs"},
                    "limit": {"type": "integer", "description": "Maximum matches (default 100)"}
                },
                "required": ["pattern"]
            })),
        Tool::new("glob")
            .with_description("Find files by glob pattern, respecting .gitignore.")
            .with_schema(json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Glob pattern, e.g. **/*.tsx"},
                    "path": {"type": "string", "description": "Directory to search (default workspace root)"},
                    "limit": {"type": "integer", "description": "Maximum paths (default 200)"}
                },
                "required": ["pattern"]
            })),
    ]
    .into_iter()
    .chain(
        crate::self_update_enabled().then(|| {
            Tool::new("restart")
                .with_description("Apply pending code changes and restart Tars at a safe point, then continue the conversation automatically.")
                .with_schema(json!({
                    "type": "object",
                    "properties": {
                        "reason": {"type": "string", "description": "Why the restart is needed"},
                        "continuation": {"type": "string", "description": "What to continue with after restart (default: continue the task)"}
                    },
                    "required": ["reason"]
                }))
        }),
    )
    .chain(
        (crate::config::storage_mode() == "tarsfs").then(|| {
            Tool::new("tarsfs")
                .with_description(
                    "Inspect or maintain the embedded versioned filesystem for this workspace: status, diff, log, branches, sync (refresh to branch head), publish (merge branch into main), gc (remove unreachable objects and stale workspaces).",
                )
                .with_schema(json!({
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": ["status", "diff", "log", "branches", "sync", "publish", "gc"],
                            "description": "TarsFS action to run"
                        }
                    },
                    "required": ["action"]
                }))
        })
    )
    .collect()
}

pub fn definitions_for(workdir: &Path, tars_dir: Option<&Path>) -> Vec<Tool> {
    let mut list = definitions();
    list.extend(crate::exttools::definitions(workdir, tars_dir));
    list
}

fn path_arg(args: &Value) -> Result<String, String> {
    args.get("path")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "missing path argument".to_owned())
}

pub fn execute(name: &str, args: &Value, ctx: &ToolContext) -> ToolOutput {
    let result = match name {
        "read" => tool_read(args, ctx),
        "write" => tool_write(args, ctx),
        "apply_patch" => tool_patch(args, ctx),
        "bash" => tool_bash(args, ctx),
        "grep" => tool_grep(args, ctx),
        "glob" => tool_glob(args, ctx),
        other => Err(format!("unknown tool: {other}")),
    };
    match result {
        Ok(output) => ToolOutput::ok(output),
        Err(message) => ToolOutput::err(message),
    }
}

fn tool_read(args: &Value, ctx: &ToolContext) -> Result<String, String> {
    let path = path_arg(args)?;
    let target = apply_patch::resolve(&ctx.workdir, &path)?;
    let text = std::fs::read_to_string(&target).map_err(|e| format!("cannot read {path}: {e}"))?;
    let offset = args
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(400)
        .clamp(1, MAX_READ_LINES as u64) as usize;
    let lines: Vec<&str> = text.split('\n').collect();
    let total = lines.len();
    let end = (offset - 1 + limit).min(total);
    let mut out = String::new();
    let mut bytes = 0usize;
    let mut shown = 0usize;
    for (index, line) in lines.iter().enumerate().skip(offset - 1).take(limit) {
        let clipped: String = line.chars().take(2000).collect();
        let row = format!("{:>5}\t{}\n", index + 1, clipped);
        if bytes + row.len() > MAX_READ_BYTES {
            break;
        }
        bytes += row.len();
        out.push_str(&row);
        shown += 1;
    }
    if shown == 0 {
        return Ok(format!("(empty or offset past end; file has {total} lines)"));
    }
    if end < total || shown < end.saturating_sub(offset - 1) {
        out.push_str(&format!(
            "(showing lines {offset}-{} of {total})\n",
            offset + shown - 1
        ));
    }
    Ok(out)
}

fn tool_write(args: &Value, ctx: &ToolContext) -> Result<String, String> {
    let path = path_arg(args)?;
    let content = args
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing content argument".to_owned())?;
    let target = apply_patch::resolve(&ctx.workdir, &path)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create directory {}: {e}", parent.display()))?;
    }
    std::fs::write(&target, content).map_err(|e| format!("cannot write {path}: {e}"))?;
    Ok(format!("Wrote {} bytes to {path}", content.len()))
}

fn tool_patch(args: &Value, ctx: &ToolContext) -> Result<String, String> {
    let input = args
        .get("input")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing input argument".to_owned())?;
    apply_patch::apply(&ctx.workdir, input).map(|result| result.summary)
}

fn tool_bash(args: &Value, ctx: &ToolContext) -> Result<String, String> {
    let command = args
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing command argument".to_owned())?;
    let timeout = args
        .get("timeout")
        .and_then(Value::as_u64)
        .unwrap_or(120)
        .clamp(1, 1800);

    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", command]);
        c
    } else {
        let mut c = Command::new("bash");
        c.args(["-lc", command]);
        c
    };
    cmd.current_dir(&ctx.workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start shell: {e}"))?;

    let read_all = |stream: Option<Box<dyn Read + Send>>| -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut data = Vec::new();
            if let Some(mut reader) = stream {
                let mut buffer = [0u8; 8192];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if data.len() < MAX_BASH_BYTES * 2 {
                                data.extend_from_slice(&buffer[..n]);
                            }
                        }
                    }
                }
            }
            data
        })
    };
    let stdout_reader = read_all(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let stderr_reader = read_all(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));

    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut timed_out = false;
    let mut cancelled = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if ctx.cancel.load(Ordering::SeqCst) {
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
    let mut out = String::from_utf8_lossy(&stdout).into_owned();
    let err_text = String::from_utf8_lossy(&stderr);
    if !err_text.is_empty() {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&err_text);
    }
    let truncated = out.len() > MAX_BASH_BYTES;
    if truncated {
        out.truncate(MAX_BASH_BYTES);
        out.push_str("\n(output truncated)");
    }
    let code = status.and_then(|s| s.code());
    let mut header = String::new();
    if cancelled {
        header.push_str("(cancelled) ");
    }
    if timed_out {
        header.push_str(&format!("(timed out after {timeout}s) "));
    }
    if let Some(code) = code {
        if code != 0 {
            header.push_str(&format!("(exit {code}) "));
        }
    }
    if header.is_empty() {
        Ok(out)
    } else if out.is_empty() {
        Ok(header.trim_end().to_owned())
    } else {
        Ok(format!("{header}\n{out}"))
    }
}

fn search_root(ctx: &ToolContext, args: &Value) -> Result<std::path::PathBuf, String> {
    match args.get("path").and_then(Value::as_str) {
        Some(path) => apply_patch::resolve(&ctx.workdir, path),
        None => Ok(ctx.workdir.clone()),
    }
}

fn tool_grep(args: &Value, ctx: &ToolContext) -> Result<String, String> {
    let pattern = args
        .get("pattern")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing pattern argument".to_owned())?;
    let regex = regex::Regex::new(pattern).map_err(|e| format!("bad regex: {e}"))?;
    let root = search_root(ctx, args)?;
    let include = args
        .get("include")
        .and_then(Value::as_str)
        .map(|glob| Glob::new(glob).map(|g| g.compile_matcher()))
        .transpose()
        .map_err(|e| format!("bad include glob: {e}"))?;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(100)
        .clamp(1, MAX_MATCHES as u64) as usize;

    let mut results = Vec::new();
    let mut truncated = false;
    let mut walk_root = root.clone();
    if walk_root.is_file() {
        walk_root = walk_root.parent().unwrap_or(&ctx.workdir).to_path_buf();
    }
    for entry in WalkBuilder::new(&walk_root)
        .hidden(true)
        .git_ignore(true)
        .max_filesize(Some(2 * 1024 * 1024))
        .build()
        .filter_map(Result::ok)
    {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let file_path = entry.path();
        if root.is_file() && file_path != root {
            continue;
        }
        let relative = file_path
            .strip_prefix(&ctx.workdir)
            .unwrap_or(file_path)
            .to_string_lossy()
            .replace('\\', "/");
        if let Some(matcher) = &include {
            if !matcher.is_match(&relative) {
                continue;
            }
        }
        let Ok(bytes) = std::fs::read(file_path) else {
            continue;
        };
        if bytes.iter().take(4096).any(|&b| b == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (index, line) in text.lines().enumerate() {
            if regex.is_match(line) {
                let line_preview: String = line.chars().take(300).collect();
                results.push(format!("{relative}:{}:{line_preview}", index + 1));
                if results.len() >= limit {
                    truncated = true;
                    break;
                }
            }
        }
        if truncated {
            break;
        }
    }
    if results.is_empty() {
        return Ok("No matches.".to_owned());
    }
    let mut out = results.join("\n");
    if truncated {
        out.push_str(&format!("\n(stopped at {limit} matches)"));
    }
    Ok(out)
}

fn tool_glob(args: &Value, ctx: &ToolContext) -> Result<String, String> {
    let pattern = args
        .get("pattern")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing pattern argument".to_owned())?;
    let matcher = Glob::new(pattern)
        .map_err(|e| format!("bad glob: {e}"))?
        .compile_matcher();
    let root = search_root(ctx, args)?;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(200)
        .clamp(1, 2000) as usize;

    let mut paths = Vec::new();
    for entry in WalkBuilder::new(&root)
        .hidden(true)
        .git_ignore(true)
        .build()
        .filter_map(Result::ok)
    {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let file_path = entry.path();
        let relative = file_path
            .strip_prefix(&ctx.workdir)
            .unwrap_or(file_path)
            .to_string_lossy()
            .replace('\\', "/");
        if matcher.is_match(&relative) || matcher.is_match(Path::new(&relative)) {
            paths.push(relative);
        }
    }
    paths.sort();
    if paths.is_empty() {
        return Ok("No files found.".to_owned());
    }
    let shown = paths.len().min(limit);
    let mut out = paths[..shown].join("\n");
    if paths.len() > shown {
        out.push_str(&format!("\n({shown} of {} files shown)", paths.len()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_ctx() -> ToolContext {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir: PathBuf =
            std::env::temp_dir().join(format!("tars-tools-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        ToolContext {
            workdir: dir,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    #[test]
    fn replay_safety_matches_tool_semantics() {
        assert!(replay_safe("read", &json!({"path": "a"})));
        assert!(replay_safe("grep", &json!({"pattern": "a"})));
        assert!(replay_safe("write", &json!({"path": "a", "content": "x"})));
        assert!(replay_safe("tarsfs", &json!({"action": "status"})));
        assert!(!replay_safe("tarsfs", &json!({"action": "publish"})));
        assert!(!replay_safe("apply_patch", &json!({"input": "..."})));
        assert!(!replay_safe("bash", &json!({"command": "echo hi"})));
    }

    #[test]
    fn write_read_roundtrip() {
        let ctx = temp_ctx();
        let written = execute(
            "write",
            &json!({"path": "src/hello.txt", "content": "one\ntwo\nthree\n"}),
            &ctx,
        );
        assert!(!written.is_error);
        let read = execute("read", &json!({"path": "src/hello.txt", "offset": 2, "limit": 2}), &ctx);
        assert!(!read.is_error);
        assert!(read.content.contains("2\ttwo"));
        assert!(read.content.contains("3\tthree"));
        assert!(read.content.contains("showing lines 2-3 of 4"));
    }

    #[test]
    fn patch_and_search() {
        let ctx = temp_ctx();
        let patched = execute(
            "apply_patch",
            &json!({"input": "*** Begin Patch\n*** Add File: lib.rs\n+fn answer() -> i32 {\n+    42\n+}\n*** End Patch"}),
            &ctx,
        );
        assert!(!patched.is_error, "{}", patched.content);
        let grep = execute("grep", &json!({"pattern": "answer\\(", "include": "**/*.rs"}), &ctx);
        assert!(!grep.is_error);
        assert!(grep.content.contains("lib.rs:1:"));
        let glob = execute("glob", &json!({"pattern": "**/*.rs"}), &ctx);
        assert!(glob.content.contains("lib.rs"));
        let updated = execute(
            "apply_patch",
            &json!({"input": "*** Begin Patch\n*** Update File: lib.rs\n@@\n-    42\n+    43\n*** End Patch"}),
            &ctx,
        );
        assert!(!updated.is_error);
        let read = execute("read", &json!({"path": "lib.rs"}), &ctx);
        assert!(read.content.contains("43"));
    }

    #[test]
    fn bash_output_and_exit() {
        let ctx = temp_ctx();
        let ok = execute("bash", &json!({"command": "echo hi && pwd"}), &ctx);
        assert!(!ok.is_error);
        assert!(ok.content.contains("hi"));
        let failed = execute("bash", &json!({"command": "echo oops >&2; exit 3"}), &ctx);
        assert!(failed.content.contains("(exit 3)"));
        assert!(failed.content.contains("oops"));
    }
}

pub fn prompt_snippets() -> Vec<(&'static str, &'static str)> {
    let mut snippets = vec![
        ("read", "Read file contents"),
        ("write", "Create or overwrite files"),
        ("apply_patch", "Make precise file edits with patches, including multiple files in one call"),
        ("bash", "Execute bash commands (ls, grep, find, etc.)"),
        ("grep", "Search file contents for patterns (respects .gitignore)"),
        ("glob", "Find files by glob pattern (respects .gitignore)"),
    ];
    if crate::self_update_enabled() {
        snippets.push(("restart", "Sync changes, restart Tars after self-updates, and continue automatically"));
    }
    snippets
}

pub fn prompt_snippets_for(workdir: &Path, tars_dir: Option<&Path>) -> Vec<(String, String)> {
    let mut snippets: Vec<(String, String)> = prompt_snippets()
        .into_iter()
        .map(|(name, snippet)| (name.to_owned(), snippet.to_owned()))
        .collect();
    snippets.extend(crate::exttools::prompt_snippets(workdir, tars_dir));
    snippets
}

pub fn prompt_guidelines() -> Vec<&'static str> {
    let mut guidelines = vec![
        "Use read to examine files instead of cat or sed.",
        "Use write only for new files or complete rewrites.",
        "Use apply_patch for targeted edits; batch changes to one file or multiple files in one call.",
        "Use grep and glob instead of shell commands for searching files.",
    ];
    if crate::self_update_enabled() {
        guidelines.push("Use restart only after changing Tars itself; call it alone and put the next instruction in continuation.");
    }
    guidelines
}
