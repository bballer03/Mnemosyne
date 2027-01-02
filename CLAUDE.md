# Working rules

Sources of truth, in order: docs/parity/ledger.csv (what is done),
docs/parity/NOW.md (what is next), docs/parity/specs/ (how MAT behaves),
docs/parity/design/ (how it looks). Ignore docs/archive.

Row status:
- todo: not started
- doing: being worked on. Only one row at a time
- built: code exists, proof missing
- verified: proof exists, and the evidence column says where
- blocked: cannot go on; the notes say what was tried or what is needed
- later / dropped: only I set these (the X rows may be dropped)

Proof means:
- Engine rows: the diff harness shows Mnemosyne equal to MAT on every
  reference dump. Explain any difference in notes, with the cause.
- UI rows: a screenshot of the running app on a real dump, plus a browser
  test that uses the feature.
- Unit tests alone are never proof.

Always:
- Work on the row in NOW.md. New ideas become new ledger rows, not code.
- Make no new planning, status or evidence files. Update the two that exist.
- Show "not available" when a result cannot be computed. Never estimate or
  invent a result to fill a gap.
- An existing test is not a reason to keep a bad design. If a test only
  protects something we are replacing, replace the test and say so.
- No new AI features before phase 6. Just keep the existing ones compiling.
- New features read the heap only through the Snapshot API and appear only
  through the query registry, once phase 1 has built them.

Licence: Mnemosyne is Apache-2.0 and MAT is EPL-2.0. Learn behaviour from MAT,
then write our own code. Do not copy or translate MAT code, help text, icons
or messages. Build sessions do not open ../mat Java source: they use
docs/parity/specs/ and the MAT program itself. Do not commit MAT's test dumps.
(Phase 0 exception: it has no specs, so MAT source may be read for facts.)

Nobody is watching the run, so never stop to ask:
- Decisions (product choice, CLI or MCP interface change, a row much bigger
  than it looked): take the safest option that can be undone, and go on. Add
  the question, choice and reason to docs/parity/QUESTIONS.md, newest first,
  with an empty "Answer:" line. Split an oversized row first.
- KEEP-OR-SCRAP.md is treated as approved. Delete old code only when its
  replacement is verified, each deletion in its own commit.
- Stuck: after two different failed attempts at the same problem, set the row
  to blocked with what you tried, and end the run. Never weaken a check.
- Blocked by a tool or permission: do not work around it. Record the exact
  command I need to run in QUESTIONS.md, set the row to blocked, and move on.
- MAT is installed in ../mat-app (ParseHeapDump.sh); do not download it.
  MAT's source is in ../mat.
- UI rows need docs/parity/design/README.md. If it is missing, block the UI
  rows, ask for it in QUESTIONS.md, and continue with the engine rows.
- P1-01: write the decision note with measurements and choose the index
  layout that uses less peak memory.

Never push to main, merge a pull request, force push, create or push a tag (a
v* tag starts a public release), publish a crate or package, or make a release.
Never delete anything outside this repository.

## Gates

From owner note 2. For phases 1 to 5 these replace step 1 and step 6 of Prompt 5
and the --fresh-mat rule in AUTOPILOT.md. Steps 2 to 5 stay as they are.

- MAT's answers cannot change while the dump, the MAT build and the query are the
  same, so use the kept ones. Only the phase 6 gate asks MAT everything again.
- One clean build and one diff.py run of all reference dumps in each mode is the
  evidence for every row that names diff.py. Do not run it again row by row.
- Run other evidence (browser tests, cancel.py, progress.py, scripts in target/)
  once per script, and only for rows of this phase. Do not repeat comparisons
  with an old binary: they proved that a change was safe when it was made.
- Measure the 1 GB dump three times at most, and the 5 M object dump once, only
  when engine code changed since the last gate.
- Start the long runs in the background first. Review the code, look for invented
  or cut results and test the new dump while they run. Timings run alone.
- A gate after a NO-GO is a short one: review the commits since the last gate, run
  the evidence of the fixed rows and of rows whose code those commits changed, the
  test suites, and one diff.py run in each mode. Attack the fixed part and what
  is like it, so that the same kind of fault is not left somewhere else.
- When you find a fault, look for the same kind in the whole phase before you end,
  and list all of them, so that one fix round covers them.
- Aim for 75 minutes for a first gate and 30 for a short one. This is an aim for
  planning, not a reason to skip a check above or to call something proven.
- The phase 6 gate is a full one from a clean build and an empty cache, with
  --fresh-mat and the evidence of every row of every phase.
