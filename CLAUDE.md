# CLAUDE.md — Rules for this repo

You are building SysMon, a fast desktop app in Rust for Linux (Zorin OS, Ubuntu, Debian): a disk
space analyser with a treemap (like WizTree) plus a hardware monitor (like HWMonitor).
The owner does not program; you write all the code.
Read `ARCHITECTURE.md`, `ROADMAP.md` and `NOTES.md` before every session.
`Projekt-Leitfaden.md` (German) is the owner's general guide; this file is the project's version of it.

## Workflow
- Work phase by phase from `ROADMAP.md`. Never start phase N+1 while phase N's acceptance
  criteria are unmet.
- Small, logical commits (Conventional Commits: `feat:`, `fix:`, `refactor:`, `test:`, `docs:`).
  Never commit a half-finished state.
- Before every commit `scripts/check.sh` must pass (formatter, clippy with warnings as errors, all tests).
- Look at a screenshot of every visible UI change before committing it (how: `README.md`, "For developers").
- At the end of each phase: tick the boxes in `ROADMAP.md`, add a short entry to `NOTES.md`
  (what was built, decisions, known issues), push.
- Only ask the owner when a decision is irreversible (file format, licence, public API), costs
  money, or something is truly blocking. Offer 2–4 options, the recommendation first. Otherwise
  decide and record it in `NOTES.md`.
- Agents: `planner` plans non-trivial tasks; always one `code-reviewer` after every change;
  all three reviewers (`team-review` skill) only when the owner asks; `coder-a` + `coder-b`
  (`pair-coding` skill) only for very big and difficult tasks.
- Fix real review findings at once, with a test, as their own `fix:` commit.
- Explain user-visible results in plain language (what to click to test it).

## Git
- Each session works on its own branch. `main` only after the owner's explicit OK.
- Never force-push, never rewrite other people's commits. Merge on conflicts.
- Never commit secrets (`.env`, keys).

## Hard rules: the user's files and the system
1. **Never delete permanently.** The only destructive action is "move to trash", and only after a
   confirmation dialog that shows the full path. Never call `remove_file` or `remove_dir` on user files.
2. **Scanning only reads.** It never follows symbolic links and never leaves the chosen file
   system unless the user picks another one.
3. **No root.** The app runs as a normal user. An unreadable folder or sensor is counted or left
   out, never a crash. `pkexec` only after a click of the user and for one task: the updater
   (see the guide, section 7), raising a priority, starting and stopping services, saving the memory of one
   of the user's own programs.
4. **Never block the window.** Scanning and sensor reading run on their own threads.
5. **Never invent a value.** A sensor that is missing shows as missing, not as 0.
6. Paths go to other programs as separate arguments, never through a shell.

## Code conventions
- The Rust version is pinned in `rust-toolchain.toml`.
- Crate boundaries as in `ARCHITECTURE.md`; `sysmon-scan` and `sysmon-sensors` never depend on
  `sysmon-app` or `egui`.
- Parsers are pure functions `&str -> value`, tested with real sample strings from `/proc` and `/sys`.
- The UI never changes data directly; it emits an `Action` that one central place applies.
- Errors: `thiserror` in libraries, `anyhow` only in `sysmon-app`. No crashes on bad input.
- Public items get doc comments. No dead code, no commented-out code. No `unsafe`.
- IDs are typed (newtypes), never raw indices across crate boundaries.

## Tests
- Every feature has a test that would fail if the code were wrong.
- No flaky tests: no `sleep`, no real network, no wall-clock assertions.
- Performance questions are answered by measuring, in tests marked `#[ignore]`.

## Documentation
- Keep README / ARCHITECTURE / ROADMAP / NOTES current, in the same commit as the code.
  Every non-code folder has a short `README.md`.
- Documentation, comments and code in English, short sentences. Answers to the owner in German,
  in plain words ("Klicke auf …, dann siehst du …").
