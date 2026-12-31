use futures_util::StreamExt;
use genai::adapter::AdapterKind;
use genai::chat::{
    ChatMessage, ChatOptions, ChatRequest, ChatRole, ChatStreamEvent, ContentPart, ReasoningEffort,
    ToolCall, ToolResponse,
};
use genai::resolver::{AuthData, Endpoint, ModelMapper, ServiceTargetResolver};
use genai::{Client, ModelIden};
use nsh_core::prelude::*;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Mutex as AsyncMutex, Notify};

mod apply_patch;
mod config;
mod exttools;
mod hooks;
mod tarsfs;
mod prompt;
mod resources;
mod store;
mod tools;

const MAX_ROUNDS: u32 = 64;
const AUTO_COMPACT_RESERVE: u64 = 16_384;

#[native_module("tars-native")]
fn native(registry: &mut Registry) {
    registry.module::<Tars>();
}

static CONVS: LazyLock<Mutex<HashMap<String, Vec<ChatMessage>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static STREAMS: LazyLock<Mutex<HashMap<u64, Arc<StreamHandle>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static JOBS: LazyLock<Mutex<HashMap<String, Arc<StreamJob>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static STARTING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static IDLE_NOTIFY: LazyLock<Notify> = LazyLock::new(Notify::new);
static DRAIN_LOCK: LazyLock<AsyncMutex<()>> = LazyLock::new(|| AsyncMutex::new(()));
pub fn self_update_enabled() -> bool {
    cfg!(debug_assertions)
        || std::env::var("TARS_FORCE_SELF_UPDATE")
            .map(|value| value == "1")
            .unwrap_or(false)
}

fn canonical_dir(path: &Path) -> Option<PathBuf> {
    if !path.is_dir() {
        return None;
    }
    Some(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()))
}

fn default_workdir() -> PathBuf {
    if let Some(dir) = std::env::var("TARS_WORKDIR")
        .ok()
        .and_then(|value| canonical_dir(Path::new(&value)))
    {
        return dir;
    }
    if let Some(dir) = config::saved_workdir().and_then(|value| canonical_dir(&value)) {
        return dir;
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(PathBuf::from);
    let home_canonical = home.as_deref().and_then(|value| canonical_dir(value));
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .and_then(|dir| canonical_dir(&dir));
    if let Some(cwd) = std::env::current_dir().ok().and_then(|dir| canonical_dir(&dir)) {
        let is_root = cwd.parent().is_none();
        let is_home = home_canonical.as_ref().map(|h| h == &cwd).unwrap_or(false);
        let has_project_marker = ["nsh.json", ".git", "Cargo.toml", "package.json"]
            .iter()
            .any(|marker| cwd.join(marker).exists());
        let is_install = exe_dir
            .as_ref()
            .map(|exe| {
                exe == &cwd
                    || cwd.starts_with(exe)
                    || (!has_project_marker && exe.starts_with(&cwd))
            })
            .unwrap_or(false);
        if !is_root && !is_home && !is_install {
            return cwd;
        }
    }
    let fallback = home
        .unwrap_or_else(|| std::env::temp_dir())
        .join("tars-workspace");
    let _ = std::fs::create_dir_all(&fallback);
    canonical_dir(&fallback).unwrap_or(fallback)
}

static WORKDIR: LazyLock<Mutex<PathBuf>> = LazyLock::new(|| Mutex::new(default_workdir()));
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_TASK: AtomicU64 = AtomicU64::new(1);
static STORE: OnceLock<Result<Arc<store::Store>, String>> = OnceLock::new();

fn store() -> Result<Arc<store::Store>, String> {
    STORE
        .get_or_init(|| {
            let dir = store::default_data_dir()?;
            let opened = store::Store::open(&dir.join("tars.redb"))?;
            Ok(Arc::new(opened))
        })
        .clone()
}

fn new_session_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("s{millis}")
}

fn load_conversation(conversation: &str, workdir: &Path) -> Vec<ChatMessage> {
    let database = store().ok();
    let meta = database
        .as_ref()
        .and_then(|db| db.session(conversation).ok())
        .flatten();
    let stored = database
        .as_ref()
        .and_then(|db| db.load(conversation).ok())
        .unwrap_or_default();
    let start = meta
        .as_ref()
        .map(|m| m.compacted_through as usize)
        .unwrap_or(0);
    let mut messages = Vec::with_capacity(stored.len() + 2);
    messages.push(ChatMessage::system(system_prompt(workdir)));
    if let Some(summary) = meta
        .as_ref()
        .and_then(|m| m.summary.as_deref())
        .filter(|text| !text.trim().is_empty())
    {
        messages.push(ChatMessage::assistant(format!(
            "[Conversation summary of earlier messages]\n\n{summary}"
        )));
    }
    messages.extend(
        stored
            .into_iter()
            .skip(start)
            .filter(|m| m.role != ChatRole::System),
    );
    messages
}

fn reload_conversation(conversation: &str, workdir: &Path) {
    CONVS.lock().unwrap().insert(
        conversation.to_owned(),
        load_conversation(conversation, workdir),
    );
}

fn transcript(messages: &[ChatMessage]) -> Value {
    let mut outputs: HashMap<String, String> = HashMap::new();
    for message in messages {
        if message.role != ChatRole::Tool {
            continue;
        }
        for part in message.content.parts() {
            if let ContentPart::ToolResponse(response) = part {
                outputs.insert(response.call_id.clone(), response.content.clone());
            }
        }
    }
    let mut items = Vec::new();
    for message in messages {
        match message.role {
            ChatRole::User => {
                let text = message.content.texts().join("");
                if !text.is_empty() {
                    items.push(json!({"role": "user", "text": text}));
                }
            }
            ChatRole::Assistant => {
                let reasoning = message
                    .content
                    .parts()
                    .iter()
                    .filter_map(|part| match part {
                        ContentPart::ReasoningContent(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("");
                let text = message.content.texts().join("");
                if !text.is_empty() || !reasoning.is_empty() {
                    let summary = text.starts_with("[Conversation summary of earlier messages]");
                    items.push(json!({
                        "role": "assistant",
                        "text": text,
                        "reasoning": reasoning,
                        "summary": summary,
                    }));
                }
                for part in message.content.parts() {
                    if let ContentPart::ToolCall(call) = part {
                        items.push(json!({
                            "role": "tool",
                            "id": call.call_id,
                            "toolName": call.fn_name,
                            "toolArgs": call.fn_arguments.to_string(),
                            "toolOutput": outputs.get(&call.call_id).cloned().unwrap_or_default(),
                            "toolDone": outputs.contains_key(&call.call_id),
                            "toolError": false,
                        }));
                    }
                }
            }
            _ => {}
        }
    }
    Value::Array(items)
}

fn session_transcript(stored: &[ChatMessage], meta: Option<&store::SessionMeta>) -> Value {
    let start = meta
        .map(|m| m.compacted_through as usize)
        .unwrap_or(0);
    let mut view = Vec::new();
    if let Some(summary) = meta
        .and_then(|m| m.summary.as_deref())
        .filter(|text| !text.trim().is_empty())
    {
        view.push(ChatMessage::assistant(format!(
            "[Conversation summary of earlier messages]\n\n{summary}"
        )));
    }
    view.extend(
        stored
            .iter()
            .skip(start)
            .filter(|message| message.role != ChatRole::System)
            .cloned(),
    );
    transcript(&view)
}

fn current_workdir() -> PathBuf {
    WORKDIR.lock().unwrap().clone()
}

fn session_workdir(database: &store::Store, session: &str) -> PathBuf {
    if let Ok(Some(meta)) = database.session(session) {
        let text = meta.workdir.trim();
        if !text.is_empty() {
            let dir = PathBuf::from(text);
            if dir.is_dir() {
                return dir.canonicalize().unwrap_or(dir);
            }
        }
    }
    current_workdir()
}

fn session_active(session: &str) -> bool {
    JOBS.lock().unwrap().contains_key(session)
        || STARTING.lock().unwrap().contains(session)
}

fn new_task_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = NEXT_TASK.fetch_add(1, Ordering::SeqCst);
    format!("t{nanos}-{seq}")
}

fn new_task(conversation: &str, kind: &str, state: &str, checkpoint: Value) -> store::Task {
    let timestamp = store::now_secs();
    store::Task {
        id: new_task_id(),
        session: conversation.to_owned(),
        kind: kind.to_owned(),
        state: state.to_owned(),
        checkpoint,
        created: timestamp,
        updated: timestamp,
    }
}

fn save_task(task: &mut store::Task) -> Result<(), String> {
    task.updated = store::now_secs();
    store()?.put_task(task)
}

fn load_task(id: &str) -> Result<Option<store::Task>, String> {
    store()?.task(id)
}

fn set_task_state(id: &str, state: &str, extra: Option<Value>) -> Result<Option<store::Task>, String> {
    let Some(mut task) = load_task(id)? else {
        return Ok(None);
    };
    task.state = state.to_owned();
    if let Some(Value::Object(patch)) = extra {
        if let Value::Object(checkpoint) = &mut task.checkpoint {
            for (key, value) in patch {
                checkpoint.insert(key, value);
            }
        }
    }
    save_task(&mut task)?;
    Ok(Some(task))
}

fn finish_turn_task(turn_task: &str, state: &str, reason: &str) {
    if let Err(error) = set_task_state(
        turn_task,
        state,
        Some(json!({"reason": reason, "finished": true})),
    ) {
        eprintln!("tars: cannot persist turn task state: {error}");
    }
}

fn append_message_with_tasks(
    conversation: &str,
    message: ChatMessage,
    tasks: &[store::Task],
) -> Result<(), String> {
    CONVS
        .lock()
        .unwrap()
        .entry(conversation.to_owned())
        .or_default()
        .push(message.clone());
    if let Err(error) = store().and_then(|s| {
        if tasks.is_empty() {
            s.append_keep_last(conversation, &message)
        } else {
            s.append_with_tasks_keep_last(conversation, &message, tasks)
        }
    }) {
        eprintln!("tars: cannot persist message: {error}");
        return Err(error);
    }
    Ok(())
}

fn take_pending_from(dir: &Path) -> Option<String> {
    let path = dir.join("pending.json");
    let raw = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let text = serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|value| value.get("text").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| raw.clone());
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn take_pending_continuation() -> Option<String> {
    store::default_data_dir()
        .ok()
        .and_then(|dir| take_pending_from(&dir))
}

fn system_prompt(workdir: &Path) -> String {
    let cfg = config::load().ok();
    let mut text = prompt::build(workdir, cfg.as_ref());
    if config::storage_mode() == "tarsfs" {
        text.push_str("\n\n<storage>\nTools operate on this session's versioned workspace checkout; use workspace-relative paths.\n</storage>");
    }
    text
}

struct Inner {
    stream: Option<genai::chat::ChatStream>,
    client: Client,
    model: String,
    conversation: String,
    workdir: PathBuf,
    queue: VecDeque<String>,
    text: String,
    reasoning: String,
    finished: bool,
    rounds: u32,
    prompt_tokens: u64,
    completion_tokens: u64,
    total_tokens: u64,
    context_tokens: u64,
    cache_read_tokens: u64,
    turn_task: String,
    model_task: Option<String>,
    recovering: bool,
    context_window: u64,
    restart_requested: Option<String>,
    tool_batch: Option<ToolBatch>,
    ready_tool: Option<PreparedTool>,
}

struct ToolBatch {
    workdir: PathBuf,
    tars_dir: Option<PathBuf>,
    session: String,
    calls: VecDeque<ToolCall>,
    tars_ws: Option<Result<Arc<Mutex<tarsfs::Workspace>>, String>>,
    layer_error: Option<String>,
    restart_continuation: Option<String>,
}

struct PreparedTool {
    workdir: PathBuf,
    tars_dir: Option<PathBuf>,
    session: String,
    round: u32,
    call_id: String,
    name: String,
    args: Value,
    blocked: Option<String>,
    tars_ws: Option<Result<Arc<Mutex<tarsfs::Workspace>>, String>>,
    layer_error: Option<String>,
    task: store::Task,
}

struct EventLog {
    events: Vec<String>,
    finished: bool,
    live_start: u64,
    revision: u64,
}

struct StreamJob {
    conversation: String,
    cancel: Arc<AtomicBool>,
    notify: Notify,
    log: Mutex<EventLog>,
    revision: watch::Sender<u64>,
}

struct StreamHandle {
    conversation: String,
    job: Arc<StreamJob>,
    cursor: AsyncMutex<u64>,
    superseded: AtomicBool,
}

impl StreamJob {
    fn new(conversation: String) -> Arc<Self> {
        let (revision, _) = watch::channel(0);
        Arc::new(Self {
            conversation,
            cancel: Arc::new(AtomicBool::new(false)),
            notify: Notify::new(),
            log: Mutex::new(EventLog {
                events: Vec::new(),
                finished: false,
                live_start: 0,
                revision: 0,
            }),
            revision,
        })
    }

    fn publish(&self, event: String) {
        let revision = {
            let mut log = self.log.lock().unwrap();
            log.events.push(event);
            log.revision += 1;
            log.revision
        };
        let _ = self.revision.send_replace(revision);
    }

    fn commit_boundary(&self) {
        let mut log = self.log.lock().unwrap();
        log.live_start = log.events.len() as u64;
    }

    fn finish(&self) {
        let revision = {
            let mut log = self.log.lock().unwrap();
            if log.finished {
                return;
            }
            log.finished = true;
            log.revision += 1;
            log.revision
        };
        let _ = self.revision.send_replace(revision);
    }

    fn wake(&self) {
        let revision = {
            let mut log = self.log.lock().unwrap();
            log.revision += 1;
            log.revision
        };
        let _ = self.revision.send_replace(revision);
    }

    fn live_cursor(&self) -> u64 {
        self.log.lock().unwrap().live_start
    }
}

fn insert_reader(job: Arc<StreamJob>, cursor: u64) -> String {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let handle = Arc::new(StreamHandle {
        conversation: job.conversation.clone(),
        job,
        cursor: AsyncMutex::new(cursor),
        superseded: AtomicBool::new(false),
    });
    STREAMS.lock().unwrap().insert(id, handle);
    id.to_string()
}

fn attach_reader(job: Arc<StreamJob>, cursor: u64) -> String {
    let stale: Vec<Arc<StreamHandle>> = {
        let mut streams = STREAMS.lock().unwrap();
        let ids: Vec<u64> = streams
            .iter()
            .filter(|(_, handle)| handle.conversation == job.conversation)
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter().filter_map(|id| streams.remove(&id)).collect()
    };
    for handle in stale {
        handle.superseded.store(true, Ordering::SeqCst);
        handle.job.wake();
    }
    insert_reader(job, cursor)
}

fn finish_job(job: &Arc<StreamJob>) {
    job.finish();
    let removed = {
        let mut jobs = JOBS.lock().unwrap();
        if let Some(current) = jobs.get(&job.conversation) {
            if Arc::ptr_eq(current, job) {
                jobs.remove(&job.conversation);
                true
            } else {
                false
            }
        } else {
            false
        }
    };
    if removed {
        IDLE_NOTIFY.notify_waiters();
        kick_drain(&job.conversation);
    }
}

struct FinishJobGuard(Arc<StreamJob>);

impl Drop for FinishJobGuard {
    fn drop(&mut self) {
        finish_job(&self.0);
    }
}

fn kick_drain(session: &str) {
    let has_queue = store()
        .and_then(|database| database.queued_inputs(session))
        .map(|inputs| !inputs.is_empty())
        .unwrap_or(false);
    if !has_queue {
        return;
    }
    let session = session.to_owned();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tars drain runtime");
        let _ = runtime.block_on(drain_queue(&session));
    });
}

fn spawn_job(inner: Inner, attach: bool) -> Option<String> {
    let job = StreamJob::new(inner.conversation.clone());
    {
        let mut jobs = JOBS.lock().unwrap();
        if let Some(previous) = jobs.insert(job.conversation.clone(), job.clone()) {
            previous.cancel.store(true, Ordering::SeqCst);
            previous.notify.notify_waiters();
        }
    }
    let reader = if attach {
        Some(attach_reader(job.clone(), 0))
    } else {
        None
    };
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tars job runtime");
        runtime.block_on(run_job(job, inner));
    });
    reader
}

async fn run_job(job: Arc<StreamJob>, mut inner: Inner) {
    let _guard = FinishJobGuard(job.clone());
    let cancel = job.cancel.clone();
    loop {
        if let Some(event) = inner.queue.pop_front() {
            let finished = inner.finished && inner.queue.is_empty();
            job.publish(event);
            if finished {
                break;
            }
            continue;
        }
        if inner.finished {
            let event = done_event(&mut inner, "end");
            job.publish(event);
            break;
        }
        if inner.recovering {
            inner.recovering = false;
            recover_inner(&cancel, &mut inner).await;
            continue;
        }
        if let Some(prepared) = inner.ready_tool.take() {
            execute_prepared_tool(&cancel, prepared, &mut inner.queue).await;
            continue;
        }
        if inner.tool_batch.is_some() {
            advance_tools(&cancel, &mut inner).await;
            continue;
        }
        if cancel.load(Ordering::SeqCst) {
            let text = std::mem::take(&mut inner.text);
            let reasoning = std::mem::take(&mut inner.reasoning);
            inner.stream = None;
            if !text.is_empty() || !reasoning.is_empty() {
                append_message(
                    &inner.conversation,
                    assistant_message(&text, &reasoning, &[]),
                );
            }
            let event = done_event(&mut inner, "cancelled");
            job.publish(event);
            break;
        }
        let Some(stream) = inner.stream.as_mut() else {
            let event = done_event(&mut inner, "end");
            job.publish(event);
            break;
        };
        let next = tokio::select! {
            biased;
            _ = job.notify.notified() => None,
            item = stream.next() => Some(item),
        };
        match next {
            None => {
                let text = std::mem::take(&mut inner.text);
                let reasoning = std::mem::take(&mut inner.reasoning);
                inner.stream = None;
                append_assistant_message(
                    &mut inner,
                    assistant_message(&text, &reasoning, &[]),
                    true,
                );
                let event = done_event(&mut inner, "cancelled");
                job.publish(event);
                break;
            }
            Some(None) => {
                let text = std::mem::take(&mut inner.text);
                let reasoning = std::mem::take(&mut inner.reasoning);
                inner.stream = None;
                append_assistant_message(
                    &mut inner,
                    assistant_message(&text, &reasoning, &[]),
                    true,
                );
                let event = done_event(&mut inner, "end");
                inner.queue.push_back(event);
                continue;
            }
            Some(Some(Ok(ChatStreamEvent::Chunk(chunk)))) => {
                inner.text.push_str(&chunk.content);
                job.publish(json!({"type": "text", "delta": chunk.content}).to_string());
                continue;
            }
            Some(Some(Ok(ChatStreamEvent::ReasoningChunk(chunk)))) => {
                inner.reasoning.push_str(&chunk.content);
                job.publish(json!({"type": "reasoning", "delta": chunk.content}).to_string());
                continue;
            }
            Some(Some(Ok(ChatStreamEvent::End(end)))) => {
                inner.stream = None;
                let text = std::mem::take(&mut inner.text);
                let reasoning = std::mem::take(&mut inner.reasoning);
                let calls = tool_calls_from(end, &mut inner);
                let final_answer = calls.is_empty();
                append_assistant_message(
                    &mut inner,
                    assistant_message(&text, &reasoning, &calls),
                    final_answer,
                );
                if calls.is_empty() {
                    let event = done_event(&mut inner, "end");
                    inner.queue.push_back(event);
                    continue;
                }
                let batch = prepare_tool_batch(&inner.conversation, calls, &inner.workdir).await;
                inner.tool_batch = Some(batch);
                continue;
            }
            Some(Some(Ok(_))) => continue,
            Some(Some(Err(err))) => {
                inner.stream = None;
                let text = std::mem::take(&mut inner.text);
                let reasoning = std::mem::take(&mut inner.reasoning);
                if !text.is_empty() || !reasoning.is_empty() {
                    append_message(
                        &inner.conversation,
                        assistant_message(&text, &reasoning, &[]),
                    );
                }
                let event = error_event(&mut inner, &err.to_string());
                inner.queue.push_back(event);
                continue;
            }
        }
    }
}

fn build_client(cfg: &config::Config, conversation: &str) -> Result<Client, String> {
    let mut endpoint = cfg.base_url.clone();
    if !endpoint.ends_with('/') {
        endpoint.push('/');
    }
    let endpoint = Endpoint::from_owned(endpoint);
    let auth_data = AuthData::from_single(cfg.api_key.clone());
    let model = cfg.model.clone();
    let session = format!("tars-{conversation}");

    let mut base_options = ChatOptions::default()
        .with_capture_usage(true)
        .with_capture_content(true)
        .with_capture_tool_calls(true)
        .with_extra_headers([("x-opencode-session", session)]);
    if let Some(effort) = cfg
        .reasoning_effort
        .as_deref()
        .and_then(reasoning_effort_from_keyword)
    {
        base_options = base_options.with_reasoning_effort(effort);
    }
    if cfg.thinking_format.as_deref() == Some("deepseek") && cfg.thinking_level != "off" {
        base_options = base_options.with_extra_body(json!({"thinking": {"type": "enabled"}}));
    }

    Client::builder()
        .with_adapter_kind(AdapterKind::OpenAI)
        .with_model_mapper(ModelMapper::from_mapper_fn(|m: ModelIden| Ok(m)))
        .with_service_target_resolver(ServiceTargetResolver::from_resolver_fn(
            move |_: genai::ServiceTarget| {
                Ok(genai::ServiceTarget {
                    endpoint: endpoint.clone(),
                    auth: auth_data.clone(),
                    model: ModelIden::new(AdapterKind::OpenAI, model.clone()),
                })
            },
        ))
        .with_chat_options(base_options)
        .build()
        .map_err(|e| e.to_string())
}

fn reasoning_effort_from_keyword(keyword: &str) -> Option<ReasoningEffort> {
    match keyword.trim().to_ascii_lowercase().as_str() {
        "zero" | "none" | "off" => Some(ReasoningEffort::Zero),
        "minimal" => Some(ReasoningEffort::Minimal),
        "low" => Some(ReasoningEffort::Low),
        "medium" => Some(ReasoningEffort::Medium),
        "high" => Some(ReasoningEffort::High),
        "xhigh" => Some(ReasoningEffort::XHigh),
        "max" => Some(ReasoningEffort::Max),
        _ => None,
    }
}

fn append_message(conversation: &str, message: ChatMessage) {
    CONVS
        .lock()
        .unwrap()
        .entry(conversation.to_owned())
        .or_default()
        .push(message.clone());
    if let Err(error) = store().and_then(|s| s.append_keep_last(conversation, &message)) {
        eprintln!("tars: cannot persist message: {error}");
    }
}

fn history_of(conversation: &str) -> Vec<ChatMessage> {
    CONVS
        .lock()
        .unwrap()
        .get(conversation)
        .cloned()
        .unwrap_or_default()
}

fn assistant_message(text: &str, reasoning: &str, tool_calls: &[ToolCall]) -> ChatMessage {
    let mut message = ChatMessage::assistant(text.to_owned());
    if !reasoning.is_empty() {
        message = message.with_reasoning_content(Some(reasoning.to_owned()));
    }
    for call in tool_calls {
        message.content.push(ContentPart::ToolCall(call.clone()));
    }
    message
}

fn add_usage(inner: &mut Inner, usage: Option<&genai::chat::Usage>) {
    if let Some(usage) = usage {
        if let Ok(value) = serde_json::to_value(usage) {
            let prompt = value.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0);
            let completion = value.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0);
            let total = value.get("total_tokens").and_then(Value::as_u64).unwrap_or(0);
            let cached = usage
                .prompt_tokens_details
                .as_ref()
                .and_then(|details| details.cached_tokens)
                .unwrap_or(0);
            let cached = if cached > 0 { cached as u64 } else { 0 };
            inner.prompt_tokens += prompt;
            inner.completion_tokens += completion;
            inner.total_tokens += total;
            inner.cache_read_tokens += cached;
            if prompt + completion > 0 {
                inner.context_tokens = prompt + completion;
            }
        }
    }
}

fn cache_hit_percent(inner: &Inner) -> u64 {
    if inner.prompt_tokens == 0 {
        0
    } else {
        (inner.cache_read_tokens * 100 + inner.prompt_tokens / 2) / inner.prompt_tokens
    }
}

fn usage_json(inner: &Inner) -> Value {
    json!({
        "prompt_tokens": inner.prompt_tokens,
        "completion_tokens": inner.completion_tokens,
        "total_tokens": inner.total_tokens,
        "context_tokens": inner.context_tokens,
        "cache_read_tokens": inner.cache_read_tokens,
        "cache_hit_percent": cache_hit_percent(inner),
    })
}

fn model_task_state(inner: &mut Inner, state: &str, note: &str) {
    let Some(id) = inner.model_task.take() else {
        return;
    };
    if let Err(error) = set_task_state(&id, state, Some(json!({"note": note}))) {
        eprintln!("tars: cannot persist model task state: {error}");
    }
}

fn done_event(inner: &mut Inner, reason: &str) -> String {
    inner.finished = true;
    model_task_state(inner, "aborted", reason);
    let turn_state = match reason {
        "cancelled" => "aborted",
        "max_rounds" => "failed",
        _ => "done",
    };
    finish_turn_task(&inner.turn_task, turn_state, reason);
    if let Err(error) =
        store().and_then(|s| s.set_context_tokens(&inner.conversation, inner.context_tokens))
    {
        eprintln!("tars: cannot persist context tokens: {error}");
    }
    let workdir = inner.workdir.clone();
    let tars_dir = store::default_data_dir().ok();
    let mut usage = usage_json(inner);
    match store().and_then(|database| {
        database.add_usage_totals(
            &inner.conversation,
            inner.prompt_tokens,
            inner.completion_tokens,
            inner.cache_read_tokens,
        )
    }) {
        Ok((prompt, completion, cache_read)) => {
            usage["session_prompt_tokens"] = json!(prompt);
            usage["session_completion_tokens"] = json!(completion);
            usage["session_cache_read_tokens"] = json!(cache_read);
        }
        Err(error) => eprintln!("tars: cannot persist usage totals: {error}"),
    }
    hooks::notify(
        &workdir,
        tars_dir.as_deref(),
        "turn_end",
        Some(&inner.conversation),
        json!({
            "event": "turn_end",
            "session": inner.conversation,
            "workdir": workdir.display().to_string().replace('\\', "/"),
            "reason": reason,
            "usage": usage,
        }),
    );
    json!({"type": "done", "reason": reason, "usage": usage}).to_string()
}

fn finish_max_rounds(inner: &mut Inner) -> String {
    let note = format!(
        "Stopped after reaching the {MAX_ROUNDS}-round limit for one turn. Reply to continue; all progress and tool results so far are saved."
    );
    append_message(
        &inner.conversation,
        assistant_message(&note, "", &[]),
    );
    inner.queue.push_back(json!({"type": "note", "text": note}).to_string());
    done_event(inner, "max_rounds")
}

fn error_event(inner: &mut Inner, message: &str) -> String {
    inner.finished = true;
    model_task_state(inner, "failed", message);
    finish_turn_task(&inner.turn_task, "failed", "error");
    json!({"type": "error", "message": message}).to_string()
}

fn tool_calls_from(end: genai::chat::StreamEnd, inner: &mut Inner) -> Vec<ToolCall> {
    add_usage(inner, end.captured_usage.as_ref());
    let mut calls = Vec::new();
    if let Some(content) = end.captured_content {
        for part in content.into_parts() {
            if let ContentPart::ToolCall(call) = part {
                calls.push(call);
            }
        }
    }
    calls
}

struct ResolvedTool {
    call_id: String,
    original_name: String,
    name: String,
    args: Value,
    blocked: Option<String>,
}

async fn execute_resolved_tool(
    workdir: &Path,
    tars_dir: Option<&Path>,
    session: &str,
    call_id: &str,
    name: &str,
    args: &Value,
    blocked: Option<&str>,
    tars_ws: &Option<Result<Arc<Mutex<tarsfs::Workspace>>, String>>,
    layer_error: &Option<String>,
    cancel: Arc<AtomicBool>,
) -> tools::ToolOutput {
    let result = if let Some(reason) = blocked {
        tools::ToolOutput {
            content: reason.to_owned(),
            is_error: true,
        }
    } else if let Some(reason) = layer_error {
        tools::ToolOutput {
            content: format!("TarsFS unavailable: {reason}"),
            is_error: true,
        }
    } else if name == "tarsfs" {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "missing action argument".to_owned());
        let outcome = match action {
            Err(error) => Err(error),
            Ok(action) => {
                let workdir = workdir.to_path_buf();
                let session = session.to_owned();
                blocking(move || tarsfs::command(&workdir, &session, &action))
                    .await
                    .unwrap_or_else(|err| Err(format!("tarsfs task panicked: {err}")))
            }
        };
        match outcome {
            Ok(output) => tools::ToolOutput {
                content: output,
                is_error: false,
            },
            Err(error) => tools::ToolOutput {
                content: error,
                is_error: true,
            },
        }
    } else if let Some(Ok(ws)) = tars_ws {
        let ws = ws.clone();
        let exec_name = name.to_owned();
        let exec_args = args.clone();
        let ext_session = session.to_owned();
        let ext_tars_dir = tars_dir.map(Path::to_path_buf);
        blocking(move || {
            let mut guard = match ws.lock() {
                Ok(guard) => guard,
                Err(_) => {
                    return tools::ToolOutput {
                        content: "TarsFS workspace lock poisoned".to_owned(),
                        is_error: true,
                    };
                }
            };
            let ctx = tools::ToolContext {
                workdir: guard.dir.clone(),
                cancel,
            };
            let external =
                crate::exttools::is_tool(&exec_name, &ctx.workdir, ext_tars_dir.as_deref());
            let mut executed = tools::execute_with_ext(
                &exec_name,
                &exec_args,
                &ctx,
                &ext_session,
                ext_tars_dir.as_deref(),
            );
            if !executed.is_error
                && (matches!(exec_name.as_str(), "write" | "apply_patch" | "bash") || external)
            {
                let message = tarsfs::commit_message(&exec_name, &exec_args);
                match tarsfs::commit_in_place(&mut guard, &message) {
                    Ok(_) => {
                        if let Err(err) = tarsfs::publish_in_place(&guard) {
                            executed.content = format!(
                                "{}\nTarsFS: branch kept separate ({err})",
                                executed.content.trim_end()
                            );
                        }
                    }
                    Err(err) => {
                        executed.content =
                            format!("{}\nTarsFS: {err}", executed.content.trim_end());
                        executed.is_error = true;
                    }
                }
            }
            executed
        })
        .await
        .unwrap_or_else(|err| tools::ToolOutput {
            content: format!("tool panicked: {err}"),
            is_error: true,
        })
    } else {
        let exec_name = name.to_owned();
        let exec_args = args.clone();
        let workdir = workdir.to_path_buf();
        let ext_session = session.to_owned();
        let ext_tars_dir = tars_dir.map(Path::to_path_buf);
        blocking(move || {
            let ctx = tools::ToolContext {
                workdir,
                cancel,
            };
            tools::execute_with_ext(
                &exec_name,
                &exec_args,
                &ctx,
                &ext_session,
                ext_tars_dir.as_deref(),
            )
        })
        .await
        .unwrap_or_else(|err| tools::ToolOutput {
            content: format!("tool panicked: {err}"),
            is_error: true,
        })
    };
    let (output, is_error) = hooks::tool_result(
        workdir,
        tars_dir,
        session,
        name,
        args,
        &result.content,
        result.is_error,
    );
    tools::ToolOutput {
        content: output,
        is_error,
    }
}

fn tool_checkpoint(round: u32, call: &ToolCall, name: &str, args: &Value, blocked: Option<&str>) -> Value {
    json!({
        "round": round,
        "call_id": call.call_id,
        "original_name": call.fn_name,
        "name": name,
        "args": args,
        "blocked": blocked,
        "replay_safe": tools::replay_safe(name, args),
    })
}

fn record_tool_result(
    session: &str,
    call_id: &str,
    name: &str,
    round: u32,
    mut task: store::Task,
    result: tools::ToolOutput,
    queue: &mut VecDeque<String>,
) {
    task.state = "done".to_owned();
    task.updated = store::now_secs();
    if let Value::Object(map) = &mut task.checkpoint {
        map.insert("output".to_owned(), json!(result.content));
        map.insert("is_error".to_owned(), json!(result.is_error));
        map.insert("round".to_owned(), json!(round));
    }
    let message = ChatMessage::from(ToolResponse::new(
        call_id.to_owned(),
        result.content.clone(),
    ));
    if let Err(error) = append_message_with_tasks(session, message, std::slice::from_ref(&task)) {
        eprintln!("tars: cannot persist tool result: {error}");
        append_message(
            session,
            ChatMessage::from(ToolResponse::new(
                call_id.to_owned(),
                result.content.clone(),
            )),
        );
    }
    queue.push_back(
        json!({
            "type": "tool_result",
            "id": call_id,
            "name": name,
            "output": result.content,
            "isError": result.is_error,
        })
        .to_string(),
    );
}

async fn execute_and_record_tool(
    workdir: &Path,
    tars_dir: Option<&Path>,
    session: &str,
    round: u32,
    call: &ToolCall,
    resolved: ResolvedTool,
    task: store::Task,
    tars_ws: &Option<Result<Arc<Mutex<tarsfs::Workspace>>, String>>,
    layer_error: &Option<String>,
    cancel: Arc<AtomicBool>,
    queue: &mut VecDeque<String>,
) {
    queue.push_back(
        json!({
            "type": "tool_start",
            "id": resolved.call_id,
            "name": resolved.name,
            "args": resolved.args,
        })
        .to_string(),
    );
    let result = execute_resolved_tool(
        workdir,
        tars_dir,
        session,
        &call.call_id,
        &resolved.name,
        &resolved.args,
        resolved.blocked.as_deref(),
        tars_ws,
        layer_error,
        cancel,
    )
    .await;
    record_tool_result(
        session,
        &resolved.call_id,
        &resolved.name,
        round,
        task,
        result,
        queue,
    );
}

async fn execute_prepared_tool(
    cancel_flag: &Arc<AtomicBool>,
    prepared: PreparedTool,
    queue: &mut VecDeque<String>,
) {
    let result = execute_resolved_tool(
        &prepared.workdir,
        prepared.tars_dir.as_deref(),
        &prepared.session,
        &prepared.call_id,
        &prepared.name,
        &prepared.args,
        prepared.blocked.as_deref(),
        &prepared.tars_ws,
        &prepared.layer_error,
        cancel_flag.clone(),
    )
    .await;
    record_tool_result(
        &prepared.session,
        &prepared.call_id,
        &prepared.name,
        prepared.round,
        prepared.task,
        result,
        queue,
    );
}

async fn prepare_tool_batch(
    conversation: &str,
    calls: Vec<ToolCall>,
    workdir: &Path,
) -> ToolBatch {
    let workdir = workdir.to_path_buf();
    let tars_dir = store::default_data_dir().ok();
    let tars_ws = if config::storage_mode() == "tarsfs" {
        let workdir = workdir.clone();
        let session = conversation.to_owned();
        Some(
            blocking(move || tarsfs::workspace(&workdir, &session))
                .await
                .unwrap_or_else(|err| Err(format!("TarsFS worker failed: {err}"))),
        )
    } else {
        None
    };
    let layer_error = match &tars_ws {
        Some(Err(err)) => Some(err.clone()),
        _ => None,
    };
    ToolBatch {
        workdir,
        tars_dir,
        session: conversation.to_owned(),
        calls: calls.into(),
        tars_ws,
        layer_error,
        restart_continuation: None,
    }
}

async fn advance_tools(cancel_flag: &Arc<AtomicBool>, inner: &mut Inner) {
    loop {
        let next_call = match inner.tool_batch.as_mut() {
            Some(batch) => batch.calls.pop_front(),
            None => return,
        };
        let Some(call) = next_call else {
            let batch = inner.tool_batch.take().expect("tool batch");
            if let Some(continuation) = batch.restart_continuation {
                inner.finished = true;
                if let Ok(database) = store() {
                    let _ = database.set_context_tokens(&inner.conversation, inner.context_tokens);
                    let _ = database.add_usage_totals(
                        &inner.conversation,
                        inner.prompt_tokens,
                        inner.completion_tokens,
                        inner.cache_read_tokens,
                    );
                }
                inner.queue.push_back(
                    json!({
                        "type": "restart",
                        "continuation": continuation,
                    })
                    .to_string(),
                );
                return;
            }
            if cancel_flag.load(Ordering::SeqCst) {
                let event = done_event(inner, "cancelled");
                inner.queue.push_back(event);
                return;
            }
            if inner.rounds >= MAX_ROUNDS {
                let event = finish_max_rounds(inner);
                inner.queue.push_back(event);
                return;
            }
            inner.rounds += 1;
            if let Err(err) = begin_model_call(inner).await {
                let event = error_event(inner, &err);
                inner.queue.push_back(event);
            }
            return;
        };

        let (workdir, tars_dir, session, restart_continuation) = {
            let batch = inner.tool_batch.as_ref().expect("tool batch");
            (
                batch.workdir.clone(),
                batch.tars_dir.clone(),
                batch.session.clone(),
                batch.restart_continuation.clone(),
            )
        };

        if restart_continuation.is_some() {
            let output = "Skipped: restart requested before this call.".to_owned();
            inner.queue.push_back(
                json!({
                    "type": "tool_start",
                    "id": call.call_id,
                    "name": call.fn_name,
                    "args": call.fn_arguments,
                })
                .to_string(),
            );
            append_message(
                &session,
                ChatMessage::from(ToolResponse::new(call.call_id.clone(), output.clone())),
            );
            inner.queue.push_back(
                json!({
                    "type": "tool_result",
                    "id": call.call_id,
                    "name": call.fn_name,
                    "output": output,
                    "isError": false,
                })
                .to_string(),
            );
            continue;
        }

        let decision = hooks::tool_call(
            &workdir,
            tars_dir.as_deref(),
            &session,
            &call.fn_name,
            &call.fn_arguments,
        );
        let (name, args, blocked) = match decision {
            Ok((name, args)) => (name, args, None),
            Err(reason) => (call.fn_name.clone(), call.fn_arguments.clone(), Some(reason)),
        };
        if name == "restart" && blocked.is_none() && self_update_enabled() {
            let reason = args
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("self-update")
                .to_owned();
            let continuation = args
                .get("continuation")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
                .unwrap_or("Continue the task after restart.")
                .trim()
                .to_owned();
            let mut task = new_task(
                &session,
                "restart",
                "running",
                json!({"reason": reason, "continuation": continuation}),
            );
            if let Err(error) = save_task(&mut task) {
                eprintln!("tars: cannot persist restart task: {error}");
            }
            inner.queue.push_back(
                json!({
                    "type": "tool_start",
                    "id": call.call_id,
                    "name": "restart",
                    "args": args,
                })
                .to_string(),
            );
            let raw = format!(
                "Restart scheduled ({reason}). The host will restart and continue automatically."
            );
            let (output, is_error) = hooks::tool_result(
                &workdir,
                tars_dir.as_deref(),
                &session,
                "restart",
                &args,
                &raw,
                false,
            );
            task.state = "done".to_owned();
            patch_task(
                &mut task,
                Some("done"),
                json!({"output": output, "is_error": is_error}),
            );
            append_message_with_tasks(
                &session,
                ChatMessage::from(ToolResponse::new(call.call_id.clone(), output.clone())),
                std::slice::from_ref(&task),
            )
            .ok();
            inner.queue.push_back(
                json!({
                    "type": "tool_result",
                    "id": call.call_id,
                    "name": "restart",
                    "output": output,
                    "isError": is_error,
                })
                .to_string(),
            );
            inner.rounds += 1;
            if let Ok(Some(mut turn)) = load_task(&inner.turn_task) {
                patch_task(
                    &mut turn,
                    Some("running"),
                    json!({
                        "round": inner.rounds,
                        "restart": true,
                        "continuation": continuation,
                    }),
                );
                append_message_with_tasks(
                    &session,
                    ChatMessage::user(continuation.clone()),
                    std::slice::from_ref(&turn),
                )
                .ok();
            }
            if let Some(batch) = inner.tool_batch.as_mut() {
                batch.restart_continuation = Some(continuation);
            }
            continue;
        }

        let mut task = new_task(
            &session,
            "tool_call",
            "running",
            tool_checkpoint(inner.rounds, &call, &name, &args, blocked.as_deref()),
        );
        if let Err(error) = save_task(&mut task) {
            eprintln!("tars: cannot persist tool task: {error}");
        }
        inner.queue.push_back(
            json!({
                "type": "tool_start",
                "id": call.call_id,
                "name": name,
                "args": args,
            })
            .to_string(),
        );
        let (tars_ws, layer_error) = {
            let batch = inner.tool_batch.as_ref().expect("tool batch");
            (batch.tars_ws.clone(), batch.layer_error.clone())
        };
        inner.ready_tool = Some(PreparedTool {
            workdir,
            tars_dir,
            session,
            round: inner.rounds,
            call_id: call.call_id,
            name,
            args,
            blocked,
            tars_ws,
            layer_error,
            task,
        });
        return;
    }
}

fn patch_task(task: &mut store::Task, state: Option<&str>, entries: Value) {
    if let Some(state) = state {
        task.state = state.to_owned();
    }
    task.updated = store::now_secs();
    if let Value::Object(patch) = entries {
        if let Value::Object(checkpoint) = &mut task.checkpoint {
            for (key, value) in patch {
                checkpoint.insert(key, value);
            }
        }
    }
}

fn append_assistant_message(inner: &mut Inner, message: ChatMessage, final_answer: bool) {
    let mut tasks = Vec::new();
    if let Some(id) = inner.model_task.take() {
        if let Ok(Some(mut task)) = load_task(&id) {
            patch_task(
                &mut task,
                Some("done"),
                json!({"round": inner.rounds, "note": "response committed"}),
            );
            tasks.push(task);
        }
    }
    if final_answer {
        if let Ok(Some(mut turn)) = load_task(&inner.turn_task) {
            patch_task(&mut turn, Some("done"), json!({"reason": "end", "finished": true}));
            tasks.push(turn);
        }
    }
    if let Err(error) = append_message_with_tasks(&inner.conversation, message, &tasks) {
        eprintln!("tars: cannot persist assistant message: {error}");
    }
}

fn unresolved_tool_calls(messages: &[ChatMessage]) -> Vec<ToolCall> {
    let mut responded = std::collections::HashSet::new();
    for message in messages {
        for part in message.content.parts() {
            if let ContentPart::ToolResponse(response) = part {
                responded.insert(response.call_id.clone());
            }
        }
    }
    let mut missing = Vec::new();
    for message in messages {
        if message.role != ChatRole::Assistant {
            continue;
        }
        for part in message.content.parts() {
            if let ContentPart::ToolCall(call) = part {
                if !responded.contains(&call.call_id) {
                    missing.push(call.clone());
                }
            }
        }
    }
    missing
}

async fn begin_model_call(inner: &mut Inner) -> Result<(), String> {
    if inner.context_window > 0 {
        let workdir = inner.workdir.clone();
        let history = history_of(&inner.conversation);
        let body = if history.first().map(|m| m.role == ChatRole::System).unwrap_or(false) {
            &history[1..]
        } else {
            &history[..]
        };
        let estimated = estimate_context_tokens(body, &system_prompt(&workdir));
        let reserve = AUTO_COMPACT_RESERVE
            .min(inner.context_window / 4)
            .max(256);
        if estimated >= inner.context_window.saturating_sub(reserve) {
            match run_compaction(
                &inner.conversation,
                &workdir,
                &inner.client,
                &inner.model,
                "auto",
                None,
                1,
            )
            .await
            {
                Ok(Some(info)) => {
                    let tokens = info
                        .get("contextTokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(estimated);
                    inner.context_tokens = tokens;
                    inner.queue.push_back(
                        json!({
                            "type": "note",
                            "text": format!("Auto-compacted conversation to ~{tokens} tokens."),
                        })
                        .to_string(),
                    );
                }
                Ok(None) => {}
                Err(error) => inner.queue.push_back(
                    json!({
                        "type": "note",
                        "text": format!("Auto-compaction failed: {error}"),
                    })
                    .to_string(),
                ),
            }
        }
    }
    let round = inner.rounds.max(1);
    if let Some(mut turn) = load_task(&inner.turn_task)? {
        if let Value::Object(map) = &mut turn.checkpoint {
            map.insert("round".to_owned(), json!(round));
        }
        save_task(&mut turn)?;
    }
    let mut task = new_task(
        &inner.conversation,
        "model_call",
        "running",
        json!({"round": round}),
    );
    save_task(&mut task)?;
    inner.model_task = Some(task.id.clone());
    let tars_dir = store::default_data_dir().ok();
    let request = ChatRequest::new(history_of(&inner.conversation))
        .with_tools(tools::definitions_for(&inner.workdir, tars_dir.as_deref()));
    match inner
        .client
        .exec_chat_stream(&inner.model.clone(), request, None)
        .await
    {
        Ok(response) => {
            inner.stream = Some(response.stream);
            Ok(())
        }
        Err(err) => {
            inner.model_task = None;
            let _ = set_task_state(&task.id, "failed", Some(json!({"error": err.to_string()})));
            Err(err.to_string())
        }
    }
}

async fn recover_inner(cancel_flag: &Arc<AtomicBool>, inner: &mut Inner) {
    let workdir = inner.workdir.clone();
    let tars_dir = store::default_data_dir().ok();
    let session = inner.conversation.clone();
    let tars_ws = if config::storage_mode() == "tarsfs" {
        let workdir = workdir.clone();
        let session = session.clone();
        Some(
            blocking(move || tarsfs::workspace(&workdir, &session))
                .await
                .unwrap_or_else(|err| Err(format!("TarsFS worker failed: {err}"))),
        )
    } else {
        None
    };
    let layer_error = match &tars_ws {
        Some(Err(err)) => Some(err.clone()),
        _ => None,
    };

    let tasks = store()
        .and_then(|database| database.tasks(&session))
        .unwrap_or_default();
    for mut task in tasks.clone() {
        if (task.kind == "model_call" || task.kind == "compaction") && task.state == "running" {
            task.state = "aborted".to_owned();
            task.updated = store::now_secs();
            if let Value::Object(map) = &mut task.checkpoint {
                map.insert(
                    "note".to_owned(),
                    json!("interrupted by restart; will be retried when needed"),
                );
            }
            if let Err(error) = save_task(&mut task) {
                eprintln!("tars: cannot mark model task aborted: {error}");
            }
        }
    }

    let calls = unresolved_tool_calls(&history_of(&session));
    let had_unresolved = !calls.is_empty();
    for call in calls {
        let existing = tasks
            .iter()
            .filter(|task| {
                task.kind == "tool_call"
                    && task.checkpoint.get("call_id").and_then(Value::as_str)
                        == Some(call.call_id.as_str())
            })
            .max_by_key(|task| task.created)
            .cloned();
        if let Some(mut task) = existing {
            let checkpoint = task.checkpoint.clone();
            let name = checkpoint
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&call.fn_name)
                .to_owned();
            let args = checkpoint
                .get("args")
                .cloned()
                .unwrap_or_else(|| call.fn_arguments.clone());
            let blocked = checkpoint
                .get("blocked")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let replay_safe = checkpoint
                .get("replay_safe")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| tools::replay_safe(&name, &args));
            let resolved = ResolvedTool {
                call_id: call.call_id.clone(),
                original_name: call.fn_name.clone(),
                name: name.clone(),
                args: args.clone(),
                blocked: blocked.clone(),
            };
            if task.state == "done" || task.state == "aborted" {
                let output = checkpoint
                    .get("output")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        format!(
                            "(interrupted by restart; tool call {name} was not replayed)"
                        )
                    });
                let is_error = checkpoint
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(task.state == "aborted");
                inner.queue.push_back(
                    json!({
                        "type": "tool_start",
                        "id": call.call_id,
                        "name": name,
                        "args": args,
                    })
                    .to_string(),
                );
                let message =
                    ChatMessage::from(ToolResponse::new(call.call_id.clone(), output.clone()));
                if let Err(error) =
                    append_message_with_tasks(&session, message, std::slice::from_ref(&task))
                {
                    eprintln!("tars: cannot persist recovered tool result: {error}");
                }
                inner.queue.push_back(
                    json!({
                        "type": "tool_result",
                        "id": call.call_id,
                        "name": name,
                        "output": output,
                        "isError": is_error,
                    })
                    .to_string(),
                );
                continue;
            }
            if blocked.is_none() && !replay_safe {
                let output = format!(
                    "(interrupted by restart; tool call {name} was not replayed)"
                );
                inner.queue.push_back(
                    json!({
                        "type": "tool_start",
                        "id": call.call_id,
                        "name": name,
                        "args": args,
                    })
                    .to_string(),
                );
                task.state = "aborted".to_owned();
                task.updated = store::now_secs();
                if let Value::Object(map) = &mut task.checkpoint {
                    map.insert("output".to_owned(), json!(output));
                    map.insert("is_error".to_owned(), json!(true));
                }
                let message =
                    ChatMessage::from(ToolResponse::new(call.call_id.clone(), output.clone()));
                if let Err(error) =
                    append_message_with_tasks(&session, message, std::slice::from_ref(&task))
                {
                    eprintln!("tars: cannot persist interrupted tool result: {error}");
                }
                inner.queue.push_back(
                    json!({
                        "type": "tool_result",
                        "id": call.call_id,
                        "name": name,
                        "output": output,
                        "isError": true,
                    })
                    .to_string(),
                );
                continue;
            }
            execute_and_record_tool(
                &workdir,
                tars_dir.as_deref(),
                &session,
                checkpoint
                    .get("round")
                    .and_then(Value::as_u64)
                    .unwrap_or(inner.rounds.max(1) as u64) as u32,
                &call,
                resolved,
                task,
                &tars_ws,
                &layer_error,
                cancel_flag.clone(),
                &mut inner.queue,
            )
            .await;
            continue;
        }

        let decision = hooks::tool_call(
            &workdir,
            tars_dir.as_deref(),
            &session,
            &call.fn_name,
            &call.fn_arguments,
        );
        let (name, args, blocked) = match decision {
            Ok((name, args)) => (name, args, None),
            Err(reason) => (call.fn_name.clone(), call.fn_arguments.clone(), Some(reason)),
        };
        let mut task = new_task(
            &session,
            "tool_call",
            "running",
            tool_checkpoint(inner.rounds.max(1), &call, &name, &args, blocked.as_deref()),
        );
        if let Err(error) = save_task(&mut task) {
            eprintln!("tars: cannot persist recovered tool task: {error}");
        }
        let resolved = ResolvedTool {
            call_id: call.call_id.clone(),
            original_name: call.fn_name.clone(),
            name,
            args,
            blocked,
        };
        execute_and_record_tool(
            &workdir,
            tars_dir.as_deref(),
            &session,
            inner.rounds.max(1),
            &call,
            resolved,
            task,
            &tars_ws,
            &layer_error,
            cancel_flag.clone(),
            &mut inner.queue,
        )
        .await;
    }

    if cancel_flag.load(Ordering::SeqCst) {
        let event = done_event(inner, "cancelled");
        inner.queue.push_back(event);
        return;
    }

    let turn = load_task(&inner.turn_task)
        .ok()
        .flatten()
        .unwrap_or_else(|| new_task(&session, "turn", "running", json!({"round": 0})));
    let last_round = turn
        .checkpoint
        .get("round")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    if had_unresolved {
        if last_round.max(1) >= MAX_ROUNDS {
            let event = finish_max_rounds(inner);
            inner.queue.push_back(event);
            return;
        }
        inner.rounds = last_round.max(1) + 1;
    } else {
        inner.rounds = last_round.max(1);
    }
    inner.recovering = false;
    if let Err(err) = begin_model_call(inner).await {
        let event = error_event(inner, &err);
        inner.queue.push_back(event);
    }
}

const COMPACT_PROMPT: &str = "You are compacting a coding-agent conversation so work can continue. Summarize what was discussed and done: the user's goal and constraints, decisions made, files changed or inspected, commands run and their results, and any open tasks. Keep exact paths, identifiers, and command names. Be concise but complete. Reply with the summary only.\n\nConversation:\n";

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let clipped: String = text.chars().take(max).collect();
        format!("{clipped}...(truncated)")
    }
}

fn summarize_source(messages: &[ChatMessage]) -> String {
    let mut out = String::new();
    for message in messages {
        match message.role {
            ChatRole::User => {
                let text = message.content.texts().join("\n");
                if !text.trim().is_empty() {
                    out.push_str(&format!("User: {}\n", clip(text.trim(), 4000)));
                }
            }
            ChatRole::Assistant => {
                for part in message.content.parts() {
                    if let ContentPart::ToolCall(call) = part {
                        let args = call.fn_arguments.to_string();
                        out.push_str(&format!(
                            "Assistant called tool {} with {}\n",
                            call.fn_name,
                            clip(&args, 500)
                        ));
                    }
                }
                let text = message.content.texts().join("\n");
                if !text.trim().is_empty() {
                    out.push_str(&format!("Assistant: {}\n", clip(text.trim(), 4000)));
                }
            }
            ChatRole::Tool => {
                for part in message.content.parts() {
                    if let ContentPart::ToolResponse(response) = part {
                        out.push_str(&format!(
                            "Tool result ({}): {}\n",
                            response.fn_name.clone().unwrap_or_default(),
                            clip(&response.content, 1500)
                        ));
                    }
                }
            }
            ChatRole::System => {}
        }
    }
    clip(&out, 80_000)
}

fn estimate_text_tokens(text: &str) -> u64 {
    ((text.len() as u64) + 3) / 4
}

fn preview_line(text: &str, max_chars: usize) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single.chars();
    let preview: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else if preview.is_empty() {
        String::new()
    } else {
        preview
    }
}

fn context_message_view(message: &ChatMessage) -> (String, String, u64, usize) {
    let category;
    let label;
    let mut parts: Vec<String> = Vec::new();
    match message.role {
        ChatRole::User => {
            category = "user";
            label = "User message".to_owned();
            let text = message.content.texts().join(" ");
            if !text.trim().is_empty() {
                parts.push(text);
            }
        }
        ChatRole::Assistant => {
            category = "assistant";
            label = "Assistant message".to_owned();
            let text = message.content.texts().join(" ");
            if !text.trim().is_empty() {
                parts.push(text);
            }
            for part in message.content.parts() {
                match part {
                    ContentPart::ReasoningContent(text) => {
                        if !text.trim().is_empty() {
                            parts.push(format!("thinking: {text}"));
                        }
                    }
                    ContentPart::ToolCall(call) => {
                        parts.push(format!("call {}({})", call.fn_name, call.fn_arguments));
                    }
                    _ => {}
                }
            }
        }
        ChatRole::Tool => {
            category = "tool";
            label = "Tool output".to_owned();
            for part in message.content.parts() {
                if let ContentPart::ToolResponse(response) = part {
                    let name = response.fn_name.clone().unwrap_or_default();
                    parts.push(if name.is_empty() {
                        response.content.clone()
                    } else {
                        format!("{name}: {}", response.content)
                    });
                }
            }
        }
        ChatRole::System => {
            category = "system";
            label = "System".to_owned();
            parts.push(message.content.texts().join(" "));
        }
    }
    let text = parts.join(" ");
    let bytes = serde_json::to_string(message).map(|s| s.len()).unwrap_or(text.len() + 32);
    let tokens = ((bytes as u64) + 3) / 4;
    let chars = text.chars().count();
    (category.to_owned(), label, tokens, chars)
}

fn estimate_context_tokens(messages: &[ChatMessage], system: &str) -> u64 {
    let bytes = serde_json::to_string(messages).map(|s| s.len()).unwrap_or(0) + system.len();
    ((bytes as u64) + 3) / 4
}

const SYNC_IGNORED_DIRS: &[&str] = &[".nsh", "target", ".git", ".tars", "node_modules", "__pycache__"];

fn sync_tree(workspace: &Path, project: &Path, dir: &Path, changed: &mut Vec<String>) -> Result<(), String> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        let relative = path.strip_prefix(workspace).unwrap_or(&path);
        let relative_text = relative.to_string_lossy().replace('\\', "/");
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if meta.file_type().is_symlink() {
            if SYNC_IGNORED_DIRS.contains(&name) {
                continue;
            }
            let target = project.join(relative);
            let link = std::fs::read_link(&path).map_err(|e| e.to_string())?;
            let same = std::fs::read_link(&target)
                .map(|existing| existing == link)
                .unwrap_or(false);
            if same {
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let _ = std::fs::remove_file(&target);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&link, &target).map_err(|e| e.to_string())?;
            changed.push(relative_text);
            continue;
        }
        if meta.is_dir() {
            if SYNC_IGNORED_DIRS.contains(&name) {
                continue;
            }
            sync_tree(workspace, project, &path, changed)?;
        } else if meta.is_file() {
            let target = project.join(relative);
            let source_bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let same = std::fs::read(&target).map(|bytes| bytes == source_bytes).unwrap_or(false);
            let same_mode = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::metadata(&target)
                        .map(|m| m.permissions().mode() & 0o777 == meta.permissions().mode() & 0o777)
                        .unwrap_or(false)
                }
                #[cfg(not(unix))]
                {
                    true
                }
            };
            if same && same_mode {
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            if !same {
                std::fs::write(&target, source_bytes).map_err(|e| e.to_string())?;
            }
            #[cfg(unix)]
            std::fs::set_permissions(&target, meta.permissions()).map_err(|e| e.to_string())?;
            changed.push(relative_text);
        }
    }
    Ok(())
}

fn collect_sync_paths(workspace: &Path, dir: &Path, out: &mut std::collections::BTreeSet<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if SYNC_IGNORED_DIRS.contains(&name) {
            continue;
        }
        if meta.is_dir() && !meta.file_type().is_symlink() {
            collect_sync_paths(workspace, &path, out)?;
        } else {
            let relative = path.strip_prefix(workspace).unwrap_or(&path);
            out.insert(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

fn prune_project_tree(
    project: &Path,
    dir: &Path,
    keep: &std::collections::BTreeSet<String>,
    changed: &mut Vec<String>,
) -> Result<(), String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(()),
    };
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if SYNC_IGNORED_DIRS.contains(&name) {
            continue;
        }
        if meta.is_dir() && !meta.file_type().is_symlink() {
            prune_project_tree(project, &path, keep, changed)?;
            let is_empty = std::fs::read_dir(&path)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if is_empty {
                let _ = std::fs::remove_dir(&path);
            }
        } else {
            let relative = path.strip_prefix(project).unwrap_or(&path);
            let relative_text = relative.to_string_lossy().replace('\\', "/");
            if !keep.contains(&relative_text) {
                std::fs::remove_file(&path)
                    .map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
                changed.push(relative_text);
            }
        }
    }
    Ok(())
}

fn sync_workspace(workspace: &Path, project: &Path) -> Result<Vec<String>, String> {
    let workspace = workspace.canonicalize().unwrap_or_else(|_| workspace.to_path_buf());
    let project = project.canonicalize().unwrap_or_else(|_| project.to_path_buf());
    if workspace == project {
        return Ok(Vec::new());
    }
    let mut changed = Vec::new();
    sync_tree(&workspace, &project, &workspace, &mut changed)?;
    let mut keep = std::collections::BTreeSet::new();
    collect_sync_paths(&workspace, &workspace, &mut keep)?;
    let mut removed = Vec::new();
    prune_project_tree(&project, &project, &keep, &mut removed)?;
    changed.extend(removed);
    changed.sort();
    changed.dedup();
    Ok(changed)
}

fn build_inner(
    cfg: &config::Config,
    client: Client,
    conversation: &str,
    workdir: PathBuf,
    turn_task: String,
    rounds: u32,
    recovering: bool,
) -> Inner {
    Inner {
        stream: None,
        client,
        model: cfg.model.clone(),
        conversation: conversation.to_owned(),
        workdir,
        queue: VecDeque::new(),
        text: String::new(),
        reasoning: String::new(),
        finished: false,
        rounds: rounds.max(1),
        prompt_tokens: 0,
        completion_tokens: 0,
        total_tokens: 0,
        context_tokens: 0,
        cache_read_tokens: 0,
        turn_task,
        model_task: None,
        recovering,
        context_window: cfg.context_window,
        restart_requested: None,
        tool_batch: None,
        ready_tool: None,
    }
}

struct StartingGuard(String);

impl Drop for StartingGuard {
    fn drop(&mut self) {
        STARTING.lock().unwrap().remove(&self.0);
        IDLE_NOTIFY.notify_waiters();
    }
}

struct RecoveryStart {
    started: bool,
    stream: Option<String>,
}

fn start_recovery_job(
    conversation: &str,
    workdir: &Path,
    attach: bool,
) -> Result<RecoveryStart, String> {
    if attach {
        let existing = STREAMS
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, handle)| handle.conversation == conversation)
            .map(|(id, _)| *id)
            .max()
            .map(|id| id.to_string());
        if existing.is_some() {
            return Ok(RecoveryStart {
                started: false,
                stream: existing,
            });
        }
    }
    if let Some(job) = JOBS.lock().unwrap().get(conversation).cloned() {
        if attach {
            let cursor = job.live_cursor();
            return Ok(RecoveryStart {
                started: false,
                stream: Some(attach_reader(job, cursor)),
            });
        }
        return Ok(RecoveryStart {
            started: false,
            stream: None,
        });
    }
    let database = store()?;
    let tasks = database.tasks(conversation)?;
    let turn = tasks
        .iter()
        .filter(|task| {
            task.kind == "turn" && (task.state == "running" || task.state == "waiting")
        })
        .max_by_key(|task| (task.created, task.updated))
        .cloned();
    let Some(turn) = turn else {
        return Ok(RecoveryStart {
            started: false,
            stream: None,
        });
    };
    let cfg = config::load()?;
    let client = build_client(&cfg, conversation)?;
    let round = turn
        .checkpoint
        .get("round")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let inner = build_inner(
        &cfg,
        client,
        conversation,
        workdir.to_path_buf(),
        turn.id,
        round,
        true,
    );
    let stream = spawn_job(inner, attach);
    Ok(RecoveryStart {
        started: true,
        stream,
    })
}

fn start_recovery_stream(conversation: &str, workdir: &Path) -> Result<Option<String>, String> {
    Ok(start_recovery_job(conversation, workdir, true)?.stream)
}

async fn drain_queue(session: &str) -> Result<Option<String>, String> {
    let _guard = DRAIN_LOCK.lock().await;
    if session_active(session) {
        return Ok(None);
    }
    let database = store()?;
    let Some(input) = database.queued_inputs(session)?.into_iter().next() else {
        return Ok(None);
    };
    let cfg = config::load()?;
    let workdir = session_workdir(&database, session);
    let client = build_client(&cfg, session)?;
    STARTING.lock().unwrap().insert(session.to_owned());
    let _starting = StartingGuard(session.to_owned());
    if !CONVS.lock().unwrap().contains_key(session) {
        CONVS
            .lock()
            .unwrap()
            .insert(session.to_owned(), load_conversation(session, &workdir));
    }
    let turn = new_task(
        session,
        "turn",
        "running",
        json!({"round": 1, "input": input.text, "input_id": input.id}),
    );
    database.append_input_turn(
        session,
        &input.id,
        &ChatMessage::user(input.text.clone()),
        &turn,
    )?;
    CONVS
        .lock()
        .unwrap()
        .entry(session.to_owned())
        .or_default()
        .push(ChatMessage::user(input.text));
    let mut inner = build_inner(&cfg, client, session, workdir, turn.id.clone(), 1, false);
    if let Err(error) = begin_model_call(&mut inner).await {
        finish_turn_task(&turn.id, "failed", "request_failed");
        return Err(error);
    }
    drop(spawn_job(inner, false));
    Ok(Some(turn.id))
}

fn wait_json(database: &store::Store, session: &str, timed_out: bool) -> Value {
    let meta = database.session(session).ok().flatten();
    let stored = database.load(session).unwrap_or_default();
    let active = session_active(session);
    let queued = database
        .queued_inputs(session)
        .map(|inputs| inputs.len())
        .unwrap_or(0);
    let last_text = stored.iter().rev().find_map(|message| {
        if message.role == ChatRole::Assistant {
            let text = message.content.texts().join("");
            if !text.trim().is_empty() {
                return Some(text);
            }
        }
        None
    });
    json!({
        "session": session,
        "idle": !active && queued == 0,
        "timedOut": timed_out,
        "active": active,
        "queued": queued,
        "state": if active { "running" } else if queued > 0 { "queued" } else { "idle" },
        "contextTokens": meta.as_ref().map(|m| m.context_tokens).unwrap_or(0),
        "usage": session_usage_json(meta.as_ref()),
        "messageCount": stored.len(),
        "lastText": last_text,
    })
}

async fn run_compaction(
    conversation: &str,
    workdir: &Path,
    client: &Client,
    model: &str,
    mode: &str,
    instructions: Option<&str>,
    keep_turns: usize,
) -> Result<Option<Value>, String> {
    let database = store()?;
    let Some(meta) = database.session(conversation)? else {
        return Ok(None);
    };
    let all = database.load(conversation)?;
    let start = meta.compacted_through as usize;
    if start >= all.len() {
        return Ok(None);
    }
    let retained: Vec<ChatMessage> = all[start..]
        .iter()
        .filter(|message| message.role != ChatRole::System)
        .cloned()
        .collect();
    let user_positions: Vec<usize> = retained
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == ChatRole::User)
        .map(|(index, _)| index)
        .collect();
    if user_positions.len() < 2 {
        return Ok(None);
    }
    let keep = keep_turns.max(1).min(user_positions.len() - 1);
    let split = user_positions[user_positions.len() - keep];
    if split == 0 {
        return Ok(None);
    }
    let old = &retained[..split];
    let kept = retained[split..].to_vec();
    let mut source = String::new();
    if let Some(previous) = meta
        .summary
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        source.push_str("Earlier conversation summary:\n");
        source.push_str(previous);
        source.push_str("\n\n");
    }
    source.push_str(&summarize_source(old));
    let mut prompt = format!("{COMPACT_PROMPT}{source}");
    if let Some(extra) = instructions.filter(|text| !text.trim().is_empty()) {
        prompt.push_str("\n\nAdditional instructions:\n");
        prompt.push_str(extra);
    }
    let new_through = start as u64 + split as u64;
    let mut task = new_task(
        conversation,
        "compaction",
        "running",
        json!({"mode": mode, "through": new_through}),
    );
    save_task(&mut task)?;
    let response = match client
        .exec_chat(model, ChatRequest::new(vec![ChatMessage::user(prompt)]), None)
        .await
    {
        Ok(response) => response,
        Err(error) => {
            let _ = set_task_state(
                &task.id,
                "failed",
                Some(json!({"error": error.to_string()})),
            );
            return Err(format!("compaction failed: {error}"));
        }
    };
    let summary = response.first_text().unwrap_or("").trim().to_owned();
    if summary.is_empty() {
        let _ = set_task_state(
            &task.id,
            "failed",
            Some(json!({"error": "empty summary"})),
        );
        return Err("compaction returned an empty summary".to_owned());
    }
    let summary_message = ChatMessage::assistant(format!(
        "[Conversation summary of earlier messages]\n\n{summary}"
    ));
    let mut view = Vec::with_capacity(kept.len() + 1);
    view.push(summary_message);
    view.extend(kept.iter().cloned());
    let system = system_prompt(workdir);
    let estimated = estimate_context_tokens(&view, &system);
    patch_task(
        &mut task,
        Some("done"),
        json!({
            "summary_chars": summary.len(),
            "context_tokens": estimated,
            "messages_compacted": old.len(),
        }),
    );
    database.set_compaction(conversation, &summary, new_through, estimated, &task)?;
    let mut full = Vec::with_capacity(view.len() + 1);
    full.push(ChatMessage::system(system));
    full.extend(view.iter().cloned());
    CONVS
        .lock()
        .unwrap()
        .insert(conversation.to_owned(), full);
    Ok(Some(json!({
        "compacted": true,
        "mode": mode,
        "droppedMessages": old.len(),
        "keptMessages": kept.len(),
        "summaryChars": summary.len(),
        "contextTokens": estimated,
        "messages": transcript(&view),
    })))
}

#[module]
pub struct Tars;

fn info_json(cfg: Option<&config::Config>) -> Value {
    let ui = config::load_ui();
    json!({
        "provider": cfg.map(|cfg| cfg.provider.clone()).unwrap_or_default(),
        "model": cfg.map(|cfg| cfg.model.clone()).unwrap_or_default(),
        "modelName": cfg.map(|cfg| cfg.model_name.clone()).unwrap_or_default(),
        "contextWindow": cfg.map(|cfg| cfg.context_window).unwrap_or(0),
        "baseUrl": cfg.map(|cfg| cfg.base_url.clone()).unwrap_or_default(),
        "reasoning": cfg.map(|cfg| cfg.reasoning).unwrap_or(false),
        "thinkingLevel": cfg.map(|cfg| cfg.thinking_level.clone()).unwrap_or_else(|| "off".to_owned()),
        "thinkingLevels": cfg.map(|cfg| cfg.thinking_levels.clone()).unwrap_or_default(),
        "workdir": current_workdir().to_string_lossy(),
        "fontScale": ui.font_scale,
        "spacing": ui.spacing,
        "theme": ui.theme,
        "storage": ui.storage,
        "resumeOnStart": ui.resume_on_start,
    })
}

fn session_usage_json(meta: Option<&store::SessionMeta>) -> Value {
    match meta {
        Some(meta) => json!({
            "prompt_tokens": meta.total_prompt_tokens,
            "completion_tokens": meta.total_completion_tokens,
            "cache_read_tokens": meta.total_cache_read_tokens,
        }),
        None => json!({
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "cache_read_tokens": 0,
        }),
    }
}

#[module]
impl Tars {
    pub fn info() -> Result<String, String> {
        let cfg = config::load().ok();
        Ok(info_json(cfg.as_ref()).to_string())
    }

    pub fn models() -> Result<String, String> {
        let cfg = config::load().ok();
        let models = config::list_models()?;
        Ok(config::models_json(cfg.as_ref(), &models).to_string())
    }

    pub fn providers() -> Result<String, String> {
        let providers = config::list_providers()?;
        Ok(config::providers_json(&providers).to_string())
    }

    pub async fn refreshCatalog() -> Result<String, String> {
        let updated = tokio::task::spawn_blocking(config::refresh_catalog)
            .await
            .map_err(|e| e.to_string())??;
        Ok(json!({
            "updated": updated.is_some(),
            "version": updated,
        })
        .to_string())
    }

    pub fn login(provider: String, key: String) -> Result<String, String> {
        config::login(&provider, &key)?;
        Ok(json!({"provider": provider}).to_string())
    }

    pub fn logout(provider: String) -> Result<String, String> {
        config::logout(&provider)?;
        Ok(json!({"provider": provider}).to_string())
    }

    pub fn setModel(provider: String, model: String) -> Result<String, String> {
        let cfg = config::select_model(&provider, &model)?;
        Ok(info_json(Some(&cfg)).to_string())
    }

    pub fn setThinkingLevel(level: String) -> Result<String, String> {
        let cfg = config::set_thinking_level(&level)?;
        Ok(info_json(Some(&cfg)).to_string())
    }

    pub fn setTheme(theme: String) -> Result<String, String> {
        config::set_theme(&theme)?;
        let cfg = config::load().ok();
        Ok(info_json(cfg.as_ref()).to_string())
    }

    pub fn setStorage(mode: String) -> Result<String, String> {
        let workdir = current_workdir();
        let conversation = store()?.last_session()?.unwrap_or_default();
        tarsfs::command(&workdir, &conversation, &mode)?;
        let cfg = config::load().ok();
        Ok(info_json(cfg.as_ref()).to_string())
    }

    pub fn tarsfs(conversation: String, command: String) -> Result<String, String> {
        let workdir = current_workdir();
        tarsfs::command(&workdir, &conversation, &command)
    }

    pub fn templates() -> Result<String, String> {
        let workdir = current_workdir();
        let tars_dir = store::default_data_dir().ok();
        let templates = resources::discover_templates(&workdir, tars_dir.as_deref());
        Ok(resources::templates_json(&templates).to_string())
    }

    pub fn expandTemplate(name: String, args: String) -> Result<String, String> {
        let workdir = current_workdir();
        let tars_dir = store::default_data_dir().ok();
        let templates = resources::discover_templates(&workdir, tars_dir.as_deref());
        let template = templates
            .into_iter()
            .find(|template| template.name == name)
            .ok_or_else(|| format!("template not found: {name}"))?;
        let parsed = resources::split_args(&args);
        let text = resources::expand_template(&template.body, &parsed);
        Ok(json!({"name": template.name, "text": text}).to_string())
    }

    pub fn skills() -> Result<String, String> {
        let workdir = current_workdir();
        let tars_dir = store::default_data_dir().ok();
        let skills = resources::discover_skills(&workdir, tars_dir.as_deref());
        Ok(resources::skills_json(&skills).to_string())
    }

    pub fn skill(name: String, args: String) -> Result<String, String> {
        let workdir = current_workdir();
        let tars_dir = store::default_data_dir().ok();
        let skill = resources::discover_skills(&workdir, tars_dir.as_deref())
            .into_iter()
            .find(|skill| skill.name == name)
            .ok_or_else(|| format!("skill not found: {name}"))?;
        Ok(json!({"name": skill.name, "text": resources::skill_request(&skill, &args)}).to_string())
    }

    pub fn workdir() -> String {
        current_workdir().to_string_lossy().into_owned()
    }

    pub fn set_workdir(path: String) -> Result<String, String> {
        let dir = PathBuf::from(&path);
        let resolved = dir.canonicalize().map_err(|e| format!("bad workdir {path}: {e}"))?;
        if !resolved.is_dir() {
            return Err(format!("not a directory: {path}"));
        }
        *WORKDIR.lock().unwrap() = resolved.clone();
        let _ = config::save_workdir(&resolved);
        Ok(resolved.to_string_lossy().into_owned())
    }

    pub fn reset(conversation: String) -> () {
        CONVS.lock().unwrap().remove(&conversation);
    }

    pub fn newSession() -> String {
        new_session_id()
    }

    pub fn resume() -> Result<String, String> {
        let database = store()?;
        let session = match database.last_session()? {
            Some(last) if database.session(&last)?.is_some() => last,
            _ => new_session_id(),
        };
        let stored = database.load(&session)?;
        let meta = database.session(&session)?;
        let workdir = if meta.is_some() {
            let resolved = session_workdir(&database, &session);
            *WORKDIR.lock().unwrap() = resolved.clone();
            let _ = config::save_workdir(&resolved);
            resolved
        } else {
            current_workdir()
        };
        if meta.is_some() {
            CONVS
                .lock()
                .unwrap()
                .insert(session.clone(), load_conversation(&session, &workdir));
            let tars_dir = store::default_data_dir().ok();
            hooks::notify(
                &workdir,
                tars_dir.as_deref(),
                "session_start",
                Some(&session),
                json!({
                    "event": "session_start",
                    "session": session,
                    "workdir": workdir.display().to_string().replace('\\', "/"),
                    "reason": "resume",
                }),
            );
        }
        let pending = take_pending_continuation();
        let _ = database.prune_tasks(&session, 50);
        let (resume_stream, recovery_error) = if meta.is_some() {
            match start_recovery_stream(&session, &workdir) {
                Ok(stream) => (stream, None),
                Err(error) => (None, Some(error)),
            }
        } else {
            (None, None)
        };
        Ok(json!({
            "session": session,
            "workdir": workdir.to_string_lossy(),
            "contextTokens": meta.as_ref().map(|m| m.context_tokens).unwrap_or(0),
            "usage": session_usage_json(meta.as_ref()),
            "pending": pending,
            "resumeStream": resume_stream,
            "recoveryError": recovery_error,
            "messages": session_transcript(&stored, meta.as_ref()),
        })
        .to_string())
    }

    pub fn open(session: String) -> Result<String, String> {
        let database = store()?;
        let meta = database
            .session(&session)?
            .ok_or_else(|| format!("session not found: {session}"))?;
        let stored = database.load(&session)?;
        let mut workdir = current_workdir();
        if !meta.workdir.is_empty() {
            let dir = PathBuf::from(&meta.workdir);
            if dir.is_dir() {
                workdir = dir.canonicalize().unwrap_or(dir);
                *WORKDIR.lock().unwrap() = workdir.clone();
                let _ = config::save_workdir(&workdir);
            }
        }
        database.set_last(&session)?;
        CONVS
            .lock()
            .unwrap()
            .insert(session.clone(), load_conversation(&session, &workdir));
        let tars_dir = store::default_data_dir().ok();
        hooks::notify(
            &workdir,
            tars_dir.as_deref(),
            "session_start",
            Some(&session),
            json!({
                "event": "session_start",
                "session": session,
                "workdir": workdir.display().to_string().replace('\\', "/"),
                "reason": "open",
            }),
        );
        let _ = database.prune_tasks(&session, 50);
        let (resume_stream, recovery_error) = match start_recovery_stream(&session, &workdir) {
            Ok(stream) => (stream, None),
            Err(error) => (None, Some(error)),
        };
        Ok(json!({
            "session": session,
            "workdir": workdir.to_string_lossy(),
            "contextTokens": meta.context_tokens,
            "usage": session_usage_json(Some(&meta)),
            "resumeStream": resume_stream,
            "recoveryError": recovery_error,
            "messages": session_transcript(&stored, Some(&meta)),
        })
        .to_string())
    }

    /// The id of the newest active stream for `conversation`, or an empty string.
    pub fn active(conversation: String) -> String {
        let streams = STREAMS.lock().unwrap();
        let mut active: Option<u64> = None;
        for (id, handle) in streams.iter() {
            if handle.conversation == conversation && active.map_or(true, |current| *id > current) {
                active = Some(*id);
            }
        }
        active.map(|id| id.to_string()).unwrap_or_default()
    }

    /// Read-only snapshot of a session's transcript and whether a turn is still running.
    pub fn progress(session: String) -> Result<String, String> {
        let database = store()?;
        let meta = database.session(&session)?;
        let stored = database.load(&session)?;
        let active = session_active(&session);
        let queued = database
            .queued_inputs(&session)
            .map(|inputs| inputs.len())
            .unwrap_or(0);
        Ok(json!({
            "session": session,
            "active": active,
            "queued": queued,
            "state": if active { "running" } else if queued > 0 { "queued" } else { "idle" },
            "contextTokens": meta.as_ref().map(|m| m.context_tokens).unwrap_or(0),
            "usage": session_usage_json(meta.as_ref()),
            "messages": session_transcript(&stored, meta.as_ref()),
        })
        .to_string())
    }

    pub fn sessions() -> Result<String, String> {
        let list: Vec<Value> = store()?
            .list_sessions()?
            .into_iter()
            .map(|meta| {
                json!({
                    "id": meta.id,
                    "title": meta.title,
                    "workdir": meta.workdir,
                    "updated": meta.updated,
                    "parent": meta.parent,
                })
            })
            .collect();
        Ok(Value::Array(list).to_string())
    }

    pub async fn fork(conversation: String) -> Result<String, String> {
        let workdir = current_workdir();
        let database = store()?;
        let new_id = new_session_id();
        database.fork(&conversation, &new_id)?;
        if config::storage_mode() == "tarsfs" {
            if let Err(err) = tarsfs::fork_session(&workdir, &conversation, &new_id) {
                eprintln!("tars: cannot fork tarsfs branch: {err}");
            }
        }
        CONVS
            .lock()
            .unwrap()
            .insert(new_id.clone(), load_conversation(&new_id, &workdir));
        Ok(new_id)
    }

    pub async fn compact(conversation: String) -> Result<String, String> {
        let cfg = config::load()?;
        let workdir = current_workdir();
        if !CONVS.lock().unwrap().contains_key(&conversation) {
            reload_conversation(&conversation, &workdir);
        }
        let client = build_client(&cfg, &conversation)?;
        match run_compaction(
            &conversation,
            &workdir,
            &client,
            &cfg.model,
            "manual",
            None,
            2,
        )
        .await?
        {
            Some(mut info) => {
                info["compacted"] = json!(true);
                Ok(info.to_string())
            }
            None => Ok(json!({
                "compacted": false,
                "reason": "Not enough history to compact yet.",
            })
            .to_string()),
        }
    }

    pub fn tasks(session: String) -> Result<String, String> {
        let list = store()?.tasks(&session)?;
        let items: Vec<Value> = list
            .into_iter()
            .map(|task| {
                json!({
                    "id": task.id,
                    "kind": task.kind,
                    "state": task.state,
                    "round": task.checkpoint.get("round"),
                    "toolName": task.checkpoint.get("name").or_else(|| task.checkpoint.get("original_name")),
                    "callId": task.checkpoint.get("call_id"),
                    "mode": task.checkpoint.get("mode"),
                    "note": task.checkpoint.get("note").or_else(|| task.checkpoint.get("reason")),
                    "args": task.checkpoint.get("args"),
                    "output": task.checkpoint.get("output"),
                    "isError": task.checkpoint.get("is_error"),
                    "error": task.checkpoint.get("error"),
                    "blocked": task.checkpoint.get("blocked"),
                    "replaySafe": task.checkpoint.get("replay_safe"),
                    "created": task.created,
                    "updated": task.updated,
                })
            })
            .collect();
        Ok(json!({"tasks": items}).to_string())
    }

    pub fn context(session: String) -> Result<String, String> {
        let cfg = config::load().ok();
        let database = store()?;
        let workdir = session_workdir(&database, &session);
        let meta = database.session(&session)?;
        let stored = database.load(&session)?;
        let tars_dir = store::default_data_dir().ok();
        let mut stack: Vec<Value> = Vec::new();
        let mut system_text = String::new();
        let mut system_chars = 0usize;
        for (label, text) in prompt::build_sections(&workdir, cfg.as_ref(), tars_dir.as_deref()) {
            let tokens = estimate_text_tokens(&text);
            let chars = text.chars().count();
            system_text.push_str(&text);
            system_chars += chars;
            stack.push(json!({
                "label": label,
                "category": "system",
                "tokens": tokens,
                "chars": chars,
                "preview": preview_line(&text, 600),
            }));
        }
        if config::storage_mode() == "tarsfs" {
            let text = "<storage>\nTools operate on this session's versioned workspace checkout; use workspace-relative paths.\n</storage>";
            let tokens = estimate_text_tokens(text);
            let chars = text.chars().count();
            system_text.push_str(text);
            system_chars += chars;
            stack.push(json!({
                "label": "Storage",
                "category": "system",
                "tokens": tokens,
                "chars": chars,
                "preview": preview_line(text, 600),
            }));
        }
        let tool_defs = tools::definitions_for(&workdir, tars_dir.as_deref());
        let tool_text = serde_json::to_string(&tool_defs).unwrap_or_default();
        let tool_tokens = estimate_text_tokens(&tool_text);
        let tool_chars = tool_text.chars().count();
        let tool_names = tool_defs.iter().map(|tool| tool.name.to_string()).collect::<Vec<_>>().join(", ");
        stack.push(json!({
            "label": "Tool definitions",
            "category": "tools",
            "tokens": tool_tokens,
            "chars": tool_chars,
            "preview": preview_line(&format!("{} tools: {tool_names}", tool_defs.len()), 600),
        }));
        let start = meta.as_ref().map(|m| m.compacted_through as usize).unwrap_or(0);
        if let Some(summary) = meta
            .as_ref()
            .and_then(|m| m.summary.as_deref())
            .filter(|text| !text.trim().is_empty())
        {
            let text = format!("[Conversation summary of earlier messages]\n\n{summary}");
            stack.push(json!({
                "label": "Conversation summary",
                "category": "summary",
                "tokens": estimate_text_tokens(&text),
                "chars": text.chars().count(),
                "preview": preview_line(&text, 600),
            }));
        }
        for message in stored.iter().skip(start).filter(|message| message.role != ChatRole::System) {
            let (category, label, tokens, chars) = context_message_view(message);
            let preview = {
                let mut parts: Vec<String> = Vec::new();
                let text = message.content.texts().join(" ");
                if !text.trim().is_empty() {
                    parts.push(text);
                }
                for part in message.content.parts() {
                    match part {
                        ContentPart::ReasoningContent(text) if !text.trim().is_empty() => {
                            parts.push(format!("thinking: {text}"));
                        }
                        ContentPart::ToolCall(call) => {
                            parts.push(format!("{}({})", call.fn_name, call.fn_arguments));
                        }
                        ContentPart::ToolResponse(response) => parts.push(response.content.clone()),
                        _ => {}
                    }
                }
                preview_line(&parts.join(" "), 600)
            };
            stack.push(json!({
                "label": label,
                "category": category,
                "tokens": tokens,
                "chars": chars,
                "preview": preview,
            }));
        }
        let used_tokens: u64 = stack
            .iter()
            .filter_map(|item| item.get("tokens").and_then(Value::as_u64))
            .sum();
        let context_window = cfg.as_ref().map(|cfg| cfg.context_window).unwrap_or(0);
        let category_keys = ["system", "tools", "summary", "user", "assistant", "tool"];
        let mut categories: Vec<Value> = Vec::new();
        for key in category_keys {
            let tokens: u64 = stack
                .iter()
                .filter(|item| item.get("category").and_then(Value::as_str) == Some(key))
                .filter_map(|item| item.get("tokens").and_then(Value::as_u64))
                .sum();
            if tokens > 0 {
                categories.push(json!({"key": key, "tokens": tokens}));
            }
        }
        if context_window > used_tokens {
            categories.push(json!({"key": "free", "tokens": context_window - used_tokens}));
        }
        let reported = meta.as_ref().map(|m| m.context_tokens).unwrap_or(0);
        let autocompact_buffer = if context_window > 0 {
            AUTO_COMPACT_RESERVE
                .min(context_window / 4)
                .max(256)
                .min(context_window)
        } else {
            0
        };
        let memory_files: Vec<Value> = prompt::load_context_files(&workdir, tars_dir.as_deref())
            .into_iter()
            .map(|(path, content)| {
                json!({
                    "path": path.display().to_string().replace('\\', "/"),
                    "tokens": estimate_text_tokens(&content),
                })
            })
            .collect();
        let skills: Vec<Value> = resources::discover_skills(&workdir, tars_dir.as_deref())
            .into_iter()
            .filter(|skill| !skill.disable_model_invocation)
            .map(|skill| {
                json!({
                    "name": skill.name,
                    "description": skill.description,
                    "path": skill.path.display().to_string().replace('\\', "/"),
                    "tokens": estimate_text_tokens(&skill.body),
                })
            })
            .collect();
        let total_chars = system_chars
            + stack
                .iter()
                .filter(|item| item.get("category").and_then(Value::as_str) != Some("system"))
                .filter_map(|item| item.get("chars").and_then(Value::as_u64))
                .sum::<u64>() as usize;
        Ok(json!({
            "session": session,
            "workdir": workdir.to_string_lossy(),
            "contextWindow": context_window,
            "usedTokens": used_tokens,
            "reportedTokens": reported,
            "freeTokens": context_window.saturating_sub(used_tokens),
            "autocompactBuffer": autocompact_buffer,
            "memoryFiles": memory_files,
            "skills": skills,
            "chars": total_chars,
            "categories": categories,
            "stack": stack,
        })
        .to_string())
    }

    pub async fn send(conversation: String, text: String) -> Result<String, String> {
        let cfg = config::load()?;
        let database = store()?;
        let workdir = session_workdir(&database, &conversation);
        let client = build_client(&cfg, &conversation)?;
        let tars_dir = store::default_data_dir().ok();
        let text = hooks::before_send(&workdir, tars_dir.as_deref(), &conversation, &text)?;

        let needs_load = !CONVS.lock().unwrap().contains_key(&conversation);
        if needs_load {
            CONVS
                .lock()
                .unwrap()
                .insert(conversation.clone(), load_conversation(&conversation, &workdir));
        }
        database.ensure_session(&conversation, &workdir.to_string_lossy())?;
        database.set_last(&conversation)?;
        let _ = database.prune_tasks(&conversation, 50);
        let turn = new_task(
            &conversation,
            "turn",
            "running",
            json!({"round": 1, "input": text}),
        );
        append_message_with_tasks(
            &conversation,
            ChatMessage::user(text),
            std::slice::from_ref(&turn),
        )?;

        let mut inner = build_inner(
            &cfg,
            client,
            &conversation,
            workdir,
            turn.id.clone(),
            1,
            false,
        );
        if let Err(error) = begin_model_call(&mut inner).await {
            finish_turn_task(&turn.id, "failed", "request_failed");
            return Err(error);
        }
        Ok(spawn_job(inner, true).expect("foreground job has a reader"))
    }

    /// Create a stored session in `workdir` without opening it or changing the active session.
    pub fn createSession(workdir: String, title: String) -> Result<String, String> {
        let dir = if workdir.trim().is_empty() {
            current_workdir()
        } else {
            let path = PathBuf::from(workdir.trim());
            let resolved = path
                .canonicalize()
                .map_err(|e| format!("bad workdir {}: {e}", path.display()))?;
            if !resolved.is_dir() {
                return Err(format!("not a directory: {}", path.display()));
            }
            resolved
        };
        let database = store()?;
        let base = new_session_id();
        let mut id = base.clone();
        let mut suffix = 1;
        while database.session(&id)?.is_some() {
            id = format!("{base}-{suffix}");
            suffix += 1;
        }
        database.ensure_session(&id, &dir.to_string_lossy())?;
        if !title.trim().is_empty() {
            database.set_title(&id, title.trim())?;
        }
        Ok(id)
    }

    /// Queue a message for a session. When the session is idle, a turn starts immediately.
    /// A running turn is never interrupted, and the UI's active session is not changed.
    pub async fn post(session: String, text: String) -> Result<String, String> {
        let database = store()?;
        let existing = database.session(&session)?;
        let workdir = if existing.is_some() {
            session_workdir(&database, &session)
        } else {
            current_workdir()
        };
        if existing.is_none() {
            database.ensure_session(&session, &workdir.to_string_lossy())?;
        }
        let tars_dir = store::default_data_dir().ok();
        let text = hooks::before_send(&workdir, tars_dir.as_deref(), &session, &text)?;
        if text.trim().is_empty() {
            return Err("empty message".to_owned());
        }
        if database.queued_inputs(&session)?.len() >= 100 {
            return Err("session queue is full".to_owned());
        }
        let input = database.enqueue_input(&session, &text)?;
        let started = drain_queue(&session).await?.is_some();
        let active = session_active(&session);
        let queued = database.queued_inputs(&session)?.len();
        Ok(json!({
            "session": session,
            "input": input.id,
            "started": started,
            "active": active,
            "queued": queued,
        })
        .to_string())
    }

    /// Wait until a session has no running turn and no queued inputs, or until timeoutMs elapses.
    pub async fn waitSession(session: String, timeoutMs: u64) -> Result<String, String> {
        let database = store()?;
        let timeout = Duration::from_millis(timeoutMs.min(600_000));
        let start = tokio::time::Instant::now();
        loop {
            let notified = IDLE_NOTIFY.notified();
            if !session_active(&session) && database.queued_inputs(&session)?.is_empty() {
                return Ok(wait_json(&database, &session, false).to_string());
            }
            if timeoutMs == 0 || start.elapsed() >= timeout {
                return Ok(wait_json(&database, &session, true).to_string());
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            let _ = tokio::time::timeout(remaining, notified).await;
        }
    }

    /// Resume unfinished turns and queued inputs in every session, in the background.
    pub async fn recoverAll() -> Result<String, String> {
        let database = store()?;
        let sessions = database.list_sessions()?;
        let mut resumed = Vec::new();
        for meta in sessions {
            if session_active(&meta.id) {
                continue;
            }
            let unfinished_turn = database
                .unfinished_tasks(&meta.id)?
                .iter()
                .any(|task| task.kind == "turn");
            let queued = database.queued_inputs(&meta.id)?.len();
            if unfinished_turn {
                let workdir = session_workdir(&database, &meta.id);
                match start_recovery_job(&meta.id, &workdir, false) {
                    Ok(result) if result.started => {
                        resumed.push(json!({"session": meta.id, "action": "resume"}))
                    }
                    Ok(_) => {}
                    Err(error) => resumed
                        .push(json!({"session": meta.id, "action": "error", "error": error})),
                }
            } else if queued > 0 {
                match drain_queue(&meta.id).await {
                    Ok(Some(_)) => resumed.push(json!({"session": meta.id, "action": "queue"})),
                    Ok(None) => {}
                    Err(error) => resumed
                        .push(json!({"session": meta.id, "action": "error", "error": error})),
                }
            }
        }
        Ok(json!({"resumed": resumed}).to_string())
    }

    /// Cancel the active turn of a session, if any.
    pub fn cancelSession(session: String) -> () {
        if let Some(job) = JOBS.lock().unwrap().get(&session).cloned() {
            job.cancel.store(true, Ordering::SeqCst);
            job.notify.notify_waiters();
        }
    }

    pub async fn next_event(id: String) -> Result<String, String> {
        let id_num: u64 = id.parse().map_err(|_| "bad stream id".to_owned())?;
        let handle = STREAMS
            .lock()
            .unwrap()
            .get(&id_num)
            .cloned()
            .ok_or_else(|| "unknown stream".to_owned())?;
        let mut cursor = handle.cursor.lock().await;
        loop {
            if handle.superseded.load(Ordering::SeqCst) {
                drop(cursor);
                return Ok(json!({"type": "done", "reason": "superseded"}).to_string());
            }
            let mut revision = handle.job.revision.subscribe();
            let (event, finished) = {
                let log = handle.job.log.lock().unwrap();
                let next = log.events.get(*cursor as usize).cloned();
                if next.is_some() {
                    *cursor += 1;
                }
                let finished = log.finished && *cursor >= log.events.len() as u64;
                (next, finished)
            };
            if let Some(event) = event {
                if finished {
                    drop(cursor);
                    STREAMS.lock().unwrap().remove(&id_num);
                }
                return Ok(event);
            }
            if finished {
                drop(cursor);
                STREAMS.lock().unwrap().remove(&id_num);
                return Ok(json!({"type": "done"}).to_string());
            }
            if revision.changed().await.is_err() {
                drop(cursor);
                return Ok(json!({"type": "done"}).to_string());
            }
        }
    }

    pub fn restart() -> Result<String, String> {
        if !self_update_enabled() {
            return Err("restart is unavailable in packaged builds".to_owned());
        }
        let workdir = current_workdir();
        let session = store()?.last_session()?.ok_or_else(|| "no active session".to_owned())?;
        let workspace = if config::storage_mode() == "tarsfs" {
            let ws = tarsfs::workspace(&workdir, &session)?;
            tarsfs::commit(&ws, "checkpoint before restart")?;
            let dir = ws
                .lock()
                .map_err(|_| "TarsFS workspace lock poisoned".to_owned())?
                .dir
                .clone();
            dir
        } else {
            workdir.clone()
        };
        let changed = sync_workspace(&workspace, &workdir)?;
        let (resume_stream, recovery_error) = match start_recovery_stream(&session, &workdir) {
            Ok(stream) => (stream, None),
            Err(error) => (None, Some(error)),
        };
        Ok(json!({
            "restarting": true,
            "synced": changed,
            "resumeStream": resume_stream,
            "recoveryError": recovery_error,
        })
        .to_string())
    }

    pub fn cancel(id: String) -> () {
        if let Ok(id) = id.parse::<u64>() {
            if let Some(handle) = STREAMS.lock().unwrap().get(&id) {
                handle.job.cancel.store(true, Ordering::SeqCst);
                handle.job.notify.notify_waiters();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_tool_calls_are_ordered_and_complete() {
        let mut assistant = ChatMessage::assistant("checking");
        assistant.content.push(ContentPart::ToolCall(ToolCall {
            call_id: "c1".to_owned(),
            fn_name: "read".to_owned(),
            fn_arguments: json!({"path": "a"}),
            thought_signatures: None,
        }));
        assistant.content.push(ContentPart::ToolCall(ToolCall {
            call_id: "c2".to_owned(),
            fn_name: "bash".to_owned(),
            fn_arguments: json!({"command": "ls"}),
            thought_signatures: None,
        }));
        let messages = vec![
            ChatMessage::user("go"),
            assistant,
            ChatMessage::from(ToolResponse::new("c1", "body")),
        ];
        let missing = unresolved_tool_calls(&messages);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].call_id, "c2");
        let mut complete = messages;
        complete.push(ChatMessage::from(ToolResponse::new("c2", "out")));
        assert!(unresolved_tool_calls(&complete).is_empty());
    }

    #[test]
    fn sync_workspace_copies_changes_and_skips_ignored() {
        let base = std::env::temp_dir().join(format!("tars-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let workspace = base.join("workspace");
        let project = base.join("project");
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        std::fs::create_dir_all(workspace.join("target")).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(workspace.join("src/a.rs"), "fn a() {}\n").unwrap();
        std::fs::write(workspace.join("target/skip"), "no").unwrap();
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::write(project.join(".git/keep"), "git\n").unwrap();
        std::fs::write(project.join("stale.txt"), "old\n").unwrap();
        let changed = sync_workspace(&workspace, &project).unwrap();
        assert_eq!(
            changed,
            vec!["src/a.rs".to_owned(), "stale.txt".to_owned()]
        );
        assert_eq!(
            std::fs::read_to_string(project.join("src/a.rs")).unwrap(),
            "fn a() {}\n"
        );
        assert!(!project.join("stale.txt").exists());
        assert!(project.join(".git/keep").exists());
        assert!(!project.join("target/skip").exists());
        assert!(sync_workspace(&workspace, &project).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn pending_continuation_is_consumed_once() {
        let dir = std::env::temp_dir().join(format!("tars-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(take_pending_from(&dir), None);
        std::fs::write(dir.join("pending.json"), "{\"text\":\"continue the task\"}").unwrap();
        assert_eq!(take_pending_from(&dir).as_deref(), Some("continue the task"));
        assert_eq!(take_pending_from(&dir), None);
        std::fs::write(dir.join("pending.json"), "plain text").unwrap();
        assert_eq!(take_pending_from(&dir).as_deref(), Some("plain text"));
        std::fs::write(dir.join("pending.json"), "{\"text\":\"   \"}").unwrap();
        assert_eq!(take_pending_from(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
