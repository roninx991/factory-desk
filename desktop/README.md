# Factory Desk

A Windows desktop app for the software factory. It shows the live board, lets you
read every job file, and has a chat window that drives Claude Code, so you never
need the terminal. Permission prompts show up in the chat as Allow / Deny cards.

**The factory comes with the app, and nothing is written into your project.** The
project only gets the factory's git branches and merge commits.

## Where things live

```
%LOCALAPPDATA%\dev.factorydesk.app\projects\<name>-<hash>\   one folder per project
  factory\          board.json, backlog.md, project.md, jobs\<job-id>\*.md
  worktrees\        the builder's git worktrees (branch factory/<job-id>)
  agents.json       the 7 agents, passed with --agents
  orchestrator.md   the orchestrator instructions, passed with --append-system-prompt-file
  allow-rules.json  your "Always allow" rules for this project
  settings.json     generated from those rules plus the context-folder rules, passed with --settings
%APPDATA%\dev.factorydesk.app\settings.json   the project list and app-wide settings (claude.exe, permissions, model)
```

If a project already has a `factory/` board from terminal use, it is imported once,
and the project's copy is left as it was.

## How it works

| Part | What it does |
|------|--------------|
| `src-tauri/src/kit.rs` | The skill and agents in `kit/factory/` are compiled into the app. For each project the app generates `agents.json` and `orchestrator.md`, filling in that project's app-data paths, and creates the starter files from `kit/`. |
| `src-tauri/src/board.rs` | Reads the board, the backlog and the job files from app data. Watches the folder with the OS file watcher and pushes debounced snapshots to the UI. Nothing polls. |
| `src-tauri/src/claude.rs` | Runs one long-lived `claude -p --input-format stream-json --output-format stream-json --permission-prompt-tool stdio` in your project. Background agents wake the orchestrator on their own, so the factory loop runs unattended. `can_use_tool` requests become Allow / Deny cards. The tool input stays in Rust, so the UI can only approve or reject it, never change it. |
| `src-tauri/src/settings.rs` | The project folder, the claude.exe path, the permission mode and the model. |
| `ui/` | Static HTML, CSS and JS with no build step: the board (with **+ Add** for backlog items), the file drawer, the chat and settings. |

- **Always allow** applies Claude's suggested rule to the running session and saves
  it in the project's app-data `settings.json`, never in your project.
- **bypassPermissions** is deliberately not offered as a permission mode.

## Build

Requires Rust (MSVC toolchain), the Visual Studio 2022 C++ Build Tools, and `cargo install tauri-cli --version "^2"`.

```
cd desktop/src-tauri
cargo test                    # unit tests
cargo tauri dev               # run from source
cargo tauri build             # → target/release/bundle/nsis/Factory Desk_0.1.0_x64-setup.exe
```

The installer is a per-user NSIS setup and needs no admin rights. It adds a Start
menu entry and an uninstaller in Apps & features. The uninstaller can also delete the
app data. It installs WebView2 if it's missing, which is never the case on Windows 11.

## Use

1. Create a project with **+ New** in the Projects pane on the left. Give it a name,
   and pick the folder the agents should work in. It can be any codebase, or an empty
   folder. You can create as many projects as you like.
   - Each project has its own board, backlog, chat and Claude session.
   - Sessions run side by side, so a job keeps going while you look at another
     project.
   - The pane shows a pulsing dot while Claude works, an amber badge when actions
     wait for your approval, and a red badge for jobs that need a human.
   - **⋯** renames a project, or removes it from the list. Removing keeps its board
     in app data, so adding the same folder again brings it back.
   - The first job profiles the codebase (language, test command, conventions). The
     orchestrator asks before running `git init` or committing.
   - **Context folders (read-only)**, in the New/Edit project dialog, are extra
     folders the agents may read but never change: shared libraries, docs, a sibling
     service. The agents still work only in the project folder. This is enforced in
     three layers:
     1. Every agent's instructions list the folders as read-only.
     2. Generated permission rules allow `Read`, and deny `Edit`, `Write` and
        `NotebookEdit` there. Deny rules win over every permission mode.
     3. The folders are never added as working directories, so a Bash command that
        touches one needs your approval in the manual and acceptEdits modes. Its
        card is marked with a ⚠ warning. In auto mode, Claude's classifier can
        approve Bash on its own, so use manual or acceptEdits if context must stay
        untouched.

     Rule paths use Claude Code's absolute form, `//c/Users/…/**`.
   - **Models**, in the New/Edit project dialog, sets the model for each stage:
     orchestrator, spec writer, builder, the four reviewers and approver. Choose
     Default, Fable, Opus, Sonnet or Haiku.
     - "Default" keeps the agent's built-in model, or for the orchestrator, the
       app-wide **Default orchestrator model** in Settings.
     - Fable needs usage credits on some plans. Without them, that agent fails and
       the chat says so.
     - Changing models regenerates the project's agents and restarts its session.
2. Add features with **+ Add** in the Backlog column. Then press **▶ Next from
   backlog**, or type `/factory <feature>` in the chat.
3. Approve or deny the actions Claude asks to run. Cards that need a human have
   **Approve & merge** and **Rework…** buttons.
4. Click any card to read its spec, build log, reviews and decision. The open file
   updates live as agents write it.
