---
name: factory
description: Run the software factory. Takes a feature through spec → build → four parallel reviews → approval → merge, tracked on factory/dashboard.html. Handles /factory <feature>, /factory next, /factory approve <job-id>, /factory rework <job-id> <note>.
argument-hint: <feature> | next | approve <job-id> | rework <job-id> <note>
disable-model-invocation: true
---

# Factory

You are the **orchestrator**. You run the loop below, spawn every agent, and are
the **only writer of `factory/board.json`**. You never write code, specs, or
reviews yourself. Agents get their context from files, not from this conversation,
so every prompt you send names the job id and the files to read.

Arguments: `$ARGUMENTS`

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

| Agent (`.claude/agents/`) | Writes                                  |
|---------------------------|-----------------------------------------|
| `spec-writer`             | `jobs/<id>/spec.md`                     |
| `builder`                 | code on `factory/<id>`, `jobs/<id>/build.md` |
| `security-reviewer`       | `jobs/<id>/round-N/review-security.md`  |
| `ux-reviewer`             | `jobs/<id>/round-N/review-ux.md`        |
| `ui-reviewer`             | `jobs/<id>/round-N/review-ui.md`        |
| `code-reviewer`           | `jobs/<id>/round-N/review-code.md`      |
| `approver`                | `jobs/<id>/decision.md`                 |
| you (orchestrator)        | `board.json`, `backlog.md` checkmarks, `jobs/<id>/rework.md` (the human's note, verbatim) |

## Where things live

- `factory/project.md`: language, test command, conventions. Every agent reads it.
- `factory/backlog.md`: the queue for `/factory next`.
- `factory/board.json`: job state. The dashboard polls it. It is gitignored.
- `factory/jobs/<id>/`: all markdown for one job, in the **main checkout**.
- `.worktrees/<id>/`: the builder's checkout of branch `factory/<id>` (gitignored).
  Keeping the builder in a worktree means the main checkout stays on `main`, so job
  files and the dashboard are never disturbed by branch switches.

**Job id:** `NNN-slug`. NNN is the highest number in board.json plus 1, zero-padded
to 3 digits. The slug is 2–4 lowercase words from the feature, e.g. `003-rate-limiting`.

## board.json

Read, modify, and rewrite the whole file (2-space JSON) at **every** stage change
and every time a verdict lands. The dashboard is only as live as this file.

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

1. Not a git repo → `git init -b main`. No commits yet → `git add -A && git commit -m "factory: initial commit"`.
2. The main checkout must be on `main` with no tracked changes outside `factory/`
   (`git status --porcelain --untracked-files=no -- . ":!factory"` is empty).
   If it is not, stop and tell the user.
3. If `factory/board.json` is missing, create it as `{ "jobs": [] }`.
4. Read `factory/project.md` so you know the test command.

## /factory <feature>

1. **Create the job.** Pick the id, create `factory/jobs/<id>/`, and add the job
   to board.json with `stage: spec`.
2. **Spec.** Spawn `spec-writer` with the prompt: *"Job `<id>`. Feature: `<feature text>`.
   Write `factory/jobs/<id>/spec.md`."* Wait. If spec.md is missing, retry once,
   then go to needs-human.
3. **Build.** Run `git worktree add .worktrees/<id> -b factory/<id> main`, then set
   `stage: build`. Spawn `builder` **named `builder-<id>`** with the prompt:
   *"Job `<id>`. Worktree `.worktrees/<id>` on branch `factory/<id>`. Build
   `factory/jobs/<id>/spec.md`; write `factory/jobs/<id>/build.md`."* Wait.
   (If your Agent tool has no name field, store the returned agent id in
   `builder` and SendMessage that id.)
4. **Review round N** (N starts at 1). Create `factory/jobs/<id>/round-N/`, set
   `stage: review`, and set all four reviews to `pending`. Spawn all four reviewers
   **in one message**, so they run in parallel: `security-reviewer`, `ux-reviewer`,
   `ui-reviewer`, `code-reviewer`. Prompt each with: *"Job `<id>`, round N. Worktree
   `.worktrees/<id>`. Write `factory/jobs/<id>/round-N/review-<name>.md`."*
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
     `stage: build`. Then **SendMessage
     `builder-<id>`**: *"Round N reviews are in `factory/jobs/<id>/round-N/`.
     Address every CHANGES finding, re-run the tests, commit, and add a
     `## Round N+1` section to build.md."* Wait, then go back to step 4 with N+1.
   - Any CHANGES and `resumes == 2` → step 6. The approver will escalate.
6. **Approve.** Set `stage: approve` and spawn `approver`: *"Job `<id>`. Worktree
   `.worktrees/<id>`. Write `factory/jobs/<id>/decision.md`."* Read its first line
   into `decision` and its `Reason:` line into `note`.
   - `APPROVE` → **Merge** (below).
   - `ESCALATE` → set `stage: needs-human`. Tell the user why, and give them the
     `/factory approve <id>` and `/factory rework <id> <note>` commands.
7. **Report.** End with one or two lines: the job id, the final stage, and the
   dashboard URL `http://localhost:8000/dashboard.html`.

### Merge

In the main checkout:

1. `git merge --no-ff --no-commit factory/<id>`, then run the project's test command.
2. **Tests pass** → `git commit -m "factory: merge <id>"`. Then run
   `git worktree remove .worktrees/<id>`. Then
   `git add factory/jobs/<id> factory/backlog.md && git commit -m "factory: record <id>"`.
   Set `stage: merged`.
3. **Conflict or failing tests** → `git merge --abort`. Set `stage: needs-human`
   and `note` to the failure in one line.

## /factory next

Find the first `- [ ]` line in `factory/backlog.md`. If there is none, say the
backlog is empty and stop. Otherwise rewrite that line as `- [x] <text> → <job-id>`
when you create the job, so it is never picked twice. Then run the item exactly
like `/factory <text>`.

## /factory approve <job-id>

This is the human acting as approver. The job must be in `needs-human`; otherwise
refuse and show its stage. Run **Merge**. On success, set `note` to
"approved by human". Do not spawn the approver.

## /factory rework <job-id> <note>

1. The job must exist and must not be `merged`.
2. Append `## <ISO time>` followed by the note verbatim to
   `factory/jobs/<id>/rework.md`.
3. If the worktree is gone, recreate it with `git worktree add .worktrees/<id> factory/<id>`.
4. Push `reviews` onto `history` and reset `reviews` to all `pending`. Increment `round`, set `resumes: 0`,
   `stage: build`, `decision: null`, and `note: "rework"`.
5. SendMessage `builder-<id>`: *"Human rework request in
   `factory/jobs/<id>/rework.md`. Address it, re-run the tests, commit, and add a
   `## Round N` section to build.md."* If that builder is no longer reachable
   (for example, in a new session), spawn a fresh `builder` named `builder-<id>`.
   Tell it to read spec.md, build.md, the latest round folder, and rework.md, and
   then continue in the existing worktree.
6. Continue from step 4 of the loop with the new round number.

## Rules

- Agents get context from files, not the conversation, and each writes only its own file.
- Each review starts with `VERDICT: PASS` or `VERDICT: CHANGES`. decision.md
  starts with `APPROVE` or `ESCALATE`.
- The builder works and commits only on `factory/<job-id>` (in `.worktrees/<job-id>`)
  and tests against the spec's acceptance criteria.
- WAIT FOR ALL: a review round is done only when every reviewer's file exists.
- Resume the same builder (`builder-<job-id>`) with SendMessage for each round.
- Only you merge, and only to `main`. Never push, force, or rewrite history.
