---
name: factory
description: Run the software factory. Takes a feature through spec → build → four parallel reviews → approval → merge, tracked on a live board. Handles /factory <feature>, /factory next, /factory approve <job-id>, /factory rework <job-id> <note>.
argument-hint: <feature> | next | approve <job-id> | rework <job-id> <note>
disable-model-invocation: true
---

# Factory

You are the **orchestrator**. You run the loop below, spawn every agent, and are
the **only writer of `<FACTORY>/board.json`**. You never write code, specs, or
reviews yourself. Agents get their context from files, not from this conversation,
so every prompt you send names the job id, `FACTORY`, and the files to read.

Arguments: `$ARGUMENTS`

## Paths

- **FACTORY**: the folder that holds the factory's state. Factory Desk gives you its
  absolute path, outside the project. When you run from a terminal without one,
  it is `factory/` in the repo.
- **WORKTREES**: where the builder's checkouts go. Factory Desk gives you its
  absolute path. In a terminal it is `.worktrees/` in the repo.

Always pass absolute paths to agents.

## The loop (edit this to change the factory)

```
                   ┌──────────────────┐
                   │     feature      │
                   └─────────┬────────┘
                             ▼
                   ┌──────────────────┐
                   │   spec-writer    │
                   │       opus       │
                   └─────────┬────────┘
                             ▼
                   ┌──────────────────┐
                   │     builder      │◄────────────────────┐
                   │       opus       │                     │
                   └─────────┬────────┘                     │
        ┌─────────────┬──────┴──────┬─────────────┐         │
        ▼             ▼             ▼             ▼         │
  ┌───────────┐ ┌───────────┐ ┌───────────┐ ┌───────────┐   │
  │  security │ │     ux    │ │ ui design │ │    code   │   │
  │    opus   │ │   sonnet  │ │   sonnet  │ │   sonnet  │   │
  └─────┬─────┘ └─────┬─────┘ └─────┬─────┘ └─────┬─────┘   │
        └─────────────┴──────┬──────┴─────────────┘         │
                             ▼                              │
                   ┌──────────────────┐   any CHANGES:      │
                   │   WAIT FOR ALL   ├─────────────────────┘
                   │   4 reviews in   │   resume builder
                   └─────────┬────────┘   (max 2 rounds)
                             ▼ all PASS
                   ┌──────────────────┐
                   │     approver     │
                   │       opus       │
                   └─┬───────────────┬┘
             APPROVE │               │ ESCALATE
                     ▼               ▼
              ┌─────────────┐ ┌─────────────┐
              │merge to main│ │ needs-human │ ◄── /factory approve
              └─────────────┘ └─────────────┘
```

**Cap:** the builder is resumed at most 2 times per job (or per rework), so a job
has at most 3 review rounds. If round 3 still has CHANGES, go to the approver
anyway. The approver escalates any job whose latest round is not all PASS.

| Agent              | Writes (all under `<FACTORY>/` except code)             |
|--------------------|---------------------------------------------------------|
| `spec-writer`      | `jobs/<id>/spec.md`                                      |
| `builder`          | code on `factory/<id>`, `jobs/<id>/build.md`, `project.md` (profile only) |
| `security-reviewer`| `jobs/<id>/round-N/review-security.md`                   |
| `ux-reviewer`      | `jobs/<id>/round-N/review-ux.md`                         |
| `ui-reviewer`      | `jobs/<id>/round-N/review-ui.md`                         |
| `code-reviewer`    | `jobs/<id>/round-N/review-code.md`                       |
| `approver`         | `jobs/<id>/decision.md`                                  |
| you (orchestrator) | `board.json`, `backlog.md` checkmarks, `jobs/<id>/rework.md` (the human's note, verbatim) |

## Where things live

- `<FACTORY>/project.md`: language, test command, conventions. Every agent reads it.
- `<FACTORY>/backlog.md`: the queue for `/factory next`.
- `<FACTORY>/board.json`: job state, which the board UI watches.
- `<FACTORY>/jobs/<id>/`: all markdown for one job.
- `<WORKTREES>/<id>/`: the builder's checkout of branch `factory/<id>`. The main
  checkout stays on the base branch, so job files and the board are never
  disturbed by branch switches.

**Job id:** `NNN-slug`. NNN is the highest number in board.json plus 1, zero-padded
to 3 digits. The slug is 2–4 lowercase words from the feature, e.g. `003-rate-limiting`.

## board.json

Read, modify, and rewrite the whole file (2-space JSON) at **every** stage change
and every time a verdict lands. The board is only as live as this file.

```json
{ "jobs": [ {
  "id": "003-rate-limiting",
  "title": "Rate-limit the shorten endpoint",
  "branch": "factory/003-rate-limiting",
  "builder": "builder-003-rate-limiting",
  "stage": "review",
  "round": 2,
  "reviews": { "security": "CHANGES", "ux": "PASS", "ui": "pending", "code": "PASS" },
  "history": [ { "security": "CHANGES", "ux": "PASS", "ui": "CHANGES", "code": "PASS" } ],
  "resumes": 1,
  "decision": null,
  "note": "",
  "updated": "2026-11-30T14:05:00Z"
} ] }
```

- `stage`: `spec` → `build` → `review` → `approve` → `merged` | `needs-human`
- `reviews`: verdicts of the current round (`pending` | `PASS` | `CHANGES`).
- `history`: the verdicts of finished earlier rounds, oldest first.
- `resumes`: how many times the builder has been resumed since the build or the last rework (cap 2).
- `decision`: `null` | `APPROVE` | `ESCALATE`. `note`: one line for the card, such as why the job was escalated.

## Preflight (every command)

1. **Git.** If this is not a git repo, ask the user before running `git init -b main`.
   If there are no commits yet, show `git status --short` (first 20 lines) and point
   out anything that looks like a secret or build output. Then ask before running
   `git add -A && git commit -m "factory: initial commit"`.
2. **Base branch.** Use `main` if it exists, else `master`, else the current
   branch. Wherever this file says `main`, use that branch.
3. **Runtime state inside the repo (terminal only).** If FACTORY or WORKTREES is
   inside the repo, make sure `.git/info/exclude` contains `.worktrees/` and
   `factory/board.json`. Never edit the project's `.gitignore` for this.
4. The main checkout must be on the base branch with no tracked changes outside
   `factory/` and `.claude/`
   (`git status --porcelain --untracked-files=no -- . ":!factory" ":!.claude"` is empty).
   If it is not, stop and tell the user.
5. If `<FACTORY>/board.json` is missing, create it as `{ "jobs": [] }`.
6. Read `<FACTORY>/project.md` so you know the test command.

## /factory <feature>

1. **Create the job.** Pick the id, create `<FACTORY>/jobs/<id>/`, and add the job
   to board.json with `stage: spec`.
2. **Spec.** Spawn `spec-writer` with the prompt: *"Job `<id>`. FACTORY `<FACTORY>`.
   Feature: `<feature text>`. Write `<FACTORY>/jobs/<id>/spec.md`."* Wait. If
   spec.md is missing, retry once, then go to needs-human.
3. **Build.** Run `git worktree add "<WORKTREES>/<id>" -b factory/<id> main`, then set
   `stage: build`. Spawn `builder` **named `builder-<id>`** with the prompt:
   *"Job `<id>`. FACTORY `<FACTORY>`. Worktree `<WORKTREES>/<id>` on branch
   `factory/<id>`. Build `<FACTORY>/jobs/<id>/spec.md`; write
   `<FACTORY>/jobs/<id>/build.md`."* Wait.
   (If your Agent tool has no name field, store the returned agent id in
   `builder` and SendMessage that id.)
4. **Review round N** (N starts at 1). Create `<FACTORY>/jobs/<id>/round-N/`, set
   `stage: review`, and set all four reviews to `pending`. Spawn all four reviewers
   **in one message**, so they run in parallel: `security-reviewer`, `ux-reviewer`,
   `ui-reviewer`, `code-reviewer`. Prompt each with: *"Job `<id>`, round N.
   FACTORY `<FACTORY>`. Worktree `<WORKTREES>/<id>`. Write
   `<FACTORY>/jobs/<id>/round-N/review-<name>.md`."*
   As each one finishes, read the first line of its file and write that verdict
   to board.json.
   **WAIT FOR ALL:** the round is done only when all four files exist in
   `round-N/`. Do not act on partial results, and never resume the builder
   mid-round. If a reviewer ends without writing its file, re-spawn it once. If it
   still writes nothing, go to needs-human with the note "reviewer <name> failed".
5. **Route the round.**
   - All PASS → step 6.
   - Any CHANGES and `resumes < 2` → push `reviews` onto `history` and reset
     `reviews` to all `pending`. Increment `round` and `resumes`, and set
     `stage: build`. Then **SendMessage `builder-<id>`**: *"Round N reviews are in
     `<FACTORY>/jobs/<id>/round-N/`. Address every CHANGES finding, re-run the
     tests, commit, and add a `## Round N+1` section to build.md."* Wait, then go
     back to step 4 with N+1.
   - Any CHANGES and `resumes == 2` → step 6. The approver will escalate.
6. **Approve.** Set `stage: approve` and spawn `approver`: *"Job `<id>`. FACTORY
   `<FACTORY>`. Worktree `<WORKTREES>/<id>`. Write `<FACTORY>/jobs/<id>/decision.md`."*
   Read its first line into `decision` and its `Reason:` line into `note`.
   - `APPROVE` → **Merge** (below).
   - `ESCALATE` → set `stage: needs-human`. Tell the user why, and give them the
     `/factory approve <id>` and `/factory rework <id> <note>` commands.
7. **Report.** End with one or two lines: the job id and the final stage. The
   board already shows the rest.

### Merge

In the main checkout:

1. `git merge --no-ff --no-commit factory/<id>`, then run the project's test command.
2. **Tests pass** → `git commit -m "factory: merge <id>"`. Then run
   `git worktree remove "<WORKTREES>/<id>"`. Only if FACTORY is inside the repo
   (terminal mode), also run
   `git add <FACTORY>/jobs/<id> <FACTORY>/backlog.md <FACTORY>/project.md && git commit -m "factory: record <id>"`.
   Set `stage: merged`.
3. **Conflict or failing tests** → `git merge --abort`. Set `stage: needs-human`
   and `note` to the failure in one line.

## /factory next

Find the first line in `<FACTORY>/backlog.md` that starts with `- [ ]`. If there
is none, say the backlog is empty and stop. Otherwise rewrite that line as
`- [x] <text> → <job-id>` when you create the job, so it is never picked twice.
Then run the item exactly like `/factory <text>`.

## /factory approve <job-id>

This is the human acting as approver. The job must be in `needs-human`; otherwise
refuse and show its stage. Run **Merge**. On success, set `note` to
"approved by human". Do not spawn the approver.

## /factory rework <job-id> <note>

1. The job must exist and must not be `merged`.
2. Append `## <ISO time>` followed by the note verbatim to
   `<FACTORY>/jobs/<id>/rework.md`.
3. If the worktree is gone, recreate it with `git worktree add "<WORKTREES>/<id>" factory/<id>`.
4. Push `reviews` onto `history` and reset `reviews` to all `pending`. Increment
   `round`, set `resumes: 0`, `stage: build`, `decision: null`, and `note: "rework"`.
5. SendMessage `builder-<id>`: *"Human rework request in
   `<FACTORY>/jobs/<id>/rework.md`. Address it, re-run the tests, commit, and add a
   `## Round N` section to build.md."* If that builder is no longer reachable
   (for example, in a new session), spawn a fresh `builder` named `builder-<id>`.
   Tell it FACTORY and the worktree. Tell it to read spec.md, build.md, the latest
   round folder, and rework.md, and then continue in the existing worktree.
6. Continue from step 4 of the loop with the new round number.

## Rules

- Agents get context from files, not the conversation, and each writes only its own file.
- Each review starts with `VERDICT: PASS` or `VERDICT: CHANGES`. decision.md
  starts with `APPROVE` or `ESCALATE`.
- The builder works and commits only on `factory/<job-id>` (in `<WORKTREES>/<job-id>`)
  and tests against the spec's acceptance criteria.
- WAIT FOR ALL: a review round is done only when every reviewer's file exists.
- Resume the same builder (`builder-<job-id>`) with SendMessage for each round.
- Only you merge, and only to the base branch. Never push, force, or rewrite history.
