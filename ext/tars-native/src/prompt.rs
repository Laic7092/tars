use crate::config::Config;
use crate::resources;
use crate::store;
use crate::tools;
use std::path::{Path, PathBuf};

const CONTEXT_FILES: &[&str] = &[
    "AGENTS.override.md",
    "AGENTS.md",
    "AGENTS.MD",
    "CLAUDE.md",
    "CLAUDE.MD",
];

const DEFAULT_PREAMBLE: &str = "You are a coding assistant running inside Tars, a coding agent harness. Help users inspect files, run commands, and modify code.";

fn read_nonempty(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn first_in_dir(dir: &Path, names: &[&str]) -> Option<(PathBuf, String)> {
    for name in names {
        let path = dir.join(name);
        if let Some(text) = read_nonempty(&path) {
            return Some((path, text));
        }
    }
    None
}

fn project_config_dir(workdir: &Path) -> PathBuf {
    workdir.join(".tars")
}

fn load_override(workdir: &Path, tars_dir: Option<&Path>, name: &str) -> Option<String> {
    let project = project_config_dir(workdir).join(name);
    if let Some(text) = read_nonempty(&project) {
        return Some(text);
    }
    if let Some(dir) = tars_dir {
        let global = dir.join(name);
        if let Some(text) = read_nonempty(&global) {
            return Some(text);
        }
    }
    None
}

pub(crate) fn load_context_files(workdir: &Path, tars_dir: Option<&Path>) -> Vec<(PathBuf, String)> {
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    if let Some(dir) = tars_dir {
        if let Some(found) = first_in_dir(dir, CONTEXT_FILES) {
            files.push(found);
        }
    }
    let mut ancestors: Vec<PathBuf> = workdir
        .ancestors()
        .map(Path::to_path_buf)
        .collect::<Vec<_>>();
    ancestors.reverse();
    for dir in ancestors {
        if let Some(found) = first_in_dir(&dir, CONTEXT_FILES) {
            if !files.iter().any(|(existing, _)| existing == &found.0) {
                files.push(found);
            }
        }
    }
    files
}

fn render_context(files: &[(PathBuf, String)]) -> String {
    let entries: Vec<String> = files
        .iter()
        .map(|(path, content)| {
            format!(
                "<project_instructions path=\"{}\">\n{}\n</project_instructions>",
                path.display().to_string().replace('\\', "/"),
                content
            )
        })
        .collect();
    format!(
        "Project-specific instructions and guidelines:\n\n{}",
        entries.join("\n\n")
    )
}

fn render_tools(workdir: &Path, tars_dir: Option<&Path>) -> String {
    let mut lines: Vec<String> = tools::prompt_snippets_for(workdir, tars_dir)
        .into_iter()
        .map(|(name, snippet)| format!("- {name}: {snippet}"))
        .collect();
    lines.push(String::new());
    lines.push("Additional tools may be available.".to_owned());
    lines.join("\n")
}

fn render_rules() -> String {
    let mut rules: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |rule: &str| {
        let normalized = rule.trim();
        if !normalized.is_empty() && seen.insert(normalized.to_owned()) {
            rules.push(normalized.to_owned());
        }
    };
    for rule in tools::prompt_guidelines() {
        add(rule);
    }
    add("Be concise in your responses");
    add("Show file paths clearly when working with files");
    rules
        .into_iter()
        .map(|rule| format!("- {rule}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_model(cfg: &Config) -> String {
    if cfg.model_name.is_empty() || cfg.model_name == cfg.model {
        format!(
            "You are powered by the model {} (id: {}, provider: {}).",
            cfg.model, cfg.model, cfg.provider
        )
    } else {
        format!(
            "You are powered by the model {} (id: {}, provider: {}).",
            cfg.model_name, cfg.model, cfg.provider
        )
    }
}

pub fn build(workdir: &Path, cfg: Option<&Config>) -> String {
    let tars_dir = store::default_data_dir().ok();
    build_with(workdir, cfg, tars_dir.as_deref())
}

pub(crate) fn build_sections(
    workdir: &Path,
    cfg: Option<&Config>,
    tars_dir: Option<&Path>,
) -> Vec<(String, String)> {
    let preamble = load_override(workdir, tars_dir, "SYSTEM.md").unwrap_or_else(|| DEFAULT_PREAMBLE.to_owned());
    let addendum = load_override(workdir, tars_dir, "APPEND_SYSTEM.md");
    let context_files = load_context_files(workdir, tars_dir);

    let mut rendered: Vec<(String, String)> = Vec::new();
    rendered.push(("Preamble".to_owned(), preamble));
    rendered.push((
        "Tools prompt".to_owned(),
        format!("<tools>\n{}\n</tools>", render_tools(workdir, tars_dir)),
    ));
    rendered.push(("Rules".to_owned(), format!("<rules>\n{}\n</rules>", render_rules())));
    if let Some(skills) = resources::skills_prompt(workdir, tars_dir) {
        rendered.push(("Skills".to_owned(), format!("<skills>\n{skills}\n</skills>")));
    }
    if let Some(addendum) = addendum {
        rendered.push(("Addendum".to_owned(), format!("<addendum>\n{addendum}\n</addendum>")));
    }
    if !context_files.is_empty() {
        rendered.push((
            "Project context".to_owned(),
            format!("<project_context>\n{}\n</project_context>", render_context(&context_files)),
        ));
    }
    if let Some(cfg) = cfg {
        rendered.push(("Model".to_owned(), format!("<model>\n{}\n</model>", render_model(cfg))));
    }
    rendered.push((
        "cwd".to_owned(),
        format!("<cwd>\n{}\n</cwd>", workdir.display().to_string().replace('\\', "/")),
    ));
    rendered
}

pub(crate) fn build_with(workdir: &Path, cfg: Option<&Config>, tars_dir: Option<&Path>) -> String {
    build_sections(workdir, cfg, tars_dir)
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tars-prompt-{tag}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_cfg() -> Config {
        Config {
            provider: "test-provider".to_owned(),
            model: "test-model".to_owned(),
            model_name: "Test Model".to_owned(),
            base_url: "https://example.test/v1".to_owned(),
            api_key: "unused".to_owned(),
            context_window: 128_000,
            reasoning: false,
            thinking_level: "off".to_owned(),
            thinking_levels: vec!["off".to_owned()],
            reasoning_effort: None,
            thinking_format: None,
        }
    }

    #[test]
    fn default_sections_render_in_order() {
        let root = temp_dir("default");
        let workdir = root.join("project");
        std::fs::create_dir_all(&workdir).unwrap();
        let prompt = build_with(&workdir, Some(&test_cfg()), None);
        let preamble_at = prompt
            .find("You are a coding assistant running inside Tars")
            .unwrap();
        let tools_at = prompt.find("<tools>").unwrap();
        let rules_at = prompt.find("<rules>").unwrap();
        let model_at = prompt.find("<model>").unwrap();
        let cwd_at = prompt.find("<cwd>").unwrap();
        assert!(preamble_at < tools_at && tools_at < rules_at && rules_at < model_at && model_at < cwd_at);
        assert!(prompt.contains("- read:"));
        assert!(prompt.contains("- apply_patch:"));
        assert!(prompt.contains("You are powered by the model Test Model (id: test-model, provider: test-provider)."));
        assert!(prompt.contains(&format!("<cwd>\n{}", workdir.display().to_string().replace('\\', "/"))));
        assert!(!prompt.contains("<preamble>"));
        assert!(!prompt.contains("<project_context>"));
    }

    #[test]
    fn system_and_append_overrides() {
        let root = temp_dir("override");
        let workdir = root.join("project");
        let tars_dir = root.join("tarsdir");
        std::fs::create_dir_all(workdir.join(".tars")).unwrap();
        std::fs::create_dir_all(&tars_dir).unwrap();
        std::fs::write(tars_dir.join("SYSTEM.md"), "global system").unwrap();
        std::fs::write(tars_dir.join("APPEND_SYSTEM.md"), "global append").unwrap();
        std::fs::write(workdir.join(".tars/SYSTEM.md"), "project system").unwrap();
        std::fs::write(workdir.join(".tars/APPEND_SYSTEM.md"), "project append").unwrap();

        let prompt = build_with(&workdir, None, Some(&tars_dir));
        assert!(prompt.starts_with("project system\n\n<tools>"));
        assert!(prompt.contains("<addendum>\nproject append\n</addendum>"));
        assert!(!prompt.contains("global system"));
        assert!(!prompt.contains("global append"));
    }

    #[test]
    fn skills_render_between_rules_and_addendum() {
        let root = temp_dir("skills");
        let workdir = root.join("project");
        let tars_dir = root.join("tarsdir");
        std::fs::create_dir_all(workdir.join(".tars")).unwrap();
        std::fs::create_dir_all(tars_dir.join("skills/review")).unwrap();
        std::fs::write(
            tars_dir.join("skills/review/SKILL.md"),
            "---\nname: review\ndescription: Review code\n---\nRead carefully.\n",
        )
        .unwrap();
        std::fs::write(workdir.join(".tars/APPEND_SYSTEM.md"), "append").unwrap();
        let prompt = build_with(&workdir, None, Some(&tars_dir));
        let rules_at = prompt.find("<rules>").unwrap();
        let skills_at = prompt.find("<skills>").unwrap();
        let addendum_at = prompt.find("<addendum>").unwrap();
        assert!(rules_at < skills_at && skills_at < addendum_at);
        assert!(prompt.contains("- review: Review code (path: "));
        assert!(!prompt.contains("Read carefully."));
    }

    #[test]
    fn context_files_walk_up_and_override() {
        let root = temp_dir("context");
        let workdir = root.join("project");
        let nested = workdir.join("sub/dir");
        let tars_dir = root.join("tarsdir");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&tars_dir).unwrap();
        std::fs::write(tars_dir.join("AGENTS.md"), "user rules").unwrap();
        std::fs::write(workdir.join("AGENTS.md"), "root project rules").unwrap();
        std::fs::write(workdir.join("sub/AGENTS.override.md"), "sub override rules").unwrap();
        std::fs::write(workdir.join("sub/AGENTS.md"), "sub ignored rules").unwrap();

        let files = load_context_files(&nested, Some(&tars_dir));
        let contents: Vec<&str> = files.iter().map(|(_, content)| content.as_str()).collect();
        assert_eq!(contents, vec!["user rules", "root project rules", "sub override rules"]);

        let prompt = build_with(&nested, None, Some(&tars_dir));
        assert!(prompt.contains("<project_context>"));
        assert!(prompt.contains("<project_instructions path="));
        assert!(prompt.find("root project rules").unwrap() < prompt.find("sub override rules").unwrap());
    }
}

