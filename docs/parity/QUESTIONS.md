# Questions

Newest first. Write after "Answer:". The next run applies it.

## Q106 (2027-01-02) P2-31: where the name goes in `run` and MCP

Choice: `run` gets a last column `object_name` (empty if the object has none) in
every table with an `address` column, and the `run_*` MCP tools get
`object_names`, one entry (or null) per row. No other column changes. The name is
the object's text as it is, cut after 256 characters; MAT writes text outside
printable ASCII as \uXXXX and cuts that form. The loader at address 0 is
"<bootstrap>", as elsewhere in our output.
Reason: a script that reads columns by place keeps its places.
Answer:

## Q105 (2027-01-02) Gate 13: are MAT's object names part of phase 2?

Choice: yes, new row P2-31. MAT writes a thread's name beside it and the
phase 2 screens show none, which is what stopped the gate's walkthrough.
Answer:

## Owner note 4 (2027-01-02) Rows that the plan missed
**Question:** which old pages and platforms have no row yet?
Answer: Add these rows to the ledger, all with area ui so that loop A takes them,
then mark this applied. If a gate is running, add them after it. They are new
rows, not gate findings. No page in the old look may be left at the end.
Phase 3:
- P3-510 Start screen in the workbench style, at `/`: open a dump, recent dumps,
  progress and cancel while one opens, importing a JSON artifact, and clear errors.
  Target: docs/parity/design/Start.png and States.png.
Phase 4:
- P4-510 Flame graph as a workbench tab, opened from the palette and the row menu.
- P4-511 Policy check (ci-check) as a workbench tab: choose a policy file, see which
  rules pass or fail, and open the rows behind a failed rule.
- P4-512 What the old leak pages could do and the workbench cannot yet (explain,
  source map, fix): a place beside the selection, labelled as advice. Share parts
  with P6-02 and P6-03 and narrow those rows if this covers them.
- P4-513 CI builds and tests the workspace, session-ops and the desktop app on
  windows-latest. Watch for memory maps, replacing an index that is open, paths,
  temporary files and long names. Fix what fails, never skip a test to pass.
- P4-514 That CI job also uploads the unsigned portable Windows zip as a build
  artifact of the pull request, after starting the program once on the runner and
  opening a small dump with it. Do not publish a release and do not push a tag.
Phase 6:
- P6-05 also needs these to be done first, and then deletes `Old views`.
- P6-510 The owner tries the Windows zip on his own PC. Write the exact steps and
  where to download it in QUESTIONS.md. This row stays blocked until he answers.
For rows without a picture, follow design/README.md: shared table or tree, same
toolbar, same inspector, no new layout.
Applied 2027-01-02 (gate 13): rows P3-510, P4-510 to P4-514 and P6-510 added; P6-05 noted.

## Q104 (2027-01-02) P2-28: which merged paths are kept, and for how long

Choice: the session keeps the paths of the last search only, for its set and
exclusions, until another merge or until the dump or heap changes, also after
its tabs are closed (about 25 bytes for each object of the dump). Another
grouping of an older set searches again.
Reason: one slot has a fixed memory cost and needs no bookkeeping of tabs.

Answer:

## Q103 (2027-01-02) P2-27: the keys for a row that is not next to the selection

The design gives Up, Down, Shift and Ctrl+click, and no key for the last one.
Choice: Ctrl (Cmd) + Up/Down moves a cursor and leaves the selection; Space adds
the cursor's row or takes it out; Shift+Space adds the rows from the last
selected one, as Shift+click does. A plain arrow goes on from the cursor. The
cursor row has a 1 px accent outline while the table has the keys.
Reason: the usual list keys of desktop programs, and no key of the design's
table changes meaning. The overview table selects one row only, as its mouse does.

Answer:

## Q102 (2027-01-02) P2-29: a new query for the field names
Choice: a query `reference_fields <set>` (class, field, objects), which `run`,
MCP and the row menu therefore list too. It names the reference fields declared
by the set's classes and their superclasses, and the statics of class objects in
the set. It does not name `<class>`, `<super>`, `<classloader>` or array places,
which can still be typed.
Reason: a dialog can read the heap only through a query; removing it is easy.
Answer:

## Q101 (2027-01-02) P2-23: copy and save value — choices
Choices: (a) the values come from a new query, `object_values` (address, value,
bytes_hex), so `run` and MCP have it too, as new features go through the
registry. (b) "Value" is the text of strings and `char[]`, the number of a boxed
number, else `class @ address`. MAT also shows names for threads, class loaders
and some others; those are not done. (c) "OQL query" for several rows names
their classes; if that takes more than the set, their addresses, up to 1,000
objects and 8 classes, else the entry is off. (d) Values of up to 100,000
objects at once. (e) Saving is a browser download, as the other exports are. The
desktop (Tauri) window was not tried; if it ignores downloads, a native save
dialog is needed.
Reason: the smallest surface that meets the spec; each can be widened later.
Answer:

## Q100 (2027-01-02) P2-22: an object with two records of one type of GC root
MAT counts it twice: on sun_jdk6_18_x64.hprof its System Class total is 1143
and its JNI Global total 30, for 1076 and 24 objects. Mnemosyne counts each
object once under a type, as Q93 did for the dominator tree. diff.py checks that
MAT's totals are exactly its records and ours exactly the objects under them.
Also: type and class rows show shallow sizes (MAT leaves them empty), and MAT's
batch pages show only the top level, so the levels under it are compared with
what MAT's OQL says of each root object.
Choice: count objects. Reason: a doubled count is a wrong number.
Answer:

## Q99 (2027-01-02) P2-30: what "default screen" means, and which old pages stay
Choices: (a) `/` stays the start screen (open a dump or import a JSON artifact);
an opened heap goes to the workbench, which has "Open or close" and "Old views"
links back. An imported JSON artifact still goes to the dashboard, as the
workbench needs a heap.
(b) Only the old dominator page is deleted (P2-14 replaces it). A JSON artifact's
top dominators can no longer be browsed on a page of their own.
(c) The other old pages wait for P6-05, as their replacements are not verified:
dashboard (the only way to leak explain and fix), query console (P5-03), threads
(P4), artifact explorer (collection, string and classloader analyses, P4),
compare (P5-04), and the object inspector, which those pages link to by id.
Reason: deleting them now would take features away; a revert brings (b) back.
Answer:

## Q98 (2027-01-02) P2-20, P2-21: retained sets — choices
Choices: (a) `-xfile path` is read by the command line only. The UI, the local
server and MCP have no argument that reads a file, so none of them can be made
to show a file's lines in an error.
(b) An exclusion that names no class, or an address with no object, is an error
(MAT ignores it). A field name no object has is ignored, as MAT does.
(c) Field names are typed, not offered from the set's classes: that is the new
row P2-29.
Reason: the narrowest surface; each can be widened later.
Answer:

## Q97 (2027-01-02) P2-19: merged paths — how much MAT can confirm, and the look
Choices: (a) MAT's batch pages (text, HTML) show only the top rows of a merged
tree, in all three groupings. diff.py compares those exactly, and the length of
whole paths for sets of one object against MAT's `path2gc`. Rows further down are
not compared with MAT one by one (the P3-07 merged tree, which MAT does open,
uses the same breadth-first order). If you can open the MAT window, a look at a
few levels would close this.
(b) Merged paths are a result tab of their own with the shared tree and a
"Show as" switch, not the lower panel of design/Paths.png.
(c) Changing the grouping or the exclusions searches again (MAT keeps the paths
when only the grouping changes); the answers are the same.
(d) Rows that reach as many objects have no order in MAT; ours list them by
address, or by class name.
Reason: the shared tree already selects, copies and gives the row menu.
## QB12 (2027-01-02) P4-21, P4-22: what the installed MAT cannot say
(a) This MAT build has no sample_objects command (it is newer than the release).
Choices: wait for a newer MAT, or prove the sample from MAT's object lists and
sizes, sorted by the rule in the spec. Chosen: the second; the random sample is
only checked to be a repeatable subset (spec P4-21).
(b) MAT's select_objects_by_field stops with an error at a primitive in the middle
of a path, or a reference the dump does not hold. Choices: the same error, or skip
those and count them in the note. Chosen: skip and count.
Reason: nothing is invented, and both can be changed later.
Answer:

## QB11 (2027-01-02) P4-16: what the found strings look like
MAT's find_strings gives an object list, each row named with its text and
opening to its references. Mnemosyne's object lists have no text column (P4-501).
Choices: the plain object list, which shows no text, or a table with a `value`
column whose rows do not open. Chosen: the `value` column.
Reason: the text is what was searched for; the list can become a tree again once
every table names objects (P4-501). Also: MAT matches only the first 1024
characters of a text; Mnemosyne matches all of it, so it can find more.
Answer:

## QB10 (2027-01-02) P4-13, P4-14: where MAT refuses and Mnemosyne answers
MAT refuses `hash_set_values` of a CopyOnWriteArraySet, and fails on a list with
an element the dump does not hold. Choices: refuse as MAT does, or list what is
there. Chosen: list it (a set's values, and the held elements). Enum sets: as QB7.
Reason: the answer is real and complete for what the dump holds.
Answer:

## QB9 (2027-01-02) P4-18: waste in char arrays on JDK 9+ dumps
Strings of a JDK 9+ dump hold byte[] and do not share it. Choices: look for
waste in byte[] too, or keep MAT's char[] question and say "not available: the
Strings of this dump hold byte[]". Chosen: the second (spec P4-18).
Reason: substring copies there, so a byte[] answer would find nothing real; it
can be added later.
Answer:

## QB8 (2027-01-02) P4-15: MAT finds no constant arrays at all
This MAT build answers primitive_arrays_with_a_constant_value with 0 rows on
dumps that hold thousands of zero-filled arrays (it compares with an object
number). Choices: copy that, or list them. Chosen: list them, checked by an
independent reader of the dump file instead of MAT (spec P4-15).
Reason: an empty answer would be a made-up result.
Answer:

## QB7 (2027-01-02) P4-12: enum sets, and map order in hash_entries
(a) MAT's hash_entries lists every constant of a RegularEnumSet that holds the first one and
nothing of one that does not, whatever its bits say (sets with bits 7 and 3 show all three;
4, 6 and 2 show none). Choices: copy it, or list what the bits say. Chosen: the bits.
(b) With several classes MAT lists maps class by class; Mnemosyne in object order (spec).
Reason: (a) copying would show elements a set does not hold; diff.py checks these sets
against the bit field MAT reports. (b) only the order of maps differs.
Answer:

## QB6 (2027-01-02) P4-06 to P4-08: what the collection queries say, and where MAT is followed
Choices: (a) new queries `collections_grouped_by_size` and `collection_fill_ratio`
(flags `-segments=N`, `-collection`, `-size_attribute`, `-array_attribute`,
`-include_subclasses`). (b) Where MAT's answers show a quirk, Mnemosyne answers
as MAT does: a slot naming an object the dump does not hold counts, unless no
slot of the array names one it holds; the old ConcurrentHashMap counts as full.
(c) The range above the last one is "> 5.00" (MAT writes the largest double as
its bound). (d) Collections that cannot be read are counted in a note.
Reason: additions only; (b) keeps the numbers equal to MAT on every reference
dump, and both quirks can be changed alone if you want the raw counts.
Answer:

## Q96 (2027-01-02) merge of parity/b: two ways to write an argument's value
Both branches added arguments that take a value, written differently:
`immediate_dominators -skip X` and `path2gc -excludes X -numberOfPaths 5` (the
next argument), and `big_drops_in_dominator_tree -skip=X` and
`find_leaks -threshold=5` (joined by `=`).
Choice: the merge keeps both, each query as it was; the other form is refused
with a message that says how to write it.
Reason: scripts, tests and MCP already use both, and one form for all can still
be chosen later.
Answer:

## Q95 (2027-01-01) P2-17: the look of the paths view, and four differences from MAT
Choices: (a) paths are the shared tree with a bar below it (Find next path, how
many were found, what was left out), not the chain of dots in design/Paths.png:
the tree shows branching paths, and its rows select, copy and take the menu.
(b) In `-excludes`, `$` in a class name stands for itself, as everywhere else in
Mnemosyne; MAT reads it as a regex anchor, so there it needs `\$`. (c) The kind
of GC root is also said of the object asked about; MAT says it of path ends
only. (d) A run from a row or the palette starts with one path; `run` and MCP
default to 30, as MAT does. (e) Object lists and paths now name a thread's
stack references ("<Java Local>"), as MAT does.
(f) The G key runs MAT's default (weak, soft and phantom references excluded)
and the menu shows "G" beside that entry; design/Menu.png shows it beside
"With all references". The menu also has the spec's other presets (pairs, all
Reference subclasses), more than the picture.
Reason: (a) the spec asks for a tree; a chain view can be added over the same
rows if you want the picture exactly. (b) to (e): nothing shown is wrong or less.
Answer:

## Q94 (2027-01-01) P2-16: how a row's two sets are chosen
Choices: (a) a row of `immediate_dominators` stands for its dominators; its
dominated objects are the second set: `run --row N --dominated` (new option),
`"dominated": true` with `row` in the MCP tool, and in the UI a second menu
group. The groups are "Dominating objects" and "Dominated objects", as
"Dominators" is already the name of a menu category. (b) `-skip <regex>` is the
registry's first argument with a value; MCP takes it as a string `skip`.
Reason: additions only, nothing that worked before changes.
Answer:

## Q93 (2027-01-01) P2-15: one object given twice, and a typed query name
Choices: (a) where two values give the same object (an address and its class),
MAT's grouped dominator tree counts it twice, its ungrouped one once;
Mnemosyne counts it once in both, as its other object sets do. (b) In the
palette a query typed by its whole name now comes first: else "dominator_tree"
with a row selected ran `show_dominator_tree`.
Reason: (a) a doubled count is a wrong number; (b) smallest fix.
Answer:

## Q92 (2027-01-01) P2-14: what the grouped dominator tree does differently
Choices: (a) `dominator_tree` takes the flags `-by_class`, `-by_class_loader`
and `-by_package` (CLI and MCP); grouped rows have columns address, class (the
group's name), objects, shallow, retained, share. (b) MAT's class loader rows
are each one byte short (its four rows add up to less than its own heap size);
Mnemosyne shows the true sums. (c) The bootstrap loader is "<bootstrap>", as in
the histogram, not MAT's "<system class loader>". (d) A class under a package
opens to its objects, as one under a loader does. (e) A row under an array is
named `[i]` whatever the array's size (the spec says MAT stops at 512 bytes),
as the design shows. (f) The page shows the share with one decimal, as the
design and the other screens do; `run` has two, as the spec says. (g) The
design's "Hide below 0.1%" and "Export" are not built (no spec; export is
P2-23 or later).
Reason: spec and design with the smallest change; each is easy to change.
Answer:

## QB5 (2027-01-02) P4-06: collection layouts of IBM JVMs and of MAT's own classes
**Question:** MAT's table also reads IBM J9 class layouts and MAT's internal
collections. Do we need them?
**Choice:** no, HotSpot and OpenJDK layouts only. To undo, add rows to the table.
**Reason:** no reference dump has them, so they could not be proved equal to MAT.
Answer:

## QB4 (2027-01-01) P4-01 to P4-03: which stacks belong to a heap in a file of several
**Question:** on two-heaps.hprof, with the first heap read, MAT shows the stack of the
second dump (TwoHeaps.java line 26; the first dump was taken at line 19). Copy MAT?
**Choice:** no. We show the stack records read up to the chosen heap, as P1-12 does for
names. The harness allows this one line. To undo, let later records replace earlier
ones in `read_stack_frame` and `read_stack_trace` (`binary_parser.rs`).
**Reason:** MAT's line is from another moment than the objects shown with it.
Answer:

## QB3 (2027-01-01) P3-08: how the HTML report is asked for
**Question:** a report is a file, not a table of rows, so it does not fit a named
query. How should the CLI and MCP offer it?
**Choice:** a new command `mnemosyne html-report <dump> <suspects|overview|top_components>
-o FILE` (`--json` writes the same data as JSON), and a new MCP tool `html_report`
that returns the page as text and writes no file. Everything in the report comes
from named queries. Long tables show 100 rows, a tree level 25, six levels.
**Reason:** both only add something, so they are easy to undo.
Answer:

## QB2 (2027-01-01) P3-05, P3-06: MAT's `-aggressive` argument is left out
**Question:** the spec says that `aggressive` takes weakly held objects out of a component.
In the installed MAT it changes no number on any of 22 reference dumps, not even for a
component whose objects all have finalizers. Should we have it?
**Choice:** no such argument. To undo, add a flag to both queries in
`core/src/query/registry.rs` and pass it to `Report::new`.
**Reason:** there is no MAT answer to compare with, and our reading of the spec gave
numbers MAT does not.
Answer:

## QB1 (2027-01-01) The nested rows of big drops are not compared with MAT
**Question:** `big_drops_in_dominator_tree` is a tree, and MAT run headless prints
only its top rows. The top rows are equal on all 22 reference dumps with three
skip patterns. The rows under a drop rest on the spec's rule and a unit test. Is
P3-03 verified?
**Choice:** yes, verified, with the limit in the row's notes. To undo, set it to
built.
**Reason:** the rows under a drop come from the same walk as the top rows, on the
dominator tree that is already compared with MAT, and no headless way to get them
from MAT was found. To check by hand: run the query in MAT's window on
target/parity-dumps/leaky.hprof, open the first row, and compare.
## Q91 (2027-01-01) P2-13: the inspector's query
Choices: (a) a new registry query, `object_info <object>` (CLI `run` and an MCP
tool), which takes exactly one object and backs the inspector. (b) A class lists
no attributes: a HotSpot dump gives class objects no instance fields. (c) The
index format is now 9, to keep static field values, so saved indexes are made
again once. (d) The inspector shows the spec's four tabs; design/Main.png
stacks Fields, Statics and Class without tabs. Its "Show path to GC root" button
waits for the paths view (P2-17).
Reason: the inspector can only show what the registry gives; easy to change.
Answer:

## Q90 (2027-01-01) P2-10, P2-11: how reference trees open
Choices: (a) `list_objects` takes a new flag `-inbound` (CLI and MCP) instead of a
new query. (b) The menu offers "outgoing references" and "incoming references";
for exactly one object either opens the design's References tab with both. Enter
and an opened address still give a plain list (of outgoing references). (c) The
UI shows address with class in one "Object" column, which sorts and filters by
class; there is no address filter there. (d) The index format is now 8, to keep
static field names, so saved indexes are made again once.
Reason: spec and design with the smallest change; each is easy to change.
Answer:

## Q89 (2027-01-01) P2-07: what the overview leaves out or changes
Choices: (a) the workbench now opens on the overview; the histogram is a link on
it, not run at once. (b) Two new queries and MCP tools, `heap_dump_overview` and
`biggest_objects`. (c) "File" shows the file's name, not its full path: the host
keeps paths from the page on purpose. (d) "Taken" is in UTC, as the core has no
time zones. (e) The JVM is the version number only (`java.version`, else
`java.specification.version`, as MAT falls back), not MAT's three lines.
Reason: spec and design, with the smallest change; each is easy to change.
Answer:

## Q88 (2027-01-01) P2-05: queries that need objects, with nothing selected
The spec offers such a query only when the selection stands for an object, and
also asks for all queries in the palette. Choice: with nothing selected the
palette lists them under "Choose the objects first", and picking one opens the
argument dialog; the row menu is unchanged. Reason: else they are reachable only
by typing a command; the section is one line to remove.
Answer:

## Q87 (2027-01-01) P2-04: history place and closed results
The design shows no history and no back or forward. Choice: two arrow buttons
and a "History" menu at the left of the toolbar (keys Alt Left and Alt Right).
A closed tab keeps its result, so it opens again without a new run; one with
over 1,000,000 rows is dropped to give its memory back and is run again. Back
and forward pass over closed tabs. Reason: smallest addition to the drawn
shell; place, limit and rule are each easy to change.
Answer:

## Q86 (2026-12-31) P2-02: where the column filters go
The spec asks for a filter row under the header. With one, the first data row
starts at 172 px, over the 150 px the design allows. Choice: each column's filter
box sits inside its 28 px header cell, beside the name. Reason: one filter per
column stays, and the design's heights hold; a row of its own is easy to add back.
Answer:

## Q85 (2026-12-31) P2-01: Ctrl W in a browser
Chrome keeps Ctrl W to close its own tab, so a page in local server mode cannot
use it. Choice: the workbench closes a result tab on Ctrl W (works in the
desktop app) and also on Alt W. Reason: the design key stays, and there is a key
that works in the browser; easy to change.
Answer:

## Q84 (2026-12-31) P2-25 has no screen, and a huge object list costs 7.8 GB
**Question:** (a) P2-25 is a UI row with no screen of its own; can its screenshot
be of the app the browser test called from? (b) Its operations page the largest
result of the 1 GB dump in under 1 s, but making that result takes 9.9 s and
7.8 GB, as `run` always has. Keep P2-25 open for that?
**Choice:** (a) yes: the proof is the browser test comparing every answer with
the CLI, and the session tests. (b) no: split off as P2-26 (todo, phase 2).
**Reason:** the screens that show the results are rows of their own with their
own screenshots; the memory cost is in the registry's rows, a change of its own.
To undo, set P2-25 to built.
Answer:

## Q83 (2026-12-31) Phase 1 passes gate 12 with two speed and memory gaps
**Question:** all dumps equal MAT and the tests pass, but two things miss their
mark: (a) Ctrl-C while dominators are computed took 1.90 s once, over the 1 s
that scripts/parity/progress.py (row P1-13) allows; the next run took 0.06 s;
(b) with --keep-unreachable the parse of the 1 GB dump peaks at 1410 MB, MAT's
at 1243 MB. Keep phase 1 open for them?
**Choice:** no, GO. Both are phase 6 rows (P6-09, P6-10); progress.py is not
changed and P1-13 stays verified with the failure in its notes.
**Reason:** neither is a wrong number, crash, invented result, red CI or blocker
(owner note 1), and neither comes from the last change: the gate 11 build does
both. (a) is a kernel disk wait after the signal took effect. To undo, set P1-13
or P1-01 back to built and NEXT to `BUILD phase=1`.
Answer:

## Q82 (2026-12-31) Gate 11 is NO-GO; phase 1 has failed more than three times
**Question:** the fixes of gate 10 hold and all 23 reference dumps equal MAT, but
a new dump differs when unreachable objects are kept (not the default): MAT and
Mnemosyne make a different object the root of a cycle of garbage, so three class
retained sizes differ (P1-82). Fix it and gate again, or move it to phase 6 and
start phase 2?
**Choice:** stop and wait (STATE: WAITING), as the loop rules say for a phase
that has failed three times. To go on, answer "fix P1-82" or "move P1-82 to
phase 6", and set the first line of NOW.md to `STATE: RUN` (for the second, set
`NEXT:` to the phase 2 step).
**Reason:** your owner note 1 keeps a wrong number in the current phase. It was a
known gap (P0-12 notes: MAT's choice was not copied) that no dump had shown. My
advice: fix it, with one try at finding MAT's rule, then a short gate. If each
gate keeps finding one rare case, phase 6 is the place for the next ones.
Answer:
Applied 2026-12-31: your note in NOW.md ("if a gate failed, fix its findings
first") set STATE: RUN, so P1-82 was fixed and the short gate runs next.

## Q81 (2026-12-31) Gate 10 is NO-GO; phase 1 has failed more than three times
**Question:** all 22 dumps equal MAT and the fixes of gate 9 hold, but a new dump
showed that a class name with a letter outside the basic plane (U+1D518, for
example) is read wrong: a query by that name matches 0 of 700 objects (P1-79).
Fix it and gate again, or move it to a later phase and start phase 2?
**Choice:** stop and wait (STATE: WAITING), as the loop rules say for a phase
that has failed three times. To go on, answer "fix P1-79" or "move P1-79 to
phase 6", and set the first line of NOW.md to `STATE: RUN` (for the second, set
`NEXT:` to the phase 2 step).
**Reason:** a wrong answer keeps the row in phase 1 (owner note 1), and passing
the gate is not mine to decide. My advice: fix it (two places and a parse cache
version), then a short gate.
Answer:
Applied 2026-12-31: your note in NOW.md ("if a gate failed, fix its findings first")
set STATE: RUN, so P1-79 was fixed and the short gate runs next.

## Q80 (2026-12-31) The deep object diff.py checks on the long-chain dump
**Choice:** on a dump with the `Gate4$Ünïcode_Ωmega` chain, the deep object is
the node about 100 references down (101st largest retained size), as is already
done for `DumpSet$Node`, not the deepest one.
**Reason:** listing every whole path to find the deepest is tens of GB of output,
and MAT overflows its stack printing a path of 60000 objects. So that one path is
not compared with MAT. To undo, revert `CHAIN_CLASS` in `scripts/parity/diff.py`.
Answer:

## Q79 (2026-12-31) A flame graph holds at most 100000 frames (P1-76)
**Choice:** a larger `max_frames` is cut to 100000 without an error, for every
root. The CLI prints it, the MCP reply has `max_frames_cut_to`, and `not_shown`
counts the bytes left out.
**Reason:** a 22 MB dump with one long chain aborted the CLI. Same number and
behaviour as Q75 and Q77. To undo, revert the commit or change `FRAME_CEILING`.
Answer:

## Owner note 2 (2026-12-31) Reviews without repeated work
**Question:** how can a gate take less than 3.5 hours and still find real faults?
Answer: Copy the rules below into CLAUDE.md under "Gates", then mark this applied.
They replace step 1 and step 6 of Prompt 5 and the --fresh-mat rule in
AUTOPILOT.md for phases 1 to 5. Steps 2 to 5 stay as they are.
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
Applied 2026-12-31: copied into CLAUDE.md under "Gates". Gate 9 had already run in
full; the list of faults like its one is in NOW.md.

## Q78 (2026-12-31) Phase 1 has failed its gate three times
**Question:** gates 7, 8 and 9 were NO-GO, each on an abort from a very large
caller-sized number. Gate 9 found no wrong number: all 20 reference dumps, the
200 MB dump and a new one equal MAT. The one failure is `--max-frames
1000000000` on a gc-root-path flame graph of a 1 GB dump (P1-76). What now?
**Choice:** stop and wait (STATE: WAITING), as the loop rules say for a third
failed gate. To go on, either answer "fix P1-76 and run the gate again", or
"move it to a later phase and start phase 2".
**Reason:** the rule is yours, and passing the gate with a known crash would
weaken the check. My advice: fix it (one ceiling, small) and run the gate again.
Answer:
Applied 2026-12-31: your note in NOW.md ("if a gate failed, fix its findings
first") set STATE: RUN, so P1-76 was fixed and the gate runs again after P1-77.

## Q77 (2026-12-31) No list a caller sizes is longer than 100000 entries (P1-76)
**Choice:** a larger `top_n` or `max_paths`, or a threshold of 0, is cut to
100000 entries without an error; the answer says so and the totals count
everything. GC paths also hold at most 1000000 objects together. This covers
CLI, MCP and workflows. CLI `query` still writes every row.
**Reason:** the server aborted. Same number and behaviour as Q75. To undo,
revert the commit or change `LIST_CEILING`.
Answer:

## Q76 (2026-12-31) Rows with equal sort keys may come in another order than MAT's
**Question:** the gate 8 dump has two package groups with 500 objects each;
sorted by objects, MAT and Mnemosyne list them in opposite orders. Is that a
wrong number that phase 1 must fix?
**Choice:** no. Same rows and numbers; ties keep our own stable order (spec
P1-08). The harness compares by position, so it is row P6-07, not phase 1.
**Reason:** owner note 1 keeps in a phase only wrong numbers, crashes, invented
results, red CI and blockers.
Answer:

## Q75 (2026-12-31) An MCP reply holds at most 100000 rows (P1-64)
**Choice:** `limit` above 100000 is cut to 100000 in `query_heap` and every
`run_*` query, without an error; `truncated` or `more` says rows are left out.
`run_*` reads the rest with `offset`; `query_heap` has no paging, the CLI
`query` writes everything.
**Reason:** `limit` 1e9 on a 5 M object dump aborted the server. An answer that
says it is cut is safer than an error. To undo, revert the commit.
Answer:

## Owner note 1 (2026-12-30) Finish phase 1 and start the UI
**Question:** which rows must be done before phase 2?
Answer: None of the open ones. Run the phase 1 gate next, then start phase 2.
Move the other open phase 1 rows by changing only their phase column; keep the
ids, and lose none. A row that is already done stays where it is:
- P1-41 and P1-42: the phase of the first query or menu that needs them.
- P1-44: phase 2, or drop it when the new UI replaces that screen.
- P1-62: phase 2, before P2-17 (paths to GC roots). P1-65: phase 2.
- P1-64: phase 5. P1-50 and P1-63: phase 6.
- Any newer open phase 1 row: by the rule below.
From now on, in phases 1 to 5, a problem found while building or in a gate joins
the current phase only when a number is wrong, something crashes or does not
finish, a result is invented, CI is red, or the next phase cannot work without
it. Every other finding becomes a row in the later phase it fits, or in phase 6.
Gates and the proof for each row stay as strict as before.
Applied 2026-12-31: P1-41, P1-42 (first menu and overview that need them) and
P1-44 moved to phase 2, P1-71 to phase 5 (compare), P1-50 and P1-70 to phase 6.
P1-62 to P1-65 were already verified and stay. Phase 1 gate run next.

## Q74 (2026-12-31) Object diffs split from P1-68
**Choice:** P1-68 covers class diffs only (27.8 s to 8.9 s on a 1 GB dump
against itself); object diffs (32 s, 41 s with the leak cross-reference) are
P1-71. A class diff now reads both dumps at once, so the progress shown is the
first dump's.
**Reason:** object mode needs both dominator trees and its own matching pass, a
much bigger change. To undo, revert the commit.
Answer:

## Q73 (2026-12-30) Query replies are cut: 100 rows over MCP, 1000 in the desktop console (P1-64)
**Choice:** MCP `query_heap` takes an optional `limit` (default 100, as the
`run_*` queries); `total_matched` still counts every row and `truncated` says
rows are left out. The desktop and local server console is sent 1000 rows and a
note, "showing 1000 of N rows.". No paging; the CLI `query` writes everything.
**Reason:** `SELECT * FROM "java.lang.String"` on the 1 GB dump was one 260 MB
reply after 116 s with 8 GB of memory. To undo, revert the commit.
Answer:

## Q72 (2026-12-30) Only the CLI writes query rows as they are made (P1-59)
**Choice:** P1-59 is the CLI `query` command, where it was measured. MCP
`query_oql` and the desktop query still put every row in one reply; that is the
new row P1-64.
**Reason:** they cannot stream one JSON reply, so the fix is to cut their rows
with a total (as P1-48 did for `inspect`), which changes their interface. To
undo, drop P1-64.
Answer:

## Q71 (2026-12-30) Reference lists are cut to 100 by default; `inspect --all-references` (P1-48)
**Choice:** `inspect` (CLI, MCP `inspect_object`, desktop, the traverse-object-graph
workflow) lists the first 100 references out, referrers in (by object id) and
dominator children (by retained size), each beside a `*_total` count. Text output
says how many are shown. CLI `--all-references` writes everything. The desktop
`get_references`/`get_referrers` give 100 and `total`. MCP and the desktop have no
"all" option (OQL `inbounds`/`outbounds` lists all). The workflow's next step can
only choose from the listed ids.
**Reason:** a class object has one referrer per instance: 210 MB of output on the
1 GB dump. To undo, revert the commit.
Answer:

## Q70 (2026-12-30) P1-54 split: selects that read values or many columns
**Choice:** P1-54 is the cases it was measured on (ids, classes, `@gcRootPath`).
`SELECT @toString` over every object (14 s on the 1 GB dump) and four columns of
every object (11.5 s, 5.8 GB of memory) are the new row P1-59.
**Reason:** what is left is the cost of one row in memory per object and of
reading 5 M strings from the dump; getting under 10 s needs rows that stream or
are made in parallel, which changes how every query returns. To undo, merge the
rows back.
Answer:

## Q69 (2026-12-30) P1-52 split again: analyze first
**Choice:** P1-52 is now only cancel of the analyses that `analyze` and an
open from the UI run. Cancel of the other long operations is P1-57, progress is
P1-58.
**Reason:** the row held three pieces, and only the first was measured. To
undo, merge the rows back.
Answer:

## Q68 (2026-12-30) Progress and cancel over our line protocol (P1-46)
**Choice:** the server speaks its own one-line JSON, not full JSON-RPC, so it
takes MCP's names inside that: `params._meta.progressToken`,
`notifications/progress` and `notifications/cancelled` with `requestId`.
`progress` only numbers the notifications (no `total`), because each stage
counts from zero; the stage's `phase`, `completed`, `total` and `unit` are
beside it. A cancelled request still gets a response, with code
`operation_cancelled`, where MCP would send none. Requests are still answered
one at a time.
**Reason:** an addition only; a client that sends neither sees no change. A
response tells the client that the work has really stopped. To undo, revert the
commit.
Answer:

## Q67 (2026-12-30) P1-45 split again; the cancel handle belongs to the running thread
**Choice:** P1-45 is now cancel of a query on the desktop and local server
(the only hosts that can cancel one today). Named queries are P1-51, long
analyses and query progress P1-52, stale .tmp index files P1-53. The handle is
the existing observer, set for the thread by `operation::cancellable`; long
loops ask `stop_asked()` and end early, and `cancellable` drops what was made.
The spec says one handle "passed through the Snapshot API": it is not an
argument of the Snapshot methods, so no signature changes.
**Reason:** the row held four pieces, and passing a handle would change every
query function and caller. Loops must run on the thread that called
`cancellable`; all queries do. To undo, revert the commit.
Answer:

## Q66 (2026-12-30) Histogram grouping is three flags (P1-43)
**Choice:** `-by_superclass`, `-by_class_loader` and `-by_package` (MCP
booleans), at most one, where MAT has `-groupBy`. The columns stay `class`,
`objects`, `shallow_size`, so a group's name is in `class`. A package row is
named in full (`java.util`), MAT's bootstrap row is `<bootstrap>` here. A
superclass's own objects get no row of their own under it. `min_retained_size`
is "not available" with grouping, and a group row gives no OQL text.
**Reason:** named queries take on/off flags only; an addition. To undo, revert
the commit.
Answer:

## Q65 (2026-12-30) The triage workflow's fix step now says "not available" (P1-18)
**Choice:** `fix` and `propose_fix` give a patch only for a source file found
under the project root. The `triage_memory_leak` workflow has no project root
input, so its `propose_fix` step now returns no suggestion and `not_available`
with the reason. Adding the input is the new row P1-50.
**Reason:** its patch was a template for a file nobody had looked for. A new
step input changes the MCP interface, which is more than this row. To undo,
revert the commit.
Answer:

## Q64 (2026-12-30) Inbound arrays are built on first use, not at parse (P1-16)
**Choice:** the first question about inbounds makes one pass over all
references and keeps the arrays for the rest of the process (4 bytes per
reference and per object). Nothing is added to the parse or to the cache file.
The spec says "built once at parse", as MAT does. The object diff's field
signature still counts fields and elements only, not the class.
**Reason:** parse peak memory is within 4-16 MB of MAT's limit (P1-01), and
building them took no measurable time on the 1 GB dump (`inspect` 2.5 s). To
undo, call it from the parser.
Answer:

## Q63 (2026-12-30) Long `@gcRootPath` results are cut by default; `--full-paths` (P1-15)
**Choice:** in OQL results from `query`, MCP `query_heap` and the desktop, a
path of more than 60 objects is written as its first and last 30 around
`[K of N objects omitted]`, and a result with a path column stops taking rows at
6 MB of cell text. CLI and UI print a note; JSON has `total_matched`,
`truncated` and the new `paths_cut`. Paths of 60 objects or fewer are
unchanged. New CLI flag `query --full-paths` writes everything; MCP and the
desktop have no such option (`find_gc_path` gives one path whole). `WHERE` still
matches against the whole path.
**Reason:** `SELECT @gcRootPath FROM "*"` printed 3.2 GB. To undo, revert the
commit.
Answer:

## Q62 (2026-12-30) P1-13 split; `MNEMOSYNE_PROGRESS=json` for machine-readable progress
**Choice:** P1-13 is now progress and Ctrl-C for a parse from the CLI. Queries
are P1-45, MCP P1-46, the UI P1-47. The spinner on a terminal says the stage
and its percentage. With `MNEMOSYNE_PROGRESS=json` every event is a JSON line
on stderr (`phase`, `completed`, `total`, `unit`, `elapsedMs`); stdout is
unchanged. No new flag and no signal handler: Ctrl-C ends the process as
before. Stages after reading count steps, not objects.
**Reason:** the row was much bigger than it looked, and a variable is easy to
remove. To undo, revert the commit.
Answer:

## Q61 (2026-12-30) A file with several heaps opens at heap 1, `--heap-number` chooses (P1-12)
**Choice:** a new global CLI flag `--heap-number N` and the variable
`MNEMOSYNE_HEAP_NUMBER` (for `serve`, `mnemosyne-web` and the desktop app). The
choice holds for the whole process, so `diff` reads heap N of both files. With
`run`, give the flag before the query name. Without it heap 1 is read and a
note says what else the file holds; MAT instead refuses until told. A number
the file does not have is an error (MCP code `no_such_heap`). Each heap has its
own snapshot cache entry. The note is on stderr, in `analyze` provenance and in
MCP `run_*` results (`heap`).
**Reason:** an addition; files with one heap behave as before. To undo, revert
the commit.
Answer:

## Q60 (2026-12-30) Gzip dumps: field values come from an unpacked temporary file (P1-11)
**Choice:** the parse streams the `.gz`. The first question about field values
unpacks the whole dump into a file with no name in the snapshot cache folder
(`MNEMOSYNE_SNAPSHOT_DIR` or the user cache), which goes when the process ends.
It needs free disk space of the unpacked size and repeats in each process
(about 0.4 s per 200 MB). MAT instead keeps restart points in the stream; that
would need our own inflate state saving. Nothing is written beside the dump.
`--mode auto` still picks overview by the size of the file on disk, so a `.gz`
goes to overview later than its plain copy would.
**Reason:** small, exact and easy to replace. To undo, revert the commit.
Answer:

## Q59 (2026-12-30) Local server is its own binary, `mnemosyne-web` (P1-10)
**Choice:** not a `mnemosyne` subcommand: the CLI is published to crates.io and
the session crate it would need is not. Build and run:
`cargo build --manifest-path tauri/Cargo.toml -p mnemosyne-desktop-session --bin mnemosyne-web`,
then `tauri/target/debug/mnemosyne-web <dump>` from the repo root (UI built in
ui/dist). Limits in this mode: Open always opens the dump given at start; heap
and project paths outside its directory are refused; snapshots and workflows are
kept in a temporary directory for the run; there is no desktop log path. New UI
dev dependency `playwright-core`; its test needs Google Chrome and is not in CI.
**Reason:** an addition that changes no existing interface. To undo, revert the
commit (the desktop commands moved into the session crate in the same commit).
Answer:

## Q58 (2026-12-30) P1-09 split: sort, filter and totals now, histogram grouping later (P1-43)
**Choice:** P1-09 is sort, filter and totals. Grouping the histogram by
superclass, class loader or package is the new row P1-43: it needs rows of
groups that open into classes. Visible changes: `run` has `--sort` and
`--filter` and ends with a `Total:` line; the MCP query tools have `sort`,
`filter` and `totals`. As in MAT, a text filter matches anywhere in the value
and is case-sensitive. Unlike MAT, a bad filter is an error (MAT shows the
unfiltered table), and `!=` and `..` take no thousands separators. `--row`
picks from the sorted and filtered rows; the list it opens is not rearranged.
**Reason:** the row was too big for one step. To undo, revert the commit.
Answer:

## Q57 (2026-12-30) P1-08 split: table and tree now, other result kinds with their first query (P1-42)
**Choice:** P1-08 is typed columns, paging and tree levels. Text, named-property
and composite results are the new row P1-42: no query gives one yet. Visible
changes: `run dominator_tree` and `run_dominator_tree` have a `retained_share`
column; `run` gained `--expand`, `--offset` and `--limit` (default: every row,
as before); MCP gained `offset` and `expand`, and its `columns` are now
`{name, type, total}` objects instead of names.
**Reason:** a result type nothing produces cannot be proved against MAT. To
undo, revert the commit.
Answer:

## Q56 (2026-12-30) One MCP tool per named query (P1-07)
**Choice:** MCP gained `run_histogram`, `run_list_objects` and
`run_dominator_tree`, made from the query registry, with a category and typed
parameters in `list_tools`. That is the machine-readable schema; no new CLI
flag. They return at most `limit` rows (default 100) and always `total_rows`.
Preset menu entries are a new row (P1-41): no query has one yet and there is no
menu to show them. `query_heap` and the other tools are unchanged.
**Reason:** separate tools keep every parameter typed, and a heap can have
millions of rows. To undo, revert the commit.
Answer:

## Q55 (2026-12-30) `run dominator_tree` lists the top level only (P1-40)
**Choice:** P1-40 is split from P1-07. `run <dump> dominator_tree` lists every
object no other object dominates, with shallow and retained size, largest
first. It takes no objects. A row's children, the percentage column and paging
wait for P1-08. `run --help` is now made from the query declarations.
**Reason:** children and percentages need the tree and column types of P1-08.
To undo, revert the commit.
Answer:

## Q54 (2026-12-30) New command `run` for named queries (P1-38, P1-06)
**Choice:** P1-07 is split; its first part is built with P1-06. New CLI command
`mnemosyne run <dump> [--row N] <query> <values and -flags>` with the queries
`histogram` and `list_objects`. `query` stays OQL. A set of objects is a union:
an object named by two values counts once (MAT's histogram counts it twice).
`-retained` waits for P1-37, and the OQL text of a row for P1-39. No existing
command or output changed.
**Reason:** an object set cannot be compared with MAT without a command that
takes one. To undo, revert the commit.
Answer:

## Q53 (2026-12-30) Retained set of a set split from P1-04 (P1-37)
**Choice:** P1-04 is closed with the tree, the retained sizes and the order of
dominated objects. The exact retained set of several objects, and the lower-bound
size, moved to P1-37, to be built after P1-07 as a `show_retained_set` query.
Visible change: `inspect` and the library's `dominated_by` list dominated objects
largest retained first (by address before). The parse cache is schema version 6,
so older entries are parsed again.
**Reason:** nothing can show a retained set yet, so it could not be compared with
MAT, and new commands belong in the query registry.
Answer:

## Q52 (2026-12-30) Field values are always read from the dump (P1-03)
**Choice:** nothing keeps field values while parsing any more. They are read
from the dump file when asked. Interface changes:
- `--retain-field-data` (diff, inspect) is hidden, accepted and ignored.
- MCP tools no longer advertise `retain_field_data`; a call that sends it still
  works. `inspect` always shows an instance's fields, and the `full-fingerprint`
  diff no longer needs a flag (error `feature_unavailable_without_field_data` is
  gone).
- `has_field_data` is gone from snapshot info and manifests; the parse cache is
  schema version 5.
- The duplicate array report now reads every primitive array, not only `byte[]`
  and `char[]`, so it can list more groups.
- A value question on a dump that is gone or changed (size or time) answers
  "not available: dump file missing or changed".
The dump file is mapped while it is read. If another program cuts it short at
that moment, the process can crash.
**Reason:** the spec says no second parse and no flag. To undo, revert the P1-03
commit.
Answer:

## Q51 (2026-12-30) Inbound arrays moved from P1-01 to P1-16
**Choice:** P1-01 is closed without inbound reference arrays. P1-16
(`inbounds` without a scan per object) builds them. `Snapshot` gained
`class_of` and `reference_count`. No output change.
**Reason:** nothing reads inbound references yet, so they would only cost memory
and could not be proved.
Answer:

## Q50 (2026-12-30) `leaks` peak split from P1-01 (P1-35)
**Choice:** P1-35 brings `leaks` under MAT's peak (done). P1-01 keeps `analyze`
(1760 MB, MAT 1253) and the inbound arrays. `Snapshot` gained `shallow_size`.
No output change.
**Reason:** the analyses of `analyze` are a separate piece of work.
Answer:

## Q49 (2026-12-30) Column copies split from P1-01 (P1-34)
**Choice:** P1-34 sorts and removes objects without a second copy of each
column (done). P1-01 keeps the dominator step, the arrays on disk, the inbound
arrays and the peak target. No library or output change.
**Reason:** the rest of P1-01 is still more than one run.
Answer:

## Q48 (2026-12-30) Parsing now writes a scratch file in the cache directory (P1-33)
**Choice:** P1-33 is split from P1-01. After a parse, the object addresses,
shallow sizes, kinds and array lengths go to a file with no name in the snapshot
cache directory (`MNEMOSYNE_SNAPSHOT_DIR`, else the user cache directory) and
are mapped, so they take no memory in the dominator step. This also happens when
the parse is not cached. If the file cannot be written, they stay in memory.
`tempfile` became a runtime dependency of core.
**Reason:** layout B (Q39). The temporary directory is often held in memory, so
it is not used. To undo, remove the `spill` call in the parser.
Answer:

## Q47 (2026-12-30) Dominator work arrays split from P1-01 (P1-32)
**Choice:** P1-32 takes three arrays out of the dominator computation (done);
P1-01 keeps the arrays on disk, the inbound arrays and the peak target. No
library or output change.
**Reason:** the rest of P1-01 is still more than one run.
Answer:

## Q46 (2026-12-30) The dominator step split from P1-01 (P1-31)
**Choice:** P1-31 removes the second copies the dominator step held (done);
P1-01 keeps the arrays on disk, the inbound arrays and the peak target. This
changes library code: `DominatorTree::dominated_by` returns an iterator, not a
slice, and `Snapshot` gained `outgoing_slot` and `object_ids`. CLI, MCP and
desktop output is the same. The parse cache is schema version 4, so older
entries are parsed again.
**Reason:** the rest of P1-01 is still more than one run.
Answer:

## Q45 (2026-12-30) Smaller object columns split from P1-01 (P1-30)
**Choice:** P1-30 stores class, shallow size, array length and reference start
in 4 bytes (done). The parse cache is schema version 3: entries of version 2 are
parsed again. P1-01 keeps the dominator step, the arrays on disk, the inbound
arrays and the peak target.
**Reason:** the rest of P1-01 is still more than one run.
Answer:

## Q44 (2026-12-30) The parse cache changed format (P1-02)
**Choice:** the cache is now `<sha256>.mnidx`, mapped on reopen, in the same
directory as before. Old `.json` entries are not read, and the next save for the
same dump deletes its old one. Schema version 2. New crates: `memmap2`,
`bytemuck` (both can be used under Apache-2.0).
**Reason:** JSON must be read whole into memory. To undo, revert the P1-02 commit.
Not tried on Windows: there, saving over an index that another process has open
can report an error after the new file is in place.
Answer:

## Q43 (2026-12-30) Speed of analyze split from P1-01 (P1-28)
**Choice:** P1-28 moves grouped retained sizes to object numbers (done). P1-01
keeps the arrays on disk, the inbound arrays and the peak target.
**Reason:** the histogram took 9.7 of the 14 s on a 5 M object dump, and the rest
of P1-01 is still more than one run.
Answer:

## Q42 (2026-12-30) P1-01 split once more (P1-27)
**Choice:** P1-27 holds references as object numbers; P1-01 keeps the arrays on
disk (layout B), the inbound arrays and the peak target.
**Reason:** the rest of P1-01 is still more than one run, and the on-disk arrays
need 4-byte references first.
Answer:

## Q41 (2026-12-30) P1-01 split again, cache first (P1-25)
**Choice:** P1-25 writes the parse cache straight to disk (done), P1-26 holds
objects as arrays, and P1-01 then puts the arrays on disk (layout B, Q39).
The cache is now compact JSON, not indented.
**Reason:** the rest of P1-01 is more than one run, and the cache write was 2.5 GB
of the 3.8 GB peak on a 206 MB dump. P1-02 replaces the cache format.
Answer:

## Q40 (2026-12-30) The library no longer shows the parsed structures (P1-05)
**Choice:** `ObjectGraph`'s fields and reading methods are private to
`mnemosyne-core`. Other crates read through the `Snapshot` trait. This breaks
library code that used them; CLI, MCP and desktop behave as before.
**Reason:** the row asks for it, and P1-01 replaces these structures. To undo,
make the fields public again. The next release should say the library changed.
Answer:

## Q39 (2026-12-30) Index layout and the split of P1-01
**Choice:** layout B: the parser writes each index array to disk as soon as it
is made and reads it back only for the step that needs it (A keeps them all in
memory). P1-01 is split. P1-19 (dominator tree as arrays) is done first, then
P1-05 (Snapshot API, itself to be split) so that features stop using the object
hash map, then P1-01 puts layout B under that API.
**Measured** with a throwaway reader on a 1.09 GB dump (27.0 M objects, 46.0 M
references), peak resident memory: A 2209 MB, B 1312 MB, both 11 s. MAT
`ParseHeapDump.sh` on the same dump: 37 s, 1253 MB (`-Xmx1024m`). Today's build
needs 4.5 GB for a 206 MB dump (5 M objects), so it cannot open the 1 GB one here.
B is still 59 MB above MAT; its first pass alone takes 1033 MB with 24 bytes per
object it can give up.
**Reason:** CLAUDE.md asks for the lower peak. Replacing the hash map first
would touch about 500 uses twice.
Answer:

## Q38 (2026-12-30) Thread count column and template fixes (P1-17, P1-18)
**Choice:** head the thread column `Dominated Objects`, which is what it counts,
and keep the JSON keys `thread_local_count` and `thread_local_bytes`. `fix`
gives a template patch only when it found the source file under
`--project-root`, and uses the same default severity as `leaks`.
**Reason:** renaming the keys would break readers. A patch for a file that was
not found (today `java/lang/Class.java`) looks like a result and is not one.
Answer:

## Q37 (2026-12-30) A file with several heaps (P1-12)
**Choice:** keep opening it, read heap `#1` (as the diff harness does with MAT),
say that there are others and let the user pick another. MAT instead refuses
until a number is given.
**Reason:** a command that works today keeps working, and the output says what
was read.
Answer:

## Q36 (2026-12-30) Sixth phase 0 gate: NO-GO, the loop is waiting
**Question:** every other check passed, but `analyze` lists 12 of 5604 top-level
dominators in text, Markdown and TOON without saying the list is cut (P0-44 is
back to built). Fix it and pass phase 0 on its own proof, or fix it and run a
seventh gate?
**Choice:** stopped with STATE: WAITING, as the rule for a repeatedly failed
gate says. My recommendation: fix it (one line in three writers, with a test)
and pass phase 0 without another gate. The compared numbers have matched MAT on
every dump for the last gates; what is left is wording in text reports, which
phase 1's query registry replaces. To resume, write the answer and set NOW.md's
first line to `STATE: RUN`.
**Reason:** a list that looks complete is against the rules of this phase.
Status: no answer yet, but your note in NOW.md said to fix a failed gate's
findings first, so P0-44 is fixed and verified. The next step is gate 7, unless
you answer here that phase 0 passes on its own proof.
Answer: Fix P0-44 and prove it. Then pass phase 0 on its own proof, without a
seventh gate, set NOW.md to phase 1 and start it. If a gate is already done when
you read this, fix a wrong number, a crash or red CI first, and put its other
findings in rows of later phases. This is for phase 0 only: the gates of later
phases stay as they are.
Applied 2026-12-30: P0-44 was already verified (c722f68), gate 6 had no wrong
number or crash left, and its other findings are P1-18. Phase 0 is passed on its
own proof and NOW.md is at phase 1.

## Q35 (2026-12-29) What the class loader report lists (P0-54)
**Choice:** every live loader, now also `<bootstrap>` (object id 0) and loaders
that defined no class. Neither can be a "potential leak". A name that one loader
defined several times stays out of `duplicate_classes`; it is in the new
`same_loader_duplicates`, and text outputs say how many there are. MCP
`detect_classloader_leaks` groups gain `class_count`.
**Reason:** MAT lists the same loaders. It also calls the repeated names
duplicates, but the JVM makes them itself (100 `LambdaForm$MH` on JDK 11), so a
CI rule on duplicates would fail on every such heap. Also: Q34 has no answer,
but your note in NOW.md said to fix the gate's finding first, so I did, and the
next step is one more gate. If you would rather pass phase 0 as it is, say so
in Q34.
Answer:

## Q34 (2026-12-29) Fifth phase 0 gate: NO-GO, the loop is waiting
**Question:** all phase 0 rows still pass and a new dump matches MAT, but
`analyze --classloaders` reports removed (unreachable) class loaders and can
call a class duplicated when only one copy is live (P0-54). Fix it and pass
phase 0 without a sixth gate, fix it and gate again, or move it to P4-04?
**Choice:** stopped with STATE: WAITING, as the rule for a repeatedly failed
gate says. My recommendation: fix P0-54 (small), then pass phase 0 on its own
proof. Each gate so far has found something new in outputs the diff harness
does not compare, so another full gate is likely to do so again. To resume,
write the answer and set NOW.md's first line to `STATE: RUN`.
**Reason:** a duplicate class that is not there points a user at a class loader
leak they do not have.
Answer:

## Q33 (2026-12-29) Label for the dominator count (P0-52)
**Choice:** text and Markdown say "(immediately dominates N objects)". In TOON
the key `descendants` is now `immediately_dominates`. JSON and MCP keep
`dominates`.
**Reason:** the number counts direct dominator children only. Keeping the old
key would keep the wrong label for TOON readers.
Answer:

## Q32 (2026-12-29) Fourth phase 0 gate: NO-GO, the loop is waiting
**Question:** the compared numbers match MAT on 18 reference dumps, but the gate
found a failing desktop test with red CI (P0-46, P0-25), a quadratic leak
report (P0-50), ordinary objects shown as strings (P0-51) and a wrong
"descendants" label (P0-52). Fix these and gate again, or pass phase 0 and move
some to later phases?
**Choice:** stopped with STATE: WAITING, because phase 0 has failed its gate
more than three times. My recommendation: fix all four (each is small), then
gate once more. To resume, write the answer and set NOW.md's first line to
`STATE: RUN`. **Reason:** red CI, a command that does not finish and invented
text are all against the rules of this phase.
Status: no answer yet, but your note in NOW.md says to fix a failed gate's
findings first, so the runs do that. P0-46 and P0-25 are fixed.
Answer:

## Q31 (2026-12-29) How a cut list gives its full length (P0-44, P0-48)
**Choice:** only additive JSON fields: `suspects_total` on each leak record
(so the bare arrays of `leaks` and MCP `detect_leaks` keep their shape),
`changed_class_total` and `class_diff_total` on a diff, and `added_total`,
`removed_total` and `retained_changed_total` in the object diff's `totals`.
Text, Markdown, HTML, TOON and the CLI tables say "Showing N of M". No list got
longer. A rule-based fix suggestion now has no `confidence` field.
**Reason:** wrapping the leak arrays in an object would break readers. The
template's percentage was a constant per severity.
Answer:

## Q30 (2026-12-29) Rule-based insights name no model (P0-46)
**Choice:** `model` and `confidence` are left out of insights JSON (CLI and MCP)
unless a provider wrote the answer. Text, Markdown, HTML and TOON say "Source:
built-in rules (no model)" (TOON key `source`, replacing `model` and
`confidence_pct`). Stub mode counts as rules.
**Reason:** no model ran, and the percentage came from a formula over the leak
count and temperature.
Answer:

## Q29 (2026-12-29) `changed_classes` in diff output (P0-45)
**Choice:** it now lists real classes with their shallow sizes, ten at most in
both modes (object mode gave five). Without an object graph it is `null` in
JSON and MCP, "not available" in text and TOON, instead of record tags.
**Reason:** an empty list would read as "nothing changed". A reader that needs
an array there has to handle `null`.
Answer:

## Q28 (2026-12-29) How the other formats show the flag reports (P0-43)
**Choice:** TOON, Markdown, HTML and `--format text -o` now write the threads,
strings, collections, duplicate arrays and top instances reports from their
serialized form: every field, exact byte numbers, stack traces as JSON in one
cell. Overview mode cannot build them and says so on stderr.
**Reason:** one writer shows every field of every report; layouts designed per
report belong to the query registry and the UI.
Answer:

## Q27 (2026-12-29) What a flame graph shows and leaves out (P0-42)
**Choice:** the dominator graph merges objects of one class under the same
parents and counts every object's own size. All three graphs now end with a
`<not shown>` frame, and their JSON has the new `heap_bytes` and `not_shown`.
Also: Q26 has no answer, but NOW.md was set to RUN with your note to fix the
gate findings first, so I took that as "fix them, then gate once more".
**Reason:** without the frame, a graph that leaves out small stacks looks like
the whole heap. Tools that read the folded text see one more line.
Answer:

## Q26 (2026-12-29) Third phase 0 gate: NO-GO, the loop is waiting
**Question:** the engine numbers match MAT, but commands the diff harness does
not compare still show wrong or cut output (P0-39 and P0-42 to P0-47). Fix
them and gate once more, or pass phase 0 and move them to later phases?
**Choice:** stopped with STATE: WAITING, as the rule for a third failed gate
says. My recommendation: fix them (they are small), then gate once more. To
resume, write the answer and set NOW.md's first line to `STATE: RUN` if your
loop does not start a run while it is WAITING. **Reason:** a flame graph that
loses 18% of the heap is a wrong number in the phase about right numbers.
Answer:

## Q25 (2026-12-29) `--by-referrer` counts class references (P0-38)
**Choice:** the ranking now counts the same references as the dominator tree and
MAT's inbounds: an instance counts for its class object too. Class objects of
common classes now lead the list. `inspect` and OQL `inbounds`/`outbounds` still
leave the class reference out (P1-16). **Reason:** the engine proof is equality
with MAT. It changes `referrer_report` values in CLI and MCP output; the fields
are the same.
Answer:

## Q24 (2026-12-29) Leak records: `instances` is now `retained_objects` (P0-37)
**Choice:** removed `instances` from leak records (CLI and MCP JSON, TOON,
tables) and added `retained_objects` and `object_id`. The first record of a class
keeps its old id, so `leak_id` policy rules still match; later records of the
class add `-2`, `-3`. **Reason:** the number was the size of one object's
retained set. A reader of `instances` now fails loudly instead of reading a wrong
meaning, and one id per record lets `explain` pick one. Which objects are
suspects is P3-01.
Answer:

## Q23 (2026-12-29) ConcurrentHashMap size differs from MAT (P0-36)
**Choice:** the size is `baseCount` plus `counterCells`, which is what `size()`
returns. MAT's collection queries read `baseCount` alone and show too few
entries for maps written by several threads. The collection report JSON (CLI and
MCP) gains `min_capacity` and `unread_collections`. **Reason:** the MAT number
is not the map's size; the new fields say what the other numbers leave out.
Answer:

## Q22 (2026-12-29) Second phase 0 gate: NO-GO
**Choice:** wrong values that are shown today (collection report, leak record
counts, rounding to 0.00 MB), the `--by-referrer` hang and the failing harness
tests are phase 0 rows (P0-03, P0-36 to P0-39), by the rule of Q19. Leak
suspect choice, the class loader retained column and memory on large dumps are
left to P3-01, P4-04 and P1-01. **Reason:** they are redesigns that those rows
replace. A third failed gate stops the loop: if you would rather move these
findings to the later phases, say so here.
Answer:

## Q21 (2026-12-29) A leak_suspect rule that matches no suspect (P0-34)
**Choice:** it now fails as "retained size is not available: no leak suspect
matches"; before, it used 0. **Reason:** only some objects are listed as
suspects, so no match says nothing about their size. A CI policy that guards a
class with `op = "<"` now fails while that class is not a suspect; use
`scope = "class"` for a check that always has a number.
Answer:

## Q20 (2026-12-29) Long strings and large arrays (P0-32, P0-33)
**Choice:** `@toString` now cuts a string after 1024 characters and adds `...`,
as MAT does (before: 256 and `…`). The 1 MiB limit on keeping `byte[]` and
`char[]` contents is removed. **Reason:** it gives MAT's text, and string and
duplicate-array analysis no longer leave big ones out without saying so. It
changes CLI and MCP `query` output, and uses up to the size of those arrays in
extra memory; P1-01 decides how contents are kept.
Answer:

## Q19 (2026-12-29) Where the phase 0 gate findings go
**Choice:** wrong values (string decoding, large strings, a policy rule passing
on 0, harness gaps) are new phase 0 rows P0-32 to P0-35. OQL `dominators(x)`
meaning something else than in MAT is left to P5-02, and speed and memory on
large dumps to P1-01. **Reason:** phase 0 is about numbers being right; the
other two are already phase 5 and phase 1 work.
Answer:

## Q18 (2026-12-29) What a fingerprint's retained bytes count in object diff (P0-23)
**Choice:** `before_retained_bytes` and `after_retained_bytes` are now the
retained set of all objects with the fingerprint, not the sum over them.
**Reason:** nested objects were counted many times. `object_growth_threshold`
reads these values, so a CI policy can now give a different result.
Answer:

## Q17 (2026-12-29) A new report field for the top-level count (P0-22)
**Choice:** added `graph.dominator_root_count` to the analysis JSON (CLI and
MCP), absent without an object graph; the policy rule of the same name then
fails as "not available". **Reason:** the dominator list holds 12 entries, so
the count has to travel with it. A policy that passed below a small limit can
now fail, because real dumps have thousands of top-level objects.
Answer:

## Q16 (2026-12-29) Keeping unreachable objects in other commands (P0-21)
**Choice:** added `--keep-unreachable` to `leaks`, `gc-path`, `inspect` and
`query`, and `keep_unreachable` to their MCP tools. It cannot be combined with a
snapshot. The root added for kept objects is now reported as `unreachable`
instead of `unknown` (`@gcRootPath`, flame graphs, and a new policy root name).
**Reason:** it matches `analyze` and MAT, and only runs that ask for it change.
Answer:

## Q15 (2026-12-29) Heap size and object count without an object graph (P0-20)
**Choice:** `total_size_bytes` is now the used heap (MAT's number) and is
`null` when there is no object graph (`parse`, `parse_heap`, overview mode);
`delta_bytes` follows it. The file size moved to the new `file_size_bytes`.
The `total_bytes` and `total_instances` policy rules now fail as "not
available" in overview mode (which `auto` picks above 4 GiB), and overview's
`total_instances` is renamed `total_object_records`. **Reason:** file size and
record counts are not MAT's numbers. A CI policy that used these rules in
overview mode now fails; run it with `--mode deep`.
Answer:

## Q14 (2026-12-29) What `retained_size` with `scope = "class"` counts (P0-18)
**Choice:** it is now the retained set of all instances of the class (MAT's
number), not the sum of the leak suspects of that class. A `class_pattern` that
matches several classes now fails with "not available", as does a dump with no
object graph; both used to give a number. Row P1-14 computes the pattern case.
**Reason:** retained sizes of different classes overlap and cannot be added.
This can change the result of an existing CI policy.
Answer:

## Q13 (2026-12-29) The report's dominator list is now top level only (P0-17)
**Choice:** kept the list at 12 entries and kept the `immediate_dominator`
field, which is now always `null`. **Reason:** removing the field or changing
the length would break readers of the JSON for no gain. A policy with
`dominator_root_count` below 12 can now fail where it passed, because nested
entries no longer take up places in the list; the true count is P0-22.
Answer:

## Q12 (2026-12-29) A file with two heap dumps (P0-14)
**Choice:** every command reads the first heap dump and logs a warning; the
reports do not say so and there is no option to read the second. **Reason:** it
is what MAT does with `#1` (see Q7). Before this, two of these files gave no
graph at all. A report field or a flag can be added later.
Answer:

## Q11 (2026-12-29) Removing unreachable objects (P0-12)
**Choice:** every command now removes them from its results, as MAT does. The
option to keep them is `analyze --keep-unreachable` and `keep_unreachable` on
MCP `analyze_heap` only; such a run uses no snapshot. Parser tests and one
fixture that had no usable GC root were changed to match. **Reason:** removal
is what MAT reports; other commands can get the option later (P0-21) without
breaking anything. This changes CLI and MCP results and adds one flag.
Answer:

## Q10 (2026-12-29) Snapshots from another build (P0-11)
**Choice:** a cached snapshot written by different parser or graph code is
ignored by auto-discovery and refused by `--snapshot`, `snapshot load` and the
MCP equivalents with the existing `snapshot_schema_mismatch` (exit 11).
`snapshot list` still shows it, so it can be removed. So every upgrade drops
saved snapshots. **Reason:** the alternative is reporting old wrong numbers.
Answer:

## Q9 (2026-12-29) What "objects" means, and what `parse` shows (P0-09)
**Choice:** the object count is the reachable objects, class objects included
(MAT's number). `parse` and `parse_heap` build no graph, so `total_objects` is
now `null` ("not available") there, and `delta_objects` is `null` when a dump
gives no graph. A policy rule on total instances fails in that case instead of
passing unchecked. **Reason:** the old number was the count of HPROF records.
This changes CLI and MCP output.
Answer:

## Q8 (2026-12-29) What a dump with no object graph returns (P0-08)
`leaks`, `explain`, `chat`, `fix`, `detect_leaks` and `create_ai_session` used to
answer with leaks guessed from record statistics. **Choice:** they now fail with
"leak suspects are not available"; `analyze` still succeeds, with no leaks and a
note saying why. `gc-path` also fails (exit 8) instead of inventing a path, and
no longer stops at depth 6 by default. **Reason:** an empty list would read as
"no leaks", and CLAUDE.md forbids guessing.
Answer:

## Q7 (2026-12-29) Dumps that hold two heap snapshots
MAT refuses three of its test dumps unless told which heap snapshot to read.
**Choice:** the harness compares against the first (`#1`). **Reason:** it is
the plain default and one constant in `scripts/parity/diff.py` changes it. What
Mnemosyne itself should do with such files is decided in P0-14.
Answer:

## Q6 (2026-12-29) What proves the harness row (P0-03)
The harness cannot show "equal" until the P0 fixes land. **Choice:** marked it
verified on a real run, with MAT's numbers cross-checked against
`jmap -histo:live` (Node, HashMap$Node and Object[] equal; byte[] and String
within 0.2%; int[] differs, 519 in MAT against 1147 in jmap, cause not checked).
**Reason:** its job is to report differences correctly. It is a one-line revert.
Answer:

## Q5 (2026-12-29) Eclipse workspace left in the repo root
An untracked `workspace/` folder (56 bytes, from a MAT run before this loop) was
in the tree. **Choice:** committed to branch `parity/parked-2026-12-29` (local,
not pushed), as the loop rule says. Delete the branch if you do not want it.
Answer:

## Q4 (2026-12-29) Old agent process files
**Choice:** deleted `.github/agents`, `.github/prompts`, `.github/skills` and
`.superpowers/`, shortened AGENTS.md and copilot-instructions.md to point at
CLAUDE.md, and removed the GitNexus section (the tool has no index for this
clone). **Reason:** one process, not three. All of it is in git history.
Answer:

## Q3 (2026-12-29) Branch name
Prompt 1 asks for branch `parity/phase-0`; the loop says stay on `parity/auto`.
**Choice:** `parity/auto`. **Reason:** the loop rule is the newer instruction.
Answer:

## Q2 (2026-12-29) Proposed-drop rows X-01 to X-06
**Choice:** marked dropped, as the unattended rule says to treat the table as
approved. Set any row back to todo to revive it.
Answer:

## Q1 (2026-12-29) KEEP-OR-SCRAP verdicts beyond the defaults
**Choice:** also scrap the plugin module, ArtifactExplorerPage,
SnapshotManagerPage and the guided-landing features (see KEEP-OR-SCRAP.md).
**Reason:** each duplicates the registry or the workbench. Nothing is deleted
until the replacement is verified, so changing a verdict is free until then.
Answer:
