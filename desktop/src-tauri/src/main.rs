// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod board;
mod claude;
mod kit;
mod settings;

use serde_json::{json, Value};
use std::{collections::HashMap, fs, path::Path, sync::Arc, sync::Mutex};
use tauri::{AppHandle, Manager, RunEvent, State};
use tauri_plugin_dialog::DialogExt;

pub struct AppState {
    pub settings: Mutex<settings::Settings>,
    /// Prepared app-data folders, by project id. A project whose folder is missing has none.
    pub projects: Mutex<HashMap<String, kit::Project>>,
    pub watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// One Claude session per project, created on first use.
    pub sessions: Mutex<HashMap<String, Arc<claude::Claude>>>,
}

impl AppState {
    fn session(&self, id: &str) -> Arc<claude::Claude> {
        self.sessions.lock().unwrap().entry(id.to_string()).or_insert_with(|| claude::Claude::new(id)).clone()
    }
    fn prepared(&self, id: &str) -> Result<kit::Project, String> {
        self.projects.lock().unwrap().get(id).cloned().ok_or_else(|| "This project's folder can't be found.".into())
    }
    fn stop_all(&self) {
        for s in self.sessions.lock().unwrap().values() {
            s.stop();
        }
    }
}

pub fn project_snapshot(app: &AppHandle, id: &str) -> Value {
    let state = app.state::<AppState>();
    let project = state.projects.lock().unwrap().get(id).cloned();
    let repo = state.settings.lock().unwrap().project(id).map(|p| p.path.clone()).unwrap_or_default();
    let mut snap = board::snapshot(&repo, project.as_ref().map(|p| p.factory.as_path()));
    if project.is_none() && !repo.is_empty() {
        snap["error"] = json!(format!("The folder {repo} can't be found. It may have been moved or deleted."));
    }
    snap
}

fn project_info(state: &AppState, p: &settings::ProjectEntry) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "path": p.path,
        "context": p.context,
        "models": p.models,
        "missing": !state.projects.lock().unwrap().contains_key(&p.id),
    })
}

/* ---------------- projects ---------------- */

#[tauri::command]
fn list_projects(state: State<AppState>) -> Value {
    let s = state.settings.lock().unwrap().clone();
    json!({
        "projects": s.projects.iter().map(|p| project_info(&state, p)).collect::<Vec<_>>(),
        "active": s.active_project,
    })
}

#[tauri::command]
fn add_project(app: AppHandle, state: State<AppState>, name: String, path: String, context: Vec<String>, models: kit::Models) -> Result<Value, String> {
    let path = path.trim().trim_end_matches(['\\', '/']).to_string();
    if path.is_empty() || !Path::new(&path).is_dir() {
        return Err("Choose an existing folder for the agents to work in.".into());
    }
    let id = kit::project_id(&path);
    if let Some(existing) = state.settings.lock().unwrap().project(&id) {
        return Err(format!("That folder is already the project “{}”.", existing.name));
    }
    let context = kit::validate_context(&path, &context)?;
    let models = kit::validate_models(&models)?;
    let (project, report) = kit::ensure(&app, &path, &context, &models)?;
    let name = match name.trim() {
        "" => settings::folder_name(&path),
        n => n.chars().take(80).collect(),
    };
    let entry = settings::ProjectEntry { id: id.clone(), name, path, context, models, last_session: String::new() };
    {
        let mut s = state.settings.lock().unwrap();
        s.projects.push(entry.clone());
        s.active_project = id.clone();
        settings::save(&app, &s)?;
    }
    state.projects.lock().unwrap().insert(id, project);
    board::restart_watch(&app);
    Ok(json!({ "project": project_info(&state, &entry), "report": report }))
}

/// Renames a project and/or changes its read-only context folders or models. Changing
/// context or models regenerates the agents and rules and restarts that project's
/// session. Returns whether a running session was restarted.
#[tauri::command]
fn update_project(app: AppHandle, state: State<AppState>, id: String, name: String, context: Vec<String>, models: kit::Models) -> Result<bool, String> {
    let name: String = name.trim().chars().take(80).collect();
    if name.is_empty() {
        return Err("A project needs a name.".into());
    }
    let entry = state.settings.lock().unwrap().project(&id).cloned().ok_or("Unknown project.")?;
    let context = kit::validate_context(&entry.path, &context)?;
    let models = kit::validate_models(&models)?;
    let context_changed = context != entry.context || models != entry.models;
    if context_changed {
        let (project, _) = kit::ensure(&app, &entry.path, &context, &models)?;
        state.projects.lock().unwrap().insert(id.clone(), project);
    }
    {
        let mut s = state.settings.lock().unwrap();
        let p = s.project_mut(&id).ok_or("Unknown project.")?;
        p.name = name;
        p.context = context;
        p.models = models;
        settings::save(&app, &s)?;
    }
    let restarted = context_changed && state.sessions.lock().unwrap().get(&id).is_some_and(|s| s.running());
    if context_changed {
        if let Some(s) = state.sessions.lock().unwrap().get(&id) {
            s.stop();
        }
    }
    Ok(restarted)
}

/// Removes the project from the list. Its board stays in app data, so adding the
/// same folder again brings it back.
#[tauri::command]
fn remove_project(app: AppHandle, state: State<AppState>, id: String) -> Result<(), String> {
    if let Some(s) = state.sessions.lock().unwrap().remove(&id) {
        s.stop();
    }
    {
        let mut s = state.settings.lock().unwrap();
        s.projects.retain(|p| p.id != id);
        if s.active_project == id {
            s.active_project = s.projects.first().map(|p| p.id.clone()).unwrap_or_default();
        }
        settings::save(&app, &s)?;
    }
    state.projects.lock().unwrap().remove(&id);
    board::restart_watch(&app);
    Ok(())
}

#[tauri::command]
fn set_active_project(app: AppHandle, state: State<AppState>, id: String) -> Result<(), String> {
    let mut s = state.settings.lock().unwrap();
    if s.project(&id).is_none() {
        return Err("Unknown project.".into());
    }
    s.active_project = id;
    settings::save(&app, &s)
}

#[tauri::command]
fn get_snapshot(app: AppHandle, project: String) -> Value {
    project_snapshot(&app, &project)
}

#[tauri::command]
fn add_backlog_item(state: State<AppState>, project: String, text: String) -> Result<(), String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || text.chars().count() > 500 {
        return Err("A backlog item is one line of 1–500 characters.".into());
    }
    let path = state.prepared(&project)?.factory.join("backlog.md");
    let mut body = fs::read_to_string(&path).unwrap_or_default();
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    body.push_str(&format!("- [ ] {text}\n"));
    fs::write(&path, body).map_err(|e| format!("Could not update the backlog: {e}"))
}

#[tauri::command]
fn list_job_files(state: State<AppState>, project: String, job: String) -> Result<Vec<String>, String> {
    board::list_job_files(&state.prepared(&project)?.factory, &job)
}

#[tauri::command]
fn read_job_file(state: State<AppState>, project: String, job: String, path: String) -> Result<String, String> {
    board::read_job_file(&state.prepared(&project)?.factory, &job, &path)
}

/* ---------------- global settings ---------------- */

#[tauri::command]
fn get_settings(state: State<AppState>) -> Value {
    let s = state.settings.lock().unwrap();
    json!({ "claudePath": s.claude_path, "permissionMode": s.permission_mode, "model": s.model })
}

/// Saves the app-wide settings. Changing any of them restarts every Claude session.
#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, claude_path: String, permission_mode: String, model: String) -> Result<bool, String> {
    let changed = {
        let mut s = state.settings.lock().unwrap();
        let changed = s.claude_path != claude_path.trim() || s.permission_mode != permission_mode || s.model != model;
        s.claude_path = claude_path.trim().to_string();
        s.permission_mode = permission_mode;
        s.model = model;
        settings::save(&app, &s)?;
        changed
    };
    if changed {
        state.stop_all();
    }
    Ok(changed)
}

/// The agents whose models a project can change, with their built-in models.
#[tauri::command]
fn agent_catalog() -> Value {
    kit::agent_catalog()
}

#[tauri::command]
fn detect_claude() -> String {
    settings::detect_claude()
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .set_title("Choose the folder the agents should work in")
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string())
}

/* ---------------- chat (one session per project) ---------------- */

#[tauri::command]
fn chat_send(app: AppHandle, state: State<AppState>, project: String, text: String) -> Result<(), String> {
    state.prepared(&project)?;
    state.session(&project).send(&app, &text)
}

#[tauri::command]
fn chat_respond(state: State<AppState>, project: String, request_id: String, decision: String) -> Result<(), String> {
    let prepared = state.projects.lock().unwrap().get(&project).cloned();
    state.session(&project).respond(&request_id, &decision, prepared.as_ref())
}

#[tauri::command]
fn chat_interrupt(state: State<AppState>, project: String) -> Result<(), String> {
    state.session(&project).interrupt()
}

#[tauri::command]
fn chat_new(app: AppHandle, state: State<AppState>, project: String) -> Result<(), String> {
    state.session(&project).stop();
    let mut s = state.settings.lock().unwrap();
    if let Some(p) = s.project_mut(&project) {
        p.last_session.clear();
    }
    settings::save(&app, &s)
}

#[tauri::command]
fn chat_running(state: State<AppState>, project: String) -> bool {
    state.sessions.lock().unwrap().get(&project).is_some_and(|s| s.running())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            settings: Mutex::new(settings::Settings::default()),
            projects: Mutex::new(HashMap::new()),
            watcher: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
        })
        .setup(|app| {
            let handle = app.handle().clone();
            let state = app.state::<AppState>();
            let s = settings::load(&handle);
            // Prepare every project's app-data folder; a missing folder just stays unprepared.
            for p in &s.projects {
                if let Ok((project, _)) = kit::ensure(&handle, &p.path, &p.context, &p.models) {
                    state.projects.lock().unwrap().insert(p.id.clone(), project);
                }
            }
            *state.settings.lock().unwrap() = s;
            board::restart_watch(&handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_projects,
            add_project,
            update_project,
            remove_project,
            set_active_project,
            get_snapshot,
            add_backlog_item,
            list_job_files,
            read_job_file,
            get_settings,
            save_settings,
            agent_catalog,
            detect_claude,
            pick_folder,
            chat_send,
            chat_respond,
            chat_interrupt,
            chat_new,
            chat_running,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build Factory Desk")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                app.state::<AppState>().stop_all();
            }
        });
}
