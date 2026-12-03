//! App settings, stored as JSON in %APPDATA%\dev.factorydesk.app\settings.json.
//! The project list lives here. Each project's board lives in local app data (see kit.rs).

use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};
use tauri::{AppHandle, Manager};

/// Permission modes the app offers. `bypassPermissions` is deliberately not one of them.
pub const PERMISSION_MODES: &[&str] = &["manual", "acceptEdits", "auto"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProjectEntry {
    /// Stable id derived from the folder path; also the name of its app-data folder.
    pub id: String,
    pub name: String,
    /// The folder the agents work in.
    pub path: String,
    /// Read-only reference folders the agents may consult.
    pub context: Vec<String>,
    /// Model overrides for this project: agent name (or "orchestrator") → model alias.
    /// Missing entries use the agent's built-in model (or the app-wide orchestrator model).
    pub models: std::collections::BTreeMap<String, String>,
    /// Claude session to resume for this project; empty = fresh session.
    pub last_session: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub projects: Vec<ProjectEntry>,
    pub active_project: String,
    /// Path to claude.exe; empty = auto-detect.
    pub claude_path: String,
    /// Claude Code permission mode; prompts it raises are shown in the chat.
    pub permission_mode: String,
    /// Model alias for the orchestrator sessions; empty = Claude Code default.
    pub model: String,
    // Single-project settings from version 0.1, migrated on load.
    #[serde(skip_serializing)]
    pub repo: String,
    #[serde(skip_serializing)]
    pub last_session: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            projects: vec![],
            active_project: String::new(),
            claude_path: String::new(),
            permission_mode: "manual".into(),
            model: String::new(),
            repo: String::new(),
            last_session: String::new(),
        }
    }
}

impl Settings {
    pub fn mode(&self) -> &str {
        if PERMISSION_MODES.contains(&self.permission_mode.as_str()) {
            &self.permission_mode
        } else {
            "manual"
        }
    }
    pub fn project(&self, id: &str) -> Option<&ProjectEntry> {
        self.projects.iter().find(|p| p.id == id)
    }
    pub fn project_mut(&mut self, id: &str) -> Option<&mut ProjectEntry> {
        self.projects.iter_mut().find(|p| p.id == id)
    }
}

pub fn folder_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.to_string())
}

fn file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("settings.json"))
}

pub fn load(app: &AppHandle) -> Settings {
    let mut s: Settings = file(app)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if s.projects.is_empty() && !s.repo.is_empty() {
        let id = crate::kit::project_id(&s.repo);
        s.projects.push(ProjectEntry {
            id: id.clone(),
            name: folder_name(&s.repo),
            path: s.repo.clone(),
            context: vec![],
            models: Default::default(),
            last_session: s.last_session.clone(),
        });
        s.active_project = id;
        let _ = save(app, &s);
    }
    s
}

pub fn save(app: &AppHandle, s: &Settings) -> Result<(), String> {
    let p = file(app).ok_or("No config directory available")?;
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    fs::write(&p, text).map_err(|e| format!("Could not save settings: {e}"))
}

/// Finds claude.exe on PATH, then in the default native-installer location.
pub fn detect_claude() -> String {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in ["claude.exe", "claude"] {
                let c = dir.join(name);
                if c.is_file() {
                    return c.display().to_string();
                }
            }
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let c = PathBuf::from(home).join(".local").join("bin").join("claude.exe");
        if c.is_file() {
            return c.display().to_string();
        }
    }
    String::new()
}
