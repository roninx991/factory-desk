//! The factory kit, compiled into the app. **Nothing is written into the user's project.**
//!
//! - The agents and the orchestrator's instructions are handed to Claude Code on its
//!   command line (`--agents`, `--append-system-prompt-file`, `--settings`).
//! - All factory state lives in the app's local data folder, one folder per project:
//!
//! ```text
//! %LOCALAPPDATA%\dev.factorydesk.app\projects\<name>-<hash>\
//!   project.json       which folder this is
//!   factory\           FACTORY: board.json, backlog.md, project.md, jobs\
//!   worktrees\         WORKTREES: the builder's git worktrees
//!   agents.json        generated agent definitions
//!   orchestrator.md    generated orchestrator instructions
//!   allow-rules.json   the user's "Always allow" rules for this project
//!   settings.json      generated: allow rules + read-only rules for context folders
//! ```
//!
//! **Context folders** are extra folders the agents may read but never change. They
//! are enforced three ways:
//! 1. Every agent's instructions list them as read-only.
//! 2. settings.json allows `Read` (and so Grep/Glob) and denies `Edit`/`Write` there.
//!    Deny rules win over every permission mode.
//! 3. They are never added as working directories, so a Bash command touching them
//!    still needs the user's approval in the manual and acceptEdits modes. claude.rs
//!    also marks such requests on their cards.

use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use tauri::{AppHandle, Manager};

/// The factory definitions bundled with the app (kit/factory/).
const SKILL: &str = include_str!("../../kit/factory/SKILL.md");
const AGENTS: &[&str] = &[
    include_str!("../../kit/factory/agents/spec-writer.md"),
    include_str!("../../kit/factory/agents/builder.md"),
    include_str!("../../kit/factory/agents/security-reviewer.md"),
    include_str!("../../kit/factory/agents/ux-reviewer.md"),
    include_str!("../../kit/factory/agents/ui-reviewer.md"),
    include_str!("../../kit/factory/agents/code-reviewer.md"),
    include_str!("../../kit/factory/agents/approver.md"),
];
/// Model aliases a project may pick for the orchestrator or an agent.
/// (Fable needs usage credits on some plans; Claude Code reports that per agent.)
pub const MODEL_CHOICES: &[&str] = &["fable", "opus", "sonnet", "haiku"];

/// Per-project model overrides: agent name (or "orchestrator") → alias.
pub type Models = BTreeMap<String, String>;

/// Display order and labels for the model settings, grouped by stage.
const AGENT_LABELS: &[(&str, &str, &str)] = &[
    ("spec-writer", "Spec writer", "Spec"),
    ("builder", "Builder", "Build"),
    ("security-reviewer", "Security review", "Review"),
    ("ux-reviewer", "UX review", "Review"),
    ("ui-reviewer", "UI design review", "Review"),
    ("code-reviewer", "Code review", "Review"),
    ("approver", "Approver", "Approve"),
];

const PROJECT_TEMPLATE: &str = include_str!("../../kit/project.md");
const BACKLOG_TEMPLATE: &str = include_str!("../../kit/backlog.md");

#[derive(Clone, Debug)]
pub struct Project {
    pub repo: String,
    /// Read-only folders the agents may consult.
    pub context: Vec<String>,
    /// Model overrides for this project.
    pub models: Models,
    pub root: PathBuf,
    pub factory: PathBuf,
    pub worktrees: PathBuf,
    pub agents_file: PathBuf,
    pub prompt_file: PathBuf,
    pub rules_file: PathBuf,
    pub settings_file: PathBuf,
}

/// FNV-1a; stable across builds (unlike std's hasher).
fn fingerprint(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let s = s.trim_matches('-').to_string();
    let s: String = s.chars().take(32).collect();
    if s.is_empty() { "project".into() } else { s }
}

/// Forward slashes work everywhere on Windows and need no escaping in Bash.
pub fn fwd(p: &Path) -> String {
    p.display().to_string().replace('\\', "/")
}

/// Lower-cased, backslashed, no trailing separator: for comparing paths.
pub fn norm(path: &str) -> String {
    path.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Stable id for a project folder: `<folder-name>-<hash>`, the same however the path is spelled.
pub fn project_id(repo: &str) -> String {
    let trimmed = repo.trim_end_matches(['\\', '/']);
    let name = Path::new(trimmed).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    format!("{}-{}", slug(&name), &fingerprint(&norm(repo))[..8])
}

fn project_for(base: &Path, repo: &str, context: &[String]) -> Project {
    let root = base.join(project_id(repo));
    Project {
        repo: repo.to_string(),
        context: context.to_vec(),
        models: Models::new(),
        factory: root.join("factory"),
        worktrees: root.join("worktrees"),
        agents_file: root.join("agents.json"),
        prompt_file: root.join("orchestrator.md"),
        rules_file: root.join("allow-rules.json"),
        settings_file: root.join("settings.json"),
        root,
    }
}

/// True if `child` is `parent` or inside it.
pub fn is_within(child: &str, parent: &str) -> bool {
    let (c, p) = (norm(child), norm(parent));
    c == p || c.starts_with(&(p + "\\"))
}

/// Checks and normalises a project's context folders. They must exist and must not
/// overlap the project folder: a context folder holding the project would block the
/// agents' own writes, and one inside the project is already readable.
pub fn validate_context(repo: &str, context: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for raw in context {
        let c = raw.trim().trim_end_matches(['\\', '/']).to_string();
        if c.is_empty() {
            continue;
        }
        if !Path::new(&c).is_dir() {
            return Err(format!("Context folder not found: {c}"));
        }
        if is_within(repo, &c) {
            return Err(format!("{c} contains the project folder, so the agents couldn't write to the project. Choose a folder outside it."));
        }
        if is_within(&c, repo) {
            return Err(format!("{c} is inside the project folder, which the agents can already read."));
        }
        if !out.iter().any(|o| norm(o) == norm(&c)) {
            out.push(c);
        }
    }
    Ok(out)
}

/// Claude Code permission-rule path for an absolute Windows folder: `//c/Users/x/dir/**`.
/// (`//C:/...` does not match; verified against Claude Code.)
pub fn rule_path(dir: &str) -> String {
    let f = dir.replace('\\', "/").trim_end_matches('/').to_string();
    let b = f.as_bytes();
    if b.len() >= 2 && b[1] == b':' {
        format!("//{}{}/**", f[..1].to_lowercase(), &f[2..])
    } else {
        format!("{f}/**")
    }
}

/// `---\nkey: value\n---\nbody` → (pairs, body)
fn split_frontmatter(md: &str) -> (Vec<(String, String)>, String) {
    let md = md.replace("\r\n", "\n");
    if let Some(rest) = md.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---\n") {
            let pairs = rest[..end]
                .lines()
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .collect();
            return (pairs, rest[end + 5..].to_string());
        }
    }
    (vec![], md)
}

fn context_section(context: &[String]) -> String {
    if context.is_empty() {
        return String::new();
    }
    let list: String = context.iter().map(|c| format!("- `{}`\n", fwd(Path::new(c)))).collect();
    format!(
        "\n\n## Context folders (read-only)\n\n\
         The user gave this project reference folders:\n\n{list}\n\
         Read them whenever they help, for example for conventions, shared code, docs or APIs \
         this project depends on. **Never create, edit, move or delete anything in them, and \
         never run a command that changes them.** Copy what you need into the project \
         instead. Writes there are blocked, and the user will see any attempt."
    )
}

/// The seven agents in Claude Code's `--agents` JSON format, each told about the context folders.
pub fn agents_json(context: &[String], models: &Models) -> Value {
    let extra = context_section(context);
    let mut map = Map::new();
    for md in AGENTS {
        let (fm, body) = split_frontmatter(md);
        let get = |k: &str| fm.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let mut agent = json!({ "description": get("description"), "prompt": format!("{}{extra}", body.trim()) });
        let tools: Vec<String> = get("tools").split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        if !tools.is_empty() {
            agent["tools"] = json!(tools);
        }
        let model = models.get(&get("name")).cloned().unwrap_or_else(|| get("model"));
        if !model.is_empty() {
            agent["model"] = json!(model);
        }
        map.insert(get("name"), agent);
    }
    Value::Object(map)
}

/// The agents a project can set models for, in stage order, with their built-in models.
pub fn agent_catalog() -> Value {
    let defaults: BTreeMap<String, String> = AGENTS
        .iter()
        .map(|md| {
            let (fm, _) = split_frontmatter(md);
            let get = |k: &str| fm.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()).unwrap_or_default();
            (get("name"), get("model"))
        })
        .collect();
    json!({
        "choices": MODEL_CHOICES,
        "agents": AGENT_LABELS.iter().map(|(name, label, stage)| json!({
            "name": name, "label": label, "stage": stage, "default": defaults.get(*name).cloned().unwrap_or_default(),
        })).collect::<Vec<_>>(),
    })
}

/// Keeps only known agents (plus "orchestrator") with a known alias; empty means "default".
pub fn validate_models(models: &Models) -> Result<Models, String> {
    let mut out = Models::new();
    for (k, v) in models {
        let v = v.trim().to_lowercase();
        if v.is_empty() {
            continue;
        }
        if k != "orchestrator" && !AGENT_LABELS.iter().any(|(n, _, _)| n == k) {
            return Err(format!("Unknown agent: {k}"));
        }
        if !MODEL_CHOICES.contains(&v.as_str()) {
            return Err(format!("Unknown model for {k}: {v}"));
        }
        out.insert(k.clone(), v);
    }
    Ok(out)
}

/// The orchestrator's instructions with this project's absolute paths filled in.
pub fn orchestrator_prompt(p: &Project) -> String {
    let (_, body) = split_frontmatter(SKILL);
    let body = body.replace(
        "Arguments: `$ARGUMENTS`",
        "Arguments: the text after `/factory` in the user's message.",
    );
    let context = if p.context.is_empty() {
        String::new()
    } else {
        format!(
            "{}\n\nEvery agent already knows these folders are read-only. Mention them in a \
             spec when they matter for the feature.",
            context_section(&p.context)
        )
    };
    format!(
        "# Factory Desk\n\n\
         You are running inside Factory Desk, a desktop app that shows the factory board and \
         chats with the user. The project is the current working directory (`{repo}`). All \
         work happens there.\n\n\
         - **FACTORY** = `{factory}`\n\
         - **WORKTREES** = `{worktrees}`\n\n\
         Both folders are outside the project on purpose. Never create `factory/` or \
         `.worktrees/` inside the project, and never commit factory state to it.{context}\n\n\
         The user drives the factory with chat messages that start with `/factory`, for \
         example `/factory next` or `/factory approve 003-rate-limiting`. Treat the text after \
         `/factory` as the command's arguments and follow the factory instructions below \
         exactly. Answer other messages normally.\n\n\
         The agents named below (spec-writer, builder, security-reviewer, ux-reviewer, \
         ui-reviewer, code-reviewer, approver) are already defined. Spawn them with the Agent \
         tool by those names.\n\n---\n\n{body}",
        repo = fwd(Path::new(&p.repo)),
        factory = fwd(&p.factory),
        worktrees = fwd(&p.worktrees),
    )
}

fn write(path: &Path, body: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    }
    fs::write(path, body).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Copies the factory state (.md/.json) of an older in-repo `factory/` folder.
fn import_dir(from: &Path, to: &Path) -> Result<usize, String> {
    let mut n = 0;
    let Ok(entries) = fs::read_dir(from) else { return Ok(0) };
    for e in entries.flatten() {
        let (src, name) = (e.path(), e.file_name().to_string_lossy().to_string());
        if src.is_dir() {
            if name != "worktrees" {
                n += import_dir(&src, &to.join(&name))?;
            }
        } else if name.ends_with(".md") || name.ends_with(".json") {
            fs::create_dir_all(to).map_err(|e| e.to_string())?;
            fs::copy(&src, to.join(&name)).map_err(|e| format!("Could not import {}: {e}", src.display()))?;
            n += 1;
        }
    }
    Ok(n)
}

fn user_rules(p: &Project) -> Vec<String> {
    if let Some(v) = fs::read_to_string(&p.rules_file).ok().and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok()) {
        return v;
    }
    // Before 0.2 the user's rules lived directly in settings.json.
    fs::read_to_string(&p.settings_file)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| serde_json::from_value(v["permissions"]["allow"].clone()).ok())
        .unwrap_or_default()
}

/// Regenerates settings.json from the user's rules plus the context folders' rules.
fn write_settings(p: &Project) -> Result<(), String> {
    let rules = user_rules(p);
    write(&p.rules_file, &serde_json::to_string_pretty(&rules).map_err(|e| e.to_string())?)?;
    let mut allow: Vec<String> = rules;
    let mut deny: Vec<String> = vec![];
    for c in &p.context {
        let r = rule_path(c);
        allow.push(format!("Read({r})"));
        deny.push(format!("Edit({r})"));
        deny.push(format!("Write({r})"));
        deny.push(format!("NotebookEdit({r})"));
    }
    let settings = json!({ "permissions": { "allow": allow, "deny": deny } });
    write(&p.settings_file, &serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?)
}

/// Prepares the app-data folders for `repo` and (re)generates the kit files.
pub fn ensure(app: &AppHandle, repo: &str, context: &[String], models: &Models) -> Result<(Project, Value), String> {
    let base = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("No local data folder: {e}"))?
        .join("projects");
    ensure_in(&base, repo, context, models)
}

pub fn ensure_in(base: &Path, repo: &str, context: &[String], models: &Models) -> Result<(Project, Value), String> {
    if repo.is_empty() || !Path::new(repo).is_dir() {
        return Err(format!("{repo} is not a folder."));
    }
    // Context folders that vanished are dropped silently; the user can add them again.
    let context: Vec<String> = context.iter().filter(|c| Path::new(c).is_dir()).cloned().collect();
    let mut p = project_for(base, repo, &context);
    p.models = models.clone();
    let fresh = !p.factory.join("board.json").exists();
    let mut imported = 0;
    if fresh {
        let legacy = Path::new(repo).join("factory");
        if legacy.join("board.json").is_file() {
            imported = import_dir(&legacy, &p.factory)?;
        }
    }
    for (rel, body) in [
        ("project.md", PROJECT_TEMPLATE),
        ("backlog.md", BACKLOG_TEMPLATE),
        ("board.json", "{\n  \"jobs\": []\n}\n"),
    ] {
        if !p.factory.join(rel).exists() {
            write(&p.factory.join(rel), body)?;
        }
    }
    fs::create_dir_all(p.factory.join("jobs")).map_err(|e| e.to_string())?;
    fs::create_dir_all(&p.worktrees).map_err(|e| e.to_string())?;
    write(&p.root.join("project.json"), &json!({ "path": repo, "context": context }).to_string())?;
    // App-owned files: regenerated on every start so they always match this app version.
    write(&p.agents_file, &serde_json::to_string_pretty(&agents_json(&context, &p.models)).map_err(|e| e.to_string())?)?;
    write(&p.prompt_file, &orchestrator_prompt(&p))?;
    write_settings(&p)?;
    let report = json!({
        "created": fresh && imported == 0,
        "imported": imported,
        "factory": fwd(&p.factory),
    });
    Ok((p, report))
}

/// Remembers "Always allow" rules for this project in app data (never in the project).
pub fn remember_rules(p: &Project, suggestions: &Value) -> Result<(), String> {
    let mut rules = user_rules(p);
    for s in suggestions.as_array().into_iter().flatten() {
        if s["type"] != "addRules" || s["behavior"] != "allow" {
            continue;
        }
        for r in s["rules"].as_array().into_iter().flatten() {
            let tool = r["toolName"].as_str().unwrap_or("");
            if tool.is_empty() {
                continue;
            }
            let rule = match r["ruleContent"].as_str() {
                Some(c) if !c.is_empty() => format!("{tool}({c})"),
                _ => tool.to_string(),
            };
            if !rules.contains(&rule) {
                rules.push(rule);
            }
        }
    }
    write(&p.rules_file, &serde_json::to_string_pretty(&rules).map_err(|e| e.to_string())?)?;
    write_settings(p)
}

/// Does this tool request touch a context folder? Returns that folder.
pub fn touches_context<'a>(p: &'a Project, input: &Value) -> Option<&'a str> {
    let mut texts: Vec<String> = vec![];
    for k in ["file_path", "notebook_path", "path", "command"] {
        if let Some(s) = input[k].as_str() {
            texts.push(s.replace('/', "\\").to_lowercase());
        }
    }
    p.context.iter().map(String::as_str).find(|c| {
        let n = norm(c);
        texts.iter().any(|t| t.contains(&n))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("factory-desk-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn s(p: &Path) -> String {
        p.to_str().unwrap().to_string()
    }

    #[test]
    fn leaves_the_project_untouched_and_sets_up_app_data() {
        let (proj, data) = (temp("proj"), temp("data"));
        let (p, report) = ensure_in(&data, &s(&proj), &[], &Models::new()).unwrap();
        assert_eq!(fs::read_dir(&proj).unwrap().count(), 0, "nothing may be written into the project");
        assert_eq!(report["created"], true);
        for f in ["board.json", "backlog.md", "project.md"] {
            assert!(p.factory.join(f).is_file(), "{f}");
        }
        assert!(p.worktrees.is_dir() && p.agents_file.is_file() && p.prompt_file.is_file());
        let prompt = fs::read_to_string(&p.prompt_file).unwrap();
        assert!(prompt.contains(&fwd(&p.factory)) && prompt.contains("## The loop"));
        assert!(!prompt.contains("$ARGUMENTS") && !prompt.contains("Context folders"));
        let (_, again) = ensure_in(&data, &s(&proj), &[], &Models::new()).unwrap();
        assert_eq!(again["created"], false);
        fs::remove_dir_all(proj).unwrap();
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn agents_json_has_all_seven_with_models_and_tools() {
        let a = agents_json(&[], &Models::new());
        assert_eq!(a.as_object().unwrap().len(), 7);
        assert_eq!(a["builder"]["model"], "opus");
        assert_eq!(a["ux-reviewer"]["model"], "sonnet");
        assert!(a["builder"]["tools"].as_array().unwrap().iter().any(|t| t == "Edit"));
        assert!(a["approver"]["prompt"].as_str().unwrap().starts_with("You are the factory's approver"));
    }

    #[test]
    fn context_folders_are_read_only_everywhere() {
        let (proj, ctx, data) = (temp("cproj"), temp("cctx"), temp("cdata"));
        let (p, _) = ensure_in(&data, &s(&proj), &[s(&ctx)], &Models::new()).unwrap();
        // every agent and the orchestrator are told
        let agents = agents_json(&p.context, &p.models);
        for (name, a) in agents.as_object().unwrap() {
            assert!(a["prompt"].as_str().unwrap().contains(&fwd(&ctx)), "{name}");
        }
        assert!(fs::read_to_string(&p.prompt_file).unwrap().contains("Context folders (read-only)"));
        // and the permission rules allow reads, deny writes
        let v: Value = serde_json::from_str(&fs::read_to_string(&p.settings_file).unwrap()).unwrap();
        let r = rule_path(&s(&ctx));
        assert!(v["permissions"]["allow"].as_array().unwrap().contains(&json!(format!("Read({r})"))));
        for t in ["Edit", "Write", "NotebookEdit"] {
            assert!(v["permissions"]["deny"].as_array().unwrap().contains(&json!(format!("{t}({r})"))), "{t}");
        }
        fs::remove_dir_all(proj).unwrap();
        fs::remove_dir_all(ctx).unwrap();
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn project_models_override_the_built_in_ones() {
        let mut m = Models::new();
        m.insert("builder".into(), "sonnet".into());
        m.insert("ux-reviewer".into(), "haiku".into());
        let a = agents_json(&[], &m);
        assert_eq!(a["builder"]["model"], "sonnet");
        assert_eq!(a["ux-reviewer"]["model"], "haiku");
        assert_eq!(a["approver"]["model"], "opus", "untouched agents keep their default");
        let (proj, data) = (temp("mproj"), temp("mdata"));
        let (p, _) = ensure_in(&data, &s(&proj), &[], &m).unwrap();
        let written: Value = serde_json::from_str(&fs::read_to_string(&p.agents_file).unwrap()).unwrap();
        assert_eq!(written["builder"]["model"], "sonnet");
        fs::remove_dir_all(proj).unwrap();
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn model_validation_and_catalog() {
        let mut m = Models::new();
        m.insert("orchestrator".into(), " Opus ".into());
        m.insert("builder".into(), "".into());
        let ok = validate_models(&m).unwrap();
        assert_eq!(ok.get("orchestrator").map(String::as_str), Some("opus"));
        assert!(!ok.contains_key("builder"), "empty means default");
        m.insert("nobody".into(), "opus".into());
        assert!(validate_models(&m).unwrap_err().contains("Unknown agent"));
        m.remove("nobody");
        m.insert("builder".into(), "gpt".into());
        assert!(validate_models(&m).unwrap_err().contains("Unknown model"));
        let cat = agent_catalog();
        assert_eq!(cat["agents"].as_array().unwrap().len(), 7);
        assert_eq!(cat["agents"][1]["name"], "builder");
        assert_eq!(cat["agents"][1]["default"], "opus");
        assert_eq!(cat["agents"][3]["default"], "sonnet");
    }

    #[test]
    fn rule_paths_use_the_lowercase_drive_form() {
        assert_eq!(rule_path("C:\\Users\\me\\docs\\"), "//c/Users/me/docs/**");
        assert_eq!(rule_path("D:/Shared"), "//d/Shared/**");
    }

    #[test]
    fn context_validation() {
        let (proj, ctx) = (temp("vproj"), temp("vctx"));
        let inner = proj.join("sub");
        fs::create_dir_all(&inner).unwrap();
        let ok = validate_context(&s(&proj), &[s(&ctx), format!("{}\\", s(&ctx)).to_uppercase(), String::new()]).unwrap();
        assert_eq!(ok, vec![s(&ctx)], "trimmed, deduped, blanks dropped");
        assert!(validate_context(&s(&proj), &[s(&inner)]).unwrap_err().contains("inside the project"));
        assert!(validate_context(&s(&inner), &[s(&proj)]).unwrap_err().contains("contains the project"));
        assert!(validate_context(&s(&proj), &[s(&proj.join("nope"))]).unwrap_err().contains("not found"));
        fs::remove_dir_all(proj).unwrap();
        fs::remove_dir_all(ctx).unwrap();
    }

    #[test]
    fn detects_requests_that_touch_context() {
        let p = project_for(Path::new("C:/data"), "C:/proj", &["D:\\Shared\\Docs".to_string()]);
        assert!(touches_context(&p, &json!({ "command": "echo x > d:/shared/docs/a.txt" })).is_some());
        assert!(touches_context(&p, &json!({ "file_path": "D:\\Shared\\Docs\\a.md" })).is_some());
        assert!(touches_context(&p, &json!({ "command": "git status" })).is_none());
    }

    #[test]
    fn imports_an_existing_in_repo_factory_once() {
        let (proj, data) = (temp("legacy"), temp("legacy-data"));
        write(&proj.join("factory/board.json"), r#"{"jobs":[{"id":"001-x"}]}"#).unwrap();
        write(&proj.join("factory/jobs/001-x/spec.md"), "# spec").unwrap();
        let (p, report) = ensure_in(&data, &s(&proj), &[], &Models::new()).unwrap();
        assert_eq!(report["imported"], 2);
        assert!(fs::read_to_string(p.factory.join("board.json")).unwrap().contains("001-x"));
        assert!(p.factory.join("jobs/001-x/spec.md").is_file());
        fs::remove_dir_all(proj).unwrap();
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn same_folder_maps_to_same_project_regardless_of_slashes_or_case() {
        let base = Path::new("C:/data");
        assert_eq!(project_for(base, "D:\\Code\\App", &[]).root, project_for(base, "d:/code/app/", &[]).root);
        assert_ne!(project_for(base, "D:\\Code\\App", &[]).root, project_for(base, "D:\\Code\\App2", &[]).root);
    }

    #[test]
    fn remembers_allow_rules_without_duplicates_and_keeps_them_across_regeneration() {
        let (proj, data) = (temp("rules"), temp("rules-data"));
        let (p, _) = ensure_in(&data, &s(&proj), &[], &Models::new()).unwrap();
        let sug = json!([{ "type": "addRules", "behavior": "allow", "destination": "localSettings",
                           "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }] }]);
        remember_rules(&p, &sug).unwrap();
        remember_rules(&p, &sug).unwrap();
        ensure_in(&data, &s(&proj), &[], &Models::new()).unwrap(); // regenerating must keep user rules
        let v: Value = serde_json::from_str(&fs::read_to_string(&p.settings_file).unwrap()).unwrap();
        assert_eq!(v["permissions"]["allow"], json!(["Bash(npm test *)"]));
        fs::remove_dir_all(proj).unwrap();
        fs::remove_dir_all(data).unwrap();
    }
}
