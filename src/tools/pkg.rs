//! Package manager: dependencies are Git repositories, installed into
//! `korr_modules/<name>` and imported with `import "name"`.
//!
//! ```text
//! korr init                                 create korr.json
//! korr add github:user/repo@v1.0.0          add + install a dependency
//! korr add https://git.example.com/x.git    any HTTPS Git URL (or file:///local/repo); --name sets the name
//! korr install                              install everything in korr.json
//! korr remove name                          remove a dependency
//! korr list                                 show installed packages
//! ```
//!
//! `korr.json`:
//!
//! ```json
//! { "name": "myapp", "version": "0.1.0", "main": "main.krr",
//!   "dependencies": { "slug": "github:user/korr-slug@v1.2.0" } }
//! ```
//!
//! `korr.lock` records the exact commit of every package so `korr install`
//! reproduces the same code on another machine. Packages may have their own
//! `korr.json`; their dependencies are installed too (one flat folder, a name
//! can only come from one source). Git is run directly (never through a shell)
//! and names, URLs and refs are validated first.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::runtime::value::{Map, Value};
use crate::stdlib::json;

pub const MODULES_DIR: &str = "korr_modules";
const MANIFEST: &str = "korr.json";
const LOCK: &str = "korr.lock";

/// `import "name"`: a bare package name (no path, no `.krr`).
pub fn is_package_import(path: &str) -> bool {
    valid_name(path)
}

fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

fn valid_ref(r: &str) -> bool {
    !r.is_empty()
        && !r.starts_with('-')
        && !r.contains("..")
        && r.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
}

/// The entry file of an installed package: `main` from its korr.json, else main.krr.
pub fn entry_of(pkg_dir: &Path) -> String {
    read_json(&pkg_dir.join(MANIFEST))
        .ok()
        .and_then(|m| get_str(&m, "main"))
        .filter(|m| m.ends_with(".krr") && !m.starts_with('/') && !m.contains(".."))
        .unwrap_or_else(|| "main.krr".to_string())
}

/// Finds `korr_modules/<name>` in `start` or one of its parents.
pub fn find_package(start: &Path, name: &str) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        let candidate = d.join(MODULES_DIR).join(name);
        if candidate.is_dir() {
            return Some(candidate);
        }
        dir = d.parent();
    }
    None
}

// ---------- JSON helpers ----------

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    json::decode(&text).map_err(|_| format!("{} is not valid JSON", path.display()))
}

fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    let text = json::encode_pretty(v).map_err(|_| "cannot encode JSON".to_string())?;
    std::fs::write(path, text + "\n").map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

fn get_str(v: &Value, key: &str) -> Option<String> {
    match v {
        Value::Map(m) => match m.borrow().get(key) {
            Some(Value::Str(s)) => Some(s.to_string()),
            _ => None,
        },
        _ => None,
    }
}

/// `(name, spec)` pairs of a manifest's "dependencies".
fn deps_of(manifest: &Value) -> Vec<(String, String)> {
    let Value::Map(m) = manifest else { return Vec::new() };
    let m = m.borrow();
    let Some(Value::Map(d)) = m.get("dependencies") else { return Vec::new() };
    d.borrow()
        .iter()
        .filter_map(|(k, v)| match v {
            Value::Str(s) => Some((k.to_string(), s.to_string())),
            _ => None,
        })
        .collect()
}

fn map_field(manifest: &Value, key: &str) -> Value {
    let Value::Map(m) = manifest else { return Value::map(Map::new()) };
    let existing = m.borrow().get(key).cloned();
    match existing {
        Some(v @ Value::Map(_)) => v,
        _ => {
            let fresh = Value::map(Map::new());
            m.borrow_mut().set(key, fresh.clone());
            fresh
        }
    }
}

// ---------- sources ----------

struct Source {
    url: String,
    reference: Option<String>,
}

/// `github:user/repo[@ref]` or `https://host/path[.git][@ref]`.
fn parse_spec(spec: &str) -> Result<Source, String> {
    let (base, reference) = match spec.rsplit_once('@') {
        // `@` inside the URL's authority (user@host) is not a ref
        Some((b, r)) if !r.contains('/') || b.starts_with("github:") => (b, Some(r.to_string())),
        _ => (spec, None),
    };
    if let Some(r) = &reference {
        if !valid_ref(r) {
            return Err(format!("invalid version/ref '{}'", r));
        }
    }
    let url = if let Some(path) = base.strip_prefix("github:") {
        let ok = path.split('/').count() == 2
            && path.split('/').all(|p| {
                !p.is_empty()
                    && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
                    && !p.starts_with('.')
            });
        if !ok {
            return Err(format!("invalid GitHub repository '{}' (expected github:user/repo)", path));
        }
        format!("https://github.com/{}.git", path)
    } else if (base.starts_with("https://") || base.starts_with("file://")) && !base.contains(char::is_whitespace) {
        base.to_string()
    } else {
        return Err(format!(
            "unsupported source '{}': use github:user/repo, an https:// Git URL or file:///path/to/repo",
            spec
        ));
    };
    Ok(Source { url, reference })
}

/// Default package name from a source: the repository name without a
/// `korr-` prefix or `.git` suffix.
fn default_name(spec: &str) -> Option<String> {
    let base = spec.split('@').next().unwrap_or(spec).trim_end_matches('/');
    let last = base.rsplit(['/', ':']).next()?.trim_end_matches(".git");
    let name = last.strip_prefix("korr-").unwrap_or(last).to_lowercase().replace('.', "-");
    valid_name(&name).then_some(name)
}

fn git(args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).env("GIT_TERMINAL_PROMPT", "0");
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let out = cmd.output().map_err(|e| format!("cannot run git ({}); install Git first", e))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Installs one package (at `commit` when locked) and returns the commit.
fn fetch(root: &Path, name: &str, src: &Source, commit: Option<&str>) -> Result<String, String> {
    let modules = root.join(MODULES_DIR);
    std::fs::create_dir_all(&modules).map_err(|e| format!("cannot create {}: {}", modules.display(), e))?;
    let dest = modules.join(name);
    let tmp = modules.join(format!(".{}-{}", name, std::process::id()));
    if tmp.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    let tmp_s = tmp.to_string_lossy().to_string();
    git(&["clone", "--quiet", "--", &src.url, &tmp_s], None)
        .map_err(|e| format!("cannot download {}: {}", src.url, e))?;
    let target = commit.map(str::to_string).or_else(|| src.reference.clone());
    if let Some(t) = &target {
        if let Err(e) = git(&["checkout", "--quiet", "--detach", t], Some(&tmp)) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("{} has no version '{}': {}", src.url, t, e));
        }
    }
    let sha = git(&["rev-parse", "HEAD"], Some(&tmp))?;
    let _ = std::fs::remove_dir_all(tmp.join(".git"));
    if dest.exists() {
        std::fs::remove_dir_all(&dest).map_err(|e| format!("cannot replace {}: {}", dest.display(), e))?;
    }
    std::fs::rename(&tmp, &dest).map_err(|e| format!("cannot install {}: {}", dest.display(), e))?;
    Ok(sha)
}

// ---------- commands ----------

fn project_root() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut dir = Some(cwd.as_path());
    while let Some(d) = dir {
        if d.join(MANIFEST).is_file() {
            return Ok(d.to_path_buf());
        }
        dir = d.parent();
    }
    Err("no korr.json here or in a parent folder — run 'korr init' first".into())
}

pub fn main(cmd: &str, args: &[String]) -> i32 {
    let r = match cmd {
        "init" => init(),
        "add" => add(args),
        "install" => install(),
        "remove" => remove(args),
        "list" => list(),
        _ => Err(format!("unknown command {}", cmd)),
    };
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {}", e);
            1
        }
    }
}

fn init() -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let path = cwd.join(MANIFEST);
    if path.exists() {
        return Err("korr.json already exists".into());
    }
    let folder =
        cwd.file_name().map(|n| n.to_string_lossy().to_lowercase().replace([' ', '.'], "-")).unwrap_or_default();
    let name = if valid_name(&folder) { folder } else { "app".to_string() };
    let mut m = Map::new();
    m.set("name", Value::str(&name));
    m.set("version", Value::str("0.1.0"));
    m.set("main", Value::str("main.krr"));
    m.set("dependencies", Value::map(Map::new()));
    write_json(&path, &Value::map(m))?;
    ignore_modules(&cwd);
    println!("Created korr.json");
    Ok(())
}

/// Adds korr_modules/ to .gitignore (packages are reinstalled from korr.lock).
fn ignore_modules(root: &Path) {
    let gi = root.join(".gitignore");
    let current = std::fs::read_to_string(&gi).unwrap_or_default();
    if !current.lines().any(|l| l.trim().trim_matches('/') == MODULES_DIR) {
        let sep = if current.is_empty() || current.ends_with('\n') { "" } else { "\n" };
        let _ = std::fs::write(&gi, format!("{}{}/{}/\n", current, sep, MODULES_DIR));
    }
}

fn add(args: &[String]) -> Result<(), String> {
    let mut spec = None;
    let mut name = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--name" {
            name = Some(args.get(i + 1).ok_or("--name needs a value")?.clone());
            i += 1;
        } else if spec.is_none() {
            spec = Some(args[i].clone());
        } else {
            return Err(format!("unexpected argument '{}'", args[i]));
        }
        i += 1;
    }
    let spec = spec.ok_or("usage: korr add github:user/repo[@version] [--name name]")?;
    parse_spec(&spec)?;
    let name = match name {
        Some(n) => n,
        None => default_name(&spec).ok_or("cannot derive a package name; pass --name <name>")?,
    };
    if !valid_name(&name) {
        return Err(format!("invalid package name '{}' (lowercase letters, digits, - and _)", name));
    }
    let root = project_root()?;
    let manifest = read_json(&root.join(MANIFEST))?;
    if let Value::Map(d) = map_field(&manifest, "dependencies") {
        d.borrow_mut().set(&name, Value::str(&spec));
    }
    write_json(&root.join(MANIFEST), &manifest)?;
    // a changed source must not reuse the old locked commit
    let lock = read_json(&root.join(LOCK)).unwrap_or_else(|_| Value::map(Map::new()));
    if let Value::Map(l) = &lock {
        l.borrow_mut().remove(&name);
    }
    write_json(&root.join(LOCK), &lock)?;
    install_in(&root)?;
    println!("Use it with: import \"{}\"", name);
    Ok(())
}

fn install() -> Result<(), String> {
    install_in(&project_root()?)
}

fn install_in(root: &Path) -> Result<(), String> {
    let manifest = read_json(&root.join(MANIFEST))?;
    let lock = read_json(&root.join(LOCK)).unwrap_or_else(|_| Value::map(Map::new()));
    let mut queue: Vec<(String, String, String)> =
        deps_of(&manifest).into_iter().map(|(n, s)| (n, s, "korr.json".to_string())).collect();
    let mut done: Vec<(String, String)> = Vec::new();
    let new_lock = Map::new();
    let new_lock = Value::map(new_lock);
    while let Some((name, spec, from)) = queue.pop() {
        if !valid_name(&name) {
            return Err(format!("invalid package name '{}' in {}", name, from));
        }
        if let Some((_, other)) = done.iter().find(|(n, _)| *n == name) {
            if *other != spec {
                return Err(format!(
                    "package '{}' is required as both '{}' and '{}' (from {})",
                    name, other, spec, from
                ));
            }
            continue;
        }
        let src = parse_spec(&spec).map_err(|e| format!("{} (dependency '{}' in {})", e, name, from))?;
        let locked = match &lock {
            Value::Map(l) => match l.borrow().get(&name) {
                Some(entry) if get_str(entry, "source").as_deref() == Some(spec.as_str()) => get_str(entry, "commit"),
                _ => None,
            },
            _ => None,
        };
        let commit = fetch(root, &name, &src, locked.as_deref())?;
        println!("  + {} {} ({})", name, spec, &commit[..commit.len().min(10)]);
        let mut entry = Map::new();
        entry.set("source", Value::str(&spec));
        entry.set("commit", Value::str(&commit));
        if let Value::Map(l) = &new_lock {
            l.borrow_mut().set(&name, Value::map(entry));
        }
        done.push((name.clone(), spec));
        let pkg_manifest = root.join(MODULES_DIR).join(&name).join(MANIFEST);
        if let Ok(m) = read_json(&pkg_manifest) {
            for (n, s) in deps_of(&m) {
                queue.push((n, s, format!("package '{}'", name)));
            }
        }
    }
    write_json(&root.join(LOCK), &new_lock)?;
    ignore_modules(root);
    if done.is_empty() {
        println!("No dependencies in korr.json (add one with: korr add github:user/repo)");
    } else {
        println!("Installed {} package(s) into {}/", done.len(), MODULES_DIR);
    }
    Ok(())
}

fn remove(args: &[String]) -> Result<(), String> {
    let name = args.first().ok_or("usage: korr remove <name>")?;
    if !valid_name(name) {
        return Err(format!("invalid package name '{}'", name));
    }
    let root = project_root()?;
    let manifest = read_json(&root.join(MANIFEST))?;
    let removed = match map_field(&manifest, "dependencies") {
        Value::Map(d) => d.borrow_mut().remove(name).is_some(),
        _ => false,
    };
    if !removed {
        return Err(format!("'{}' is not a dependency in korr.json", name));
    }
    write_json(&root.join(MANIFEST), &manifest)?;
    let dir = root.join(MODULES_DIR).join(name);
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("cannot remove {}: {}", dir.display(), e))?;
    }
    install_in(&root)?;
    println!("Removed {}", name);
    Ok(())
}

fn list() -> Result<(), String> {
    let root = project_root()?;
    let lock = read_json(&root.join(LOCK)).unwrap_or_else(|_| Value::map(Map::new()));
    let Value::Map(l) = &lock else { return Ok(()) };
    let l = l.borrow();
    if l.len() == 0 {
        println!("No packages installed.");
    }
    for (name, entry) in l.iter() {
        let present = root.join(MODULES_DIR).join(&**name).is_dir();
        println!(
            "{} {} {}{}",
            name,
            get_str(entry, "source").unwrap_or_default(),
            get_str(entry, "commit").map(|c| c[..c.len().min(10)].to_string()).unwrap_or_default(),
            if present { "" } else { "  (missing: run korr install)" }
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_and_names() {
        assert_eq!(parse_spec("github:ana/korr-slug@v1.0").unwrap().url, "https://github.com/ana/korr-slug.git");
        assert_eq!(parse_spec("github:ana/korr-slug@v1.0").unwrap().reference.as_deref(), Some("v1.0"));
        assert!(parse_spec("https://git.example.com/x.git").unwrap().reference.is_none());
        assert!(parse_spec("git@github.com:a/b.git").is_err());
        assert!(parse_spec("github:a/b@--upload-pack=x").is_err());
        assert!(parse_spec("file:///srv/git/lib.git").is_ok());
        assert!(parse_spec("ssh://host/x").is_err());
        assert!(parse_spec("github:../b").is_err());
        assert_eq!(default_name("github:ana/korr-slug@v1"), Some("slug".into()));
        assert_eq!(default_name("https://x.org/Tools/Date.Utils.git"), Some("date-utils".into()));
        assert!(valid_name("my-lib_2") && !valid_name("../x") && !valid_name("A") && !valid_name("x.krr"));
    }
}
