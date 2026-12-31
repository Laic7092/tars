use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;

#[derive(Deserialize, Default)]
struct Settings {
    #[serde(rename = "defaultProvider")]
    default_provider: Option<String>,
    #[serde(rename = "defaultModel")]
    default_model: Option<String>,
    #[serde(rename = "defaultThinkingLevel")]
    default_thinking_level: Option<String>,
}

#[derive(Deserialize)]
struct ModelsStore {
    #[serde(flatten)]
    providers: HashMap<String, ProviderModels>,
}

#[derive(Deserialize)]
struct ProviderModels {
    models: Vec<ModelEntry>,
}

#[derive(Clone, Deserialize, Default)]
struct ModelCompat {
    #[serde(rename = "thinkingFormat")]
    thinking_format: Option<String>,
}

#[derive(Clone, Deserialize)]
struct ModelEntry {
    id: String,
    name: Option<String>,
    #[serde(rename = "baseUrl")]
    base_url: String,
    api: String,
    #[serde(rename = "contextWindow")]
    context_window: Option<u64>,
    reasoning: Option<bool>,
    #[serde(rename = "thinkingLevelMap")]
    thinking_level_map: Option<HashMap<String, Option<String>>>,
    compat: Option<ModelCompat>,
}

#[derive(Deserialize, serde::Serialize)]
struct AuthFile {
    #[serde(flatten)]
    providers: HashMap<String, AuthEntry>,
}

#[derive(Deserialize, serde::Serialize)]
struct AuthEntry {
    #[serde(rename = "type")]
    kind: String,
    key: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UiFile {
    font_scale: Option<f32>,
    spacing: Option<f32>,
    model_provider: Option<String>,
    model_id: Option<String>,
    thinking_level: Option<String>,
    theme: Option<String>,
    storage: Option<String>,
    resume_on_start: Option<bool>,
    workdir: Option<String>,
}

pub struct Config {
    pub provider: String,
    pub model: String,
    pub model_name: String,
    pub base_url: String,
    pub api_key: String,
    pub context_window: u64,
    pub reasoning: bool,
    pub thinking_level: String,
    pub thinking_levels: Vec<String>,
    pub reasoning_effort: Option<String>,
    pub thinking_format: Option<String>,
}

const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

pub struct ModelInfo {
    pub provider: String,
    pub model: String,
    pub model_name: String,
    pub context_window: u64,
    pub current: bool,
}

pub struct ProviderInfo {
    pub provider: String,
    pub base_url: String,
    pub has_key: bool,
    pub model_count: usize,
    pub current: bool,
}

pub struct UiSettings {
    pub font_scale: f32,
    pub spacing: f32,
    pub theme: String,
    pub storage: String,
    pub resume_on_start: bool,
}

const THEME_IDS: [&str; 3] = ["black", "white", "sys"];

fn read_optional_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn data_dir() -> Option<PathBuf> {
    crate::store::default_data_dir().ok()
}

fn read_ui_file(dir: Option<&Path>) -> UiFile {
    let Some(dir) = dir else {
        return UiFile::default();
    };
    let Ok(text) = std::fs::read_to_string(dir.join("settings.json")) else {
        return UiFile::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn selected_pair(dir: Option<&Path>) -> Option<(String, String)> {
    let file = read_ui_file(dir);
    let provider = file.model_provider?.trim().to_owned();
    let model = file.model_id?.trim().to_owned();
    if provider.is_empty() || model.is_empty() {
        return None;
    }
    Some((provider, model))
}

fn selected_thinking_level(dir: Option<&Path>) -> Option<String> {
    let file = read_ui_file(dir);
    let level = file.thinking_level?.trim().to_owned();
    if level.is_empty() {
        return None;
    }
    Some(level)
}

fn supported_levels(entry: &ModelEntry) -> Vec<String> {
    if !entry.reasoning.unwrap_or(false) {
        return vec!["off".to_owned()];
    }
    THINKING_LEVELS
        .iter()
        .filter(|level| {
            let mapped = entry
                .thinking_level_map
                .as_ref()
                .and_then(|map| map.get(**level));
            match mapped {
                Some(None) => false,
                Some(Some(_)) => true,
                None => **level != "xhigh" && **level != "max",
            }
        })
        .map(|level| (*level).to_owned())
        .collect()
}

fn clamp_level(levels: &[String], requested: &str) -> String {
    if levels.iter().any(|level| level == requested) {
        return requested.to_owned();
    }
    let Some(requested_index) = THINKING_LEVELS.iter().position(|level| *level == requested) else {
        return levels.first().cloned().unwrap_or_else(|| "off".to_owned());
    };
    for candidate in THINKING_LEVELS.iter().skip(requested_index) {
        if levels.iter().any(|level| level == candidate) {
            return (*candidate).to_owned();
        }
    }
    for candidate in THINKING_LEVELS.iter().take(requested_index).rev() {
        if levels.iter().any(|level| level == candidate) {
            return (*candidate).to_owned();
        }
    }
    levels.first().cloned().unwrap_or_else(|| "off".to_owned())
}

fn builtin_catalog_override() -> Option<PathBuf> {
    std::env::var("TARS_PI_AI_DATA")
        .ok()
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
}

fn parse_catalog_file(
    file_provider: &str,
    text: &str,
    catalog: &mut BTreeMap<String, BTreeMap<String, ModelEntry>>,
) {
    let Ok(root) = serde_json::from_str::<Value>(text) else {
        return;
    };
    let Some(groups) = root.as_object() else {
        return;
    };
    for group in groups.values() {
        let Some(models) = group.as_object() else {
            continue;
        };
        for model in models.values() {
            let Some(id) = model.get("id").and_then(Value::as_str) else {
                continue;
            };
            let api = model.get("api").and_then(Value::as_str).unwrap_or("");
            if api != "openai-completions" {
                continue;
            }
            let kind = model.get("type").and_then(Value::as_str).unwrap_or("chat");
            if kind != "chat" {
                continue;
            }
            let base_url = model
                .get("baseUrl")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            if base_url.is_empty() || base_url.contains('{') || base_url.contains('$') {
                continue;
            }
            let provider = model
                .get("provider")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or(file_provider)
                .to_owned();
            let thinking_level_map = model
                .get("thinkingLevelMap")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .map(|(key, value)| {
                            (
                                key.clone(),
                                value.as_str().map(str::to_owned),
                            )
                        })
                        .collect::<HashMap<String, Option<String>>>()
                });
            let compat = model.get("compat").and_then(Value::as_object).map(|compat| ModelCompat {
                thinking_format: compat
                    .get("thinkingFormat")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            });
            let entry = ModelEntry {
                id: id.to_owned(),
                name: model.get("name").and_then(Value::as_str).map(str::to_owned),
                base_url,
                api: api.to_owned(),
                context_window: model.get("contextWindow").and_then(Value::as_u64),
                reasoning: model.get("reasoning").and_then(Value::as_bool),
                thinking_level_map,
                compat,
            };
            catalog
                .entry(provider)
                .or_default()
                .insert(id.to_owned(), entry);
        }
    }
}

mod embedded_catalog {
    include!(concat!(env!("OUT_DIR"), "/embedded_catalog.rs"));
}

type CatalogProviders = BTreeMap<String, Vec<ModelEntry>>;

static EMBEDDED_RAW_CATALOG: OnceLock<BTreeMap<String, BTreeMap<String, ModelEntry>>> =
    OnceLock::new();
static EMBEDDED_PROVIDER_MODELS: OnceLock<Arc<CatalogProviders>> = OnceLock::new();
static DIR_CATALOGS: LazyLock<Mutex<HashMap<String, Arc<CatalogProviders>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn embedded_raw_catalog() -> &'static BTreeMap<String, BTreeMap<String, ModelEntry>> {
    EMBEDDED_RAW_CATALOG.get_or_init(|| {
        let mut catalog = BTreeMap::new();
        for (file_provider, text) in embedded_catalog::EMBEDDED_CATALOG {
            parse_catalog_file(file_provider, text, &mut catalog);
        }
        catalog
    })
}

fn into_provider_models(
    catalog: BTreeMap<String, BTreeMap<String, ModelEntry>>,
) -> CatalogProviders {
    catalog
        .into_iter()
        .map(|(provider, models)| (provider, models.into_values().collect()))
        .collect()
}

fn embedded_provider_models() -> Arc<CatalogProviders> {
    EMBEDDED_PROVIDER_MODELS
        .get_or_init(|| Arc::new(into_provider_models(embedded_raw_catalog().clone())))
        .clone()
}

fn base_provider_models(data: Option<&Path>, builtin_dir: Option<&Path>) -> Arc<CatalogProviders> {
    let external = builtin_dir
        .map(Path::to_path_buf)
        .or_else(|| catalog_dir(data));
    let Some(dir) = external else {
        return embedded_provider_models();
    };
    let key = dir.to_string_lossy().into_owned();
    if let Some(cached) = DIR_CATALOGS.lock().unwrap().get(&key) {
        return cached.clone();
    }
    let mut merged = embedded_raw_catalog().clone();
    merge_builtin_dir(&dir, &mut merged);
    let providers = Arc::new(into_provider_models(merged));
    DIR_CATALOGS
        .lock()
        .unwrap()
        .insert(key, providers.clone());
    providers
}

fn clear_dir_catalog_cache() {
    DIR_CATALOGS.lock().unwrap().clear();
}

fn merge_builtin_dir(dir: &Path, catalog: &mut BTreeMap<String, BTreeMap<String, ModelEntry>>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    files.sort();
    for path in files {
        let file_provider = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("");
        if let Ok(text) = std::fs::read_to_string(&path) {
            parse_catalog_file(file_provider, &text, catalog);
        }
    }
}

fn resolve(
    catalog: &Catalog,
    provider: &str,
    model: &str,
    requested_thinking: Option<&str>,
) -> Result<Config, String> {
    let auth = &catalog.auth;
    let entry = catalog
        .providers
        .get(provider)
        .and_then(|models| models.iter().find(|m| m.id == model))
        .ok_or_else(|| format!("model {provider}/{model} not found in model catalog"))?;

    if entry.api != "openai-completions" {
        return Err(format!(
            "model {provider}/{model} uses unsupported api {}",
            entry.api
        ));
    }

    let auth_entry = auth
        .providers
        .get(provider)
        .ok_or_else(|| format!("provider {provider} is not logged in"))?;

    if auth_entry.kind != "api_key" {
        return Err(format!(
            "provider {provider} uses unsupported auth type {}",
            auth_entry.kind
        ));
    }

    let api_key = auth_entry
        .key
        .clone()
        .filter(|key| !key.trim().is_empty())
        .ok_or_else(|| format!("provider {provider} has no api key"))?;

    let model_name = entry
        .name
        .clone()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| model.to_owned());
    let context_window = entry.context_window.filter(|n| *n > 0).unwrap_or(128_000);
    let thinking_levels = supported_levels(entry);
    let requested = requested_thinking.unwrap_or("medium");
    let thinking_level = clamp_level(&thinking_levels, requested);
    let reasoning_effort = if entry.reasoning.unwrap_or(false) && thinking_level != "off" {
        Some(
            entry
                .thinking_level_map
                .as_ref()
                .and_then(|map| map.get(&thinking_level))
                .and_then(|value| value.clone())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| thinking_level.clone()),
        )
    } else {
        None
    };
    let thinking_format = entry
        .compat
        .as_ref()
        .and_then(|compat| compat.thinking_format.clone());

    Ok(Config {
        provider: provider.to_owned(),
        model: model.to_owned(),
        model_name,
        base_url: entry.base_url.clone(),
        api_key,
        context_window,
        reasoning: entry.reasoning.unwrap_or(false),
        thinking_level,
        thinking_levels,
        reasoning_effort,
        thinking_format,
    })
}

struct Catalog {
    settings: Settings,
    providers: Arc<CatalogProviders>,
    auth: AuthFile,
}

fn apply_models_store(store: ModelsStore, merged: &mut CatalogProviders) {
    for (provider, models) in store.providers {
        let entries = merged.entry(provider).or_default();
        for model in models.models {
            if let Some(existing) = entries.iter_mut().find(|entry| entry.id == model.id) {
                *existing = model;
            } else {
                entries.push(model);
            }
        }
        entries.sort_by(|a, b| a.id.cmp(&b.id));
    }
}

fn read_auth_file(path: &Path) -> AuthFile {
    read_optional_json(path).unwrap_or_else(|| AuthFile {
        providers: HashMap::new(),
    })
}

fn find_pi_ai_data_in_ancestors(start: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    loop {
        let candidate = current.join("node_modules/@earendil-works/pi-ai/dist/providers/data");
        if candidate.is_dir() {
            return Some(candidate);
        }
        if !current.pop() {
            return None;
        }
    }
}

fn read_tar_block<R: Read>(reader: &mut R) -> std::io::Result<Option<[u8; 512]>> {
    let mut block = [0u8; 512];
    let mut filled = 0;
    while filled < block.len() {
        let read = reader.read(&mut block[filled..])?;
        if read == 0 {
            if filled == 0 {
                return Ok(None);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated tar header",
            ));
        }
        filled += read;
    }
    Ok(Some(block))
}

fn tar_field(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

fn skip_tar_bytes<R: Read>(reader: &mut R, mut count: u64) -> std::io::Result<()> {
    let mut buffer = [0u8; 4096];
    while count > 0 {
        let want = (count as usize).min(buffer.len());
        let read = reader.read(&mut buffer[..want])?;
        if read == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated tar entry",
            ));
        }
        count -= read as u64;
    }
    Ok(())
}

const PROVIDER_DATA_PREFIX: &str = "package/dist/providers/data/";

fn extract_provider_json<R: Read>(reader: &mut R, target: &Path) -> Result<usize, String> {
    let mut written = 0;
    loop {
        let Some(header) = read_tar_block(reader).map_err(|e| e.to_string())? else {
            break;
        };
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let name = tar_field(&header[..100]);
        let prefix = tar_field(&header[345..500]);
        let full_name = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let size_text = tar_field(&header[124..136]);
        let digits = size_text.trim_start_matches('0');
        let size = if digits.is_empty() {
            0
        } else {
            u64::from_str_radix(digits, 8)
                .map_err(|_| format!("bad tar size for {full_name}"))?
        };
        let typeflag = header[156];
        let padded = (size + 511) / 512 * 512;
        let is_regular = typeflag == 0 || typeflag == b'0';
        if is_regular && full_name.starts_with(PROVIDER_DATA_PREFIX) && full_name.ends_with(".json") {
            let filename = &full_name[PROVIDER_DATA_PREFIX.len()..];
            let safe = !filename.is_empty()
                && filename
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == '_');
            if safe {
                let mut data = vec![0u8; size as usize];
                reader.read_exact(&mut data).map_err(|e| e.to_string())?;
                skip_tar_bytes(reader, padded - size).map_err(|e| e.to_string())?;
                std::fs::write(target.join(filename), &data).map_err(|e| e.to_string())?;
                written += 1;
                continue;
            }
        }
        skip_tar_bytes(reader, padded).map_err(|e| e.to_string())?;
    }
    Ok(written)
}

pub fn refresh_catalog() -> Result<Option<String>, String> {
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("tars/1.0")
        .build()
        .map_err(|e| e.to_string())?;
    let metadata: Value = client
        .get("https://registry.npmjs.org/@earendil-works/pi-ai/latest")
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(|e| format!("catalog metadata request failed: {e}"))?
        .json()
        .map_err(|e| format!("catalog metadata parse failed: {e}"))?;
    let version = metadata
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| "catalog metadata has no version".to_owned())?
        .to_owned();
    let tarball = metadata
        .get("dist")
        .and_then(|dist| dist.get("tarball"))
        .and_then(Value::as_str)
        .ok_or_else(|| "catalog metadata has no tarball".to_owned())?;
    let cache = data.join("pi-ai-data");
    let version_file = cache.join(".version");
    if has_catalog_json(&cache)
        && std::fs::read_to_string(&version_file)
            .map(|text| text.trim() == version)
            .unwrap_or(false)
    {
        return Ok(None);
    }
    let bytes = client
        .get(tarball)
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(|e| format!("catalog download failed: {e}"))?
        .bytes()
        .map_err(|e| format!("catalog download failed: {e}"))?;
    let tmp = data.join(format!("pi-ai-data.tmp-{}", std::process::id()));
    if tmp.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut decoder = flate2::read::GzDecoder::new(&bytes[..]);
    let extracted = match extract_provider_json(&mut decoder, &tmp) {
        Ok(count) => count,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(error);
        }
    };
    if extracted == 0 {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err("pi-ai tarball contained no provider data".to_owned());
    }
    std::fs::write(tmp.join(".version"), format!("{version}\n")).map_err(|e| e.to_string())?;
    let backup = data.join("pi-ai-data.old");
    if backup.exists() {
        let _ = std::fs::remove_dir_all(&backup);
    }
    if cache.exists() {
        std::fs::rename(&cache, &backup).map_err(|e| e.to_string())?;
    }
    if let Err(error) = std::fs::rename(&tmp, &cache) {
        let _ = std::fs::rename(&backup, &cache);
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(error.to_string());
    }
    let _ = std::fs::remove_dir_all(&backup);
    clear_dir_catalog_cache();
    Ok(Some(version))
}

fn has_catalog_json(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries.filter_map(|entry| entry.ok()).any(|entry| {
                entry.path().extension().and_then(|ext| ext.to_str()) == Some("json")
            })
        })
        .unwrap_or(false)
}

pub fn catalog_cache_dir(data: Option<&Path>) -> Option<PathBuf> {
    let dir = data?.join("pi-ai-data");
    has_catalog_json(&dir).then_some(dir)
}

fn catalog_dir(data: Option<&Path>) -> Option<PathBuf> {
    if let Ok(value) = std::env::var("TARS_PI_AI_DATA") {
        let path = PathBuf::from(value);
        if path.is_dir() {
            return Some(path);
        }
    }
    if let Some(dir) = std::env::current_dir()
        .ok()
        .and_then(|cwd| find_pi_ai_data_in_ancestors(&cwd))
    {
        return Some(dir);
    }
    if let Some(exe) = std::env::current_exe().ok() {
        if let Some(dir) = exe
            .parent()
            .and_then(|parent| find_pi_ai_data_in_ancestors(parent))
        {
            return Some(dir);
        }
    }
    if let Some(dir) = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|parent| find_pi_ai_data_in_ancestors(parent))
    {
        return Some(dir);
    }
    catalog_cache_dir(data)
}

fn read_catalog(data: Option<&Path>, builtin_dir: Option<&Path>) -> Catalog {
    let settings = data
        .and_then(|dir| read_optional_json(&dir.join("settings.json")))
        .unwrap_or_default();
    let base = base_provider_models(data, builtin_dir);
    let overlay = data
        .and_then(|dir| read_optional_json::<ModelsStore>(&dir.join("models-store.json")));
    let providers = match overlay {
        Some(store) => {
            let mut merged = (*base).clone();
            apply_models_store(store, &mut merged);
            Arc::new(merged)
        }
        None => base,
    };
    let auth = data
        .map(|dir| read_auth_file(&dir.join("auth.json")))
        .unwrap_or_else(|| AuthFile {
            providers: HashMap::new(),
        });
    Catalog {
        settings,
        providers,
        auth,
    }
}

fn fallback_pair(catalog: &Catalog) -> Option<(String, String)> {
    for (provider, models) in catalog.providers.iter() {
        let auth = catalog.auth.providers.get(provider)?;
        if auth.kind != "api_key"
            || auth.key.as_deref().map(str::trim).unwrap_or("").is_empty()
        {
            continue;
        }
        if let Some(entry) = models.iter().find(|model| model.api == "openai-completions") {
            return Some((provider.clone(), entry.id.clone()));
        }
    }
    None
}

fn resolve_current(
    catalog: &Catalog,
    data: Option<&Path>,
    requested_thinking: Option<&str>,
) -> Result<Config, String> {
    let thinking = requested_thinking
        .map(str::to_owned)
        .or_else(|| selected_thinking_level(data))
        .or_else(|| catalog.settings.default_thinking_level.clone());
    if let Some((provider, model)) = selected_pair(data) {
        if let Ok(config) = resolve(catalog, &provider, &model, thinking.as_deref()) {
            return Ok(config);
        }
    }
    if let (Some(provider), Some(model)) = (
        catalog.settings.default_provider.as_deref(),
        catalog.settings.default_model.as_deref(),
    ) {
        if let Ok(config) = resolve(catalog, provider, model, thinking.as_deref()) {
            return Ok(config);
        }
    }
    if let Some((provider, model)) = fallback_pair(catalog) {
        return resolve(catalog, &provider, &model, thinking.as_deref());
    }
    Err("no model configured: use /login and /model".to_owned())
}

fn load_with(data: Option<&Path>, builtin_dir: Option<&Path>) -> Result<Config, String> {
    let catalog = read_catalog(data, builtin_dir);
    resolve_current(&catalog, data, None)
}

fn load_from(data: &Path) -> Result<Config, String> {
    load_with(Some(data), None)
}

pub fn load() -> Result<Config, String> {
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    load_with(Some(&data), None)
}

fn save_setting(dir: &Path, entries: &[(&str, Value)]) -> Result<(), String> {
    let path = dir.join("settings.json");
    let mut value: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}));
    if !value.is_object() {
        value = json!({});
    }
    let object = value.as_object_mut().expect("object");
    for (key, entry) in entries {
        object.insert((*key).to_owned(), entry.clone());
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn save_selection(dir: &Path, provider: &str, model: &str) -> Result<(), String> {
    save_setting(
        dir,
        &[("modelProvider", json!(provider)), ("modelId", json!(model))],
    )
}

fn select_from_with(
    data: &Path,
    builtin_dir: Option<&Path>,
    provider: &str,
    model: &str,
) -> Result<Config, String> {
    let catalog = read_catalog(Some(data), builtin_dir);
    let config = resolve_current(&catalog, Some(data), None).ok();
    let config = match config {
        Some(config) if config.provider == provider && config.model == model => config,
        _ => resolve(&catalog, provider, model, selected_thinking_level(Some(data)).as_deref())?,
    };
    save_selection(data, provider, model)?;
    Ok(config)
}

fn select_from(data: &Path, provider: &str, model: &str) -> Result<Config, String> {
    select_from_with(data, None, provider, model)
}

pub fn select_model(provider: &str, model: &str) -> Result<Config, String> {
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    let builtin = builtin_catalog_override();
    select_from_with(&data, builtin.as_deref(), provider, model)
}

fn set_thinking_from(
    data: &Path,
    builtin_dir: Option<&Path>,
    level: &str,
) -> Result<Config, String> {
    if !THINKING_LEVELS.contains(&level) {
        return Err(format!("invalid thinking level: {level}"));
    }
    let catalog = read_catalog(Some(data), builtin_dir);
    let config = resolve_current(&catalog, Some(data), Some(level))?;
    save_setting(data, &[("thinkingLevel", json!(level))])?;
    Ok(config)
}

pub fn set_thinking_level(level: &str) -> Result<Config, String> {
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    let builtin = builtin_catalog_override();
    set_thinking_from(&data, builtin.as_deref(), level)
}

fn models_from_with(
    data: Option<&Path>,
    builtin_dir: Option<&Path>,
) -> Result<Vec<ModelInfo>, String> {
    let catalog = read_catalog(data, builtin_dir);
    let current = resolve_current(&catalog, data, None)
        .ok()
        .map(|config| (config.provider, config.model));
    let mut models = Vec::new();
    for (provider, entries) in catalog.providers.iter() {
        let Some(auth_entry) = catalog.auth.providers.get(provider) else {
            continue;
        };
        if auth_entry.kind != "api_key"
            || auth_entry.key.as_deref().map(str::trim).unwrap_or("").is_empty()
        {
            continue;
        }
        for entry in entries {
            if entry.api != "openai-completions" {
                continue;
            }
            let model_name = entry
                .name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| entry.id.clone());
            let context_window = entry.context_window.filter(|n| *n > 0).unwrap_or(128_000);
            let is_current = current
                .as_ref()
                .map(|(current_provider, current_model)| {
                    current_provider == provider && current_model == &entry.id
                })
                .unwrap_or(false);
            models.push(ModelInfo {
                provider: provider.clone(),
                model: entry.id.clone(),
                model_name,
                context_window,
                current: is_current,
            });
        }
    }
    Ok(models)
}

fn models_from(data: Option<&Path>) -> Result<Vec<ModelInfo>, String> {
    models_from_with(data, None)
}

pub fn list_models() -> Result<Vec<ModelInfo>, String> {
    let data = data_dir();
    let builtin = builtin_catalog_override();
    models_from_with(data.as_deref(), builtin.as_deref())
}

pub fn models_json(current: Option<&Config>, models: &[ModelInfo]) -> Value {
    let list: Vec<Value> = models
        .iter()
        .map(|model| {
            json!({
                "provider": model.provider,
                "model": model.model,
                "modelName": model.model_name,
                "contextWindow": model.context_window,
                "current": model.current,
            })
        })
        .collect();
    let current = current.map(|current| {
        json!({
            "provider": current.provider,
            "model": current.model,
            "modelName": current.model_name,
            "contextWindow": current.context_window,
        })
    });
    json!({
        "current": current,
        "models": list,
    })
}

fn provider_list_from_with(
    data: Option<&Path>,
    builtin_dir: Option<&Path>,
) -> Result<Vec<ProviderInfo>, String> {
    let catalog = read_catalog(data, builtin_dir);
    let current = resolve_current(&catalog, data, None)
        .ok()
        .map(|config| config.provider);
    let mut list = Vec::new();
    for (provider, entries) in catalog.providers.iter() {
        let model_count = entries
            .iter()
            .filter(|model| model.api == "openai-completions")
            .count();
        if model_count == 0 {
            continue;
        }
        let has_key = catalog
            .auth
            .providers
            .get(provider)
            .map(|auth| {
                auth.kind == "api_key"
                    && auth.key.as_deref().map(str::trim).unwrap_or("").len() > 0
            })
            .unwrap_or(false);
        let base_url = entries
            .iter()
            .find(|model| model.api == "openai-completions")
            .map(|model| model.base_url.clone())
            .unwrap_or_default();
        list.push(ProviderInfo {
            provider: provider.clone(),
            base_url,
            has_key,
            model_count,
            current: current.as_deref() == Some(provider.as_str()),
        });
    }
    Ok(list)
}

fn provider_list_from(data: Option<&Path>) -> Result<Vec<ProviderInfo>, String> {
    provider_list_from_with(data, None)
}

pub fn list_providers() -> Result<Vec<ProviderInfo>, String> {
    let data = data_dir();
    let builtin = builtin_catalog_override();
    provider_list_from_with(data.as_deref(), builtin.as_deref())
}

pub fn providers_json(providers: &[ProviderInfo]) -> Value {
    Value::Array(
        providers
            .iter()
            .map(|provider| {
                json!({
                    "provider": provider.provider,
                    "baseUrl": provider.base_url,
                    "hasKey": provider.has_key,
                    "modelCount": provider.model_count,
                    "current": provider.current,
                })
            })
            .collect(),
    )
}

fn write_auth(dir: &Path, auth: &AuthFile) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let path = dir.join("auth.json");
    let mut text = serde_json::to_string_pretty(auth).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn login_from_with(
    data: &Path,
    builtin_dir: Option<&Path>,
    provider: &str,
    key: &str,
) -> Result<(), String> {
    let catalog = read_catalog(Some(data), builtin_dir);
    let supported = catalog
        .providers
        .get(provider)
        .map(|entries| entries.iter().any(|model| model.api == "openai-completions"))
        .unwrap_or(false);
    if !supported {
        return Err(format!("provider not found in model catalog: {provider}"));
    }
    let key = key.trim();
    if key.is_empty() {
        return Err("API key cannot be empty".to_owned());
    }
    let mut auth = read_auth_file(&data.join("auth.json"));
    auth.providers.insert(
        provider.to_owned(),
        AuthEntry {
            kind: "api_key".to_owned(),
            key: Some(key.to_owned()),
        },
    );
    write_auth(data, &auth)?;
    if selected_pair(Some(data)).is_none() && catalog.settings.default_provider.is_none() {
        if let Some(model) = catalog
            .providers
            .get(provider)
            .and_then(|entries| entries.iter().find(|model| model.api == "openai-completions"))
        {
            save_selection(data, provider, &model.id)?;
        }
    }
    Ok(())
}

fn login_from(data: &Path, provider: &str, key: &str) -> Result<(), String> {
    login_from_with(data, None, provider, key)
}

fn logout_from(data: &Path, provider: &str) -> Result<(), String> {
    let mut auth = read_auth_file(&data.join("auth.json"));
    if auth.providers.remove(provider).is_none() {
        return Ok(());
    }
    write_auth(data, &auth)
}

pub fn login(provider: &str, key: &str) -> Result<(), String> {
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    let builtin = builtin_catalog_override();
    login_from_with(&data, builtin.as_deref(), provider, key)
}

pub fn logout(provider: &str) -> Result<(), String> {
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    logout_from(&data, provider)
}

pub fn saved_workdir() -> Option<PathBuf> {
    let dir = data_dir()?;
    let file = read_ui_file(Some(&dir));
    let value = file.workdir?.trim().to_owned();
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(value))
}

pub fn save_workdir(path: &Path) -> Result<(), String> {
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    save_setting(&data, &[("workdir", json!(path.to_string_lossy()))])
}

pub fn load_ui() -> UiSettings {
    load_ui_from(data_dir().as_deref())
}

fn load_ui_from(dir: Option<&Path>) -> UiSettings {
    let mut settings = UiSettings {
        font_scale: 1.0,
        spacing: 1.0,
        theme: "sys".to_owned(),
        storage: "local".to_owned(),
        resume_on_start: false,
    };
    let file = read_ui_file(dir);
    if let Some(scale) = file.font_scale.filter(|value| value.is_finite() && *value > 0.0) {
        settings.font_scale = scale.clamp(0.5, 3.0);
    }
    if let Some(spacing) = file.spacing.filter(|value| value.is_finite() && *value > 0.0) {
        settings.spacing = spacing.clamp(0.5, 2.5);
    }
    if let Some(theme) = file.theme.filter(|value| THEME_IDS.contains(&value.as_str())) {
        settings.theme = theme;
    }
    if let Some(storage) = file
        .storage
        .filter(|value| value == "local" || value == "tarsfs")
    {
        settings.storage = storage;
    }
    if let Some(resume) = file.resume_on_start {
        settings.resume_on_start = resume;
    }
    settings
}

pub fn storage_mode() -> String {
    load_ui().storage
}

pub fn set_storage(mode: &str) -> Result<String, String> {
    let mode = mode.trim();
    if mode != "local" && mode != "tarsfs" {
        return Err(format!("unknown storage mode: {mode} (use local or tarsfs)"));
    }
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    save_setting(&data, &[("storage", json!(mode))])?;
    Ok(mode.to_owned())
}

fn set_theme_from(data: &Path, theme: &str) -> Result<String, String> {
    let theme = theme.trim();
    if !THEME_IDS.contains(&theme) {
        return Err(format!("unknown theme: {theme}"));
    }
    save_setting(data, &[("theme", json!(theme))])?;
    Ok(theme.to_owned())
}

pub fn set_theme(theme: &str) -> Result<String, String> {
    let data = data_dir().ok_or_else(|| "data directory is unavailable".to_owned())?;
    set_theme_from(&data, theme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tars-config-{tag}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture(data: &Path) {
        std::fs::create_dir_all(data).unwrap();
        std::fs::write(
            data.join("settings.json"),
            json!({"defaultProvider": "p1", "defaultModel": "m1"}).to_string(),
        )
        .unwrap();
        std::fs::write(
            data.join("models-store.json"),
            json!({
                "p1": {"models": [
                    {"id": "m1", "name": "Model One", "baseUrl": "https://one.test/v1", "api": "openai-completions", "contextWindow": 1000},
                    {"id": "m2", "baseUrl": "https://one.test/v1", "api": "openai-completions"}
                ]},
                "p2": {"models": [
                    {"id": "m3", "name": "Model Three", "baseUrl": "https://two.test/v1", "api": "openai-completions"},
                    {"id": "m4", "name": "Anthropic", "baseUrl": "https://two.test", "api": "anthropic-messages"}
                ]},
                "p3": {"models": [
                    {"id": "m5", "name": "No Key", "baseUrl": "https://three.test/v1", "api": "openai-completions"}
                ]}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            data.join("auth.json"),
            json!({
                "p1": {"type": "api_key", "key": "k1"},
                "p2": {"type": "api_key", "key": "k2"},
                "p3": {"type": "api_key", "key": ""}
            })
            .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn loads_default_and_override() {
        let data = temp_dir("load").join("data");
        fixture(&data);

        let config = load_from(&data).unwrap();
        assert_eq!(config.provider, "p1");
        assert_eq!(config.model, "m1");
        assert_eq!(config.model_name, "Model One");
        assert_eq!(config.context_window, 1000);

        let selected = select_from(&data, "p2", "m3").unwrap();
        assert_eq!(selected.provider, "p2");
        assert_eq!(selected.context_window, 128_000);
        let reloaded = load_from(&data).unwrap();
        assert_eq!(reloaded.model, "m3");

        let file: Value = serde_json::from_str(&std::fs::read_to_string(data.join("settings.json")).unwrap()).unwrap();
        assert_eq!(file["modelProvider"], "p2");
        assert_eq!(file["modelId"], "m3");
        assert!(select_from(&data, "p2", "m4").is_err());
        assert!(select_from(&data, "p3", "m5").is_err());
    }

    #[test]
    fn lists_only_supported_authenticated_models() {
        let data = temp_dir("models").join("data");
        fixture(&data);

        let models = models_from(Some(&data)).unwrap();
        let ids: Vec<String> = models
            .iter()
            .map(|m| format!("{}/{}", m.provider, m.model))
            .collect();
        assert_eq!(ids, vec!["p1/m1", "p1/m2", "p2/m3"]);
        assert!(models[0].current);
        assert_eq!(models[0].model_name, "Model One");
        assert_eq!(models[1].model_name, "m2");

        select_from(&data, "p2", "m3").unwrap();
        let config = load_from(&data).unwrap();
        let json = models_json(Some(&config), &models_from(Some(&data)).unwrap());
        assert_eq!(json["current"]["model"], "m3");
        assert_eq!(json["models"][2]["current"], true);
    }

    #[test]
    fn merges_builtin_pi_ai_catalog_with_models_store() {
        let root = temp_dir("builtin");
        let data = root.join("data");
        let builtin = root.join("catalog");
        fixture(&data);
        std::fs::create_dir_all(&builtin).unwrap();
        std::fs::write(
            builtin.join("deepseek.json"),
            json!({
                "openai-completions": {
                    "chat:deepseek-chat": {
                        "id": "deepseek-chat",
                        "name": "DeepSeek Chat",
                        "api": "openai-completions",
                        "provider": "deepseek",
                        "baseUrl": "https://api.deepseek.com",
                        "contextWindow": 64000,
                        "type": "chat"
                    },
                    "chat:claude": {
                        "id": "claude",
                        "name": "Claude",
                        "api": "anthropic-messages",
                        "provider": "deepseek",
                        "baseUrl": "https://api.deepseek.com/anthropic"
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            builtin.join("cloudflare.json"),
            json!({
                "openai-completions": {
                    "chat:glm": {
                        "id": "glm",
                        "name": "GLM",
                        "api": "openai-completions",
                        "provider": "cloudflare-workers-ai",
                        "baseUrl": "https://api.cloudflare.com/{CLOUDFLARE_ACCOUNT_ID}/ai/v1"
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(builtin.join("azure.json"), json!({"openai-completions": {"chat:a": {"id": "a", "api": "openai-completions", "provider": "azure", "baseUrl": ""}}}).to_string()).unwrap();

        let providers = provider_list_from_with(Some(&data), Some(&builtin)).unwrap();
        let names: Vec<&str> = providers.iter().map(|p| p.provider.as_str()).collect();
        for expected in ["deepseek", "p1", "p2", "p3"] {
            assert!(names.contains(&expected), "missing provider {expected}");
        }
        let deepseek = providers.iter().find(|p| p.provider == "deepseek").unwrap();
        assert!(deepseek.model_count >= 1);

        login_from_with(&data, Some(&builtin), "deepseek", "dk").unwrap();
        let config = select_from_with(&data, Some(&builtin), "deepseek", "deepseek-chat").unwrap();
        assert_eq!(config.base_url, "https://api.deepseek.com");
        assert_eq!(config.api_key, "dk");
        assert_eq!(config.context_window, 64000);

        let models = models_from_with(Some(&data), Some(&builtin)).unwrap();
        assert!(models.iter().any(|m| m.provider == "deepseek" && m.model == "deepseek-chat"));
        assert!(models.iter().any(|m| m.provider == "p1" && m.model == "m1"));
        assert!(models.iter().any(|m| m.provider == "p2" && m.model == "m3"));
        assert!(select_from_with(&data, Some(&builtin), "deepseek", "claude").is_err());
    }

    #[test]
    fn embedded_catalog_works_with_empty_profile() {
        let data = temp_dir("embedded").join("data");
        std::fs::create_dir_all(&data).unwrap();
        let catalog = read_catalog(Some(&data), None);
        assert!(catalog.providers.len() >= 20);
        assert!(catalog.providers.contains_key("deepseek"));
        login_from(&data, "deepseek", "dk").unwrap();
        let config = load_from(&data).unwrap();
        assert_eq!(config.provider, "deepseek");
        assert_eq!(config.api_key, "dk");
        let auth: Value = serde_json::from_str(&std::fs::read_to_string(data.join("auth.json")).unwrap()).unwrap();
        assert_eq!(auth["deepseek"]["key"], "dk");
    }

    #[test]
    fn thinking_levels_follow_model_map() {
        let root = temp_dir("thinking");
        let data = root.join("data");
        let builtin = root.join("catalog");
        fixture(&data);
        std::fs::create_dir_all(&builtin).unwrap();
        std::fs::write(
            builtin.join("reasoner.json"),
            json!({
                "openai-completions": {
                    "chat:r1": {
                        "id": "r1",
                        "name": "Reasoner",
                        "api": "openai-completions",
                        "provider": "reasoner",
                        "baseUrl": "https://reason.test/v1",
                        "contextWindow": 32000,
                        "reasoning": true,
                        "thinkingLevelMap": {
                            "off": null,
                            "minimal": null,
                            "low": "low",
                            "medium": null,
                            "high": "high",
                            "xhigh": null,
                            "max": "max"
                        },
                        "compat": {"thinkingFormat": "deepseek"},
                        "type": "chat"
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        login_from_with(&data, Some(&builtin), "reasoner", "rk").unwrap();
        select_from_with(&data, Some(&builtin), "reasoner", "r1").unwrap();

        let defaulted = load_with(Some(&data), Some(&builtin)).unwrap();
        assert_eq!(defaulted.thinking_levels, vec!["low", "high", "max"]);
        assert_eq!(defaulted.thinking_level, "high");
        assert_eq!(defaulted.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(defaulted.thinking_format.as_deref(), Some("deepseek"));

        let low = set_thinking_from(&data, Some(&builtin), "low").unwrap();
        assert_eq!(low.thinking_level, "low");
        assert_eq!(low.reasoning_effort.as_deref(), Some("low"));
        let reloaded = load_with(Some(&data), Some(&builtin)).unwrap();
        assert_eq!(reloaded.thinking_level, "low");

        let clamped = set_thinking_from(&data, Some(&builtin), "medium").unwrap();
        assert_eq!(clamped.thinking_level, "high");
        assert!(set_thinking_from(&data, Some(&builtin), "bogus").is_err());

        select_from_with(&data, Some(&builtin), "p1", "m1").unwrap();
        let plain = load_with(Some(&data), Some(&builtin)).unwrap();
        assert_eq!(plain.thinking_levels, vec!["off"]);
        assert_eq!(plain.thinking_level, "off");
        assert_eq!(plain.reasoning_effort, None);
    }

    #[test]
    fn providers_login_and_logout() {
        let data = temp_dir("auth").join("data");
        fixture(&data);
        std::fs::write(data.join("auth.json"), "{\"p1\":{\"type\":\"api_key\",\"key\":\"k1\"}}").unwrap();

        let providers = provider_list_from(Some(&data)).unwrap();
        let p1 = providers.iter().find(|p| p.provider == "p1").unwrap();
        let p2 = providers.iter().find(|p| p.provider == "p2").unwrap();
        let p3 = providers.iter().find(|p| p.provider == "p3").unwrap();
        assert!(p1.has_key);
        assert!(!p2.has_key);
        assert!(!p3.has_key);
        assert_eq!(p1.model_count, 2);
        assert!(p1.current);

        login_from(&data, "p2", "secret").unwrap();
        let p2 = provider_list_from(Some(&data))
            .unwrap()
            .into_iter()
            .find(|p| p.provider == "p2")
            .unwrap();
        assert!(p2.has_key);
        assert!(login_from(&data, "missing", "secret").is_err());
        assert!(login_from(&data, "p3", "  ").is_err());

        select_from(&data, "p2", "m3").unwrap();
        let config = load_from(&data).unwrap();
        assert_eq!(config.api_key, "secret");

        logout_from(&data, "p2").unwrap();
        let models = models_from(Some(&data)).unwrap();
        let fallback = load_from(&data).unwrap();
        assert_eq!(fallback.provider, "p1");
        let json = models_json(Some(&fallback), &models);
        assert_eq!(json["current"]["model"], "m1");
        assert_eq!(json["models"].as_array().unwrap().len(), 2);
        let auth: Value = serde_json::from_str(&std::fs::read_to_string(data.join("auth.json")).unwrap()).unwrap();
        assert!(auth.get("p2").is_none());
        assert!(auth.get("p1").is_some());
    }

    #[test]
    fn saving_model_preserves_other_settings() {
        let data = temp_dir("save").join("data");
        fixture(&data);
        std::fs::write(data.join("settings.json"), "{\"fontScale\":1.5,\"spacing\":2.0}").unwrap();
        select_from(&data, "p2", "m3").unwrap();
        let file: Value = serde_json::from_str(&std::fs::read_to_string(data.join("settings.json")).unwrap()).unwrap();
        assert_eq!(file["fontScale"], 1.5);
        assert_eq!(file["spacing"], 2.0);
        assert_eq!(file["modelProvider"], "p2");
    }

    #[test]
    fn saves_theme_preserving_settings() {
        let data = temp_dir("theme").join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("settings.json"), "{\"fontScale\":1.2}").unwrap();
        assert_eq!(set_theme_from(&data, "white").unwrap(), "white");
        let file: Value = serde_json::from_str(&std::fs::read_to_string(data.join("settings.json")).unwrap()).unwrap();
        assert_eq!(file["fontScale"], 1.2);
        assert_eq!(file["theme"], "white");
        assert!(set_theme_from(&data, "missing").is_err());
    }

    #[test]
    fn extracts_provider_json_from_tar_gz() {
        let root = temp_dir("tar");
        let body = br#"{"openai-completions":{"chat:x":{"id":"x","api":"openai-completions","baseUrl":"https://example.test/v1","type":"chat"}}}"#;
        let name = "package/dist/providers/data/example.json";
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        let size = format!("{:011o}", body.len());
        header[124..135].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        let mut tar = Vec::new();
        tar.extend_from_slice(&header);
        tar.extend_from_slice(body);
        let pad = (512 - body.len() % 512) % 512;
        tar.extend(std::iter::repeat_n(0u8, pad + 1024));
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, &tar).unwrap();
        let gz = encoder.finish().unwrap();
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        let mut decoder = flate2::read::GzDecoder::new(&gz[..]);
        let count = extract_provider_json(&mut decoder, &target).unwrap();
        assert_eq!(count, 1);
        let text = std::fs::read_to_string(target.join("example.json")).unwrap();
        assert!(text.contains("openai-completions"));
    }

    #[test]
    fn ui_settings_resume_on_start() {
        let root = temp_dir("resume");
        assert!(!load_ui_from(Some(&root)).resume_on_start);
        std::fs::write(root.join("settings.json"), "{\"resumeOnStart\":true}").unwrap();
        assert!(load_ui_from(Some(&root)).resume_on_start);
    }
}
