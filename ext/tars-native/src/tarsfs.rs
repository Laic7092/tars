use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BLOBS: TableDefinition<&str, &[u8]> = TableDefinition::new("blobs");
const TREES: TableDefinition<&str, &[u8]> = TableDefinition::new("trees");
const COMMITS: TableDefinition<&str, &[u8]> = TableDefinition::new("commits");
const REFS: TableDefinition<&str, &[u8]> = TableDefinition::new("refs");
const PROJECTS: TableDefinition<&str, &[u8]> = TableDefinition::new("projects");

const SKIP_DIRS: [&str; 3] = [".git", "target", "node_modules"];

#[derive(Clone, Serialize, Deserialize)]
pub struct Commit {
    pub id: String,
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<String>,
    pub tree: String,
    pub message: String,
    pub time: u64,
}

impl Commit {
    fn parent_ids(&self) -> Vec<String> {
        if self.parents.is_empty() {
            self.parent.clone().into_iter().collect()
        } else {
            self.parents.clone()
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Project {
    id: String,
    name: String,
    source: String,
    created: u64,
}

type Tree = BTreeMap<String, String>;

pub struct TarsStore {
    db: Database,
    work_root: PathBuf,
    write_lock: Mutex<()>,
}

pub struct Workspace {
    pub store: Arc<TarsStore>,
    pub project: String,
    pub name: String,
    pub branch: String,
    pub dir: PathBuf,
    pub base: String,
    pub source: PathBuf,
}

fn pack_blob(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
    if encoder.write_all(bytes).is_ok() {
        if let Ok(compressed) = encoder.finish() {
            if compressed.len() < bytes.len() {
                let mut out = Vec::with_capacity(compressed.len() + 1);
                out.push(1);
                out.extend_from_slice(&compressed);
                return out;
            }
        }
    }
    let mut out = Vec::with_capacity(bytes.len() + 1);
    out.push(0);
    out.extend_from_slice(bytes);
    out
}

fn unpack_blob(data: &[u8]) -> Result<Vec<u8>, String> {
    let Some((&kind, body)) = data.split_first() else {
        return Err("empty blob record".to_owned());
    };
    match kind {
        0 => Ok(body.to_vec()),
        1 => {
            let mut out = Vec::new();
            DeflateDecoder::new(body)
                .read_to_end(&mut out)
                .map_err(|e| format!("cannot decompress blob: {e}"))?;
            Ok(out)
        }
        other => Err(format!("unknown blob encoding: {other}")),
    }
}

static GLOBAL: LazyLock<Mutex<Option<Arc<TarsStore>>>> = LazyLock::new(|| Mutex::new(None));
static WORKSPACES: LazyLock<Mutex<HashMap<String, Arc<Mutex<Workspace>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for block in padded.chunks(64) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = Vec::with_capacity(32);
    for word in h {
        out.extend_from_slice(&word.to_be_bytes());
    }
    hex(&out)
}

fn tree_id(tree: &Tree) -> String {
    let mut data = Vec::new();
    data.extend_from_slice(&(tree.len() as u64).to_be_bytes());
    for (path, entry) in tree {
        data.extend_from_slice(&(path.len() as u64).to_be_bytes());
        data.extend_from_slice(path.as_bytes());
        data.extend_from_slice(&(entry.len() as u64).to_be_bytes());
        data.extend_from_slice(entry.as_bytes());
    }
    sha256(&data)
}

fn parse_entry(value: &str) -> Result<(&str, u32), String> {
    if let Some((hash, mode)) = value.rsplit_once(':') {
        if hash.len() == 64 && !mode.is_empty() {
            let mode = u32::from_str_radix(mode, 8)
                .map_err(|_| format!("invalid tree mode: {value}"))?;
            return Ok((hash, mode));
        }
    }
    if value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok((value, 0o644))
    } else {
        Err(format!("invalid tree entry: {value}"))
    }
}

fn encode_entry(hash: &str, mode: u32) -> String {
    if mode == 0o644 {
        hash.to_owned()
    } else {
        format!("{hash}:{mode:o}")
    }
}

fn validate_tree_path(path: &str) -> Result<PathBuf, String> {
    if path.is_empty() || path.contains('\0') {
        return Err(format!("invalid tree path: {path:?}"));
    }
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        return Err(format!("absolute tree path: {path}"));
    }
    let mut out = PathBuf::new();
    for component in candidate.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("unsafe tree path: {path}"));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(format!("empty tree path: {path:?}"));
    }
    Ok(out)
}

fn relative_path(root: &Path, path: &Path) -> Result<String, String> {
    let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
    let text = relative
        .to_str()
        .ok_or_else(|| format!("non-UTF-8 path is not supported: {}", relative.display()))?;
    #[cfg(windows)]
    {
        Ok(text.replace('\\', "/"))
    }
    #[cfg(not(windows))]
    {
        Ok(text.to_owned())
    }
}

fn base_marker_path(dir: &Path) -> PathBuf {
    let parent = dir.parent().unwrap_or_else(|| Path::new("."));
    let name = dir
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("workspace");
    parent.join(format!(".{name}.base"))
}

fn save_base_marker(ws: &Workspace) {
    let _ = std::fs::write(base_marker_path(&ws.dir), ws.base.as_bytes());
}

fn load_base_marker(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(base_marker_path(dir)).ok()?;
    let trimmed = text.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

fn remove_path(path: &Path) -> Result<(), String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("cannot stat {}: {err}", path.display())),
    };
    if meta.is_dir() && !meta.file_type().is_symlink() {
        if let Err(_first) = std::fs::remove_dir_all(path) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fn make_writable(dir: &Path) {
                    if let Ok(entries) = std::fs::read_dir(dir) {
                        for entry in entries.flatten() {
                            let child = entry.path();
                            if let Ok(meta) = std::fs::symlink_metadata(&child) {
                                if meta.is_dir() && !meta.file_type().is_symlink() {
                                    let _ = std::fs::set_permissions(
                                        &child,
                                        std::fs::Permissions::from_mode(0o700),
                                    );
                                    make_writable(&child);
                                } else if meta.is_file() {
                                    let _ = std::fs::set_permissions(
                                        &child,
                                        std::fs::Permissions::from_mode(0o600),
                                    );
                                }
                            }
                        }
                    }
                    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
                }
                make_writable(path);
            }
            #[cfg(not(unix))]
            let _ = &first;
            std::fs::remove_dir_all(path)
                .map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
        }
    } else {
        std::fs::remove_file(path)
            .map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
    }
    Ok(())
}

fn project_id_for(source: &Path) -> String {
    let text = source.to_string_lossy().replace('\\', "/");
    sha256(text.as_bytes())[..16].to_owned()
}

fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let base = if cleaned.is_empty() { "session" } else { &cleaned };
    format!("{base}-{}", &sha256(name.as_bytes())[..8])
}

fn skip_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

fn should_skip_file(name: &str) -> bool {
    name == ".DS_Store" || name.ends_with(".swp")
}

fn file_mode(path: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            let mode = meta.permissions().mode() & 0o777;
            return if mode == 0 { 0o644 } else { mode as u32 };
        }
    }
    let _ = path;
    0o644
}

fn read_files(root: &Path) -> Result<Vec<(String, Vec<u8>, u32)>, String> {
    fn walk(
        root: &Path,
        dir: &Path,
        out: &mut Vec<(String, Vec<u8>, u32)>,
    ) -> Result<(), String> {
        let entries = std::fs::read_dir(dir)
            .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let mut items = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
            items.push(entry);
        }
        items.sort_by_key(|entry| entry.file_name());
        for entry in items {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|name| format!("non-UTF-8 filename is not supported: {name:?}"))?;
            let path = entry.path();
            let file_type = entry
                .file_type()
                .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
            if file_type.is_dir() {
                if skip_dir(&name) {
                    continue;
                }
                walk(root, &path, out)?;
            } else if file_type.is_symlink() {
                if skip_dir(&name) || should_skip_file(&name) {
                    continue;
                }
                let relative = relative_path(root, &path)?;
                let target = std::fs::read_link(&path)
                    .map_err(|e| format!("cannot read link {}: {e}", path.display()))?;
                let target = target
                    .into_os_string()
                    .into_string()
                    .map_err(|target| format!("non-UTF-8 symlink target is not supported: {target:?}"))?;
                out.push((relative, target.into_bytes(), 0o120777));
            } else if file_type.is_file() {
                if should_skip_file(&name) {
                    continue;
                }
                let relative = relative_path(root, &path)?;
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                out.push((relative, bytes, file_mode(&path)));
            }
            // Sockets, FIFOs and device nodes are not persisted.
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, root, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn scan_dir(root: &Path) -> Result<(Tree, Vec<(String, Vec<u8>)>), String> {
    let files = read_files(root)?;
    let mut tree = Tree::new();
    let mut blobs = Vec::new();
    for (path, bytes, mode) in files {
        let hash = sha256(&bytes);
        tree.insert(path, encode_entry(&hash, mode));
        blobs.push((hash, bytes));
    }
    Ok((tree, blobs))
}

fn diff_trees(base: &Tree, other: &Tree) -> BTreeMap<String, Option<String>> {
    let mut out = BTreeMap::new();
    let keys: BTreeSet<&String> = base.keys().chain(other.keys()).collect();
    for key in keys {
        if base.get(key) != other.get(key) {
            out.insert(key.clone(), other.get(key).cloned());
        }
    }
    out
}

fn apply_changes(tree: &mut Tree, changes: &BTreeMap<String, Option<String>>) {
    for (path, blob) in changes {
        match blob {
            Some(hash) => {
                tree.insert(path.clone(), hash.clone());
            }
            None => {
                tree.remove(path);
            }
        }
    }
}

impl TarsStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let db = Database::create(path)
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        let txn = db.begin_write().map_err(|e| e.to_string())?;
        {
            txn.open_table(BLOBS).map_err(|e| e.to_string())?;
            txn.open_table(TREES).map_err(|e| e.to_string())?;
            txn.open_table(COMMITS).map_err(|e| e.to_string())?;
            txn.open_table(REFS).map_err(|e| e.to_string())?;
            txn.open_table(PROJECTS).map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        let work_root = path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("tarsfs-work");
        Ok(Self {
            db,
            work_root,
            write_lock: Mutex::new(()),
        })
    }

    fn lock_write(&self) -> Result<std::sync::MutexGuard<'_, ()>, String> {
        match self.write_lock.lock() {
            Ok(guard) => Ok(guard),
            Err(poisoned) => Ok(poisoned.into_inner()),
        }
    }

    fn ref_key(project: &str, branch: &str) -> String {
        format!("{project}\0{branch}")
    }

    fn get_ref(&self, project: &str, branch: &str) -> Result<Option<String>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = txn.open_table(REFS).map_err(|e| e.to_string())?;
        let key = Self::ref_key(project, branch);
        match table.get(key.as_str()).map_err(|e| e.to_string())? {
            Some(value) => Ok(Some(
                String::from_utf8(value.value().to_vec()).map_err(|e| e.to_string())?,
            )),
            None => Ok(None),
        }
    }

    fn set_ref_unlocked(&self, project: &str, branch: &str, commit: &str) -> Result<(), String> {
        let key = Self::ref_key(project, branch);
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(REFS).map_err(|e| e.to_string())?;
            table
                .insert(key.as_str(), commit.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn set_ref(&self, project: &str, branch: &str, commit: &str) -> Result<(), String> {
        let _guard = self.lock_write()?;
        self.set_ref_unlocked(project, branch, commit)
    }

    fn compare_and_set_ref(
        &self,
        project: &str,
        branch: &str,
        expected: Option<&str>,
        next: &str,
    ) -> Result<bool, String> {
        let key = Self::ref_key(project, branch);
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        let changed = {
            let mut table = txn.open_table(REFS).map_err(|e| e.to_string())?;
            let current = match table.get(key.as_str()).map_err(|e| e.to_string())? {
                Some(value) => Some(
                    String::from_utf8(value.value().to_vec()).map_err(|e| e.to_string())?,
                ),
                None => None,
            };
            if current.as_deref() != expected {
                false
            } else {
                table
                    .insert(key.as_str(), next.as_bytes())
                    .map_err(|e| e.to_string())?;
                true
            }
        };
        if changed {
            txn.commit().map_err(|e| e.to_string())?;
        }
        Ok(changed)
    }

    fn commit_with_ref(
        &self,
        commit: &Commit,
        project: &str,
        branch: &str,
        expected: Option<&str>,
    ) -> Result<bool, String> {
        let commit_bytes = serde_json::to_vec(commit).map_err(|e| e.to_string())?;
        let key = Self::ref_key(project, branch);
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        let changed = {
            let mut commits = txn.open_table(COMMITS).map_err(|e| e.to_string())?;
            let mut refs = txn.open_table(REFS).map_err(|e| e.to_string())?;
            let current = match refs.get(key.as_str()).map_err(|e| e.to_string())? {
                Some(value) => Some(
                    String::from_utf8(value.value().to_vec()).map_err(|e| e.to_string())?,
                ),
                None => None,
            };
            if current.as_deref() != expected {
                false
            } else {
                commits
                    .insert(commit.id.as_str(), commit_bytes.as_slice())
                    .map_err(|e| e.to_string())?;
                refs.insert(key.as_str(), commit.id.as_bytes())
                    .map_err(|e| e.to_string())?;
                true
            }
        };
        if changed {
            txn.commit().map_err(|e| e.to_string())?;
        }
        Ok(changed)
    }

    fn get_tree(&self, id: &str) -> Result<Tree, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = txn.open_table(TREES).map_err(|e| e.to_string())?;
        let value = table
            .get(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("missing tree: {id}"))?;
        serde_json::from_slice(value.value()).map_err(|e| e.to_string())
    }

    fn get_commit(&self, id: &str) -> Result<Commit, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = txn.open_table(COMMITS).map_err(|e| e.to_string())?;
        let value = table
            .get(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("missing commit: {id}"))?;
        serde_json::from_slice(value.value()).map_err(|e| e.to_string())
    }

    fn get_blob(&self, id: &str) -> Result<Vec<u8>, String> {
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = txn.open_table(BLOBS).map_err(|e| e.to_string())?;
        let value = table
            .get(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("missing blob: {id}"))?;
        let bytes = unpack_blob(value.value())?;
        if sha256(&bytes) != id {
            return Err(format!("blob checksum mismatch: {id}"));
        }
        Ok(bytes)
    }

    fn write_objects(
        &self,
        blobs: &[(String, Vec<u8>)],
        tree: &Tree,
        tid: &str,
    ) -> Result<(), String> {
        let tree_bytes = serde_json::to_vec(tree).map_err(|e| e.to_string())?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut blob_table = txn.open_table(BLOBS).map_err(|e| e.to_string())?;
            for (hash, bytes) in blobs {
                if blob_table.get(hash.as_str()).map_err(|e| e.to_string())?.is_none() {
                    let packed = pack_blob(bytes);
                    blob_table
                        .insert(hash.as_str(), packed.as_slice())
                        .map_err(|e| e.to_string())?;
                }
            }
            let mut tree_table = txn.open_table(TREES).map_err(|e| e.to_string())?;
            tree_table
                .insert(tid, tree_bytes.as_slice())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn write_tree(&self, tree: &Tree, tid: &str) -> Result<(), String> {
        let bytes = serde_json::to_vec(tree).map_err(|e| e.to_string())?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(TREES).map_err(|e| e.to_string())?;
            table
                .insert(tid, bytes.as_slice())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn write_commit(&self, commit: &Commit) -> Result<(), String> {
        let bytes = serde_json::to_vec(commit).map_err(|e| e.to_string())?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = txn.open_table(COMMITS).map_err(|e| e.to_string())?;
            table
                .insert(commit.id.as_str(), bytes.as_slice())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn build_commit(
        &self,
        parents: &[String],
        tree: &Tree,
        message: &str,
    ) -> Result<Commit, String> {
        let tid = tree_id(tree);
        let parent_text = parents.join(",");
        let mut nonce = 0u32;
        loop {
            let time = now();
            let raw = format!("{parent_text}|{tid}|{message}|{time}|{nonce}");
            let id = sha256(raw.as_bytes());
            let commit = Commit {
                id,
                parent: parents.first().cloned(),
                parents: parents.to_vec(),
                tree: tid.clone(),
                message: message.to_owned(),
                time,
            };
            let txn = self.db.begin_read().map_err(|e| e.to_string())?;
            let table = txn.open_table(COMMITS).map_err(|e| e.to_string())?;
            let exists = table.get(commit.id.as_str()).map_err(|e| e.to_string())?.is_some();
            drop(table);
            drop(txn);
            if !exists {
                return Ok(commit);
            }
            nonce += 1;
        }
    }

    fn make_commit(
        &self,
        parent: Option<String>,
        tree: &Tree,
        message: &str,
    ) -> Result<Commit, String> {
        let parents: Vec<String> = parent.into_iter().collect();
        let commit = self.build_commit(&parents, tree, message)?;
        self.write_commit(&commit)?;
        Ok(commit)
    }

    fn ensure_project(&self, source: &Path) -> Result<Project, String> {
        let _guard = self.lock_write()?;
        self.ensure_project_unlocked(source)
    }

    fn ensure_project_unlocked(&self, source: &Path) -> Result<Project, String> {
        let canonical = source
            .canonicalize()
            .unwrap_or_else(|_| source.to_path_buf());
        let id = project_id_for(&canonical);
        {
            let txn = self.db.begin_read().map_err(|e| e.to_string())?;
            let table = txn.open_table(PROJECTS).map_err(|e| e.to_string())?;
            if let Some(value) = table.get(id.as_str()).map_err(|e| e.to_string())? {
                let project: Project =
                    serde_json::from_slice(value.value()).map_err(|e| e.to_string())?;
                return Ok(project);
            }
        }
        let name = canonical
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".to_owned());
        let project = Project {
            id: id.clone(),
            name: name.clone(),
            source: canonical.to_string_lossy().replace('\\', "/"),
            created: now(),
        };
        let (tree, blobs) = scan_dir(&canonical)?;
        let tid = tree_id(&tree);
        self.write_objects(&blobs, &tree, &tid)?;
        let commit = self.build_commit(&[], &tree, "import project")?;
        let project_bytes = serde_json::to_vec(&project).map_err(|e| e.to_string())?;
        let commit_bytes = serde_json::to_vec(&commit).map_err(|e| e.to_string())?;
        let key = Self::ref_key(&project.id, "main");
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        let existing = {
            let projects = txn.open_table(PROJECTS).map_err(|e| e.to_string())?;
            match projects.get(id.as_str()).map_err(|e| e.to_string())? {
                Some(value) => Some(
                    serde_json::from_slice(value.value()).map_err(|e| e.to_string())?,
                ),
                None => None,
            }
        };
        if let Some(existing) = existing {
            return Ok(existing);
        }
        {
            let mut projects = txn.open_table(PROJECTS).map_err(|e| e.to_string())?;
            let mut refs = txn.open_table(REFS).map_err(|e| e.to_string())?;
            let mut commits = txn.open_table(COMMITS).map_err(|e| e.to_string())?;
            projects
                .insert(project.id.as_str(), project_bytes.as_slice())
                .map_err(|e| e.to_string())?;
            refs.insert(key.as_str(), commit.id.as_bytes())
                .map_err(|e| e.to_string())?;
            commits
                .insert(commit.id.as_str(), commit_bytes.as_slice())
                .map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
        Ok(project)
    }

    fn fork_branch(&self, project: &str, from: &str, name: &str) -> Result<String, String> {
        let _guard = self.lock_write()?;
        let head = self
            .get_ref(project, from)?
            .ok_or_else(|| format!("unknown branch: {from}"))?;
        self.set_ref_unlocked(project, name, &head)?;
        Ok(head)
    }

    fn ensure_branch(&self, project: &str, from: &str, name: &str) -> Result<String, String> {
        let _guard = self.lock_write()?;
        if let Some(head) = self.get_ref(project, name)? {
            return Ok(head);
        }
        let head = self
            .get_ref(project, from)?
            .ok_or_else(|| format!("unknown branch: {from}"))?;
        if !self.compare_and_set_ref(project, name, None, &head)? {
            return self
                .get_ref(project, name)?
                .ok_or_else(|| format!("cannot create branch {name}"));
        }
        Ok(head)
    }

    fn materialize(&self, dir: &Path, tree: &Tree, source: Option<&Path>) -> Result<(), String> {
        let parent = dir.parent().unwrap_or_else(|| Path::new("."));
        let name = dir
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("workspace");
        let seq = NEXT_TMP.fetch_add(1, Ordering::SeqCst);
        let tmp = parent.join(format!(".{name}.tmp-{}-{seq}", std::process::id()));
        let _ = remove_path(&tmp);
        std::fs::create_dir_all(&tmp)
            .map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
        let result = (|| -> Result<(), String> {
            for (path, encoded) in tree {
                let relative = validate_tree_path(path)?;
                let (hash, mode) = parse_entry(encoded)?;
                let bytes = self.get_blob(hash)?;
                let target = tmp.join(&relative);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
                }
                if mode & 0o170000 == 0o120000 {
                    #[cfg(unix)]
                    {
                        let target_text = String::from_utf8(bytes)
                            .map_err(|_| format!("non-UTF-8 symlink target: {path}"))?;
                        std::os::unix::fs::symlink(&target_text, &target)
                            .map_err(|e| format!("cannot create symlink {}: {e}", target.display()))?;
                    }
                    #[cfg(not(unix))]
                    {
                        return Err(format!("symlinks are not supported on this platform: {path}"));
                    }
                } else {
                    std::fs::write(&target, bytes)
                        .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let permissions = std::fs::Permissions::from_mode(mode & 0o777);
                        std::fs::set_permissions(&target, permissions)
                            .map_err(|e| format!("cannot set mode {}: {e}", target.display()))?;
                    }
                }
            }
            if let Some(source) = source {
                #[cfg(unix)]
                for name in ["node_modules", "target"] {
                    let origin = source.join(name);
                    let link = tmp.join(name);
                    if origin.is_dir() && !link.exists() {
                        let _ = std::os::unix::fs::symlink(&origin, &link);
                    }
                }
                #[cfg(not(unix))]
                let _ = source;
            }
            Ok(())
        })();
        if let Err(err) = result {
            let _ = remove_path(&tmp);
            return Err(err);
        }
        remove_path(dir)?;
        if let Err(err) = std::fs::rename(&tmp, dir) {
            let _ = remove_path(&tmp);
            return Err(format!("cannot install {}: {err}", dir.display()));
        }
        Ok(())
    }

    fn ancestors(&self, id: &str) -> Result<BTreeSet<String>, String> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![id.to_owned()];
        while let Some(current) = stack.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            let commit = self.get_commit(&current)?;
            for parent in commit.parent_ids() {
                stack.push(parent);
            }
        }
        Ok(seen)
    }

    fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, String> {
        Ok(self.ancestors(descendant)?.contains(ancestor))
    }

    fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>, String> {
        let left = self.ancestors(a)?;
        let mut queue = VecDeque::new();
        let mut seen = BTreeSet::new();
        queue.push_back(b.to_owned());
        while let Some(current) = queue.pop_front() {
            if !seen.insert(current.clone()) {
                continue;
            }
            if left.contains(&current) {
                return Ok(Some(current));
            }
            let commit = self.get_commit(&current)?;
            for parent in commit.parent_ids() {
                queue.push_back(parent);
            }
        }
        Ok(None)
    }

    fn commit_workspace(&self, ws: &mut Workspace, message: &str) -> Result<String, String> {
        let _guard = self.lock_write()?;
        let (ours_tree, blobs) = scan_dir(&ws.dir)?;
        let base_commit = self.get_commit(&ws.base)?;
        let base_tree = self.get_tree(&base_commit.tree)?;
        let ours_changes = diff_trees(&base_tree, &ours_tree);
        if ours_changes.is_empty() {
            return Ok(ws.base.clone());
        }
        for attempt in 0..5 {
            let head = self
                .get_ref(&ws.project, &ws.branch)?
                .ok_or_else(|| format!("branch disappeared: {}", ws.branch))?;
            let (parent_ids, merged_tree, refresh) = if head == ws.base {
                (vec![ws.base.clone()], ours_tree.clone(), false)
            } else {
                let head_commit = self.get_commit(&head)?;
                let head_tree = self.get_tree(&head_commit.tree)?;
                let theirs = diff_trees(&base_tree, &head_tree);
                let mut conflicts = Vec::new();
                for (path, ours_blob) in &ours_changes {
                    if let Some(their_blob) = theirs.get(path) {
                        if their_blob != ours_blob {
                            conflicts.push(path.clone());
                        }
                    }
                }
                if !conflicts.is_empty() {
                    let conflict_set: BTreeSet<&String> = conflicts.iter().collect();
                    let mut kept = BTreeMap::new();
                    for (path, blob) in &ours_changes {
                        if !conflict_set.contains(path) {
                            kept.insert(path.clone(), blob.clone());
                        }
                    }
                    let mut workspace_tree = head_tree.clone();
                    apply_changes(&mut workspace_tree, &kept);
                    let workspace_tid = tree_id(&workspace_tree);
                    self.write_objects(&blobs, &workspace_tree, &workspace_tid)?;
                    self.materialize(&ws.dir, &workspace_tree, Some(&ws.source))?;
                    ws.base = head.clone();
                    save_base_marker(ws);
                    return Err(format!(
                        "Conflict: branch {} moved and also changed {}; conflicting files were reset to the new head and other local changes were kept, re-read the files and retry",
                        ws.branch,
                        conflicts.join(", ")
                    ));
                }
                let mut merged = head_tree;
                apply_changes(&mut merged, &ours_changes);
                (vec![head.clone()], merged, true)
            };
            let tid = tree_id(&merged_tree);
            self.write_objects(&blobs, &merged_tree, &tid)?;
            let commit = self.build_commit(&parent_ids, &merged_tree, message)?;
            if !self.commit_with_ref(&commit, &ws.project, &ws.branch, Some(&head))? {
                if attempt == 4 {
                    return Err(format!(
                        "TarsFS branch {} moved concurrently; retry the operation",
                        ws.branch
                    ));
                }
                continue;
            }
            if refresh && merged_tree != ours_tree {
                if let Err(err) = self.materialize(&ws.dir, &merged_tree, Some(&ws.source)) {
                    // Keep ws.base at the old value so a later recovery re-merges.
                    return Err(err);
                }
            }
            ws.base = commit.id.clone();
            save_base_marker(ws);
            return Ok(commit.id);
        }
        Err(format!("cannot commit branch {} after retries", ws.branch))
    }

    fn publish(&self, project: &str, branch: &str) -> Result<Value, String> {
        let _guard = self.lock_write()?;
        for attempt in 0..5 {
            let head = self
                .get_ref(project, branch)?
                .ok_or_else(|| format!("unknown branch: {branch}"))?;
            let main = self
                .get_ref(project, "main")?
                .ok_or_else(|| "project has no main branch".to_owned())?;
            if main == head {
                return Ok(json!({"published": false, "reason": "already up to date", "head": head}));
            }
            if self.is_ancestor(&main, &head)? {
                if !self.compare_and_set_ref(project, "main", Some(&main), &head)? {
                    if attempt == 4 {
                        return Err("main moved concurrently while publishing; retry".to_owned());
                    }
                    continue;
                }
                return Ok(json!({
                    "published": true,
                    "fastForward": true,
                    "branch": branch,
                    "head": head,
                    "commit": head,
                }));
            }
            if self.is_ancestor(&head, &main)? {
                return Ok(json!({
                    "published": false,
                    "reason": "branch is already contained in main",
                    "branch": branch,
                    "head": head,
                    "main": main,
                }));
            }
            let base = self
                .merge_base(&main, &head)?
                .ok_or_else(|| "no common ancestor between branch and main".to_owned())?;
            let base_tree = self.get_tree(&self.get_commit(&base)?.tree)?;
            let main_commit = self.get_commit(&main)?;
            let main_tree = self.get_tree(&main_commit.tree)?;
            let head_tree = self.get_tree(&self.get_commit(&head)?.tree)?;
            let theirs = diff_trees(&base_tree, &main_tree);
            let ours = diff_trees(&base_tree, &head_tree);
            let mut conflicts = Vec::new();
            for (path, branch_blob) in &ours {
                if let Some(main_blob) = theirs.get(path) {
                    if main_blob != branch_blob {
                        conflicts.push(path.clone());
                    }
                }
            }
            if !conflicts.is_empty() {
                return Err(format!(
                    "Conflict publishing {} to main: {}",
                    branch,
                    conflicts.join(", ")
                ));
            }
            let mut merged = main_tree;
            apply_changes(&mut merged, &ours);
            let merged_tid = tree_id(&merged);
            self.write_tree(&merged, &merged_tid)?;
            let commit = self.build_commit(
                &[main.clone(), head.clone()],
                &merged,
                &format!("publish {branch}"),
            )?;
            if !self.commit_with_ref(&commit, project, "main", Some(&main))? {
                if attempt == 4 {
                    return Err("main moved concurrently while publishing; retry".to_owned());
                }
                continue;
            }
            return Ok(json!({
                "published": true,
                "fastForward": false,
                "mergedFrom": base,
                "branch": branch,
                "head": head,
                "commit": commit.id,
            }));
        }
        Err("cannot publish after retries".to_owned())
    }

    fn log(&self, project: &str, branch: &str, limit: usize) -> Result<Vec<Commit>, String> {
        let mut current = self.get_ref(project, branch)?;
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        while let Some(id) = current {
            if !seen.insert(id.clone()) {
                break;
            }
            let commit = self.get_commit(&id)?;
            current = commit.parent.clone();
            out.push(commit);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    fn branches(&self, project: &str) -> Result<Vec<Value>, String> {
        let prefix = format!("{project}\0");
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = txn.open_table(REFS).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for entry in table.iter().map_err(|e| e.to_string())? {
            let (key, value) = entry.map_err(|e| e.to_string())?;
            let key = key.value();
            if let Some(name) = key.strip_prefix(&prefix) {
                let head = String::from_utf8_lossy(value.value()).into_owned();
                out.push(json!({"branch": name, "head": head}));
            }
        }
        out.sort_by(|a, b| {
            a["branch"]
                .as_str()
                .unwrap_or("")
                .cmp(b["branch"].as_str().unwrap_or(""))
        });
        Ok(out)
    }

    fn stats(&self, project: &str) -> Result<Value, String> {
        let prefix = format!("{project}\0");
        let txn = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = txn.open_table(REFS).map_err(|e| e.to_string())?;
        let mut heads = Vec::new();
        for entry in table.iter().map_err(|e| e.to_string())? {
            let (key, value) = entry.map_err(|e| e.to_string())?;
            if key.value().strip_prefix(&prefix).is_some() {
                heads.push(String::from_utf8_lossy(value.value()).into_owned());
            }
        }
        drop(table);
        drop(txn);
        let mut commits = BTreeSet::new();
        let mut blobs = BTreeSet::new();
        let mut stack = heads;
        while let Some(id) = stack.pop() {
            if !commits.insert(id.clone()) {
                continue;
            }
            let commit = self.get_commit(&id)?;
            for parent in commit.parent_ids() {
                stack.push(parent);
            }
            let tree = self.get_tree(&commit.tree)?;
            for entry in tree.values() {
                if let Ok((hash, _)) = parse_entry(entry) {
                    blobs.insert(hash.to_owned());
                }
            }
        }
        Ok(json!({
            "project": project,
            "blobs": blobs.len(),
            "commits": commits.len(),
        }))
    }

    fn gc_objects(&self) -> Result<Value, String> {
        let _guard = self.lock_write()?;
        let txn = self.db.begin_write().map_err(|e| e.to_string())?;
        let (reachable_commits, reachable_trees, reachable_blobs) = {
            let refs = txn.open_table(REFS).map_err(|e| e.to_string())?;
            let commits_table = txn.open_table(COMMITS).map_err(|e| e.to_string())?;
            let trees_table = txn.open_table(TREES).map_err(|e| e.to_string())?;
            let mut stack = Vec::new();
            for entry in refs.iter().map_err(|e| e.to_string())? {
                let (_key, value) = entry.map_err(|e| e.to_string())?;
                stack.push(String::from_utf8_lossy(value.value()).into_owned());
            }
            let mut reachable_commits = BTreeSet::new();
            let mut reachable_trees = BTreeSet::new();
            let mut reachable_blobs = BTreeSet::new();
            while let Some(id) = stack.pop() {
                if !reachable_commits.insert(id.clone()) {
                    continue;
                }
                let Some(value) = commits_table.get(id.as_str()).map_err(|e| e.to_string())? else {
                    return Err(format!("missing commit while collecting garbage: {id}"));
                };
                let commit: Commit =
                    serde_json::from_slice(value.value()).map_err(|e| e.to_string())?;
                stack.extend(commit.parent_ids());
                if !reachable_trees.insert(commit.tree.clone()) {
                    continue;
                }
                let Some(tree_value) = trees_table
                    .get(commit.tree.as_str())
                    .map_err(|e| e.to_string())?
                else {
                    return Err(format!("missing tree while collecting garbage: {}", commit.tree));
                };
                let tree: Tree = serde_json::from_slice(tree_value.value())
                    .map_err(|e| e.to_string())?;
                for entry in tree.values() {
                    if let Ok((hash, _)) = parse_entry(entry) {
                        reachable_blobs.insert(hash.to_owned());
                    }
                }
            }
            (reachable_commits, reachable_trees, reachable_blobs)
        };
        let removed_commits = {
            let mut table = txn.open_table(COMMITS).map_err(|e| e.to_string())?;
            let stale: Vec<String> = table
                .iter()
                .map_err(|e| e.to_string())?
                .map(|entry| {
                    entry
                        .map(|(key, _)| key.value().to_owned())
                        .map_err(|e| e.to_string())
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|key| !reachable_commits.contains(key))
                .collect();
            for key in &stale {
                table.remove(key.as_str()).map_err(|e| e.to_string())?;
            }
            stale.len()
        };
        let removed_trees = {
            let mut table = txn.open_table(TREES).map_err(|e| e.to_string())?;
            let stale: Vec<String> = table
                .iter()
                .map_err(|e| e.to_string())?
                .map(|entry| {
                    entry
                        .map(|(key, _)| key.value().to_owned())
                        .map_err(|e| e.to_string())
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|key| !reachable_trees.contains(key))
                .collect();
            for key in &stale {
                table.remove(key.as_str()).map_err(|e| e.to_string())?;
            }
            stale.len()
        };
        let removed_blobs = {
            let mut table = txn.open_table(BLOBS).map_err(|e| e.to_string())?;
            let stale: Vec<String> = table
                .iter()
                .map_err(|e| e.to_string())?
                .map(|entry| {
                    entry
                        .map(|(key, _)| key.value().to_owned())
                        .map_err(|e| e.to_string())
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|key| !reachable_blobs.contains(key))
                .collect();
            for key in &stale {
                table.remove(key.as_str()).map_err(|e| e.to_string())?;
            }
            stale.len()
        };
        txn.commit().map_err(|e| e.to_string())?;
        Ok(json!({
            "commits": removed_commits,
            "trees": removed_trees,
            "blobs": removed_blobs,
        }))
    }

    fn gc_workspaces(&self) -> Result<usize, String> {
        let expected = {
            let txn = self.db.begin_read().map_err(|e| e.to_string())?;
            let refs = txn.open_table(REFS).map_err(|e| e.to_string())?;
            let mut map: HashMap<String, BTreeSet<String>> = HashMap::new();
            for entry in refs.iter().map_err(|e| e.to_string())? {
                let (key, _value) = entry.map_err(|e| e.to_string())?;
                let key = key.value();
                let Some((project, branch)) = key.split_once('\0') else {
                    continue;
                };
                if let Some(session) = branch.strip_prefix("tars-") {
                    map.entry(project.to_owned())
                        .or_default()
                        .insert(sanitize(session));
                }
            }
            map
        };
        let active: BTreeSet<PathBuf> = match WORKSPACES.lock() {
            Ok(map) => map
                .values()
                .filter_map(|ws| ws.try_lock().ok().map(|guard| guard.dir.clone()))
                .collect(),
            Err(poisoned) => poisoned
                .into_inner()
                .values()
                .filter_map(|ws| ws.try_lock().ok().map(|guard| guard.dir.clone()))
                .collect(),
        };
        let mut removed = 0usize;
        let projects = match std::fs::read_dir(&self.work_root) {
            Ok(entries) => entries.flatten().collect::<Vec<_>>(),
            Err(_) => return Ok(0),
        };
        for project_entry in projects {
            let project_id = project_entry.file_name().to_string_lossy().into_owned();
            if !project_entry.path().is_dir() {
                continue;
            }
            let keep = expected.get(&project_id);
            let entries = match std::fs::read_dir(project_entry.path()) {
                Ok(entries) => entries.flatten().collect::<Vec<_>>(),
                Err(_) => continue,
            };
            for entry in entries {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with(".base") {
                    let stem = name.trim_start_matches('.').trim_end_matches(".base");
                    if !keep.map(|set| set.contains(stem)).unwrap_or(false) {
                        let _ = std::fs::remove_file(&path);
                    }
                    continue;
                }
                if keep.map(|set| set.contains(&name)).unwrap_or(false) {
                    continue;
                }
                if active.contains(&path) {
                    continue;
                }
                if remove_path(&path).is_ok() {
                    removed += 1;
                    let marker = project_entry.path().join(format!(".{name}.base"));
                    let _ = std::fs::remove_file(marker);
                }
            }
        }
        Ok(removed)
    }
}

fn global_store() -> Result<Arc<TarsStore>, String> {
    let mut guard = match GLOBAL.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(store) = guard.as_ref() {
        return Ok(store.clone());
    }
    let dir = crate::store::default_data_dir()?;
    let path = dir.join("tarsfs.db");
    let mut last_error = None;
    for attempt in 0..5 {
        match TarsStore::open(&path) {
            Ok(store) => {
                let store = Arc::new(store);
                *guard = Some(store.clone());
                return Ok(store);
            }
            Err(err) => {
                last_error = Some(err);
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| "cannot open tarsfs store".to_owned()))
}

pub fn store_path() -> Result<PathBuf, String> {
    let dir = crate::store::default_data_dir()?;
    Ok(dir.join("tarsfs.db"))
}

fn workspace_key(workdir: &Path, session: &str) -> String {
    let canonical = workdir
        .canonicalize()
        .unwrap_or_else(|_| workdir.to_path_buf());
    format!("{}|{session}", canonical.display())
}

fn clear_workspace_cache(workdir: &Path) {
    let canonical = workdir
        .canonicalize()
        .unwrap_or_else(|_| workdir.to_path_buf());
    let prefix = format!("{}|", canonical.display());
    let mut map = match WORKSPACES.lock() {
        Ok(map) => map,
        Err(poisoned) => poisoned.into_inner(),
    };
    map.retain(|key, _| !key.starts_with(&prefix));
}

pub fn refresh_from_source(workdir: &Path) -> Result<bool, String> {
    let store = global_store()?;
    let guard = store.lock_write()?;
    let canonical = workdir
        .canonicalize()
        .unwrap_or_else(|_| workdir.to_path_buf());
    let project = store.ensure_project_unlocked(&canonical)?;
    let main = store
        .get_ref(&project.id, "main")?
        .ok_or_else(|| "project has no main branch".to_owned())?;
    let main_tree = store.get_tree(&store.get_commit(&main)?.tree)?;
    let (disk_tree, blobs) = scan_dir(&canonical)?;
    if disk_tree == main_tree {
        return Ok(false);
    }
    let tid = tree_id(&disk_tree);
    store.write_objects(&blobs, &disk_tree, &tid)?;
    let commit = store.build_commit(
        &[main.clone()],
        &disk_tree,
        "sync project changes from disk",
    )?;
    if !store.commit_with_ref(&commit, &project.id, "main", Some(&main))? {
        return Err("main moved while importing project changes; retry".to_owned());
    }
    let branches = store.branches(&project.id)?;
    for branch in branches {
        let Some(name) = branch.get("branch").and_then(Value::as_str) else {
            continue;
        };
        if name == "main" {
            continue;
        }
        let Some(head) = store.get_ref(&project.id, name)? else {
            continue;
        };
        if store.is_ancestor(&head, &main)? {
            let _ = store.compare_and_set_ref(&project.id, name, Some(&head), &commit.id)?;
        }
    }
    drop(guard);
    clear_workspace_cache(&canonical);
    Ok(true)
}

pub fn workspace(workdir: &Path, session: &str) -> Result<Arc<Mutex<Workspace>>, String> {
    let key = workspace_key(workdir, session);
    let mut map = match WORKSPACES.lock() {
        Ok(map) => map,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(found) = map.get(&key) {
        return Ok(found.clone());
    }
    let canonical = workdir
        .canonicalize()
        .unwrap_or_else(|_| workdir.to_path_buf());
    let store = global_store()?;
    let project = store.ensure_project(&canonical)?;
    let branch = format!("tars-{session}");
    let head = store.ensure_branch(&project.id, "main", &branch)?;
    let dir = store.work_root.join(&project.id).join(sanitize(session));
    let source = PathBuf::from(&project.source);
    let mut ws = Workspace {
        store: store.clone(),
        project: project.id,
        name: project.name,
        branch,
        dir,
        base: head.clone(),
        source,
    };
    let mut materialized = false;
    if ws.dir.is_dir() {
        if let Some(stored_base) = load_base_marker(&ws.dir) {
            if store.get_commit(&stored_base).is_ok() {
                ws.base = stored_base.clone();
                let recovery = store.commit_workspace(
                    &mut ws,
                    "recover uncommitted workspace changes",
                );
                match recovery {
                    Ok(_) => {
                        let branch_head = store
                            .get_ref(&ws.project, &ws.branch)?
                            .ok_or_else(|| format!("branch disappeared: {}", ws.branch))?;
                        if ws.base == stored_base && branch_head != stored_base {
                            let tree = store.get_tree(&store.get_commit(&branch_head)?.tree)?;
                            store.materialize(&ws.dir, &tree, Some(&ws.source))?;
                            ws.base = branch_head;
                        }
                        save_base_marker(&ws);
                        materialized = true;
                    }
                    Err(err) if err.starts_with("Conflict") => {
                        // commit_workspace refreshed conflicting paths and kept
                        // non-conflicting local edits in place.
                        save_base_marker(&ws);
                        materialized = true;
                        let _ = err;
                    }
                    Err(err) => {
                        return Err(format!("cannot recover TarsFS workspace: {err}"));
                    }
                }
            }
        }
    }
    if !materialized {
        let tree = store.get_tree(&store.get_commit(&head)?.tree)?;
        store.materialize(&ws.dir, &tree, Some(&ws.source))?;
        ws.base = head;
        save_base_marker(&ws);
    }
    let ws = Arc::new(Mutex::new(ws));
    map.insert(key, ws.clone());
    Ok(ws)
}

pub fn fork_session(
    workdir: &Path,
    from_session: &str,
    session: &str,
) -> Result<(), String> {
    let store = global_store()?;
    let project = store.ensure_project(workdir)?;
    let from_branch = format!("tars-{from_session}");
    let branch = format!("tars-{session}");
    if store.get_ref(&project.id, &branch)?.is_some() {
        return Err(format!("TarsFS branch already exists: {branch}"));
    }
    if store.get_ref(&project.id, &from_branch)?.is_some() {
        store.ensure_branch(&project.id, &from_branch, &branch)?;
    } else {
        store.ensure_branch(&project.id, "main", &branch)?;
    }
    Ok(())
}

pub fn commit_in_place(ws: &mut Workspace, message: &str) -> Result<String, String> {
    let store = ws.store.clone();
    store.commit_workspace(ws, message)
}

pub fn publish_in_place(ws: &Workspace) -> Result<(), String> {
    ws.store.publish(&ws.project, &ws.branch)?;
    Ok(())
}

pub fn commit(ws: &Arc<Mutex<Workspace>>, message: &str) -> Result<String, String> {
    let mut guard = ws.lock().map_err(|_| "tarsfs workspace lock poisoned".to_owned())?;
    commit_in_place(&mut guard, message)
}

pub fn auto_publish(ws: &Arc<Mutex<Workspace>>) -> Result<(), String> {
    let guard = ws.lock().map_err(|_| "tarsfs workspace lock poisoned".to_owned())?;
    publish_in_place(&guard)
}

fn workspace_summary(ws: &Workspace) -> Result<Value, String> {
    let store = &ws.store;
    let head = store.get_ref(&ws.project, &ws.branch)?;
    let branches = store.branches(&ws.project)?;
    let log = store.log(&ws.project, &ws.branch, 5)?;
    let stats = store.stats(&ws.project)?;
    let main = store.get_ref(&ws.project, "main")?;
    Ok(json!({
        "project": ws.name,
        "projectId": ws.project,
        "branch": ws.branch,
        "head": head,
        "base": ws.base,
        "workspace": ws.dir.to_string_lossy(),
        "main": main,
        "branches": branches,
        "commits": log.iter().map(|c| json!({
            "id": c.id,
            "parent": c.parent,
            "parents": c.parent_ids(),
            "message": c.message,
            "time": c.time,
        })).collect::<Vec<_>>(),
        "stats": stats,
    }))
}

fn diff_of(store: &TarsStore, ws: &Workspace) -> Result<Value, String> {
    let (tree, _) = scan_dir(&ws.dir)?;
    let base_tree = store.get_tree(&store.get_commit(&ws.base)?.tree)?;
    let changes = diff_trees(&base_tree, &tree);
    let mut files = Vec::new();
    for (path, blob) in changes {
        let kind = match (base_tree.get(&path), blob) {
            (None, Some(_)) => "added",
            (Some(_), None) => "deleted",
            _ => "modified",
        };
        files.push(json!({"path": path, "change": kind}));
    }
    Ok(Value::Array(files))
}

pub fn command(
    workdir: &Path,
    conversation: &str,
    raw: &str,
) -> Result<String, String> {
    let mode = crate::config::storage_mode();
    let parts: Vec<&str> = raw.split_whitespace().collect();
    let action = parts.first().copied().unwrap_or("status");
    match action {
        "on" => {
            crate::config::set_storage("tarsfs")?;
            let imported = refresh_from_source(workdir)?;
            Ok(json!({
                "storage": "tarsfs",
                "importedFromDisk": imported,
                "store": store_path().ok(),
            })
            .to_string())
        }
        "off" => {
            let ws = workspace(workdir, conversation)?;
            let (dir, source) = {
                let mut guard = ws.lock().map_err(|_| "lock poisoned".to_owned())?;
                let store = guard.store.clone();
                store.commit_workspace(&mut guard, "sync before leaving tarsfs")?;
                store.publish(&guard.project, &guard.branch)?;
                (guard.dir.clone(), guard.source.clone())
            };
            let changed = crate::sync_workspace(&dir, &source)?;
            crate::config::set_storage("local")?;
            Ok(json!({
                "storage": "local",
                "synced": changed,
                "store": store_path().ok(),
            })
            .to_string())
        }
        "publish" => {
            let ws = workspace(workdir, conversation)?;
            let mut guard = ws.lock().map_err(|_| "lock poisoned".to_owned())?;
            let store = guard.store.clone();
            store.commit_workspace(&mut guard, "sync before publish")?;
            Ok(store.publish(&guard.project, &guard.branch)?.to_string())
        }
        "diff" => {
            let ws = workspace(workdir, conversation)?;
            let guard = ws.lock().map_err(|_| "lock poisoned".to_owned())?;
            Ok(diff_of(&guard.store, &guard)?.to_string())
        }
        "log" => {
            let ws = workspace(workdir, conversation)?;
            let guard = ws.lock().map_err(|_| "lock poisoned".to_owned())?;
            let commits = guard.store.log(&guard.project, &guard.branch, 20)?;
            Ok(Value::Array(
                commits
                    .iter()
                    .map(|c| json!({"id": c.id, "parent": c.parent, "parents": c.parent_ids(), "message": c.message, "time": c.time}))
                    .collect(),
            )
            .to_string())
        }
        "branches" => {
            let ws = workspace(workdir, conversation)?;
            let guard = ws.lock().map_err(|_| "lock poisoned".to_owned())?;
            Ok(Value::Array(guard.store.branches(&guard.project)?).to_string())
        }
        "sync" => {
            let ws = workspace(workdir, conversation)?;
            let mut guard = ws.lock().map_err(|_| "lock poisoned".to_owned())?;
            let store = guard.store.clone();
            let head = store
                .get_ref(&guard.project, &guard.branch)?
                .ok_or_else(|| format!("unknown branch: {}", guard.branch))?;
            if head != guard.base {
                let dirty = diff_of(&store, &guard)?;
                if dirty.as_array().map(|items| !items.is_empty()).unwrap_or(false) {
                    return Err(
                        "workspace has uncommitted changes; commit or discard them before sync"
                            .to_owned(),
                    );
                }
                let tree = store.get_tree(&store.get_commit(&head)?.tree)?;
                store.materialize(&guard.dir, &tree, Some(&guard.source))?;
                guard.base = head;
                save_base_marker(&guard);
            }
            workspace_summary(&guard).map(|value| value.to_string())
        }
        "gc" => {
            let store = global_store()?;
            let objects = store.gc_objects()?;
            let workspaces = store.gc_workspaces()?;
            Ok(json!({
                "objects": objects,
                "workspacesRemoved": workspaces,
            })
            .to_string())
        }
        "status" | "" => {
            let mut out = if mode == "tarsfs" {
                match workspace(workdir, conversation) {
                    Ok(ws) => {
                        let guard = ws.lock().map_err(|_| "lock poisoned".to_owned())?;
                        workspace_summary(&guard)?
                    }
                    Err(err) => json!({"error": err}),
                }
            } else {
                json!({"storage": mode, "workspaces": 0})
            };
            if let Some(object) = out.as_object_mut() {
                object.insert("storage".to_owned(), json!(mode));
                if let Ok(path) = store_path() {
                    object.insert("store".to_owned(), json!(path.to_string_lossy()));
                }
            }
            Ok(out.to_string())
        }
        other => Err(format!(
            "unknown tarsfs action: {other} (use status, sync, on, off, publish, diff, log, branches, gc)"
        )),
    }
}

pub fn commit_message(tool: &str, args: &Value) -> String {
    match tool {
        "write" => format!(
            "write {}",
            args.get("path").and_then(Value::as_str).unwrap_or("?")
        ),
        "apply_patch" => {
            let input = args.get("input").and_then(Value::as_str).unwrap_or("");
            let first = input
                .lines()
                .find(|line| line.starts_with("*** Update File:")
                    || line.starts_with("*** Add File:")
                    || line.starts_with("*** Delete File:"))
                .map(|line| line.trim_start_matches('*').trim().to_owned());
            match first {
                Some(line) if input.matches("*** Update File:").count() + input.matches("*** Add File:").count() + input.matches("*** Delete File:").count() > 1 => {
                    format!("apply_patch ({line} + more)")
                }
                Some(line) => format!("apply_patch: {line}"),
                None => "apply_patch".to_owned(),
            }
        }
        "bash" => {
            let command = args.get("command").and_then(Value::as_str).unwrap_or("");
            let trimmed: String = command.trim().lines().next().unwrap_or("").chars().take(80).collect();
            format!("bash: {trimmed}")
        }
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "tars-tarsfs-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn project_fixture(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = temp_dir(tag);
        let source = root.join("src-proj");
        std::fs::create_dir_all(source.join("sub")).unwrap();
        std::fs::write(source.join("a.txt"), "alpha\n").unwrap();
        std::fs::write(source.join("sub/b.txt"), "beta\n").unwrap();
        let store_path = root.join("store.db");
        (root, source, store_path)
    }

    fn open_ws(
        store: &Arc<TarsStore>,
        source: &Path,
        session: &str,
        dir: &Path,
    ) -> Workspace {
        let project = store.ensure_project(source).unwrap();
        let branch = format!("tars-{session}");
        if store.get_ref(&project.id, &branch).unwrap().is_none() {
            store.fork_branch(&project.id, "main", &branch).unwrap();
        }
        let base = store.get_ref(&project.id, &branch).unwrap().unwrap();
        let tree = store.get_tree(&store.get_commit(&base).unwrap().tree).unwrap();
        store.materialize(dir, &tree, Some(source)).unwrap();
        Workspace {
            store: store.clone(),
            project: project.id,
            name: project.name,
            branch,
            dir: dir.to_path_buf(),
            base,
            source: source.to_path_buf(),
        }
    }

    #[test]
    fn blob_dedup_and_compression() {
        let data = vec![b'a'; 4096];
        let packed = pack_blob(&data);
        assert!(packed.len() < 200, "packed {}", packed.len());
        assert_eq!(unpack_blob(&packed).unwrap(), data);
        let raw = pack_blob(b"x");
        assert_eq!(raw[0], 0);
        assert_eq!(unpack_blob(&raw).unwrap(), b"x");
        let (root, source, store_path) = project_fixture("dedup");
        let store = Arc::new(TarsStore::open(&store_path).unwrap());
        let project = store.ensure_project(&source).unwrap();
        let before = store.stats(&project.id).unwrap()["blobs"].as_u64().unwrap();
        let ws = root.join("ws");
        let mut w = open_ws(&store, &source, "s1", &ws);
        std::fs::write(ws.join("big1.bin"), &data).unwrap();
        std::fs::write(ws.join("big2.bin"), &data).unwrap();
        store.commit_workspace(&mut w, "add big files").unwrap();
        let after = store.stats(&project.id).unwrap()["blobs"].as_u64().unwrap();
        assert_eq!(after, before + 1);
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn import_materialize_and_commit() {
        let (root, source, store_path) = project_fixture("basic");
        let store = Arc::new(TarsStore::open(&store_path).unwrap());
        let workdir = root.join("ws1");
        let mut ws = open_ws(&store, &source, "s1", &workdir);
        assert_eq!(std::fs::read_to_string(workdir.join("a.txt")).unwrap(), "alpha\n");

        let before = ws.base.clone();
        std::fs::write(workdir.join("a.txt"), "alpha 2\n").unwrap();
        std::fs::write(workdir.join("new.txt"), "new\n").unwrap();
        let after = store.commit_workspace(&mut ws, "edit").unwrap();
        assert_ne!(before, after);

        let tree = store.get_tree(&store.get_commit(&after).unwrap().tree).unwrap();
        assert_eq!(tree.len(), 3);
        let log = store.log(&ws.project, &ws.branch, 10).unwrap();
        assert_eq!(log[0].message, "edit");

        std::fs::write(workdir.join("a.txt"), "alpha 2\n").unwrap();
        let same = store.commit_workspace(&mut ws, "noop").unwrap();
        assert_eq!(same, after);
    }

    #[test]
    fn fork_is_zero_copy_and_isolated() {
        let (root, source, store_path) = project_fixture("fork");
        let store = Arc::new(TarsStore::open(&store_path).unwrap());
        let mut ws1 = open_ws(&store, &source, "s1", &root.join("ws1"));
        let ws2 = open_ws(&store, &source, "s2", &root.join("ws2"));
        std::fs::write(ws1.dir.join("a.txt"), "from s1\n").unwrap();
        let c1 = store.commit_workspace(&mut ws1, "s1 edit").unwrap();
        assert_eq!(std::fs::read_to_string(ws2.dir.join("a.txt")).unwrap(), "alpha\n");
        assert_ne!(c1, ws2.base);
        let branches = store.branches(&ws1.project).unwrap();
        assert_eq!(branches.len(), 3);
    }

    #[test]
    fn conflict_on_same_file_and_clean_merge() {
        let (root, source, store_path) = project_fixture("conflict");
        let store = Arc::new(TarsStore::open(&store_path).unwrap());
        let project = store.ensure_project(&source).unwrap();
        store.fork_branch(&project.id, "main", "b1").unwrap();
        store.fork_branch(&project.id, "main", "b2").unwrap();
        let ws1 = open_ws(&store, &source, "s1", &root.join("ws1"));
        let ws2 = open_ws(&store, &source, "s2", &root.join("ws2"));
        // Simulate two agents on the same branch: ws2 forks the same branch head.
        let branch2 = "b1-shared";
        store.fork_branch(&project.id, "main", branch2).unwrap();
        let head = store.get_ref(&project.id, branch2).unwrap().unwrap();
        let tree = store.get_tree(&store.get_commit(&head).unwrap().tree).unwrap();
        let dir2 = root.join("ws2-shared");
        store.materialize(&dir2, &tree, Some(&source)).unwrap();
        let mut shared2 = Workspace {
            store: store.clone(),
            project: project.id.clone(),
            name: project.name.clone(),
            branch: branch2.to_owned(),
            dir: dir2,
            base: head.clone(),
            source: source.clone(),
        };
        let mut shared1 = Workspace {
            store: store.clone(),
            project: project.id.clone(),
            name: project.name.clone(),
            branch: branch2.to_owned(),
            dir: ws1.dir.clone(),
            base: head.clone(),
            source: source.clone(),
        };
        std::fs::remove_dir_all(&ws1.dir).unwrap();
        store.materialize(&ws1.dir, &tree, Some(&source)).unwrap();

        std::fs::write(shared1.dir.join("a.txt"), "one\n").unwrap();
        store.commit_workspace(&mut shared1, "one").unwrap();

        std::fs::write(shared2.dir.join("a.txt"), "two\n").unwrap();
        std::fs::write(shared2.dir.join("sub/b.txt"), "beta local\n").unwrap();
        let err = store.commit_workspace(&mut shared2, "two").unwrap_err();
        assert!(err.contains("Conflict"), "{err}");
        assert_eq!(std::fs::read_to_string(shared2.dir.join("a.txt")).unwrap(), "one\n");
        // Non-conflicting local edits must survive the conflict refresh.
        assert_eq!(
            std::fs::read_to_string(shared2.dir.join("sub/b.txt")).unwrap(),
            "beta local\n"
        );

        // After the conflict refresh, commit the kept local change cleanly.
        store.commit_workspace(&mut shared2, "b only").unwrap();
        let merged = store.get_tree(&store.get_commit(&shared2.base).unwrap().tree).unwrap();
        let remote = store.get_tree(&store.get_commit(&shared1.base).unwrap().tree).unwrap();
        assert_eq!(merged.get("a.txt"), remote.get("a.txt"));
        assert_eq!(merged.get("sub/b.txt").unwrap(), &sha256(b"beta local\n"));
        let _ = (ws1, ws2);
    }

    #[test]
    fn publish_fast_forward_merge_and_conflict() {
        let (root, source, store_path) = project_fixture("publish");
        let store = Arc::new(TarsStore::open(&store_path).unwrap());
        let mut ws1 = open_ws(&store, &source, "s1", &root.join("ws1"));
        std::fs::write(ws1.dir.join("a.txt"), "branch\n").unwrap();
        store.commit_workspace(&mut ws1, "branch edit").unwrap();
        let published = store.publish(&ws1.project, &ws1.branch).unwrap();
        assert_eq!(published["published"], true);
        assert_eq!(published["fastForward"], true);

        // main moves on, branch changes another file and merges.
        let mut ws2 = open_ws(&store, &source, "s2", &root.join("ws2"));
        let main_head = store.get_ref(&ws1.project, "main").unwrap().unwrap();
        let tree = store.get_tree(&store.get_commit(&main_head).unwrap().tree).unwrap();
        let main_dir = root.join("main-ws");
        store.materialize(&main_dir, &tree, Some(&source)).unwrap();
        std::fs::write(main_dir.join("sub/b.txt"), "main b\n").unwrap();
        let (new_tree, blobs) = scan_dir(&main_dir).unwrap();
        let tid = tree_id(&new_tree);
        store.write_objects(&blobs, &new_tree, &tid).unwrap();
        let c = store.make_commit(Some(main_head.clone()), &new_tree, "main edit").unwrap();
        store.set_ref(&ws1.project, "main", &c.id).unwrap();

        std::fs::write(ws2.dir.join("c.txt"), "c\n").unwrap();
        store.commit_workspace(&mut ws2, "add c").unwrap();
        let published = store.publish(&ws2.project, &ws2.branch).unwrap();
        assert_eq!(published["published"], true);
        assert_eq!(published["fastForward"], false);
        let merge_commit = store
            .get_commit(published["commit"].as_str().unwrap())
            .unwrap();
        assert_eq!(merge_commit.parents.len(), 2, "merge commit must record both parents");
        let already = store.publish(&ws2.project, &ws2.branch).unwrap();
        assert_eq!(already["published"], false);
        assert_eq!(already["reason"], "branch is already contained in main");

        // conflicting publish
        let mut ws3 = open_ws(&store, &source, "s3", &root.join("ws3"));
        let source_head = store.get_ref(&ws3.project, "main").unwrap().unwrap();
        std::fs::write(ws3.dir.join("c.txt"), "conflict c\n").unwrap();
        let _ = source_head;
        store.commit_workspace(&mut ws3, "conflict c").unwrap();
        let main_head = store.get_ref(&ws3.project, "main").unwrap().unwrap();
        let tree = store.get_tree(&store.get_commit(&main_head).unwrap().tree).unwrap();
        let main_dir2 = root.join("main-ws2");
        store.materialize(&main_dir2, &tree, Some(&source)).unwrap();
        std::fs::write(main_dir2.join("c.txt"), "main c\n").unwrap();
        let (new_tree, blobs) = scan_dir(&main_dir2).unwrap();
        let tid = tree_id(&new_tree);
        store.write_objects(&blobs, &new_tree, &tid).unwrap();
        let c = store.make_commit(Some(main_head.clone()), &new_tree, "main c").unwrap();
        store.set_ref(&ws3.project, "main", &c.id).unwrap();
        let err = store.publish(&ws3.project, &ws3.branch).unwrap_err();
        assert!(err.contains("Conflict"), "{err}");
    }

    #[test]
    fn modes_symlinks_and_empty_blob_validation() {
        let (root, source, store_path) = project_fixture("modes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = source.join("run.sh");
            std::fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::os::unix::fs::symlink("a.txt", source.join("link")).unwrap();
        }
        let store = Arc::new(TarsStore::open(&store_path).unwrap());
        let workdir = root.join("ws");
        let _ws = open_ws(&store, &source, "s1", &workdir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(workdir.join("run.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o755);
            assert!(std::fs::symlink_metadata(workdir.join("link"))
                .unwrap()
                .file_type()
                .is_symlink());
            assert_eq!(
                std::fs::read_link(workdir.join("link")).unwrap(),
                PathBuf::from("a.txt")
            );
        }
        assert!(unpack_blob(&[]).is_err());
    }

    #[test]
    fn gc_keeps_reachable_objects_and_removes_orphans() {
        let (root, source, store_path) = project_fixture("gc");
        let store = Arc::new(TarsStore::open(&store_path).unwrap());
        let project = store.ensure_project(&source).unwrap();
        let ws = open_ws(&store, &source, "s1", &root.join("ws"));
        let orphan_tree = ws.store.get_tree(&store.get_commit(&ws.base).unwrap().tree).unwrap();
        let orphan = store
            .make_commit(Some(ws.base.clone()), &orphan_tree, "orphan")
            .unwrap();
        assert!(store.get_commit(&orphan.id).is_ok());
        let removed = store.gc_objects().unwrap();
        assert_eq!(removed["commits"].as_u64().unwrap(), 1);
        assert!(store.get_commit(&orphan.id).is_err());
        assert!(store.stats(&project.id).unwrap()["commits"].as_u64().unwrap() >= 1);
    }

}
