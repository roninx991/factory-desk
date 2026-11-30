//! Reads factory state (board.json, backlog.md, job files) and watches `factory/`
//! for changes. Change events are debounced and pushed to the UI. Nothing polls.

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Everything the board needs in one value. `factory` is the project's folder in app data.
pub fn snapshot(repo: &str, factory: Option<&Path>) -> Value {
    let Some(factory) = factory.filter(|f| f.is_dir()) else {
        return json!({ "configured": false });
    };
    let board = fs::read_to_string(factory.join("board.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let jobs = board
        .as_ref()
        .and_then(|b| b.get("jobs").cloned())
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]));
    let backlog = fs::read_to_string(factory.join("backlog.md"))
        .map(|t| parse_backlog(&t))
        .unwrap_or_default();
    json!({
        "configured": true,
        "repo": repo,
        "jobs": jobs,
        "backlog": backlog,
        // false while board.json is missing or half-written; the UI keeps its last good copy.
        "boardOk": board.is_some(),
    })
}

/// `- [ ] text` / `- [x] text → 001-job` lines from backlog.md.
fn parse_backlog(text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(|line| {
            let l = line.trim_start();
            let (done, rest) = if let Some(r) = l.strip_prefix("- [ ] ") {
                (false, r)
            } else if let Some(r) = l.strip_prefix("- [x] ").or_else(|| l.strip_prefix("- [X] ")) {
                (true, r)
            } else {
                return None;
            };
            let (text, job) = rest.rsplit_once(" → ").unwrap_or((rest, ""));
            Some(json!({ "text": text.trim(), "done": done, "job": job.trim() }))
        })
        .collect()
}

fn valid_job_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn job_dir(factory: &Path, job: &str) -> Result<PathBuf, String> {
    if !valid_job_id(job) {
        return Err("Invalid job".into());
    }
    Ok(factory.join("jobs").join(job))
}

/// Markdown files of one job, relative to its folder, e.g. `spec.md`, `round-1/review-ux.md`.
pub fn list_job_files(factory: &Path, job: &str) -> Result<Vec<String>, String> {
    let dir = job_dir(factory, job)?;
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else { return Ok(out) };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let path = e.path();
        if path.is_file() && name.ends_with(".md") {
            out.push(name);
        } else if path.is_dir() {
            if let Ok(sub) = fs::read_dir(&path) {
                for s in sub.flatten() {
                    let sn = s.file_name().to_string_lossy().to_string();
                    if s.path().is_file() && sn.ends_with(".md") {
                        out.push(format!("{name}/{sn}"));
                    }
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Reads one job markdown file. The path must stay inside the job folder.
pub fn read_job_file(factory: &Path, job: &str, rel: &str) -> Result<String, String> {
    let dir = job_dir(factory, job)?;
    let parts: Vec<&str> = rel.split('/').collect();
    let safe = rel.ends_with(".md")
        && parts.len() <= 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && *p != "." && *p != ".." && !p.contains(['\\', ':']));
    if !safe {
        return Err("Invalid file path".into());
    }
    let path = parts.iter().fold(dir.clone(), |acc, p| acc.join(p));
    let (Ok(real), Ok(base)) = (path.canonicalize(), dir.canonicalize()) else {
        return Err("not-found".into());
    };
    if !real.starts_with(&base) {
        return Err("Invalid file path".into());
    }
    let meta = fs::metadata(&real).map_err(|_| "not-found".to_string())?;
    if meta.len() > MAX_FILE_BYTES {
        return Err("File is too large to show".into());
    }
    fs::read_to_string(&real).map_err(|e| e.to_string())
}

/// (Re)starts one watcher over every project's factory folder (never the worktrees,
/// which churn during builds). Changes are debounced and pushed per project.
/// Dropping the old watcher ends its thread.
pub fn restart_watch(app: &AppHandle) {
    let state = app.state::<crate::AppState>();
    let dirs: Vec<(String, PathBuf)> = state
        .projects
        .lock()
        .unwrap()
        .iter()
        .map(|(id, p)| (id.clone(), p.factory.clone()))
        .filter(|(_, d)| d.is_dir())
        .collect();
    let mut slot = state.watcher.lock().unwrap();
    *slot = None;
    if dirs.is_empty() {
        return;
    }
    let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
    let watcher: Result<RecommendedWatcher, _> = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(ev) = res {
            let _ = tx.send(ev.paths);
        }
    });
    let Ok(mut watcher) = watcher else { return };
    for (_, dir) in &dirs {
        let _ = watcher.watch(dir, RecursiveMode::Recursive);
    }
    *slot = Some(watcher);

    let app = app.clone();
    thread::spawn(move || {
        // Debounce: collect events until 120 ms of quiet, then push one snapshot per project.
        while let Ok(first) = rx.recv() {
            let mut paths = first;
            while let Ok(more) = rx.recv_timeout(Duration::from_millis(120)) {
                paths.extend(more);
            }
            let mut changed: HashMap<&str, Vec<String>> = HashMap::new();
            for p in &paths {
                for (id, dir) in &dirs {
                    if let Ok(rel) = p.strip_prefix(dir) {
                        let rel = rel.to_string_lossy().replace('\\', "/");
                        if !rel.ends_with("desktop.ini") {
                            changed.entry(id.as_str()).or_default().push(rel);
                        }
                    }
                }
            }
            for (id, mut rel) in changed {
                rel.sort();
                rel.dedup();
                let _ = app.emit("factory-changed", json!({
                    "project": id,
                    "snapshot": crate::project_snapshot(&app, id),
                    "paths": rel,
                }));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backlog_lines() {
        let b = parse_backlog("# B\n- [x] Core → 001-core\n- [ ] Home page\ntext\n  - [ ] Nested\n");
        assert_eq!(b.len(), 3);
        assert_eq!(b[0]["done"], true);
        assert_eq!(b[0]["job"], "001-core");
        assert_eq!(b[1]["text"], "Home page");
        assert_eq!(b[1]["job"], "");
    }

    #[test]
    fn rejects_traversal() {
        let f = Path::new("C:/factory");
        assert!(read_job_file(f, "001-x", "../board.json").is_err());
        assert!(read_job_file(f, "001-x", "a/b/c.md").is_err());
        assert!(read_job_file(f, "../x", "spec.md").is_err());
        assert!(read_job_file(f, "001-x", "C:/secret.md").is_err());
        assert!(read_job_file(f, "001-x", "spec.txt").is_err());
    }
}
