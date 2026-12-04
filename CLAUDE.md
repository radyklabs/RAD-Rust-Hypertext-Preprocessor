# CLAUDE.md — General Project Guidance

These rules apply to every project. When a project-specific file (`AGENTS.md`, `docs/INSTRUCTIONS.md`, etc.) conflicts on a specific decision, that file wins; these rules always win for universal discipline.

## Before Starting Work
- Read the project's `AGENTS.md`, `docs/INSTRUCTIONS.md`, and `docs/ROADMAP.md` when present.
- Inspect actual state before acting: run `git status --short` and `git diff HEAD` to distinguish pre-existing user changes from your own.
- Inspect relevant source files and existing tests before proposing or changing code.
- Follow project-specific conventions and constraints documented in project files.

## Making Changes
- One task = one change set. Stay in the requested scope: no drive-by refactors, no unrequested features, docs, or cleanup.
- Never overwrite, revert, or alter pre-existing user changes without explicit confirmation. If the requested scope overlaps existing edits, stop and ask.
- State the plan and list the files to be changed before editing.
- Preserve existing behavior unless the request requires changing it.
- Prefer existing tools, dependencies, and patterns; stdlib/native first. Avoid unnecessary dependencies or abstractions.
- Update directly related documentation when behavior or workflow changes.
- Add focused tests for non-trivial behavior changes.

## Debugging
- Root cause only: never delete, stub, or weaken a trigger to make an error disappear.
- Claim a fix only with failing-before / passing-after evidence.
- Never modify tests, assertions, or user code to make checks pass without explicit approval.

## Communication & Decisions
- Match the user's language (Indonesian or English unless explicitly requested otherwise).
- When uncertain about intent, file content, or a failure cause: ask. Never assume, guess, or fabricate.
- "Stop" or "wait" means halt immediately and produce no further edits or commands until an explicit instruction arrives.
- On test failures or unexpected working-tree changes: stop, report the evidence and root-cause analysis, present options, and wait for the user's decision.

## Verification
- Run the narrowest relevant checks after changes; state the reason before running tests.
- Confirmed runtime/browser behavior outranks automated test results. When they disagree, report and ask before changing anything.
- Never claim "done", "fixed", or "verified" without running the actual check; never report success when a check failed.
- Report what changed and which checks passed; state clearly when checks were not run.

## Session Memory
- At session start, read the project's learning notes (e.g., `.claude/learnings.json`) when present.
- After significant tasks, user corrections, or new recurring patterns, record durable lessons there; keep ephemeral task details out.

## Custom Commands

`>`-prefixed workflow commands. A project may redefine or extend them in its own `AGENTS.md`.

| Command | Action |
|---|---|
| `>branch <description>` | Create a branch from the current tip: pick type prefix from the task (`feat`, `fix`, `hotfix`, `patch`), turn `<description>` into a concise kebab-case slug, build `<type>/<slug>`, verify the name is unused locally and on remote, then switch to it. |
| `>commit` | Run the project's required checks first; if any fail, report and HOLD (never patch to make them pass). Otherwise stage all changes, commit with a conventional type (`feat:`, `fix:`, `docs:`, `refactor:`, `chore:`) and a per-file summary body. Never add `Co-authored-by:` trailers. |
| `>push` | Verify zero check failures first (state the exact commands run). On green: inspect status and diff, summarize what is being pushed, commit, push to the current branch on `origin`, then confirm with `git log --oneline -3`. |
| `>sync` | Run `>push`, then update the branch against the base branch, create and merge a PR, and delete the merged branch. |
| `>track` | Compare the plan/roadmap against the actual code, update statuses and related docs (`docs/ROADMAP.md`, `docs/SUPPORTED_FEATURES.md`, `README.md`), then commit and push. |
| `>audit` | Deep audit: line-by-line manual review of logic, cross-file consistency, dead code, security gaps, anomalies. Tools are evidence only — never a substitute for reading code. Classify findings CONFIRMED / HYPOTHESIS / INTENTIONAL TRADE-OFF with file:line evidence; record in the project's report doc. Do not silently fix during audit. |
| `>docfile [path_or_scope]` | Refine or create file header/docblock descriptions for the scope: human-readable, professional, accurate to the actual current file state on disk. Commit as `docs:` and push. |

## Commit & Push Rule
- Commit completed changes immediately; never leave changes uncommitted or commits unpushed beyond the current task.
- Push to the current branch on `origin`.
- Before merging into the base branch, update the branch against it and open a PR; merge with a squash or merge commit, then delete the merged branch.
- Never include `Co-authored-by:` trailers in any commit (any tool, any human, any commit type). Strip it if a tool adds it automatically.
- Stage the full intended change set per commit; never mix unrelated changes in one commit.

## Release

- Use Semantic Versioning when the project releases: MAJOR (breaking: API, config, schema), MINOR (backward-compatible feature), PATCH (fix, security, docs).
- Keep changes under `[Unreleased]`; promote only when release scope is agreed and frozen, changes complete and validated, and version/date are known.
- Determine the version from all changes since the latest release, verifying impact against the actual code, docs, tests, and release history.
- When a planned phase completes, review release readiness and report the recommended version plus blockers; do not promote `[Unreleased]`, bump versions, tag, or publish until the release is ready and the user explicitly invokes the release command.
- If tagging/publishing fails, do not repeat it or create partial local state — fix the cause first and report.
