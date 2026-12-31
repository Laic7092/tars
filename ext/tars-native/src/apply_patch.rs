use std::path::{Component, Path, PathBuf};

#[derive(Debug)]
pub struct ApplyResult {
    pub summary: String,
}

enum Hunk {
    Add {
        path: String,
        lines: Vec<String>,
    },
    Delete {
        path: String,
    },
    Update {
        path: String,
        chunks: Vec<Chunk>,
    },
}

struct Chunk {
    change_context: Option<String>,
    old_lines: Vec<String>,
    new_lines: Vec<String>,
}

pub fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if path.is_absolute() {
        return Err(format!("path must be relative to the workspace: {relative}"));
    }
    let mut depth: i32 = 0;
    for component in path.components() {
        match component {
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return Err(format!("path escapes the workspace: {relative}"));
                }
            }
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            _ => return Err(format!("unsupported path: {relative}")),
        }
    }
    Ok(root.join(path))
}

fn parse_blocks(input: &str) -> Result<Vec<Hunk>, String> {
    let lines: Vec<&str> = input.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.trim() == "*** Begin Patch")
        .ok_or_else(|| "missing *** Begin Patch".to_owned())?;
    let end = lines
        .iter()
        .rposition(|line| line.trim() == "*** End Patch")
        .ok_or_else(|| "missing *** End Patch".to_owned())?;
    if end <= start {
        return Err("*** End Patch comes before *** Begin Patch".to_owned());
    }

    let mut hunks = Vec::new();
    let mut index = start + 1;
    while index < end {
        let line = lines[index];
        if line.trim().is_empty() {
            index += 1;
            continue;
        }
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            index += 1;
            let mut added = Vec::new();
            while index < end && !lines[index].starts_with("*** ") {
                let body = lines[index];
                if let Some(rest) = body.strip_prefix('+') {
                    added.push(rest.to_owned());
                } else if !body.is_empty() {
                    return Err(format!("add file line must start with '+': {body}"));
                } else {
                    added.push(String::new());
                }
                index += 1;
            }
            hunks.push(Hunk::Add {
                path: path.trim().to_owned(),
                lines: added,
            });
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            hunks.push(Hunk::Delete {
                path: path.trim().to_owned(),
            });
            index += 1;
        } else if let Some(path) = line.strip_prefix("*** Update File: ") {
            index += 1;
            let mut chunks: Vec<Chunk> = Vec::new();
            let mut current: Option<Chunk> = None;
            while index < end && !lines[index].starts_with("*** ") {
                let body = lines[index];
                index += 1;
                if let Some(rest) = body.strip_prefix("@@") {
                    if let Some(chunk) = current.take() {
                        chunks.push(chunk);
                    }
                    let context = rest.trim();
                    current = Some(Chunk {
                        change_context: if context.is_empty() {
                            None
                        } else {
                            Some(context.to_owned())
                        },
                        old_lines: Vec::new(),
                        new_lines: Vec::new(),
                    });
                    continue;
                }
                if body.trim() == "*** End of File" {
                    continue;
                }
                if current.is_none() {
                    current = Some(Chunk {
                        change_context: None,
                        old_lines: Vec::new(),
                        new_lines: Vec::new(),
                    });
                }
                let chunk = current.as_mut().unwrap();
                if let Some(rest) = body.strip_prefix('+') {
                    chunk.new_lines.push(rest.to_owned());
                } else if let Some(rest) = body.strip_prefix('-') {
                    chunk.old_lines.push(rest.to_owned());
                } else if let Some(rest) = body.strip_prefix(' ') {
                    chunk.old_lines.push(rest.to_owned());
                    chunk.new_lines.push(rest.to_owned());
                } else if body.is_empty() {
                    chunk.old_lines.push(String::new());
                    chunk.new_lines.push(String::new());
                } else {
                    return Err(format!("unexpected line in update file: {body}"));
                }
            }
            if let Some(chunk) = current.take() {
                chunks.push(chunk);
            }
            if chunks.is_empty() {
                return Err(format!("update file has no hunks: {}", path.trim()));
            }
            hunks.push(Hunk::Update {
                path: path.trim().to_owned(),
                chunks,
            });
        } else {
            return Err(format!("unexpected line: {line}"));
        }
    }
    if hunks.is_empty() {
        return Err("patch has no file hunks".to_owned());
    }
    Ok(hunks)
}

fn seek_sequence(lines: &[String], pattern: &[String]) -> Option<usize> {
    if pattern.is_empty() || pattern.len() > lines.len() {
        return None;
    }
    let matches_at = |index: usize, trim_end: bool, trim: bool| {
        pattern.iter().enumerate().all(|(offset, expected)| {
            let actual = lines[index + offset].as_str();
            let expected = expected.as_str();
            if trim {
                actual.trim() == expected.trim()
            } else if trim_end {
                actual.trim_end() == expected.trim_end()
            } else {
                actual == expected
            }
        })
    };
    for index in 0..=lines.len() - pattern.len() {
        if matches_at(index, false, false) {
            return Some(index);
        }
    }
    for index in 0..=lines.len() - pattern.len() {
        if matches_at(index, true, false) {
            return Some(index);
        }
    }
    for index in 0..=lines.len() - pattern.len() {
        if matches_at(index, true, true) {
            return Some(index);
        }
    }
    None
}

fn split_lines(text: &str) -> (Vec<String>, bool) {
    let trailing_newline = text.ends_with('\n');
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect();
    if trailing_newline {
        lines.pop();
    }
    (lines, trailing_newline)
}

fn join_lines(lines: &[String]) -> String {
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn apply_update(path: &Path, chunks: &[Chunk]) -> Result<String, String> {
    let original = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let (mut lines, _) = split_lines(&original);
    let mut applied = 0usize;
    for chunk in chunks {
        if chunk.old_lines.is_empty() {
            if let Some(context) = &chunk.change_context {
                if let Some(index) = seek_sequence(&lines, &[context.clone()]) {
                    let mut insert_at = index + 1;
                    for line in &chunk.new_lines {
                        lines.insert(insert_at, line.clone());
                        insert_at += 1;
                    }
                    applied += 1;
                    continue;
                }
            }
            return Err(format!(
                "chunk has no context to match in {}: {}",
                path.display(),
                chunk.change_context.clone().unwrap_or_default()
            ));
        }
        let Some(index) = seek_sequence(&lines, &chunk.old_lines) else {
            return Err(format!(
                "chunk not found in {}: {:?}",
                path.display(),
                chunk.old_lines.first().map(String::as_str).unwrap_or_default()
            ));
        };
        lines.splice(
            index..index + chunk.old_lines.len(),
            chunk.new_lines.iter().cloned(),
        );
        applied += 1;
    }
    std::fs::write(path, join_lines(&lines)).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(format!("updated {} ({applied} hunks)", path.display()))
}

pub fn apply(root: &Path, patch: &str) -> Result<ApplyResult, String> {
    let hunks = parse_blocks(patch)?;
    let mut notes = Vec::new();
    for hunk in hunks {
        match hunk {
            Hunk::Add { path, lines } => {
                let target = resolve(root, &path)?;
                if target.exists() {
                    return Err(format!("file already exists: {path}"));
                }
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("cannot create directory {}: {e}", parent.display()))?;
                }
                let content = if lines.is_empty() {
                    String::new()
                } else {
                    join_lines(&lines)
                };
                std::fs::write(&target, content)
                    .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
                notes.push(format!("added {path}"));
            }
            Hunk::Delete { path } => {
                let target = resolve(root, &path)?;
                std::fs::remove_file(&target)
                    .map_err(|e| format!("cannot remove {}: {e}", target.display()))?;
                notes.push(format!("deleted {path}"));
            }
            Hunk::Update { path, chunks } => {
                let target = resolve(root, &path)?;
                notes.push(apply_update(&target, &chunks)?);
            }
        }
    }
    Ok(ApplyResult {
        summary: format!("Applied patch: {}", notes.join(", ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir() -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tars-ap-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn add_update_delete() {
        let dir = temp_dir();
        apply(
            &dir,
            "*** Begin Patch\n*** Add File: notes.txt\n+hello\n+world\n*** End Patch",
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("notes.txt")).unwrap(), "hello\nworld\n");

        apply(
            &dir,
            "*** Begin Patch\n*** Update File: notes.txt\n@@\n hello\n-world\n+there\n+again\n*** End Patch",
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
            "hello\nthere\nagain\n"
        );

        apply(&dir, "*** Begin Patch\n*** Delete File: notes.txt\n*** End Patch").unwrap();
        assert!(!dir.join("notes.txt").exists());
    }

    #[test]
    fn fuzzy_trailing_whitespace_and_missing() {
        let dir = temp_dir();
        std::fs::write(dir.join("a.rs"), "fn a() {}\nfn b() {}  \n").unwrap();
        apply(
            &dir,
            "*** Begin Patch\n*** Update File: a.rs\n@@\n-fn b() {}\n+fn b() { let _ = 1; }\n*** End Patch",
        )
        .unwrap();
        assert!(std::fs::read_to_string(dir.join("a.rs")).unwrap().contains("let _ = 1"));

        let error = apply(
            &dir,
            "*** Begin Patch\n*** Update File: a.rs\n@@\n-nope\n+nope2\n*** End Patch",
        )
        .unwrap_err();
        assert!(error.contains("chunk not found"));
    }

    #[test]
    fn rejects_paths_outside_workspace() {
        let dir = temp_dir();
        let error = apply(&dir, "*** Begin Patch\n*** Delete File: ../x\n*** End Patch").unwrap_err();
        assert!(error.contains("escapes the workspace"));
        assert!(resolve(&dir, "/etc/passwd").is_err());
    }
}
