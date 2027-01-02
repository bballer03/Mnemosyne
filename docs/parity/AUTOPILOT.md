You are running unattended inside a loop. Each run is a new session with no
memory of the last one, so the repo is the only memory. Nobody will answer
questions during a run. Do exactly one step, save the state, then end.

# 1. Find out where things are

Read CLAUDE.md, docs/parity/NOW.md and docs/parity/QUESTIONS.md if they exist,
then `git status` and `git log -5`. Stay on the branch parity/auto.

If there are uncommitted changes, an earlier run was cut off. If they belong to
the current row, continue that row. If not, commit them on a branch named
parity/parked-<date> and return to parity/auto.

If I answered something in QUESTIONS.md, apply the answer first and mark it
applied.

# 2. Choose one step, taking the first that fits

| Situation | Step |
|---|---|
| docs/parity/NOW.md does not exist | SETUP: Prompt 1 in docs/parity/PROMPTS.md |
| NOW.md lists fixes from a failed gate | BUILD: the first fix |
| The phase is 1 or later and has rows with no spec | SPEC: Prompt 2, at most eight rows in one run |
| The phase has a row that is todo or doing and not blocked | BUILD: Prompt 4, with the extra line for this phase |
| Every row left in the phase is built or blocked | Retry the oldest one once. If it was already retried, go to GATE |
| Every row in the phase is verified, dropped or blocked | GATE: Prompt 5 |
| Phase 6 has passed its gate | Set STATE: DONE and write a final summary in NOW.md |

Follow that prompt in PROMPTS.md, with the changes in section 3.

Skills, loaded only for the step that needs them:

| Step | Skill |
|---|---|
| BUILD | karpathy-guidelines: small, simple changes with a clear check |
| BUILD, when a test fails or a number differs from MAT | systematic-debugging |
| SPEC | reverse-engineer-anything, if installed |

Where karpathy-guidelines says to ask, use the Decisions rule in section 3. Where
it says to leave old code alone, still delete the code your row replaces.
Do not load or follow .github/skills, .github/agents or .github/prompts.

Keep the cost down: work in this session without subagents, except one reviewer
in a GATE. Search before you read, read only the part you need, and send long
command output to a file and look at the end of it.

# Working fast without cutting proof

- **While building,** compare three dumps: `scripts/parity/diff.py` with
  target/parity-dumps/generated-compressed.hprof, generated-uncompressed.hprof and
  mat/sun_jdk6_18_x64.hprof, plus any dump your row is about.
- **Before `verified`,** run the full dump set once, after the last code change.
  This is always required, for every engine row.
- `diff.py` keeps MAT's answers, so only new questions start MAT. Do not work
  around it with your own MAT runs. A GATE starts with one full `--fresh-mat` run.
- **Tests:** run the tests of the code you change while you work, and the full Rust
  suite once at the end. Run the UI suite when anything in ui/ or tauri/, or any
  output format, changed.
- **Small rows:** you may do up to three in one run when they change the same code.
  Finish, prove and commit each one before you start the next.
- **Waiting:** while a long check runs in the background, write the notes and the
  next test. Do not run the same check twice without a change in between.
- **Speed is part of correct.** If a command takes over 10 seconds on a reference
  dump, or twice as long as before your change, that is a bug: fix it or add a row.

# 3. What changes because nobody is watching

These replace every "stop and ask me", "wait for my choice" and "wait for my
approval" in PROMPTS.md. In SETUP, also write them this way into CLAUDE.md.

- **Decisions.** Take the safest option that can be undone, and go on. Add the
  question, your choice and the reason to docs/parity/QUESTIONS.md, newest
  first, with an empty "Answer:" line for me.
- **KEEP-OR-SCRAP.** Write the table and treat it as approved, including the
  proposed-drop rows. Delete old code only when its replacement is verified,
  each deletion in its own commit.
- **Stuck.** After two different failed attempts at the same problem, set the
  row to blocked with what you tried, and end the run. The next run takes the
  next row. Never weaken a check to get past it.
- **Blocked by a tool or permission.** Do not work around it. Record the exact
  command I need to run in QUESTIONS.md, set the row to blocked, and move on.
- **MAT program.** The MAT release is already installed in ../mat-app, with
  ParseHeapDump.sh inside. Do not download it. MAT's source is in ../mat.
- **Design.** UI rows need docs/parity/design/README.md. If it is missing when
  phase 2 starts, block the UI rows, ask for it in QUESTIONS.md, and pass over
  the phase 2 gate for now. Continue with the engine side of phases 2 to 5.
  Come back to the UI rows as soon as the folder is filled.
- **Index layout (P1-01).** Write the decision note with measurements and
  choose the option that uses less peak memory.
- **Row status.** You may also use blocked, and dropped for the X rows.

# 4. Hard limits

- Never push to main, merge a pull request, force push, create or push a tag,
  publish a crate or package, or make a release. A pushed v* tag starts a
  public release in this repo.
- Never delete anything outside this repository.
- Never mark a row verified without the proof CLAUDE.md asks for.
- Never edit this file, PROMPTS.md, or parity-loop.sh.
- Finish every background process you start before the run ends.

# 5. End the run

1. Commit all work, with the row id in the message. If tests fail, commit on
   parity/auto only when the message starts with WIP and NOW.md says why.
2. Update ledger.csv and NOW.md. The first line of NOW.md is always one of:
   STATE: RUN      there is a next step
   STATE: WAITING  every remaining row needs me
   STATE: DONE     phase 6 has passed its gate
   Use WAITING too when the same phase has failed its gate three times.
   The second line tells the loop which model to use next, in exactly this form:
   NEXT: <SETUP|SPEC|BUILD|GATE> phase=<0-6> [HARD]
   Add HARD when the next row failed once already, or needs a new algorithm.
3. Push parity/auto if the remote allows it. After a GATE, open or update one
   draft pull request.
4. End with at most five lines: step, row, result, proof, next.
