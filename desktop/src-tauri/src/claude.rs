//! One long-lived Claude Code session per project, driven over stream-json.
//!
//! claude -p --input-format stream-json --output-format stream-json --verbose
//!        --permission-prompt-tool stdio --permission-mode <mode>
//!        --agents <app data> --append-system-prompt-file <app data>
//!        --settings <app data> --add-dir <app data>
//!
//! - Chat messages go to stdin as `{"type":"user",...}` lines.
//! - Every stdout line is a JSON event, forwarded to the UI as `claude-event` and
//!   tagged with its project. Sessions of different projects run side by side.
//! - `can_use_tool` control requests become `claude-permission` cards. The user's
//!   answer goes back as a `control_response`. The original tool input is kept here
//!   in Rust, so the UI can only allow or deny it, never rewrite it.

use crate::kit;
use crate::settings;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
};
use tauri::{AppHandle, Emitter, Manager};

const TOOL_RESULT_CHARS: usize = 1500;
const STDERR_LINES: usize = 30;

/// Session generations are unique across all projects.
static GEN: AtomicU64 = AtomicU64::new(0);

struct Session {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    gen: u64,
}

pub struct Claude {
    project_id: String,
    session: Mutex<Option<Session>>,
    /// request_id → the original `can_use_tool` request.
    pending: Arc<Mutex<HashMap<String, Value>>>,
    seq: AtomicU64,
}

impl Claude {
    pub fn new(project_id: &str) -> Arc<Self> {
        Arc::new(Self {
            project_id: project_id.to_string(),
            session: Mutex::new(None),
            pending: Arc::new(Mutex::new(HashMap::new())),
            seq: AtomicU64::new(0),
        })
    }

    pub fn running(&self) -> bool {
        let mut guard = self.session.lock().unwrap();
        match guard.as_mut() {
            Some(s) => matches!(s.child.try_wait(), Ok(None)),
            None => false,
        }
    }

    pub fn send(self: &Arc<Self>, app: &AppHandle, text: &str) -> Result<(), String> {
        if !self.running() {
            self.start(app)?;
        }
        self.write(&json!({
            "type": "user",
            "message": { "role": "user", "content": text }
        }))
    }

    /// "always" also remembers the suggested rules for this project in app data, and
    /// applies them to the running session only, so nothing is written into the project.
    pub fn respond(&self, request_id: &str, decision: &str, project: Option<&kit::Project>) -> Result<(), String> {
        let req = self
            .pending
            .lock()
            .unwrap()
            .remove(request_id)
            .ok_or("That request is no longer pending.")?;
        let response = match decision {
            "allow" => json!({ "behavior": "allow", "updatedInput": req["input"] }),
            "always" => {
                let mut suggestions = req.get("permission_suggestions").cloned().unwrap_or_else(|| json!([]));
                if let Some(p) = project {
                    kit::remember_rules(p, &suggestions)?;
                }
                for s in suggestions.as_array_mut().into_iter().flatten() {
                    s["destination"] = json!("session");
                }
                json!({ "behavior": "allow", "updatedInput": req["input"], "updatedPermissions": suggestions })
            }
            _ => json!({ "behavior": "deny", "message": "The user denied this in Factory Desk." }),
        };
        self.write(&json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": request_id, "response": response }
        }))
    }

    pub fn interrupt(&self) -> Result<(), String> {
        let n = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.write(&json!({
            "type": "control_request",
            "request_id": format!("interrupt-{n}"),
            "request": { "subtype": "interrupt" }
        }))
    }

    pub fn stop(&self) {
        if let Some(mut s) = self.session.lock().unwrap().take() {
            let _ = s.child.kill();
            let _ = s.child.wait();
        }
        self.pending.lock().unwrap().clear();
    }

    fn write(&self, v: &Value) -> Result<(), String> {
        let stdin = {
            let guard = self.session.lock().unwrap();
            guard.as_ref().map(|s| s.stdin.clone()).ok_or("Claude is not running.")?
        };
        write_line(&stdin, v)
    }

    fn start(self: &Arc<Self>, app: &AppHandle) -> Result<(), String> {
        let state = app.state::<crate::AppState>();
        let s = state.settings.lock().unwrap().clone();
        let entry = s.project(&self.project_id).cloned().ok_or("This project no longer exists.")?;
        let project = state
            .projects
            .lock()
            .unwrap()
            .get(&self.project_id)
            .cloned()
            .ok_or("This project's folder can't be found. Check it in the project list.")?;
        let exe = if s.claude_path.is_empty() { settings::detect_claude() } else { s.claude_path.clone() };
        if exe.is_empty() {
            return Err("Claude Code was not found. Set its path in Settings.".into());
        }

        let mut cmd = Command::new(&exe);
        cmd.args([
            "-p",
            "--input-format", "stream-json",
            "--output-format", "stream-json",
            "--verbose",
            "--permission-prompt-tool", "stdio",
            "--permission-mode", s.mode(),
        ]);
        // The factory comes from the app, not from the project: agents, orchestrator
        // instructions, remembered permission rules, and access to the app-data folder.
        cmd.arg("--agents").arg(&project.agents_file);
        cmd.arg("--append-system-prompt-file").arg(&project.prompt_file);
        cmd.arg("--settings").arg(&project.settings_file);
        cmd.arg("--add-dir").arg(&project.root);
        // The project's orchestrator model wins over the app-wide default.
        let model = entry.models.get("orchestrator").cloned().unwrap_or_else(|| s.model.clone());
        if !model.is_empty() {
            cmd.args(["--model", &model]);
        }
        let resumed = !entry.last_session.is_empty();
        if resumed {
            cmd.args(["--resume", &entry.last_session]);
        }
        cmd.current_dir(&project.repo)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| format!("Could not start Claude Code ({exe}): {e}"))?;
        let stdin = Arc::new(Mutex::new(child.stdin.take().ok_or("no stdin")?));
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;

        self.pending.lock().unwrap().clear();
        *self.session.lock().unwrap() = Some(Session { child, stdin: stdin.clone(), gen });

        let tail = Arc::new(Mutex::new(VecDeque::<String>::new()));
        {
            let tail = tail.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let mut t = tail.lock().unwrap();
                    t.push_back(line);
                    if t.len() > STDERR_LINES {
                        t.pop_front();
                    }
                }
            });
        }
        {
            let (app, me, stdin) = (app.clone(), self.clone(), stdin.clone());
            thread::spawn(move || me.read_events(app, stdout, stdin, gen, tail));
        }

        write_line(&stdin, &json!({
            "type": "control_request",
            "request_id": "init",
            "request": { "subtype": "initialize" }
        }))?;
        let _ = app.emit("claude-started", json!({ "project": self.project_id, "gen": gen, "resumed": resumed, "mode": s.mode() }));
        Ok(())
    }

    /// Called by the reader thread at EOF. Reaps the child if it is still the current session.
    fn finish(&self, gen: u64) -> Option<i32> {
        let mut guard = self.session.lock().unwrap();
        if guard.as_ref().map(|s| s.gen) != Some(gen) {
            return None;
        }
        let mut s = guard.take()?;
        self.pending.lock().unwrap().clear();
        s.child.wait().ok().and_then(|st| st.code())
    }

    fn read_events(
        self: Arc<Self>,
        app: AppHandle,
        stdout: ChildStdout,
        stdin: Arc<Mutex<ChildStdin>>,
        gen: u64,
        tail: Arc<Mutex<VecDeque<String>>>,
    ) {
        let pid = self.project_id.clone();
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(mut v) = serde_json::from_str::<Value>(&line) else { continue };
            let ty = v["type"].as_str().unwrap_or("").to_string();
            match ty.as_str() {
                "control_request" => {
                    let id = v["request_id"].as_str().unwrap_or("").to_string();
                    let req = v["request"].clone();
                    if req["subtype"] == "can_use_tool" {
                        let project = app.state::<crate::AppState>().projects.lock().unwrap().get(&pid).cloned();
                        let touched = project.as_ref().and_then(|p| kit::touches_context(p, &req["input"])).map(str::to_string);
                        let tool = req["tool_name"].as_str().unwrap_or("");
                        if let (Some(folder), true) = (&touched, matches!(tool, "Write" | "Edit" | "MultiEdit" | "NotebookEdit")) {
                            // Context folders are read-only: refuse file writes there outright.
                            let _ = write_line(&stdin, &json!({
                                "type": "control_response",
                                "response": { "subtype": "success", "request_id": id, "response": {
                                    "behavior": "deny",
                                    "message": format!("{folder} is a read-only context folder. Work in the project folder instead."),
                                } }
                            }));
                            let _ = app.emit("claude-blocked", json!({ "project": pid, "gen": gen, "tool": tool, "folder": folder }));
                            continue;
                        }
                        let can_always = req["permission_suggestions"].as_array().is_some_and(|a| !a.is_empty());
                        self.pending.lock().unwrap().insert(id.clone(), req.clone());
                        let _ = app.emit("claude-permission", json!({
                            "project": pid,
                            "gen": gen,
                            "requestId": id,
                            "tool": req["tool_name"],
                            "input": req["input"],
                            "description": req["description"],
                            "canAlways": can_always,
                            "contextFolder": touched,
                        }));
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
                        }
                    } else {
                        // Hooks/MCP callbacks are not used by this app; answer so Claude never hangs.
                        let _ = write_line(&stdin, &json!({
                            "type": "control_response",
                            "response": { "subtype": "error", "request_id": id, "error": "Not supported by Factory Desk" }
                        }));
                    }
                }
                "control_response" => {
                    if v["response"]["request_id"] == "init" {
                        let names: Vec<Value> = v["response"]["response"]["commands"]
                            .as_array()
                            .map(|a| a.iter().map(|c| json!({ "name": c["name"], "hint": c["argumentHint"], "description": c["description"] })).collect())
                            .unwrap_or_default();
                        let _ = app.emit("claude-commands", json!({ "project": pid, "gen": gen, "commands": names }));
                    }
                }
                "stream_event" | "rate_limit_event" => {}
                "system" if v["subtype"] == "thinking_tokens" => {}
                _ => {
                    if ty == "system" && v["subtype"] == "init" {
                        remember_session(&app, &pid, v["session_id"].as_str().unwrap_or(""));
                    }
                    if ty == "user" {
                        trim_tool_results(&mut v);
                    }
                    let _ = app.emit("claude-event", json!({ "project": pid, "gen": gen, "msg": v }));
                }
            }
        }
        let code = self.finish(gen);
        let stderr: Vec<String> = tail.lock().unwrap().iter().cloned().collect();
        let _ = app.emit("claude-exit", json!({ "project": pid, "gen": gen, "code": code, "stderr": stderr.join("\n") }));
    }
}

fn write_line(stdin: &Arc<Mutex<ChildStdin>>, v: &Value) -> Result<(), String> {
    let mut line = serde_json::to_string(v).map_err(|e| e.to_string())?;
    line.push('\n');
    let mut w = stdin.lock().unwrap();
    w.write_all(line.as_bytes())
        .and_then(|_| w.flush())
        .map_err(|e| format!("Could not write to Claude: {e}"))
}

fn remember_session(app: &AppHandle, project_id: &str, session_id: &str) {
    if session_id.is_empty() {
        return;
    }
    let state = app.state::<crate::AppState>();
    let mut s = state.settings.lock().unwrap();
    if let Some(p) = s.project_mut(project_id) {
        if p.last_session != session_id {
            p.last_session = session_id.to_string();
            let _ = settings::save(app, &s);
        }
    }
}

/// Tool results can be whole files; the chat only needs a preview.
fn trim_tool_results(v: &mut Value) {
    let Some(blocks) = v["message"]["content"].as_array_mut() else { return };
    for b in blocks.iter_mut() {
        if b["type"] != "tool_result" {
            continue;
        }
        let text = match &b["content"] {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
            _ => String::new(),
        };
        let short: String = text.chars().take(TOOL_RESULT_CHARS).collect();
        let cut = short.len() < text.len();
        b["content"] = Value::String(if cut { format!("{short}…") } else { short });
    }
}
