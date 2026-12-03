"use strict";
// Factory Desk UI. All state comes from the Rust side:
//   factory-changed  → a project's board snapshot (pushed by a file watcher, no polling)
//   claude-*         → chat events, each tagged with its project
// Every project has its own board, chat transcript and Claude session; sessions of
// inactive projects keep running and are tracked here so the side pane can show them.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

const STAGES = [["spec", "Spec"], ["build", "Build"], ["review", "Review"], ["approve", "Approve"], ["merged", "Merged"]];
const ACTIVE_STAGES = ["spec", "build", "review", "approve"];
const REVIEWERS = [["security", "sec"], ["ux", "ux"], ["ui", "ui"], ["code", "code"]];
const clock = (d) => (d ? d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : "");

/* ================= projects ================= */
let projects = [];             // [{ id, name, path, missing }]
let active = "";               // id of the project on screen
const snaps = new Map();       // id → board snapshot
const updatedAt = new Map();   // id → Date of last snapshot

const current = () => projects.find((p) => p.id === active);
const snapOf = (id) => snaps.get(id) || { configured: false, jobs: [], backlog: [] };
const snap = () => snapOf(active);

async function loadProjects() {
  const r = await invoke("list_projects");
  projects = r.projects;
  active = projects.some((p) => p.id === r.active) ? r.active : projects[0]?.id || "";
  await Promise.all(projects.map(refreshSnapshot));
}
async function refreshSnapshot(p) {
  const id = typeof p === "string" ? p : p.id;
  snaps.set(id, await invoke("get_snapshot", { project: id }));
  updatedAt.set(id, new Date());
}
function applySnapshot(id, s) {
  const prev = snaps.get(id);
  if (s.configured && !s.boardOk && prev?.jobs?.length) s.jobs = prev.jobs; // board.json mid-write: keep last good copy
  snaps.set(id, s);
  updatedAt.set(id, new Date());
  renderProjects();
  if (id === active) { renderTop(); renderBoard(); if (openId) renderFiles(); }
}
function switchProject(id) {
  if (id === active) return;
  closeDrawer();
  addingBacklog = false; addDraft = "";
  active = id;
  invoke("set_active_project", { id }).catch(() => {});
  renderAll();
}
function renderAll() { renderProjects(); renderTop(); renderBoard(); showChat(); }

function renderProjects() {
  const el = $("plist");
  if (!projects.length) { el.innerHTML = `<div class="pnone">No projects yet.</div>`; return; }
  el.innerHTML = projects.map((p) => {
    const jobs = snapOf(p.id).jobs || [];
    const running = jobs.filter((j) => ACTIVE_STAGES.includes(j.stage)).length;
    const merged = jobs.filter((j) => j.stage === "merged").length;
    const human = jobs.filter((j) => j.stage === "needs-human").length;
    const c = chats.get(p.id);
    const waiting = c ? pendingCount(c) : 0;
    const meta = p.missing ? "folder not found"
      : [running && `${running} in progress`, merged && `${merged} merged`].filter(Boolean).join(" · ") || "no jobs yet";
    return `<div class="pitem ${p.id === active ? "on" : ""} ${p.missing ? "missing" : ""}" data-id="${esc(p.id)}" role="button" tabindex="0" title="${esc(p.path)}">
      <div class="prow"><span class="pname">${esc(p.name)}</span>
        ${c?.busy ? `<span class="pdot" title="Claude is working"></span>` : ""}
        ${waiting ? `<span class="pbadge wait" title="${waiting} action(s) waiting for your approval">${waiting}</span>` : ""}
        ${human ? `<span class="pbadge human" title="${human} job(s) need a human">${human}</span>` : ""}
        ${p.context?.length ? `<span class="pctx" title="Read-only context: ${esc(p.context.join(", "))}">+${p.context.length} ctx</span>` : ""}
        <button class="pmenu" data-menu="${esc(p.id)}" aria-label="Actions for ${esc(p.name)}">⋯</button></div>
      <div class="pmeta">${esc(meta)}</div></div>`;
  }).join("");
  el.querySelectorAll(".pitem").forEach((it) => {
    it.addEventListener("click", (e) => { if (!e.target.closest(".pmenu")) switchProject(it.dataset.id); });
    it.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target === it) switchProject(it.dataset.id); });
  });
  el.querySelectorAll(".pmenu").forEach((b) => b.addEventListener("click", (e) => { e.stopPropagation(); openMenu(b.dataset.menu, b); }));
}

/* ---------- project menu: rename / remove ---------- */
let menuFor = null;
function openMenu(id, anchor) {
  menuFor = id;
  const m = $("pmenu"), r = anchor.getBoundingClientRect();
  m.style.left = r.left + "px";
  m.style.top = r.bottom + 4 + "px";
  $("pmRemove").textContent = "Remove from list";
  delete $("pmRemove").dataset.confirm;
  m.hidden = false;
}
function closeMenu() { $("pmenu").hidden = true; menuFor = null; }
document.addEventListener("click", (e) => { if (!$("pmenu").hidden && !e.target.closest("#pmenu, .pmenu")) closeMenu(); });
$("pmRename").onclick = () => { const id = menuFor; closeMenu(); openProjectModal(id); };
$("pmRemove").onclick = async () => {
  const b = $("pmRemove");
  if (!b.dataset.confirm) { b.dataset.confirm = "1"; b.textContent = "Click again to remove"; return; }
  const id = menuFor;
  closeMenu();
  try {
    await invoke("remove_project", { id });
    chats.delete(id); snaps.delete(id);
    localStorage.removeItem(STORE(id));
    await loadProjects();
    renderAll();
  } catch (err) { alertSys(String(err)); }
};

/* ---------- new / rename project dialog ---------- */
let renaming = null, ctxDraft = [];
let catalog = { choices: [], agents: [] }, appModel = "";
const MODEL_NAMES = { fable: "Fable", opus: "Opus", sonnet: "Sonnet", haiku: "Haiku" };
const modelName = (m) => MODEL_NAMES[m] || m;
function renderModels(models) {
  const rows = [{ name: "orchestrator", label: "Orchestrator", stage: "All",
                  default: appModel ? modelName(appModel) + ", app setting" : "Claude Code default" }]
    .concat(catalog.agents.map((a) => ({ ...a, default: modelName(a.default) })));
  $("pModelGrid").innerHTML = rows.map((r, i) => {
    const showStage = i === 0 || rows[i - 1].stage !== r.stage;
    const opts = [`<option value="">Default (${esc(r.default)})</option>`]
      .concat(catalog.choices.map((c) => `<option value="${c}" ${models[r.name] === c ? "selected" : ""}>${modelName(c)}</option>`)).join("");
    return `<span class="mstage">${showStage ? esc(r.stage) : ""}</span><span class="mlabel">${esc(r.label)}</span>
      <select data-agent="${esc(r.name)}" class="${models[r.name] ? "set" : ""}" aria-label="Model for ${esc(r.label)}">${opts}</select>`;
  }).join("");
  const sum = () => {
    const n = [...$("pModelGrid").querySelectorAll("select")].filter((s) => s.value).length;
    $("pModelsSum").textContent = n ? `· ${n} changed` : "· defaults";
  };
  $("pModelGrid").querySelectorAll("select").forEach((s) => s.addEventListener("change", () => { s.classList.toggle("set", !!s.value); sum(); }));
  sum();
}
function chosenModels() {
  const out = {};
  $("pModelGrid").querySelectorAll("select").forEach((s) => { if (s.value) out[s.dataset.agent] = s.value; });
  return out;
}
function openProjectModal(id) {
  renaming = id || null;
  const p = id && projects.find((x) => x.id === id);
  $("pTitle").textContent = p ? "Edit project" : "New project";
  $("pSubmit").textContent = p ? "Save" : "Create project";
  $("pFolderLabel").hidden = !!p;
  $("pName").value = p ? p.name : "";
  $("pPath").value = "";
  $("pCtx").value = "";
  ctxDraft = p ? [...(p.context || [])] : [];
  renderCtxList();
  const models = (p && p.models) || {};
  renderModels(models);
  $("pModels").open = Object.keys(models).length > 0;
  $("pErr").hidden = true;
  $("projModal").hidden = false;
  (p ? $("pName") : $("pPath")).focus();
}
function renderCtxList() {
  $("pCtxList").innerHTML = ctxDraft.map((c, i) =>
    `<li><span class="cp" title="${esc(c)}">${esc(c)}</span><button type="button" data-i="${i}" aria-label="Remove ${esc(c)}">×</button></li>`).join("");
  $("pCtxList").querySelectorAll("button").forEach((b) => b.addEventListener("click", () => { ctxDraft.splice(+b.dataset.i, 1); renderCtxList(); }));
}
function addCtx(path) {
  path = (path || "").trim();
  if (!path) return;
  const key = (x) => x.replace(/[\\/]+$/, "").toLowerCase().replace(/\//g, "\\");
  if (!ctxDraft.some((c) => key(c) === key(path))) ctxDraft.push(path);
  $("pCtx").value = "";
  renderCtxList();
}
$("pCtxAdd").onclick = () => addCtx($("pCtx").value);
$("pCtx").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); addCtx($("pCtx").value); } });
$("pCtxBrowse").onclick = async () => { const f = await invoke("pick_folder"); if (f) addCtx(f); };
const closeProjectModal = () => ($("projModal").hidden = true);
$("newProjectBtn").onclick = () => openProjectModal();
$("pCancel").onclick = closeProjectModal;
$("pBrowse").onclick = async () => {
  const f = await invoke("pick_folder");
  if (!f) return;
  $("pPath").value = f;
  if (!$("pName").value.trim()) $("pName").value = f.split(/[\\/]/).filter(Boolean).pop() || "";
};
$("projForm").addEventListener("submit", async (e) => {
  e.preventDefault();
  const showErr = (m) => { $("pErr").textContent = m; $("pErr").hidden = false; };
  try {
    if ($("pCtx").value.trim()) addCtx($("pCtx").value);   // typed but not added yet
    if (renaming) {
      const p = projects.find((x) => x.id === renaming);
      const before = JSON.stringify(p.context || []), beforeModels = JSON.stringify(p.models || {});
      const restarted = await invoke("update_project", { id: renaming, name: $("pName").value, context: ctxDraft, models: chosenModels() });
      const fresh = (await invoke("list_projects")).projects.find((x) => x.id === renaming);
      Object.assign(p, fresh);
      closeProjectModal(); renderProjects(); renderTop();
      if (JSON.stringify(p.context || []) !== before) {
        const c = chatOf(p.id);
        push(c, { k: "sys", text: p.context.length
          ? `Context folders (read-only): ${p.context.join(", ")}.${restarted ? " The Claude session restarted to pick them up." : ""}`
          : `No context folders now.${restarted ? " The Claude session restarted." : ""}` });
        if (restarted) { c.connected = false; expirePending(c); setBusy(c, false); refreshStatus(); }
      } else if (JSON.stringify(p.models || {}) !== beforeModels) {
        const c = chatOf(p.id);
        const list = Object.entries(p.models || {}).map(([k, v]) => `${k} → ${modelName(v)}`).join(", ");
        push(c, { k: "sys", text: `Models: ${list || "all defaults"}.${restarted ? " The Claude session restarted to use them." : " They apply from the next message."}` });
        if (restarted) { c.connected = false; expirePending(c); setBusy(c, false); refreshStatus(); }
      }
      return;
    }
    const path = $("pPath").value.trim();
    if (!path) return showErr("Choose the folder the agents should work in.");
    const r = await invoke("add_project", { name: $("pName").value, path, context: ctxDraft, models: chosenModels() });
    closeProjectModal();
    projects.push(r.project);
    active = r.project.id;
    await refreshSnapshot(active);
    closeDrawer();
    renderAll();
    const c = chatOf(active);
    if (r.report.imported) push(c, { k: "sys", text: `Imported this folder's existing factory/ board (${r.report.imported} files). The folder's own copy was left as it was.` });
    else push(c, { k: "sys", text: `Project ready. Its board and job files live in Factory Desk's data folder, so the agents only add git branches and merge commits to ${r.project.path}. Add features with + Add in the Backlog column.` });
  } catch (err) { showErr(String(err)); }
});

/* ================= board ================= */
function renderTop() {
  const p = current(), s = snap();
  $("projTitle").textContent = p ? p.name : "";
  $("projTitle").title = p ? p.path : "";
  $("live").hidden = !p;
  $("live").classList.toggle("err", !s.configured);
  $("liveText").textContent = s.configured ? "live · updated " + clock(updatedAt.get(active)) : "folder not found";
  $("nextBtn").disabled = !s.configured || !(s.backlog || []).some((b) => !b.done);
}

function renderBoard() {
  const el = $("board");
  if (!projects.length) {
    el.innerHTML = `<div class="empty"><p>Create a project to get started. Pick the folder the agents should work in.<br>Each project gets its own board.</p>
      <button class="btn primary" id="emptyNew">+ New project</button></div>`;
    $("emptyNew").onclick = () => openProjectModal();
    return;
  }
  const s = snap();
  if (!s.configured) {
    el.innerHTML = `<div class="empty"><p>${esc(s.error || "This project's folder can't be found.")}</p>
      <p class="muted">Remove it from the list with ⋯, or restore the folder and restart Factory Desk.</p></div>`;
    return;
  }
  const jobs = s.jobs || [];
  const todo = (s.backlog || []).filter((b) => !b.done);
  const human = jobs.filter((j) => j.stage === "needs-human");
  let html = "";
  if (human.length) {
    html += `<section class="human"><h2>Needs human · ${human.length}</h2><div class="cards">${human.map((j) => card(j, true)).join("")}</div></section>`;
  }
  const cols = [["backlog", "Backlog"], ...STAGES];
  html += `<section class="board">${cols.map(([key, label], i) => {
    let body, n;
    if (key === "backlog") {
      n = todo.length;
      body = (addingBacklog ? `<form class="addform" id="addForm"><input id="addInput" placeholder="Describe a feature, then Enter" maxlength="500"></form>` : "")
        + todo.map((b, k) => `<div class="backlog-item ${k === 0 ? "next" : ""}">${k === 0 ? '<span class="tag">next up</span><br>' : ""}${esc(b.text)}</div>`).join("")
        || (addingBacklog ? "" : `<div class="none">Backlog is empty. Use + Add.</div>`);
    } else {
      let col = jobs.filter((j) => j.stage === key);
      if (key === "merged") col = col.slice().reverse();
      n = col.length;
      body = col.map((j) => card(j)).join("");
    }
    const add = key === "backlog" ? `<button class="addbtn" id="addBtn" title="Add a feature to the backlog">+ Add</button>` : "";
    return `<div class="col"><h2>${label}${i < cols.length - 1 ? ' <span class="arrow">→</span>' : ""}<span class="n">${n || ""}</span>${add}</h2>
      <div class="lane">${body}</div></div>`;
  }).join("")}</section>`;
  if (!jobs.length) html += `<div class="empty">No jobs yet. Add a feature, then press <b>▶ Next from backlog</b>, or type <code>/factory &lt;feature&gt;</code> in the chat.</div>`;
  el.innerHTML = html;

  wireBacklogAdd();
  el.querySelectorAll(".card").forEach((c) => {
    c.addEventListener("click", (e) => { if (!e.target.closest("[data-act]")) openDrawer(c.dataset.id); });
    c.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target === c) openDrawer(c.dataset.id); });
  });
  el.querySelectorAll("[data-act]").forEach((b) => b.addEventListener("click", (e) => {
    e.stopPropagation();
    if (b.dataset.act === "approve") sendText(`/factory approve ${b.dataset.id}`);
    else fillInput(`/factory rework ${b.dataset.id} `);
  }));
}

function card(j, human) {
  const rounds = (j.history || []).map((r, i) => row(r, i + 1, false, false));
  if (j.round && j.reviews && j.stage !== "spec" && !(j.stage === "build" && allPending(j.reviews)))
    rounds.push(row(j.reviews, j.round, true, j.stage === "review"));
  const pill = j.decision ? `<span class="pill ${esc(j.decision)}">${esc(j.decision)}</span>`
    : j.round > 1 ? `<span class="pill">round ${esc(j.round)}</span>` : "";
  const rework = j.stage === "build" && j.round > 1 ? `<div class="note">↺ builder addressing round ${j.round - 1} feedback</div>` : "";
  return `<div class="card" role="button" tabindex="0" data-id="${esc(j.id)}">
    <div class="top2"><span class="mono" title="${esc(j.id)}">${esc(j.id)}</span>${pill}</div>
    <div class="title">${esc(j.title || j.id)}</div>
    ${rounds.length ? `<div class="rounds">${rounds.join("")}</div>` : ""}
    ${rework}
    ${j.note ? `<div class="note reason">${esc(j.note)}</div>` : ""}
    ${human ? `<div class="acts"><button class="btn small primary" data-act="approve" data-id="${esc(j.id)}">Approve &amp; merge</button>
      <button class="btn small" data-act="rework" data-id="${esc(j.id)}">Rework…</button></div>` : ""}
    <div class="note mono">${esc(j.branch || "")}${j.updated ? " · " + ago(j.updated) : ""}</div>
  </div>`;
}
function row(reviews, n, cur, live) {
  return `<div class="row ${cur ? "" : "old"}"><span class="rl">R${n}</span>${REVIEWERS.map(([k, short]) => {
    const v = (reviews || {})[k] || "pending";
    return `<span class="chip ${esc(v)} ${live && v === "pending" ? "live" : ""}" title="${k}: ${esc(v)}">${short}</span>`;
  }).join("")}</div>`;
}
const allPending = (r) => REVIEWERS.every(([k]) => !r[k] || r[k] === "pending");
function ago(iso) {
  const s = Math.max(0, (Date.now() - new Date(iso)) / 1000);
  if (isNaN(s)) return "";
  return s < 60 ? "just now" : s < 3600 ? Math.floor(s / 60) + "m ago" : s < 86400 ? Math.floor(s / 3600) + "h ago" : Math.floor(s / 86400) + "d ago";
}

/* ---------- add to backlog (the backlog lives in app data, so the app edits it) ---------- */
let addingBacklog = false, addDraft = "";
function wireBacklogAdd() {
  $("addBtn").onclick = () => { addingBacklog = !addingBacklog; renderBoard(); };
  const form = $("addForm");
  if (!form) return;
  const inp = $("addInput");
  inp.value = addDraft;
  inp.focus();
  inp.oninput = () => (addDraft = inp.value);
  inp.onkeydown = (e) => { if (e.key === "Escape") { addingBacklog = false; addDraft = ""; renderBoard(); } };
  form.onsubmit = async (e) => {
    e.preventDefault();
    const text = inp.value.trim();
    if (!text) return;
    const id = active;
    try {
      await invoke("add_backlog_item", { project: id, text });
      addDraft = "";            // stay open for the next item
      applySnapshot(id, await invoke("get_snapshot", { project: id }));
    } catch (err) { alertSys(String(err)); }
  };
}

/* ================= file drawer ================= */
let openId = null, openFile = null, openText = null;
const jobById = (id) => (snap().jobs || []).find((j) => j.id === id);

function fileGroups(j, existing) {
  const groups = [["job", [["spec.md", "spec"], ["build.md", "build"], ["rework.md", "rework"], ["decision.md", "decision"]]]];
  const seen = existing.map((p) => +(p.match(/^round-(\d+)\//)?.[1] || 0));
  const max = Math.max(j.round || 0, ...seen, 0);
  for (let r = 1; r <= max; r++) {
    const verdicts = r <= (j.history || []).length ? j.history[r - 1] : r === j.round ? j.reviews || {} : {};
    groups.push(["round " + r, REVIEWERS.map(([k]) => [`round-${r}/review-${k}.md`, k, verdicts[k]])]);
  }
  return groups;
}
// spec < build < rounds < rework < decision: the default tab is the most recent interesting file.
const rank = (p) => p === "spec.md" ? 0 : p === "build.md" ? 1 : p.startsWith("round-") ? 2 + parseInt(p.slice(6)) : p === "rework.md" ? 900 : p === "decision.md" ? 1000 : -1;

async function renderFiles() {
  const j = jobById(openId);
  if (!j) return closeDrawer();
  $("dId").textContent = j.id + (j.branch ? "  ·  " + j.branch : "");
  $("dTitle").textContent = j.title || j.id;
  let existing = [];
  try { existing = await invoke("list_job_files", { project: active, job: j.id }); } catch { /* not created yet */ }
  const ok = new Set(existing);
  $("dFiles").innerHTML = fileGroups(j, existing).map(([g, fs]) => `<div class="grp"><span class="gl">${g}</span>${fs.map(([p, label, v]) =>
    `<button class="tab ${ok.has(p) ? "" : "missing"} ${v && v !== "pending" ? esc(v) : ""} ${p === openFile ? "on" : ""}" data-p="${esc(p)}" ${ok.has(p) ? "" : "disabled"}>${label}</button>`
  ).join("")}</div>`).join("");
  $("dFiles").querySelectorAll(".tab:not(.missing)").forEach((b) => b.addEventListener("click", () => loadFile(b.dataset.p)));
  if (!openFile) {
    const latest = existing.filter((p) => rank(p) >= 0).sort((a, b) => rank(a) - rank(b)).pop();
    if (latest) loadFile(latest); else $("dBody").innerHTML = `<p class="muted">No files written yet.</p>`;
  }
}
async function loadFile(path) {
  const first = path !== openFile;
  openFile = path;
  if (first) {
    openText = null;
    $("dFiles").querySelectorAll(".tab").forEach((b) => b.classList.toggle("on", b.dataset.p === path));
  }
  try {
    const text = await invoke("read_job_file", { project: active, job: openId, path });
    if (text === openText && !first) return;
    openText = text;
    $("dBody").innerHTML = markdown(text);
    if (first) $("dBody").scrollTop = 0;
  } catch {
    $("dBody").innerHTML = `<p class="muted">${esc(path)} has not been written yet.</p>`;
  }
}
function openDrawer(id) {
  openId = id; openFile = null; openText = null;
  $("dBody").innerHTML = "";
  $("drawer").hidden = $("scrim").hidden = false;
  renderFiles();
  $("dClose").focus();
}
function closeDrawer() { openId = openFile = null; $("drawer").hidden = $("scrim").hidden = true; }
$("dClose").onclick = closeDrawer;
$("scrim").onclick = closeDrawer;

/* ================= chat (one per project) ================= */
const log = $("log");
const input = $("input");
const STORE = (id) => "factorydesk.chat." + id;
const typing = Object.assign(document.createElement("div"), { className: "msg typing", hidden: true, innerHTML: "<i></i><i></i><i></i>" });
log.appendChild(typing);

const chats = new Map();   // project id → chat state
const els = new Map();     // item → element (active chat only)
let commands = [];

function chatOf(id) {
  let c = chats.get(id);
  if (c) return c;
  c = { id, items: [], tools: new Map(), tasks: new Map(), gen: 0, busy: false, connected: false, initShown: 0, t: 0 };
  try {
    for (const it of JSON.parse(localStorage.getItem(STORE(id)) || "[]")) {
      if (it.k === "perm" && it.state === "pending") it.state = "expired"; // answers can't survive a restart
      if (it.k === "tool" && it.status === "run") it.status = "ok";
      c.items.push(it);
      if (it.k === "tool") c.tools.set(it.id, it);
    }
  } catch { c.items = []; }
  chats.set(id, c);
  return c;
}
const pendingCount = (c) => c.items.filter((i) => i.k === "perm" && i.state === "pending").length;
function persist(c) {
  clearTimeout(c.t);
  c.t = setTimeout(() => localStorage.setItem(STORE(c.id), JSON.stringify(c.items.slice(-400))), 300);
}
function nearBottom() { return log.scrollHeight - log.scrollTop - log.clientHeight < 120; }
function push(c, it) {
  c.items.push(it);
  if (it.k === "tool") c.tools.set(it.id, it);
  if (c.id === active) {
    const stick = nearBottom();
    const el = renderItem(c, it);
    els.set(it, el);
    log.insertBefore(el, typing);
    if (stick || it.k === "user" || it.k === "perm") log.scrollTop = log.scrollHeight;
  }
  persist(c);
  return it;
}
function update(c, it) {
  if (c.id === active) {
    const old = els.get(it);
    if (old) { const el = renderItem(c, it); els.set(it, el); old.replaceWith(el); }
  }
  persist(c);
}
function showChat() {
  els.clear();
  log.querySelectorAll(".msg:not(.typing)").forEach((n) => n.remove());
  if (active) {
    const c = chatOf(active);
    for (const it of c.items) { const el = renderItem(c, it); els.set(it, el); log.insertBefore(el, typing); }
  }
  log.scrollTop = log.scrollHeight;
  refreshStatus();
}
function alertSys(text) { if (active) push(chatOf(active), { k: "sys", err: true, text }); }

function renderItem(c, it) {
  const d = document.createElement("div");
  switch (it.k) {
    case "user":
      d.className = "msg user"; d.textContent = it.text; break;
    case "text":
      d.className = "msg text" + (it.sub ? " sub" : "");
      d.innerHTML = `<div class="md">${markdown(it.text)}</div>`; break;
    case "tool": {
      d.className = "msg" + (it.sub ? " sub" : "");
      const icon = it.status === "run" ? "●" : it.status === "ok" ? "✓" : "✗";
      d.innerHTML = `<div class="tool ${it.status} ${it.result ? "has-result" : ""}" title="${esc(it.summary)}">
        <span class="ic">${icon}</span><span class="nm">${esc(it.name)}</span><span class="sm">${esc(it.summary)}</span></div>`;
      if (it.result) d.firstElementChild.onclick = () => {
        const r = d.querySelector(".tool-result");
        if (r) r.remove();
        else d.appendChild(Object.assign(document.createElement("div"), { className: "tool-result mono", textContent: it.result }));
      };
      break;
    }
    case "perm":
      d.className = "msg";
      d.innerHTML = it.state === "pending" ? `<div class="perm">
          <div class="pt">Allow ${esc(it.tool)}?</div>
          ${it.ctx ? `<div class="pwarn">⚠ This mentions the read-only context folder ${esc(it.ctx)}. Deny it if it would change anything there.</div>` : ""}
          <pre class="mono">${esc(it.detail)}</pre>
          ${it.description ? `<div class="pd">${esc(it.description)}</div>` : ""}
          <div class="pa">
            <button class="btn small primary" data-d="allow">Allow once</button>
            ${it.canAlways ? `<button class="btn small" data-d="always" title="Allow, and remember a rule for similar actions in this project (saved in Factory Desk, not in your project)">Always allow</button>` : ""}
            <button class="btn small danger" data-d="deny">Deny</button>
          </div></div>`
        : `<div class="perm done ${it.state}"><div class="pt">${{ allow: "✓ Allowed", always: "✓ Always allowed", deny: "✗ Denied", expired: "– Expired" }[it.state]} ${esc(it.tool)} · <span class="mono">${esc(it.summary)}</span></div></div>`;
      d.querySelectorAll("[data-d]").forEach((b) => b.addEventListener("click", () => answer(c, it, b.dataset.d)));
      break;
    case "turn":
      d.className = "msg turn"; d.textContent = it.text; break;
    default:
      d.className = "msg sys" + (it.err ? " err" : ""); d.textContent = it.text;
  }
  return d;
}

function summarize(name, x) {
  x = x || {};
  if (x.command) return x.command;
  if (x.file_path) return x.file_path;
  if (x.pattern) return x.pattern + (x.path ? "  in " + x.path : "");
  if (name === "Agent" || name === "Task") return `${x.subagent_type || "agent"} · ${x.description || ""}`;
  if (name === "SendMessage") return `to ${x.to || "?"}: ${String(x.message || "").slice(0, 80)}`;
  if (name === "Skill") return "/" + (x.skill || "") + (x.args ? " " + x.args : "");
  if (x.url) return x.url;
  if (x.description) return x.description;
  return JSON.stringify(x).slice(0, 160);
}
function permDetail(name, x) {
  x = x || {};
  const cut = (s, n) => { s = String(s ?? ""); return s.length > n ? s.slice(0, n) + "…" : s; };
  if (x.command) return x.command;
  if (name === "Write") return `${x.file_path}\n\n${cut(x.content, 600)}`;
  if (name === "Edit") return `${x.file_path}\n\n- ${cut(x.old_string, 300)}\n+ ${cut(x.new_string, 300)}`;
  return cut(JSON.stringify(x, null, 2), 1200);
}

async function answer(c, it, decision) {
  try {
    await invoke("chat_respond", { project: c.id, requestId: it.requestId, decision });
    it.state = decision;
  } catch (e) {
    it.state = "expired";
    push(c, { k: "sys", err: true, text: String(e) });
  }
  update(c, it);
  refreshStatus();
  renderProjects();
  input.focus();
}

function handle(c, m) {
  const sub = !!m.parent_tool_use_id;
  if (m.type === "system" && m.subtype === "init") {
    if (c.initShown === c.gen) return; // Claude re-sends init every turn; show it once per session
    c.initShown = c.gen;
    push(c, { k: "sys", text: `Connected · ${m.model || "default model"} · ${m.permissionMode || ""} · ${m.cwd || ""}` });
  } else if (m.type === "system" && m.subtype === "task_started") {
    c.tasks.set(m.task_id, m.subagent_type || "agent");
    push(c, { k: "sys", text: `▶ ${m.subagent_type || "agent"} started${m.description ? " · " + m.description : ""}` });
  } else if (m.type === "system" && m.subtype === "task_notification") {
    const ok = m.status === "completed";
    push(c, { k: "sys", err: !ok, text: `${ok ? "✓" : "✗"} ${c.tasks.get(m.task_id) || "agent"} ${m.status || "finished"}` });
  } else if (m.type === "assistant") {
    setBusy(c, true);
    for (const b of m.message?.content || []) {
      if (b.type === "text" && b.text?.trim()) push(c, { k: "text", text: b.text, sub });
      else if (b.type === "tool_use") push(c, { k: "tool", id: b.id, name: b.name, summary: summarize(b.name, b.input), status: "run", sub });
    }
  } else if (m.type === "user" && Array.isArray(m.message?.content)) {
    for (const b of m.message.content) {
      if (b.type !== "tool_result") continue;
      const it = c.tools.get(b.tool_use_id);
      if (!it) continue;
      it.status = b.is_error ? "err" : "ok";
      it.result = typeof b.content === "string" ? b.content : "";
      update(c, it);
    }
  } else if (m.type === "result") {
    setBusy(c, false);
    const ms = m.duration_ms;
    const secs = ms ? (ms / 1000).toFixed(ms < 10000 ? 1 : 0) + "s" : "";
    // total_cost_usd is cumulative for the session, so label it that way.
    const cost = typeof m.total_cost_usd === "number" ? "session $" + m.total_cost_usd.toFixed(m.total_cost_usd < 1 ? 3 : 2) : "";
    const what = m.subtype === "success" ? (m.is_error ? "Error" : "Done") : String(m.subtype || "stopped").replace(/_/g, " ");
    push(c, { k: "turn", text: [what, secs, cost].filter(Boolean).join(" · ") });
    if (m.is_error && m.result) push(c, { k: "sys", err: true, text: String(m.result) });
  }
}

function expirePending(c) {
  for (const it of c.items) if (it.k === "perm" && it.state === "pending") { it.state = "expired"; update(c, it); }
}
function setBusy(c, b) {
  if (c.busy === b) return;
  c.busy = b;
  if (c.id === active) refreshStatus();
  renderProjects();
}
function refreshStatus() {
  const c = active ? chatOf(active) : null;
  const waiting = c ? pendingCount(c) : 0;
  const s = $("cStatus");
  s.className = "cstatus" + (waiting ? " wait" : c?.busy ? " busy" : "");
  s.textContent = !c ? "no project" : waiting ? `waiting for your approval (${waiting})` : c.busy ? "working…" : c.connected ? "idle" : "not connected";
  $("stopBtn").hidden = !c?.busy;
  typing.hidden = !c?.busy || waiting > 0;
  input.disabled = $("sendBtn").disabled = !c || !snap().configured;
  if (!typing.hidden && nearBottom()) log.scrollTop = log.scrollHeight;
}

async function sendText(text) {
  text = text.trim();
  if (!text || !active) return;
  const c = chatOf(active);
  push(c, { k: "user", text });
  setBusy(c, true);
  try {
    await invoke("chat_send", { project: c.id, text });
    c.connected = true;
  } catch (e) {
    setBusy(c, false);
    push(c, { k: "sys", err: true, text: String(e) });
  }
  refreshStatus();
}
function fillInput(text) {
  input.value = text;
  input.focus();
  input.setSelectionRange(text.length, text.length);
  autosize();
}

// Events from Rust, routed to their project's chat. A newer session generation wins.
function chatFor(p) {
  const c = chatOf(p.project);
  if (p.gen > c.gen) c.gen = p.gen;
  return p.gen === c.gen ? c : null;
}
listen("claude-started", ({ payload: p }) => {
  const c = chatFor(p); if (!c) return;
  c.connected = true;
  push(c, { k: "sys", text: p.resumed ? "Resumed this project's previous Claude session." : "Started a new Claude session." });
  if (c.id === active) refreshStatus();
});
listen("claude-commands", ({ payload: p }) => { if (chatFor(p)) commands = (p.commands || []).filter((x) => x.name); });
listen("claude-event", ({ payload: p }) => { const c = chatFor(p); if (c) handle(c, p.msg); });
listen("claude-permission", ({ payload: p }) => {
  const c = chatFor(p); if (!c) return;
  push(c, { k: "perm", requestId: p.requestId, tool: p.tool, summary: summarize(p.tool, p.input), detail: permDetail(p.tool, p.input),
            description: p.description || "", canAlways: p.canAlways, ctx: p.contextFolder || "", state: "pending" });
  if (c.id === active) refreshStatus();
  renderProjects();
});
listen("claude-blocked", ({ payload: p }) => {
  const c = chatFor(p); if (!c) return;
  push(c, { k: "sys", err: true, text: `Blocked a ${p.tool} in ${p.folder}: context folders are read-only.` });
});
listen("claude-exit", ({ payload: p }) => {
  const c = chatOf(p.project);
  if (p.gen !== c.gen) return;
  c.connected = false;
  expirePending(c);
  setBusy(c, false);
  const bad = p.code !== 0 && p.code !== null;
  push(c, { k: "sys", err: bad, text: bad ? `Claude exited with code ${p.code}.${p.stderr ? "\n" + p.stderr : ""}` : "Claude session ended." });
  if (c.id === active) refreshStatus();
  renderProjects();
});
listen("factory-changed", ({ payload: p }) => {
  applySnapshot(p.project, p.snapshot);
  if (p.project === active && openId && openFile && p.paths.includes(`jobs/${openId}/${openFile}`)) loadFile(openFile);
});

/* ---------- composer ---------- */
const FACTORY_CMDS = [
  { name: "factory next", description: "Run the first unchecked backlog item" },
  { name: "factory ", hint: "<feature>", description: "Run a new feature through the loop" },
  { name: "factory approve ", hint: "<job-id>", description: "Merge a needs-human job into main" },
  { name: "factory rework ", hint: "<job-id> <note>", description: "Send a job back to the builder" },
];
let sugg = [], suggOn = 0;
function updateSuggest() {
  const v = input.value;
  const box = $("suggest");
  if (!/^\/\S*( \S*)?$/.test(v) || v.length > 40) { box.hidden = true; sugg = []; return; }
  const q = v.slice(1).toLowerCase();
  const all = [...FACTORY_CMDS, ...commands.filter((x) => x.name !== "factory")];
  sugg = all.filter((x) => x.name.toLowerCase().startsWith(q) && x.name.trim().toLowerCase() !== q.trim()).slice(0, 8);
  if (!sugg.length) { box.hidden = true; return; }
  suggOn = Math.min(suggOn, sugg.length - 1);
  box.innerHTML = sugg.map((x, i) => `<button type="button" class="${i === suggOn ? "on" : ""}" data-i="${i}">
    <span class="cn">/${esc(x.name.trim())}${x.hint ? " " + esc(x.hint) : ""}</span><span class="cd">${esc(x.description || "")}</span></button>`).join("");
  box.hidden = false;
  box.querySelectorAll("button").forEach((b) => b.addEventListener("mousedown", (e) => { e.preventDefault(); pick(+b.dataset.i); }));
}
function pick(i) {
  const x = sugg[i]; if (!x) return;
  const name = x.name.endsWith(" ") || x.name === "factory next" ? x.name : x.name + " ";
  $("suggest").hidden = true;
  if (name === "factory next") { input.value = ""; autosize(); sendText("/factory next"); return; }
  fillInput("/" + name);
}
function autosize() {
  input.style.height = "auto";
  input.style.height = Math.min(input.scrollHeight + 2, 180) + "px";
  input.style.overflowY = input.scrollHeight > 180 ? "auto" : "hidden";
}

input.addEventListener("input", () => { suggOn = 0; autosize(); updateSuggest(); });
input.addEventListener("keydown", (e) => {
  const open = !$("suggest").hidden && sugg.length;
  if (open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
    e.preventDefault();
    suggOn = (suggOn + (e.key === "ArrowDown" ? 1 : sugg.length - 1)) % sugg.length;
    updateSuggest();
  } else if (open && (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey))) {
    e.preventDefault(); pick(suggOn);
  } else if (e.key === "Escape" && open) {
    $("suggest").hidden = true;
  } else if (e.key === "Enter" && !e.shiftKey) {
    e.preventDefault(); const t = input.value; input.value = ""; autosize(); sendText(t);
  }
});
input.addEventListener("blur", () => setTimeout(() => ($("suggest").hidden = true), 100));
$("sendBtn").onclick = () => { const t = input.value; input.value = ""; autosize(); sendText(t); input.focus(); };
$("nextBtn").onclick = () => sendText("/factory next");
document.querySelectorAll(".chip-btn").forEach((b) => b.addEventListener("click", () => {
  let text = b.dataset.fill;
  const human = (snap().jobs || []).filter((j) => j.stage === "needs-human");
  if (/approve |rework /.test(text) && human.length === 1) text += human[0].id + " ";
  if (b.dataset.send) sendText(text); else fillInput(text);
}));
$("stopBtn").onclick = async () => {
  try { await invoke("chat_interrupt", { project: active }); } catch (e) { alertSys(String(e)); }
};
$("newBtn").onclick = async () => {
  if (!active) return;
  const b = $("newBtn"), c = chatOf(active);
  if (c.busy && !b.dataset.confirm) {
    b.dataset.confirm = "1"; b.textContent = "Click again: ends running work";
    setTimeout(() => { delete b.dataset.confirm; b.textContent = "New session"; }, 3500);
    return;
  }
  delete b.dataset.confirm; b.textContent = "New session";
  try { await invoke("chat_new", { project: c.id }); } catch (e) { alertSys(String(e)); }
  c.connected = false; c.busy = false; c.items = []; c.tools.clear(); c.tasks.clear();
  persist(c);
  showChat();
  push(c, { k: "sys", text: "New session. Your next message starts a fresh Claude Code session for this project." });
  renderProjects();
};

/* ================= settings (app-wide) ================= */
let settings = {};
async function openSettings() {
  settings = await invoke("get_settings");
  $("sClaude").value = settings.claudePath || "";
  $("sMode").value = settings.permissionMode || "manual";
  $("sModel").value = settings.model || "";
  $("settings").hidden = false;
  $("sMode").focus();
}
const closeSettings = () => ($("settings").hidden = true);
$("settingsBtn").onclick = openSettings;
$("sCancel").onclick = closeSettings;
$("sDetect").onclick = async () => {
  $("sClaude").value = (await invoke("detect_claude")) || "";
  if (!$("sClaude").value) $("sClaude").placeholder = "claude.exe not found on PATH";
};
$("settingsForm").addEventListener("submit", async (e) => {
  e.preventDefault();
  try {
    const changed = await invoke("save_settings", { claudePath: $("sClaude").value, permissionMode: $("sMode").value, model: $("sModel").value });
    appModel = $("sModel").value;
    closeSettings();
    if (changed) for (const c of chats.values()) {
      if (!c.connected && !c.busy) continue;
      c.connected = false; expirePending(c); setBusy(c, false);
      push(c, { k: "sys", text: "Settings changed. The next message starts a new Claude session." });
    }
    refreshStatus();
  } catch (err) { alertSys(String(err)); }
});

document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  if (!$("pmenu").hidden) closeMenu();
  else if (!$("projModal").hidden) closeProjectModal();
  else if (!$("settings").hidden) closeSettings();
  else if (!$("drawer").hidden) closeDrawer();
});

/* ================= start ================= */
(async function start() {
  catalog = await invoke("agent_catalog");
  appModel = (await invoke("get_settings")).model || "";
  await loadProjects();
  renderAll();
  if (!projects.length) openProjectModal();
  setInterval(() => { renderTop(); renderBoard(); }, 60_000); // keep "5m ago" fresh
  input.focus();
})();
