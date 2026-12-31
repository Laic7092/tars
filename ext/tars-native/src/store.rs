use genai::chat::{ChatMessage, ChatRole};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const SESSIONS: TableDefinition<&str, &[u8]> = TableDefinition::new("sessions");
const MESSAGES: TableDefinition<&str, &[u8]> = TableDefinition::new("messages");
const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
const TASKS: TableDefinition<&str, &[u8]> = TableDefinition::new("tasks");
const QUEUE: TableDefinition<&str, &[u8]> = TableDefinition::new("queue");
const LAST_SESSION: &str = "last_session";
static INPUT_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    pub workdir: String,
    pub created: u64,
    pub updated: u64,
    pub count: u64,
    #[serde(default)]
    pub context_tokens: u64,
    #[serde(default)]
    pub total_prompt_tokens: u64,
    #[serde(default)]
    pub total_completion_tokens: u64,
    #[serde(default)]
    pub total_cache_read_tokens: u64,
    pub parent: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub compacted_through: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub session: String,
    pub kind: String,
    pub state: String,
    pub checkpoint: serde_json::Value,
    pub created: u64,
    pub updated: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Input {
    pub id: String,
    pub session: String,
    pub text: String,
    pub created: u64,
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

fn message_key(session: &str, seq: u64) -> String {
    format!("{session}\0{seq:020}")
}

fn queue_key(session: &str, id: &str) -> String {
    format!("{session}\0{id}")
}

pub struct Store {
    db: Database,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let db = Database::create(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        Ok(Self { db })
    }

    pub fn ensure_session(&self, id: &str, workdir: &str) -> Result<SessionMeta, String> {
        if let Some(meta) = self.session(id)? {
            return Ok(meta);
        }
        let timestamp = now_secs();
        let meta = SessionMeta {
            id: id.to_owned(),
            title: String::new(),
            workdir: workdir.to_owned(),
            created: timestamp,
            updated: timestamp,
            count: 0,
            context_tokens: 0,
            total_prompt_tokens: 0,
            total_completion_tokens: 0,
            total_cache_read_tokens: 0,
            parent: None,
            summary: None,
            compacted_through: 0,
        };
        self.write_session(&meta)?;
        Ok(meta)
    }

    pub fn session(&self, id: &str) -> Result<Option<SessionMeta>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = match txn.open_table(SESSIONS) {
            Ok(table) => table,
            Err(_) => return Ok(None),
        };
        match table.get(id).map_err(|e| e.to_string())? {
            Some(value) => {
                let meta: SessionMeta = serde_json::from_slice(value.value()).map_err(|e| e.to_string())?;
                Ok(Some(meta))
            }
            None => Ok(None),
        }
    }

    fn write_session(&self, meta: &SessionMeta) -> Result<(), String> {
        let bytes = serde_json::to_vec(meta).map_err(|e| e.to_string())?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(SESSIONS).map_err(|e| e.to_string())?;
            table.insert(meta.id.as_str(), bytes.as_slice()).map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn append(&self, session: &str, message: &ChatMessage) -> Result<(), String> {
        self.append_inner(session, message, &[], true, None)
    }

    pub fn append_with_task(
        &self,
        session: &str,
        message: &ChatMessage,
        task: &Task,
    ) -> Result<(), String> {
        self.append_inner(session, message, std::slice::from_ref(task), true, None)
    }

    pub fn append_with_tasks(
        &self,
        session: &str,
        message: &ChatMessage,
        tasks: &[Task],
    ) -> Result<(), String> {
        self.append_inner(session, message, tasks, true, None)
    }

    pub fn append_keep_last(&self, session: &str, message: &ChatMessage) -> Result<(), String> {
        self.append_inner(session, message, &[], false, None)
    }

    pub fn append_with_tasks_keep_last(
        &self,
        session: &str,
        message: &ChatMessage,
        tasks: &[Task],
    ) -> Result<(), String> {
        self.append_inner(session, message, tasks, false, None)
    }

    pub fn append_input_turn(
        &self,
        session: &str,
        input_id: &str,
        message: &ChatMessage,
        turn_task: &Task,
    ) -> Result<(), String> {
        self.append_inner(
            session,
            message,
            std::slice::from_ref(turn_task),
            false,
            Some(input_id),
        )
    }

    pub fn enqueue_input(&self, session: &str, text: &str) -> Result<Input, String> {
        if self.session(session)?.is_none() {
            return Err(format!("unknown session: {session}"));
        }
        let created = now_secs();
        let nanos = now_nanos();
        let seq = INPUT_SEQ.fetch_add(1, Ordering::SeqCst);
        let input = Input {
            id: format!("i{nanos}-{seq}"),
            session: session.to_owned(),
            text: text.to_owned(),
            created,
        };
        let key = queue_key(session, &input.id);
        let bytes = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(QUEUE).map_err(|e| e.to_string())?;
            table
                .insert(key.as_str(), bytes.as_slice())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(input)
    }

    pub fn queued_inputs(&self, session: &str) -> Result<Vec<Input>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = match txn.open_table(QUEUE) {
            Ok(table) => table,
            Err(_) => return Ok(Vec::new()),
        };
        let mut inputs = Vec::new();
        for entry in table.iter().map_err(|e| e.to_string())? {
            let (_, value) = entry.map_err(|e| e.to_string())?;
            if let Ok(input) = serde_json::from_slice::<Input>(value.value()) {
                if input.session == session {
                    inputs.push(input);
                }
            }
        }
        inputs.sort_by(|a, b| {
            a.created
                .cmp(&b.created)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(inputs)
    }

    pub fn remove_input(&self, session: &str, input_id: &str) -> Result<bool, String> {
        let key = queue_key(session, input_id);
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        let removed = {
            let mut table = txn.open_table(QUEUE).map_err(|e| e.to_string())?;
            table.remove(key.as_str()).map_err(|e| e.to_string())?.is_some()
        };
        txn.commit().map_err(|e| e.to_string())?;
        Ok(removed)
    }

    fn append_inner(
        &self,
        session: &str,
        message: &ChatMessage,
        tasks_to_put: &[Task],
        touch_last: bool,
        consume_input: Option<&str>,
    ) -> Result<(), String> {
        let mut meta = self
            .session(session)?
            .ok_or_else(|| format!("unknown session: {session}"))?;
        let payload = serde_json::to_vec(message).map_err(|e| e.to_string())?;
        let key = message_key(session, meta.count);
        let timestamp = now_secs();
        if meta.title.is_empty() && message.role == ChatRole::User {
            if let Some(text) = message_text(message) {
                if !text.trim().is_empty() {
                    meta.title = text.trim().chars().take(80).collect();
                }
            }
        }
        meta.count += 1;
        meta.updated = timestamp;

        let meta_bytes = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut messages = txn.open_table(MESSAGES).map_err(|e| e.to_string())?;
            messages
                .insert(key.as_str(), payload.as_slice())
                .map_err(|e| e.to_string())?;
            let mut sessions = txn.open_table(SESSIONS).map_err(|e| e.to_string())?;
            sessions
                .insert(session, meta_bytes.as_slice())
                .map_err(|e| e.to_string())?;
            if !tasks_to_put.is_empty() {
                let mut tasks = txn.open_table(TASKS).map_err(|e| e.to_string())?;
                for task in tasks_to_put {
                    let bytes = serde_json::to_vec(task).map_err(|e| e.to_string())?;
                    tasks
                        .insert(task.id.as_str(), bytes.as_slice())
                        .map_err(|e| e.to_string())?;
                }
            }
            if let Some(input_id) = consume_input {
                let key = queue_key(session, input_id);
                let mut queue = txn.open_table(QUEUE).map_err(|e| e.to_string())?;
                let present = queue
                    .remove(key.as_str())
                    .map_err(|e| e.to_string())?
                    .is_some();
                if !present {
                    return Err(format!("input already taken: {input_id}"));
                }
            }
        }
        txn.commit().map_err(|e| e.to_string())?;
        if touch_last {
            self.set_last(session)?;
        }
        Ok(())
    }

    pub fn set_title(&self, session: &str, title: &str) -> Result<(), String> {
        let Some(mut meta) = self.session(session)? else {
            return Err(format!("unknown session: {session}"));
        };
        meta.title = title.to_owned();
        meta.updated = now_secs();
        self.write_session(&meta)
    }

    pub fn put_task(&self, task: &Task) -> Result<(), String> {
        let bytes = serde_json::to_vec(task).map_err(|e| e.to_string())?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(TASKS).map_err(|e| e.to_string())?;
            table
                .insert(task.id.as_str(), bytes.as_slice())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn task(&self, id: &str) -> Result<Option<Task>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = match txn.open_table(TASKS) {
            Ok(table) => table,
            Err(_) => return Ok(None),
        };
        match table.get(id).map_err(|e| e.to_string())? {
            Some(value) => {
                let task: Task =
                    serde_json::from_slice(value.value()).map_err(|e| e.to_string())?;
                Ok(Some(task))
            }
            None => Ok(None),
        }
    }

    pub fn tasks(&self, session: &str) -> Result<Vec<Task>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = match txn.open_table(TASKS) {
            Ok(table) => table,
            Err(_) => return Ok(Vec::new()),
        };
        let mut tasks = Vec::new();
        for entry in table.iter().map_err(|e| e.to_string())? {
            let (_, value) = entry.map_err(|e| e.to_string())?;
            if let Ok(task) = serde_json::from_slice::<Task>(value.value()) {
                if task.session == session {
                    tasks.push(task);
                }
            }
        }
        tasks.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
        Ok(tasks)
    }

    pub fn unfinished_tasks(&self, session: &str) -> Result<Vec<Task>, String> {
        Ok(self
            .tasks(session)?
            .into_iter()
            .filter(|task| task.state == "running" || task.state == "waiting")
            .collect())
    }

    pub fn load(&self, session: &str) -> Result<Vec<ChatMessage>, String> {
        let Some(meta) = self.session(session)? else {
            return Ok(Vec::new());
        };
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = match txn.open_table(MESSAGES) {
            Ok(table) => table,
            Err(_) => return Ok(Vec::new()),
        };
        let mut messages = Vec::with_capacity(meta.count as usize);
        for seq in 0..meta.count {
            let key = message_key(session, seq);
            if let Some(value) = table.get(key.as_str()).map_err(|e| e.to_string())? {
                let message: ChatMessage =
                    serde_json::from_slice(value.value()).map_err(|e| e.to_string())?;
                messages.push(message);
            }
        }
        Ok(messages)
    }

    pub fn replace(&self, session: &str, messages: &[ChatMessage]) -> Result<(), String> {
        let mut meta = self
            .session(session)?
            .ok_or_else(|| format!("unknown session: {session}"))?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(MESSAGES).map_err(|e| e.to_string())?;
            for seq in 0..meta.count {
                let key = message_key(session, seq);
                table.remove(key.as_str()).map_err(|e| e.to_string())?;
            }
            for (seq, message) in messages.iter().enumerate() {
                let key = message_key(session, seq as u64);
                let payload = serde_json::to_vec(message).map_err(|e| e.to_string())?;
                table
                    .insert(key.as_str(), payload.as_slice())
                    .map_err(|e| e.to_string())?;
            }
        }
        txn.commit().map_err(|e| e.to_string())?;
        meta.count = messages.len() as u64;
        meta.context_tokens = 0;
        meta.summary = None;
        meta.compacted_through = 0;
        meta.updated = now_secs();
        self.write_session(&meta)?;
        Ok(())
    }

    pub fn set_context_tokens(&self, session: &str, tokens: u64) -> Result<(), String> {
        let Some(mut meta) = self.session(session)? else {
            return Ok(());
        };
        if meta.context_tokens == tokens {
            return Ok(());
        }
        meta.context_tokens = tokens;
        self.write_session(&meta)?;
        Ok(())
    }

    pub fn set_compaction(
        &self,
        session: &str,
        summary: &str,
        through: u64,
        context_tokens: u64,
        task: &Task,
    ) -> Result<(), String> {
        let mut meta = self
            .session(session)?
            .ok_or_else(|| format!("unknown session: {session}"))?;
        meta.summary = Some(summary.to_owned());
        meta.compacted_through = through;
        meta.context_tokens = context_tokens;
        meta.updated = now_secs();
        let meta_bytes = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
        let task_bytes = serde_json::to_vec(task).map_err(|e| e.to_string())?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut sessions = txn.open_table(SESSIONS).map_err(|e| e.to_string())?;
            sessions
                .insert(session, meta_bytes.as_slice())
                .map_err(|e| e.to_string())?;
            let mut tasks = txn.open_table(TASKS).map_err(|e| e.to_string())?;
            tasks
                .insert(task.id.as_str(), task_bytes.as_slice())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn prune_tasks(&self, session: &str, keep_terminal: usize) -> Result<usize, String> {
        let mut tasks = self.tasks(session)?;
        tasks.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.created.cmp(&a.created)));
        let mut terminal_seen = 0usize;
        let mut remove = Vec::new();
        for task in tasks {
            let unfinished = task.state == "running" || task.state == "waiting";
            if unfinished {
                continue;
            }
            terminal_seen += 1;
            if terminal_seen > keep_terminal {
                remove.push(task.id);
            }
        }
        if remove.is_empty() {
            return Ok(0);
        }
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(TASKS).map_err(|e| e.to_string())?;
            for id in &remove {
                table.remove(id.as_str()).map_err(|e| e.to_string())?;
            }
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(remove.len())
    }

    pub fn add_usage_totals(
        &self,
        session: &str,
        prompt: u64,
        completion: u64,
        cache_read: u64,
    ) -> Result<(u64, u64, u64), String> {
        let Some(mut meta) = self.session(session)? else {
            return Ok((prompt, completion, cache_read));
        };
        meta.total_prompt_tokens = meta.total_prompt_tokens.saturating_add(prompt);
        meta.total_completion_tokens = meta.total_completion_tokens.saturating_add(completion);
        meta.total_cache_read_tokens = meta.total_cache_read_tokens.saturating_add(cache_read);
        self.write_session(&meta)?;
        Ok((
            meta.total_prompt_tokens,
            meta.total_completion_tokens,
            meta.total_cache_read_tokens,
        ))
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionMeta>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = match txn.open_table(SESSIONS) {
            Ok(table) => table,
            Err(_) => return Ok(Vec::new()),
        };
        let mut sessions = Vec::new();
        for entry in table.iter().map_err(|e| e.to_string())? {
            let (_, value) = entry.map_err(|e| e.to_string())?;
            if let Ok(meta) = serde_json::from_slice::<SessionMeta>(value.value()) {
                sessions.push(meta);
            }
        }
        sessions.sort_by(|a, b| b.updated.cmp(&a.updated));
        Ok(sessions)
    }

    pub fn last_session(&self) -> Result<Option<String>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = match txn.open_table(META) {
            Ok(table) => table,
            Err(_) => return Ok(None),
        };
        match table.get(LAST_SESSION).map_err(|e| e.to_string())? {
            Some(value) => {
                let text = String::from_utf8(value.value().to_vec()).map_err(|e| e.to_string())?;
                Ok(Some(text))
            }
            None => Ok(None),
        }
    }

    pub fn set_last(&self, session: &str) -> Result<(), String> {
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(META).map_err(|e| e.to_string())?;
            table
                .insert(LAST_SESSION, session.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn fork(&self, session: &str, new_id: &str) -> Result<SessionMeta, String> {
        let source = self
            .session(session)?
            .ok_or_else(|| format!("unknown session: {session}"))?;
        let messages = self.load(session)?;
        let timestamp = now_secs();
        let mut meta = SessionMeta {
            id: new_id.to_owned(),
            title: source.title.clone(),
            workdir: source.workdir.clone(),
            created: timestamp,
            updated: timestamp,
            count: messages.len() as u64,
            context_tokens: source.context_tokens,
            total_prompt_tokens: source.total_prompt_tokens,
            total_completion_tokens: source.total_completion_tokens,
            total_cache_read_tokens: source.total_cache_read_tokens,
            parent: Some(session.to_owned()),
            summary: source.summary.clone(),
            compacted_through: source.compacted_through,
        };
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(MESSAGES).map_err(|e| e.to_string())?;
            for (seq, message) in messages.iter().enumerate() {
                let key = message_key(new_id, seq as u64);
                let payload = serde_json::to_vec(message).map_err(|e| e.to_string())?;
                table
                    .insert(key.as_str(), payload.as_slice())
                    .map_err(|e| e.to_string())?;
            }
        }
        txn.commit().map_err(|e| e.to_string())?;
        self.write_session(&meta)?;
        self.set_last(new_id)?;
        meta.updated = timestamp;
        Ok(meta)
    }

    pub fn delete(&self, session: &str) -> Result<(), String> {
        let Some(meta) = self.session(session)? else {
            return Ok(());
        };
        let task_ids: Vec<String> = self
            .tasks(session)?
            .into_iter()
            .map(|task| task.id)
            .collect();
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut messages = txn.open_table(MESSAGES).map_err(|e| e.to_string())?;
            for seq in 0..meta.count {
                let key = message_key(session, seq);
                messages.remove(key.as_str()).map_err(|e| e.to_string())?;
            }
            let mut sessions = txn.open_table(SESSIONS).map_err(|e| e.to_string())?;
            sessions.remove(session).map_err(|e| e.to_string())?;
            let mut tasks = txn.open_table(TASKS).map_err(|e| e.to_string())?;
            for key in task_ids {
                tasks.remove(key.as_str()).map_err(|e| e.to_string())?;
            }
        }
        txn.commit().map_err(|e| e.to_string())?;
        if self.last_session()?.as_deref() == Some(session) {
            let txn = self.db.begin_write().map_err(|e| e.to_string())?;
            {
                let mut table = txn.open_table(META).map_err(|e| e.to_string())?;
                table.remove(LAST_SESSION).map_err(|e| e.to_string())?;
            }
            txn.commit().map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

fn message_text(message: &ChatMessage) -> Option<String> {
    let texts = message.content.texts();
    if texts.is_empty() {
        None
    } else {
        Some(texts.join("\n"))
    }
}

pub fn default_data_dir() -> Result<PathBuf, String> {
    if let Ok(dir) = std::env::var("TARS_DATA_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map_err(|_| "HOME is not set".to_owned())?;
    Ok(PathBuf::from(home).join(".tars"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use genai::chat::{ContentPart, ToolCall, ToolResponse};
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_store() -> Store {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tars-store-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Store::open(&dir.join("tars.redb")).unwrap()
    }

    #[test]
    fn replace_and_context_tokens() {
        let store = temp_store();
        store.ensure_session("s1", "/tmp").unwrap();
        store.append("s1", &ChatMessage::user("one")).unwrap();
        store.append("s1", &ChatMessage::user("two")).unwrap();
        store.set_context_tokens("s1", 1234).unwrap();
        assert_eq!(store.session("s1").unwrap().unwrap().context_tokens, 1234);
        store
            .replace("s1", &[ChatMessage::assistant("summary"), ChatMessage::user("two")])
            .unwrap();
        let loaded = store.load("s1").unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].content.texts().join(""), "summary");
        assert_eq!(loaded[1].content.texts().join(""), "two");
        assert_eq!(store.session("s1").unwrap().unwrap().count, 2);
        assert_eq!(store.session("s1").unwrap().unwrap().context_tokens, 0);
    }

    #[test]
    fn append_load_roundtrip() {
        let store = temp_store();
        store.ensure_session("s1", "/work").unwrap();
        store.append("s1", &ChatMessage::system("sys")).unwrap();
        store.append("s1", &ChatMessage::user("hello")).unwrap();
        let mut assistant = ChatMessage::assistant("checking");
        assistant.content.push(ContentPart::ToolCall(ToolCall {
            call_id: "c1".to_owned(),
            fn_name: "read".to_owned(),
            fn_arguments: json!({"path": "a.rs"}),
            thought_signatures: None,
        }));
        store.append("s1", &assistant).unwrap();
        store
            .append("s1", &ChatMessage::from(ToolResponse::new("c1", "file body")))
            .unwrap();

        let loaded = store.load("s1").unwrap();
        assert_eq!(loaded.len(), 4);
        assert_eq!(loaded[1].content.texts(), vec!["hello"]);
        let calls = loaded[2].content.tool_calls();
        assert_eq!(calls[0].fn_name, "read");

        let meta = store.session("s1").unwrap().unwrap();
        assert_eq!(meta.title, "hello");
        assert_eq!(meta.count, 4);
        assert_eq!(store.last_session().unwrap().as_deref(), Some("s1"));
        assert_eq!(store.list_sessions().unwrap().len(), 1);
    }

    #[test]
    fn fork_copies_history_independently() {
        let store = temp_store();
        store.ensure_session("s1", "/work").unwrap();
        store.append("s1", &ChatMessage::user("original")).unwrap();
        let meta = store.fork("s1", "s2").unwrap();
        assert_eq!(meta.parent.as_deref(), Some("s1"));
        store.append("s2", &ChatMessage::assistant("branch reply")).unwrap();
        store.append("s1", &ChatMessage::assistant("main reply")).unwrap();
        assert_eq!(store.load("s1").unwrap().len(), 2);
        assert_eq!(store.load("s2").unwrap().len(), 2);
        assert_eq!(store.load("s2").unwrap()[1].content.texts(), vec!["branch reply"]);
        assert_eq!(store.last_session().unwrap().as_deref(), Some("s1"));
    }

    #[test]
    fn tasks_persist_and_filter_unfinished() {
        let store = temp_store();
        store.ensure_session("s1", "/work").unwrap();
        let now = now_secs();
        let turn = Task {
            id: "t1".to_owned(),
            session: "s1".to_owned(),
            kind: "turn".to_owned(),
            state: "running".to_owned(),
            checkpoint: json!({"round": 1}),
            created: now,
            updated: now,
        };
        store.append_with_task("s1", &ChatMessage::user("hello"), &turn).unwrap();
        let tool = Task {
            id: "t2".to_owned(),
            session: "s1".to_owned(),
            kind: "tool_call".to_owned(),
            state: "done".to_owned(),
            checkpoint: json!({"call_id": "c1", "output": "ok"}),
            created: now + 1,
            updated: now + 1,
        };
        store.put_task(&tool).unwrap();
        assert_eq!(store.task("t1").unwrap().unwrap().state, "running");
        assert_eq!(store.tasks("s1").unwrap().len(), 2);
        let unfinished = store.unfinished_tasks("s1").unwrap();
        assert_eq!(unfinished.len(), 1);
        assert_eq!(unfinished[0].id, "t1");
        store.delete("s1").unwrap();
        assert!(store.tasks("s1").unwrap().is_empty());
    }

    #[test]
    fn append_with_tasks_is_atomic() {
        let store = temp_store();
        store.ensure_session("s1", "/work").unwrap();
        let now = now_secs();
        let model = Task {
            id: "m1".to_owned(),
            session: "s1".to_owned(),
            kind: "model_call".to_owned(),
            state: "done".to_owned(),
            checkpoint: json!({"round": 1}),
            created: now,
            updated: now,
        };
        let turn = Task {
            id: "turn1".to_owned(),
            session: "s1".to_owned(),
            kind: "turn".to_owned(),
            state: "done".to_owned(),
            checkpoint: json!({"reason": "end"}),
            created: now,
            updated: now,
        };
        store
            .append_with_tasks("s1", &ChatMessage::assistant("done"), &[model, turn])
            .unwrap();
        assert_eq!(store.load("s1").unwrap().len(), 1);
        assert_eq!(store.task("m1").unwrap().unwrap().state, "done");
        assert_eq!(store.task("turn1").unwrap().unwrap().state, "done");
    }

    #[test]
    fn compaction_keeps_old_messages_and_updates_summary() {
        let store = temp_store();
        store.ensure_session("s1", "/work").unwrap();
        store.append("s1", &ChatMessage::user("one")).unwrap();
        store.append("s1", &ChatMessage::assistant("answer one")).unwrap();
        store.append("s1", &ChatMessage::user("two")).unwrap();
        let now = now_secs();
        let task = Task {
            id: "cmp1".to_owned(),
            session: "s1".to_owned(),
            kind: "compaction".to_owned(),
            state: "done".to_owned(),
            checkpoint: json!({"mode": "manual", "through": 2}),
            created: now,
            updated: now,
        };
        store.set_compaction("s1", "summary of one", 2, 42, &task).unwrap();
        let meta = store.session("s1").unwrap().unwrap();
        assert_eq!(meta.summary.as_deref(), Some("summary of one"));
        assert_eq!(meta.compacted_through, 2);
        assert_eq!(meta.context_tokens, 42);
        assert_eq!(store.load("s1").unwrap().len(), 3);
        assert_eq!(store.task("cmp1").unwrap().unwrap().state, "done");
    }

    #[test]
    fn prune_tasks_keeps_unfinished_and_recent_terminal() {
        let store = temp_store();
        store.ensure_session("s1", "/work").unwrap();
        let now = now_secs();
        for index in 0..5 {
            let task = Task {
                id: format!("t{index}"),
                session: "s1".to_owned(),
                kind: "tool_call".to_owned(),
                state: "done".to_owned(),
                checkpoint: json!({}),
                created: now + index,
                updated: now + index,
            };
            store.put_task(&task).unwrap();
        }
        let unfinished = Task {
            id: "alive".to_owned(),
            session: "s1".to_owned(),
            kind: "turn".to_owned(),
            state: "running".to_owned(),
            checkpoint: json!({}),
            created: now,
            updated: now,
        };
        store.put_task(&unfinished).unwrap();
        let removed = store.prune_tasks("s1", 2).unwrap();
        assert_eq!(removed, 3);
        let left = store.tasks("s1").unwrap();
        assert!(left.iter().any(|task| task.id == "alive"));
        assert_eq!(left.iter().filter(|task| task.state == "done").count(), 2);
    }

    #[test]
    fn delete_removes_session() {
        let store = temp_store();
        store.ensure_session("s1", "/work").unwrap();
        store.append("s1", &ChatMessage::user("bye")).unwrap();
        store.delete("s1").unwrap();
        assert!(store.session("s1").unwrap().is_none());
        assert!(store.load("s1").unwrap().is_empty());
        assert!(store.last_session().unwrap().is_none());
    }

    #[test]
    fn queue_preserves_order_and_append_input_turn_is_atomic() {
        let store = temp_store();
        store.ensure_session("bg", "/work").unwrap();
        store.append("bg", &ChatMessage::user("first")).unwrap();
        store.ensure_session("fg", "/work").unwrap();
        store.append("fg", &ChatMessage::assistant("hello")).unwrap();
        assert_eq!(store.last_session().unwrap().as_deref(), Some("fg"));

        let first = store.enqueue_input("bg", "one").unwrap();
        let second = store.enqueue_input("bg", "two").unwrap();
        let queued = store.queued_inputs("bg").unwrap();
        assert_eq!(queued.len(), 2);
        assert_eq!(queued[0].id, first.id);
        assert_eq!(queued[1].id, second.id);
        assert!(store.queued_inputs("fg").unwrap().is_empty());

        let now = now_secs();
        let turn = Task {
            id: "turn-bg".to_owned(),
            session: "bg".to_owned(),
            kind: "turn".to_owned(),
            state: "running".to_owned(),
            checkpoint: json!({"round": 1, "input_id": first.id}),
            created: now,
            updated: now,
        };
        store
            .append_input_turn("bg", &first.id, &ChatMessage::user("one"), &turn)
            .unwrap();
        assert_eq!(store.load("bg").unwrap().len(), 2);
        assert_eq!(store.task("turn-bg").unwrap().unwrap().state, "running");
        assert_eq!(store.queued_inputs("bg").unwrap().len(), 1);
        assert_eq!(store.queued_inputs("bg").unwrap()[0].id, second.id);
        assert_eq!(store.last_session().unwrap().as_deref(), Some("fg"));
        assert!(store
            .append_input_turn("bg", &first.id, &ChatMessage::user("one"), &turn)
            .is_err());
        assert_eq!(store.load("bg").unwrap().len(), 2);
        assert!(store.remove_input("bg", &second.id).unwrap());
        assert!(store.queued_inputs("bg").unwrap().is_empty());
    }

    #[test]
    fn keep_last_appends_do_not_change_active_session() {
        let store = temp_store();
        store.ensure_session("fg", "/work").unwrap();
        store.append("fg", &ChatMessage::user("active")).unwrap();
        store.ensure_session("bg", "/work").unwrap();
        store
            .append_keep_last("bg", &ChatMessage::assistant("background"))
            .unwrap();
        store
            .append_with_tasks_keep_last(
                "bg",
                &ChatMessage::user("more"),
                &[Task {
                    id: "t-bg".to_owned(),
                    session: "bg".to_owned(),
                    kind: "turn".to_owned(),
                    state: "running".to_owned(),
                    checkpoint: json!({}),
                    created: now_secs(),
                    updated: now_secs(),
                }],
            )
            .unwrap();
        assert_eq!(store.last_session().unwrap().as_deref(), Some("fg"));
        assert_eq!(store.load("bg").unwrap().len(), 2);
        store.set_title("bg", "Worker").unwrap();
        assert_eq!(store.session("bg").unwrap().unwrap().title, "Worker");
    }
}
