# Mnemosyne × Eclipse MAT: prompt pack

Checked against `bballer03/mnemosyne` at `0ca7df7` (v0.6.1), `eclipse-mat/mat` at `1b5ccaf` and `morluto/rea` at `bc0a1e7`.

## How to use it

Put the repos side by side, and put `ledger.csv` in Mnemosyne:

```
work/
  mnemosyne/      your repo   → docs/parity/ledger.csv goes here
  mat/            git clone https://github.com/eclipse-mat/mat
```

| Prompt | Where | When |
|---|---|---|
| 1 Setup | Claude Code, in `mnemosyne/` | Once |
| 2 Spec | Claude Code, new session | Start of each phase, from phase 1 |
| 3 Design | Claude, using Claude Design | Once, any time before phase 2 |
| 4 Build | Claude Code, new session every time | Repeat until the phase is empty |
| 5 Gate | Claude Code, new session | End of each phase |
| 6 Reset | Claude Code | Only when it drifts |

Order: `1 → 4 (phase 0) → 5 → 2 → 4 (phase 1) → 5 → 2 → 4 (phase 2) → 5 …`

Start a new session for every build prompt. The repo holds the memory, so a long chat isn't needed and is where agents get confused.

### Phases

| Phase | Result |
|---|---|
| 0 Truth | The numbers match MAT |
| 1 Engine | Compact indexed heap, one query registry |
| 2 Workbench | New UI with histogram, dominators, objects and paths |
| 3 Leaks | Leak suspects, top consumers, reports |
| 4 Java | Threads, collections, strings, references, finalizers |
| 5 Power | OQL, compare, export |
| 6 AI | AI and MCP moved onto the new engine, old code deleted |

---

## Prompt 1: Setup (once)

```text
You are taking over Mnemosyne, a Rust JVM heap dump analyzer. Goal: match
Eclipse MAT's non-AI capabilities, with a much better UI, and keep
Mnemosyne's AI/MCP advantage. MAT's source is in ../mat.

This session changes documents and process only. Write no feature code.

WHAT IS ALREADY KNOWN (check each one yourself before relying on it)
A. core/src/hprof/binary_parser.rs, resolve_layout(): superclass fields are
   put first. HPROF stores the object's own class first, then superclasses.
   So inherited classes such as ArrayList decode wrongly.
B. ClassInfo.static_references is filled in and never read. Objects held by
   a static field are reported as unreachable.
   On a small live dump, 213,680 of 235,124 objects were called unreachable.
   Fixing A and B together brought that to 1,670.
C. gc-path invents a path (build_synthetic_path) when it cannot find one.
D. Shallow sizes ignore array headers, alignment and compressed references.
E. All 467 core unit tests pass with either field order in A, so passing
   tests do not show that the numbers are right.
F. ui/src/app/router.tsx stacks four panels above every page, and its comment
   says global navigation was avoided because it broke tests. There is no
   context menu and no virtualized table in ui/src.
G. The repo tracks about 2.3 MB of markdown, with overlapping status in
   STATUS.md, docs/roadmap.md, docs/product/ and docs/evidence/.

DO THIS
1. Create branch parity/phase-0.
2. Reproduce A to D. Write a small Java program (static linked list, static
   ArrayList, static HashMap, weak references), dump it with
   jmap -dump:live, and compare with jmap -histo:live. Correct the notes in
   docs/parity/ledger.csv if anything differs.
3. Create docs/parity/NOW.md, one page at most:
     Phase / Current row / Next three rows / Blocked / Last session (3 lines)
4. Move old plans, milestone designs, evidence and roadmap files to
   docs/archive/. Replace STATUS.md with a short pointer to
   docs/parity/NOW.md and ledger.csv. Keep README, ARCHITECTURE, CHANGELOG,
   CONTRIBUTING and the user guides where they are. Fix or delete scripts and
   tests that only check the old documents.
5. Add the RULES block below to CLAUDE.md, at the top. CLAUDE.md also has a
   GitNexus section that makes an impact tool compulsory. If that tool is
   installed and its index is current, keep the section. Otherwise remove it.
   Reduce .github/agents, .github/prompts and .superpowers to what is really
   used, so there is one process and not three.
6. Write docs/parity/KEEP-OR-SCRAP.md: a table of every core module, CLI
   command, MCP tool and UI feature with keep / rewrite / scrap and a
   one-line reason. Default to scrap for: synthetic GC paths, heuristic leak
   fallback, the stacked panels, perspective presets, duplicate pages, and
   the current snapshot cache once the index exists. Default to keep for:
   ci-check, flame graphs, object diff, MCP, Tauri host, AI sessions.

Then stop and show me KEEP-OR-SCRAP.md and the proposed-drop rows. Delete no
source code until I approve.

--- RULES block for CLAUDE.md ---
# Working rules

Sources of truth, in order: docs/parity/ledger.csv (what is done),
docs/parity/NOW.md (what is next), docs/parity/specs/ (how MAT behaves),
docs/parity/design/ (how it looks). Ignore docs/archive.

Row status:
- todo: not started
- doing: being worked on. Only one row at a time
- built: code exists, proof missing
- verified: proof exists, and the evidence column says where
- later / dropped: only I set these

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

Stop and ask me when: a row needs a product decision, two attempts at the same
problem have failed, a change would break the CLI or MCP interface, or the row
turns out to be much bigger than it looked (split it first).
--- end ---
```

---

## Prompt 2: Spec (start of each phase, from phase 1)

```text
Load the reverse-engineer-anything (REA) skill. This session studies MAT and
writes behaviour notes. Write no product code.

MAT's full source is in ../mat, and REA's own instructions say to use normal
repository tools for complete source. So read the source and the help files
directly. Use REA only where a question depends on the shipped MAT build, for
example when a release jar behaves differently from the source.
Keep REA's habit of labelling evidence: observed / derived / inferred.

Read docs/parity/NOW.md and the ledger rows for the current phase.

For each row (group rows that share code), write
docs/parity/specs/<id>-<name>.md, at most about one page:
1. What question the user is answering with this feature
2. Input: what it accepts (one object, a set, a class, the whole heap)
3. Arguments with defaults
4. Output: columns, tree levels, sorting, totals, number formats
5. Rules and edge cases, in your own words. For algorithms, describe the
   method and its published name, not the code
6. What the user can do next from a result row
7. How to get MAT's answer headless, with the exact command
8. Acceptance cases: dump, query and expected numbers, taken by running MAT
9. What we will do better than MAT
10. Source: MAT file and help page for each rule, with the evidence label

Where to look:
- Queries: plugins/org.eclipse.mat.api/src/org/eclipse/mat/inspections and
  .../internal/snapshot/inspections. @CommandName, @Argument and
  annotations.properties give names, arguments and categories
- Engine: plugins/org.eclipse.mat.parser and org.eclipse.mat.hprof
- Selection model: IContextObject, IContextObjectSet, IHeapObjectArgument
- UI: plugins/org.eclipse.mat.ui, in snapshot/panes and snapshot/views
- User help: plugins/org.eclipse.mat.ui.help (concepts, reference, tasks)

Do not paste MAT code or help text into the notes.

Finish by listing: rows whose size is wrong and should be split, missing rows,
rows not worth building, and questions for me. Update the ledger and NOW.md,
commit, then stop.
```

---

## Prompt 3: Design (Claude, with Claude Design)

Attach two or three screenshots of the current Mnemosyne UI, so it can see what to leave behind.

```text
Use Claude Design. Design the desktop workbench for Mnemosyne, a JVM heap dump
analyzer built with Tauri and React. The user is a backend engineer with an
out-of-memory incident and a dump of 500 MB to 10 GB. They want to know what
is holding the memory, and why.

THE PROBLEM TODAY
At 1440x900, four stacked panels and a large page title fill the screen, and
not one row of the class histogram is visible. The user moves between separate
pages, and loses context each time. There is no right-click menu.

THE CORE IDEA
Every row in every table stands for a set of objects. Select any row and run
any analysis on it. The result opens as a new tab that remembers where it came
from. All screens are this one idea.

LAYOUT
- One slim top bar: dump name, heap size, object count, search, open another
- Result tabs under it, with the trail that led to the current tab
- Main area: a dense table or tree, starting high on the screen
- Right: inspector that follows the selection (class, address, fields,
  statics, class hierarchy, value preview). Resizable and collapsible
- AI panel: closed by default, shares the right side, talks about the current
  selection, and links each statement to a row
- Bottom status bar: rows shown, selected count and total size, running task
  with cancel

STYLE
A precise engineering tool. Data first, 24 to 28 px rows, tabular numbers
aligned right, monospace for class names and addresses. Dim the package and
emphasise the class name. Small inline bars for share of heap. Light and dark
themes with equal care. One accent colour. Colour otherwise carries meaning
only. No hero titles, no cards inside cards, no glow, no gradients. Do not
imitate Eclipse, and use no MAT icons.

START WITH THIS
Show two different directions for one screen: the workbench with the histogram
open, a filter typed in, three rows selected and the inspector filled. Wait for
me to choose. Then design the rest in the chosen direction.

SCREENS
1. Start: recent dumps, drop a file, parsing progress with stage and cancel
2. Overview: heap facts, biggest objects, top suspects, clear next steps
3. Histogram: group by class / package / superclass / class loader, filter row,
   totals row, retained size not yet calculated versus calculated
4. Right-click menu on a selected row, with its submenus: list objects, paths
   to GC roots, merge paths, dominators, retained set, collections, copy
5. Dominator tree, three levels open, with share-of-heap bars
6. Incoming and outgoing references as an expandable tree
7. Path to GC roots, and merged paths for many objects
8. Leak suspects: plain statement, the evidence under it, and the path
9. Threads: stack frames with their local objects
10. OQL editor with completion, an error shown in place, and results
11. Compare two dumps: what grew, with difference and percentage
12. Command palette, and the argument dialog generated from a query's inputs
13. States: empty, no match, calculating, cancelled, too large, not available

CONTENT
Use believable JVM data: java.lang.String, byte[], java.util.HashMap$Node,
com.acme.orders.OrderCache. Include very long class names, ten-digit counts and
trees twelve levels deep, because the layout has to survive them.

ALSO DELIVER
Design tokens for both themes, table and tree row specs, a keyboard shortcut
list, and how it behaves at 1280 px and at 2560 px wide.
```

When it's finished, save the exported screens in `docs/parity/design/` and put the tokens, row specs and shortcuts in `docs/parity/design/README.md`. Build sessions read that folder.

---

## Prompt 4: Build (repeat, new session every time)

```text
Continue the MAT parity work. One ledger row this session, or one small group
that shares the same code.

1. Read CLAUDE.md, docs/parity/NOW.md, the current row in
   docs/parity/ledger.csv, its spec in docs/parity/specs/, and for UI rows
   docs/parity/design/. Read nothing in docs/archive.
2. Tell me in five lines or fewer: the row, what will be true when it is done,
   which files change, and what you will delete. Then go on without waiting,
   unless a stop rule in CLAUDE.md applies.
3. Set the row to doing.
4. Write the failing check first: a harness comparison with MAT for engine
   rows, a browser test for UI rows.
5. Build it. Delete the code it replaces in the same change.
6. Prove it as CLAUDE.md defines proof. For UI, open your screenshot and
   compare it with the design. Fix what does not match.
7. Run the full Rust and UI test suites.
8. Update the ledger row (status, evidence, notes) and NOW.md. Commit with the
   row id in the message.
9. Stop. Report: what works now, the proof, what is still wrong, next row.

If you cannot prove it, the status is built, and say what is missing.
Do not start another row.
```

**Phase 0.** There are no specs yet, so add this line:

```text
Phase 0 has no spec files: use the ledger notes and the HPROF format
description, and you may read MAT source for facts. Do the rows in this order:
P0-03, P0-04, P0-01, P0-02, then the rest. For P0-03, install the MAT release
and use its headless mode, for example
ParseHeapDump.sh <dump> -command=histogram -format=csv -unzip org.eclipse.mat.api:query
and check that MAT's row limit is not hiding rows.
```

**Phase 1.** Add this line:

```text
Before P1-01, write a one-page decision note on the index layout with two
options and measured memory on a 1 GB dump. Wait for my choice. Target: peak
memory no higher than MAT's on the same dump, and a reopened dump usable
within two seconds.
```

**Phase 2.** Add this line:

```text
Build the new workbench in ui/src/workbench beside the old UI, and run it
through the local server mode (P1-10) on a real dump. Do P2-01, P2-02 and P2-03
first: every later screen uses them. Switch the default when P2-01 to P2-19 are
verified, then delete the old routes and their tests.
```

---

## Prompt 5: Gate (end of each phase, new session)

```text
You are reviewing work you did not write. Try to prove that this phase is not
finished. Change no product code.

1. For every row marked verified in this phase, run its evidence again from a
   clean build with an empty cache. Any row that fails goes back to built, with
   the reason in notes.
2. Generate one new dump that no test has used, and compare it with MAT.
3. For UI phases, use the running app on a real dump and answer this without
   help: "What holds the most memory, and which GC root keeps it alive?"
   Record every step, and every place where you got stuck.
4. Look for results that are invented, rounded or silently cut off, and for
   code that was replaced but not deleted.
5. Check that no MAT code or text was copied.
6. Measure parse time and peak memory against MAT on the same machine.

Report: verified / sent back / missing, the three worst problems, and GO or
NO-GO. On GO, set NOW.md to the next phase and open a pull request for this
one. On NO-GO, put the fixes at the top of NOW.md.
```

---

## Prompt 6: Reset (when it drifts)

```text
Stop. You have drifted from the ledger row.

List what you changed in this session and sort it: needed for the current row /
useful but another row / not needed. Keep the first group. Turn the second into
ledger rows and park that code on a separate branch. For the third, show me the
list before you revert it.
Re-read CLAUDE.md and NOW.md, state the current row in one sentence, and
continue with that row only.
```
