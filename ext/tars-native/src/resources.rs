use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Template {
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
    pub body: String,
}

#[derive(Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub disable_model_invocation: bool,
    pub body: String,
}

fn split_frontmatter(text: &str) -> (HashMap<String, String>, String) {
    let normalized = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut fields = HashMap::new();
    let mut lines = normalized.lines();
    let Some(first) = lines.next() else {
        return (fields, String::new());
    };
    if first.trim() != "---" {
        return (fields, normalized.trim().to_owned());
    }
    let mut offset = first.len() + 1;
    let mut closed = false;
    for line in normalized[first.len()..].lines().skip(1) {
        offset += line.len() + 1;
        if line.trim() == "---" {
            closed = true;
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value);
            fields.insert(key.trim().to_owned(), value.to_owned());
        }
    }
    if !closed {
        return (fields, normalized.trim().to_owned());
    }
    let body = normalized.get(offset..).unwrap_or("").trim().to_owned();
    (fields, body)
}

fn read_directory(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|entry| entry.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("md") {
            out.push(path);
        }
    }
}

fn template_dirs(workdir: &Path, tars_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = tars_dir {
        dirs.push(dir.join("prompts"));
    }
    dirs.push(workdir.join(".tars").join("prompts"));
    dirs
}

pub fn discover_templates(workdir: &Path, tars_dir: Option<&Path>) -> Vec<Template> {
    let mut found: BTreeMap<String, Template> = BTreeMap::new();
    for dir in template_dirs(workdir, tars_dir) {
        let mut files = Vec::new();
        read_directory(&dir, &mut files);
        for path in files {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let (fields, body) = split_frontmatter(&text);
            if body.trim().is_empty() {
                continue;
            }
            let description = fields
                .get("description")
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .or_else(|| body.lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_owned))
                .unwrap_or_default();
            let argument_hint = fields
                .get("argument-hint")
                .or_else(|| fields.get("argumentHint"))
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
            found.insert(
                stem.to_owned(),
                Template {
                    name: stem.to_owned(),
                    description,
                    argument_hint,
                    body,
                },
            );
        }
    }
    found.into_values().collect()
}

pub fn templates_json(templates: &[Template]) -> Value {
    Value::Array(
        templates
            .iter()
            .map(|template| {
                json!({
                    "name": template.name,
                    "description": template.description,
                    "argumentHint": template.argument_hint,
                })
            })
            .collect(),
    )
}

pub fn split_args(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut args = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        let mut current = String::new();
        while index < chars.len() && !chars[index].is_whitespace() {
            let ch = chars[index];
            if current.is_empty() && (ch == '"' || ch == '\'') {
                let quote = ch;
                let mut end = index + 1;
                let mut closed = None;
                while end < chars.len() {
                    if chars[end] == '\\' && end + 1 < chars.len() && chars[end + 1] == quote {
                        end += 2;
                        continue;
                    }
                    if chars[end] == quote {
                        closed = Some(end);
                        break;
                    }
                    end += 1;
                }
                if let Some(close) = closed {
                    let mut scan = index + 1;
                    while scan < close {
                        if chars[scan] == '\\' && scan + 1 < close && chars[scan + 1] == quote {
                            current.push(quote);
                            scan += 2;
                        } else {
                            current.push(chars[scan]);
                            scan += 1;
                        }
                    }
                    index = close + 1;
                    continue;
                }
            }
            current.push(ch);
            index += 1;
        }
        args.push(current);
    }
    args
}

fn expand_variable(token: &str, args: &[String]) -> Option<String> {
    if let Some((index, default)) = token.split_once(":-") {
        if let Ok(position) = index.parse::<usize>() {
            let Some(slot) = position.checked_sub(1) else {
                return None;
            };
            let value = args.get(slot).cloned().unwrap_or_default();
            return Some(if value.is_empty() { default.to_owned() } else { value });
        }
        if index == "@" {
            let joined = args.join(" ");
            return Some(if joined.is_empty() { default.to_owned() } else { joined });
        }
        return None;
    }
    if let Some(position) = token.strip_prefix('@') {
        return expand_slice(position, args);
    }
    if token == "ARGUMENTS" || token == "@" {
        return Some(args.join(" "));
    }
    if let Ok(position) = token.parse::<usize>() {
        let slot = position.checked_sub(1)?;
        return Some(args.get(slot).cloned().unwrap_or_default());
    }
    None
}

fn expand_slice(spec: &str, args: &[String]) -> Option<String> {
    if spec.is_empty() {
        return Some(args.join(" "));
    }
    let spec = spec.strip_prefix(':')?;
    let mut parts = spec.splitn(2, ':');
    let start_text = parts.next()?;
    let start = start_text.parse::<usize>().ok()?;
    let start = start.saturating_sub(1);
    let selected: Vec<String> = match parts.next() {
        Some(length_text) => {
            let length = length_text.parse::<usize>().ok()?;
            args.iter().skip(start).take(length).cloned().collect()
        }
        None => args.iter().skip(start).cloned().collect(),
    };
    Some(selected.join(" "))
}

pub fn expand_template(body: &str, args: &[String]) -> String {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch != '$' {
            out.push(ch);
            index += 1;
            continue;
        }
        if index + 1 >= chars.len() {
            out.push(ch);
            index += 1;
            continue;
        }
        let next = chars[index + 1];
        if next == '{' {
            if let Some(relative) = chars[index + 2..].iter().position(|c| *c == '}') {
                let end = index + 2 + relative;
                let token: String = chars[index + 2..end].iter().collect();
                if let Some(value) = expand_variable(&token, args) {
                    out.push_str(&value);
                    index = end + 1;
                    continue;
                }
            }
            out.push(ch);
            index += 1;
            continue;
        }
        if next == '@' {
            out.push_str(&args.join(" "));
            index += 2;
            continue;
        }
        if next.is_ascii_digit() {
            let mut end = index + 2;
            while end < chars.len() && chars[end].is_ascii_digit() {
                end += 1;
            }
            let token: String = chars[index + 1..end].iter().collect();
            if let Some(value) = expand_variable(&token, args) {
                out.push_str(&value);
            } else {
                out.extend(&chars[index..end]);
            }
            index = end;
            continue;
        }
        if next.is_ascii_alphabetic() || next == '_' {
            let mut end = index + 2;
            while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                end += 1;
            }
            let token: String = chars[index + 1..end].iter().collect();
            if token == "ARGUMENTS" {
                out.push_str(&args.join(" "));
            } else {
                out.extend(&chars[index..end]);
            }
            index = end;
            continue;
        }
        out.push(ch);
        index += 1;
    }
    out
}

fn valid_skill_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 64 {
        return false;
    }
    if name.starts_with('-') || name.ends_with('-') || name.contains("--") {
        return false;
    }
    name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn collect_skill_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|entry| entry.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_file() && path.file_name().and_then(|n| n.to_str()) == Some("SKILL.md") {
            out.push(path);
        } else if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.starts_with('.') {
                collect_skill_files(&path, depth + 1, out);
            }
        }
    }
}

fn skill_dirs(workdir: &Path, tars_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = tars_dir {
        dirs.push(dir.join("skills"));
        if let Some(parent) = dir.parent() {
            dirs.push(parent.join(".agents").join("skills"));
        }
    }
    let mut ancestors: Vec<PathBuf> = workdir
        .ancestors()
        .map(Path::to_path_buf)
        .collect::<Vec<_>>();
    ancestors.reverse();
    for ancestor in ancestors {
        dirs.push(ancestor.join(".tars").join("skills"));
        dirs.push(ancestor.join(".agents").join("skills"));
    }
    dirs.dedup();
    dirs
}

pub fn discover_skills(workdir: &Path, tars_dir: Option<&Path>) -> Vec<Skill> {
    let mut found: BTreeMap<String, Skill> = BTreeMap::new();
    let mut seen_dirs: Vec<PathBuf> = Vec::new();
    for dir in skill_dirs(workdir, tars_dir) {
        if seen_dirs.iter().any(|existing| existing == &dir) {
            continue;
        }
        seen_dirs.push(dir.clone());
        let mut files = Vec::new();
        collect_skill_files(&dir, 0, &mut files);
        for path in files {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let (fields, body) = split_frontmatter(&text);
            let description = fields
                .get("description")
                .map(|value| value.trim().to_owned())
                .unwrap_or_default();
            if description.is_empty() {
                continue;
            }
            let fallback_name = path
                .parent()
                .and_then(|parent| parent.file_name())
                .and_then(|name| name.to_str())
                .unwrap_or("")
                .to_owned();
            let name = fields
                .get("name")
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or(fallback_name);
            if !valid_skill_name(&name) {
                continue;
            }
            let disable_model_invocation = fields
                .get("disable-model-invocation")
                .map(|value| value.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            found.insert(
                name.clone(),
                Skill {
                    name,
                    description,
                    path,
                    disable_model_invocation,
                    body,
                },
            );
        }
    }
    found.into_values().collect()
}

pub fn skills_json(skills: &[Skill]) -> Value {
    Value::Array(
        skills
            .iter()
            .map(|skill| {
                json!({
                    "name": skill.name,
                    "description": skill.description,
                    "path": skill.path.display().to_string().replace('\\', "/"),
                    "disableModelInvocation": skill.disable_model_invocation,
                })
            })
            .collect(),
    )
}

pub fn skill_request(skill: &Skill, args: &str) -> String {
    let path = skill.path.display().to_string().replace('\\', "/");
    let mut text = format!(
        "<skill name=\"{}\" path=\"{}\">\n{}\n</skill>",
        skill.name, path, skill.body
    );
    if !args.trim().is_empty() {
        text.push_str("\n\n");
        text.push_str(args.trim());
    }
    text
}

pub fn skills_prompt(workdir: &Path, tars_dir: Option<&Path>) -> Option<String> {
    let skills: Vec<Skill> = discover_skills(workdir, tars_dir)
        .into_iter()
        .filter(|skill| !skill.disable_model_invocation)
        .collect();
    if skills.is_empty() {
        return None;
    }
    let lines: Vec<String> = skills
        .iter()
        .map(|skill| {
            let path = skill.path.display().to_string().replace('\\', "/");
            format!("- {}: {} (path: {})", skill.name, skill.description, path)
        })
        .collect();
    Some(format!(
        "Available skills. Read a skill's SKILL.md when the task matches its description:\n{}",
        lines.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tars-res-{tag}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn templates_discover_and_override() {
        let root = temp_dir("templates");
        let workdir = root.join("project");
        let tars_dir = root.join("tars");
        std::fs::create_dir_all(workdir.join(".tars/prompts")).unwrap();
        std::fs::create_dir_all(tars_dir.join("prompts")).unwrap();
        std::fs::write(
            tars_dir.join("prompts/review.md"),
            "---\ndescription: Global review\nargument-hint: \"[focus]\"\n---\nReview ${1:-everything}.\n",
        )
        .unwrap();
        std::fs::write(
            workdir.join(".tars/prompts/review.md"),
            "---\ndescription: Project review\n---\nProject review $@\n",
        )
        .unwrap();
        std::fs::write(workdir.join(".tars/prompts/plain.md"), "First line\nsecond\n").unwrap();

        let templates = discover_templates(&workdir, Some(&tars_dir));
        let names: Vec<&str> = templates.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["plain", "review"]);
        let review = templates.iter().find(|t| t.name == "review").unwrap();
        assert_eq!(review.description, "Project review");
        assert!(review.argument_hint.is_none());
        assert_eq!(review.body, "Project review $@");
        let plain = templates.iter().find(|t| t.name == "plain").unwrap();
        assert_eq!(plain.description, "First line");

        let global = temp_dir("template-global");
        let tars_only = global.join("tars");
        std::fs::create_dir_all(tars_only.join("prompts")).unwrap();
        std::fs::write(
            tars_only.join("prompts/review.md"),
            "---\ndescription: Global review\nargument-hint: \"[focus]\"\n---\nReview ${1:-clean}.\n",
        )
        .unwrap();
        let list = discover_templates(&global.join("empty"), Some(&tars_only));
        assert_eq!(list[0].argument_hint.as_deref(), Some("[focus]"));
    }

    #[test]
    fn splits_arguments_like_pi() {
        assert_eq!(split_args("one two"), vec!["one", "two"]);
        assert_eq!(split_args("\"API compatibility\" x"), vec!["API compatibility", "x"]);
        assert_eq!(split_args("doesn't x"), vec!["doesn't", "x"]);
        assert_eq!(split_args("\"the \\\"fast\\\" path\""), vec!["the \"fast\" path"]);
        assert_eq!(split_args("\"unclosed text"), vec!["\"unclosed", "text"]);
    }

    #[test]
    fn expands_template_arguments() {
        let args = split_args("concurrency \"API safety\"");
        assert_eq!(expand_template("$1/$2/$@/$ARGUMENTS", &args), "concurrency/API safety/concurrency API safety/concurrency API safety");
        assert_eq!(expand_template("${1:-default} ${3:-fallback}", &args), "concurrency fallback");
        assert_eq!(expand_template("${@:2}", &args), "API safety");
        assert_eq!(expand_template("${@:1:1}", &args), "concurrency");
        assert_eq!(expand_template("${@:-none}", &[]), "none");
        assert_eq!(expand_template("keep $HOME and $0", &args), "keep $HOME and $0");
    }

    #[test]
    fn skills_discover_and_render() {
        let root = temp_dir("skills");
        let workdir = root.join("project");
        let tars_dir = root.join("tars");
        std::fs::create_dir_all(tars_dir.join("skills/pdf-tools")).unwrap();
        std::fs::create_dir_all(workdir.join(".agents/skills/rust-tools")).unwrap();
        std::fs::write(
            tars_dir.join("skills/pdf-tools/SKILL.md"),
            "---\nname: pdf-tools\ndescription: Work with PDFs\n---\nRead references first.\n",
        )
        .unwrap();
        std::fs::write(
            workdir.join(".agents/skills/rust-tools/SKILL.md"),
            "---\nname: rust-tools\ndescription: Rust edits\ndisable-model-invocation: true\n---\nUse cargo.\n",
        )
        .unwrap();
        std::fs::create_dir_all(workdir.join(".agents/skills/rust-tools/extra")).unwrap();
        std::fs::create_dir_all(workdir.join(".agents/skills/rust-tools/bad")).unwrap();
        std::fs::write(
            workdir.join(".agents/skills/rust-tools/extra/SKILL.md"),
            "---\ndescription: Missing name nested\n---\nNested.\n",
        )
        .unwrap();
        std::fs::write(
            workdir.join(".agents/skills/rust-tools/bad/SKILL.md"),
            "---\nname: Bad_Name\ndescription: Invalid\n---\nBad.\n",
        )
        .unwrap();

        let skills = discover_skills(&workdir, Some(&tars_dir));
        let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["extra", "pdf-tools", "rust-tools"]);
        let pdf = skills.iter().find(|s| s.name == "pdf-tools").unwrap();
        assert_eq!(pdf.description, "Work with PDFs");
        assert_eq!(pdf.body, "Read references first.");
        let rust = skills.iter().find(|s| s.name == "rust-tools").unwrap();
        assert!(rust.disable_model_invocation);
        let request = skill_request(pdf, "extract report.pdf");
        assert!(request.starts_with("<skill name=\"pdf-tools\" path=\""));
        assert!(request.contains("Read references first."));
        assert!(request.ends_with("extract report.pdf"));

        let prompt = skills_prompt(&workdir, Some(&tars_dir)).unwrap();
        assert!(prompt.contains("- pdf-tools: Work with PDFs"));
        assert!(!prompt.contains("- rust-tools:"));
    }
}
