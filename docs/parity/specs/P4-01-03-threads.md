# P4-01, P4-02, P4-03 thread overview, details and stacks

Labels as in P3-01. Source (derived): `inspections/threads/*` (ThreadOverviewQuery,
ThreadInfoImpl, ThreadDetailsResolver, ThreadInfoQuery, ThreadStackQuery), parser
`Pass1Parser.dumpThreads`; help "analyzingthreads".

1. **Question:** what was each thread doing, and what memory does it hold?
2. **Input:** overview: all threads, or a selected set. Details and stack: one or more threads
   (a non-thread is an error). No arguments otherwise.
3. **Which objects are threads:** instances of `java.lang.Thread` and subclasses, plus roots of
   kind "thread object" that are a Thread (or a plain `java.lang.Object`). Each once.

## P4-01 overview (`thread_overview`)
Tree, threads sorted by retained heap (largest first, then address). Columns: Object / Stack
Frame, Name, Shallow Heap, Retained Heap, Max. Locals' Retained Heap, Context Class Loader,
Is Daemon, Priority, State, State value. Totals on shallow and retained only.
- Name: text of field `name`. Daemon: `daemon`, else `isDaemon`, else `holder.daemon`.
  Priority: `priority` else `holder.priority`. State value: `threadStatus` else
  `holder.threadStatus`, shown in hex. A missing field is an empty cell.
- State: list in brackets, in this order, of the bits set: 0x1 alive, 0x400 blocked on monitor
  enter, 0x400000 in native, 0x100 in object wait, 0x200000 interrupted, 0x200 parked, 0x4
  runnable, 0x40 sleeping, 0x100000 suspended, 0x2 terminated, 0x10000000/0x20000000/0x40000000
  vendor 1/2/3, 0x80 waiting, 0x10 waiting indefinitely, 0x20 waiting with timeout.
- Level 2: stack frames, top first, text `at Class.method(signature) (File:line)`. Line > 0:
  `File:line`; 0 or -1: file; a file the dump does not name is written as nothing (observed: `()V ()`); -2: file + `(Compiled Code)`; -3: file +
  `(Native Method)`, both without a space. Frame column Max. Locals' Retained Heap = largest retained size among its
  locals (empty if none). Thread with no trace: no children.
- Level 3: the frame's locals (Java frame and JNI local roots with that thread serial and frame
  number; a frame number < 0 belongs to no frame). Each is an object row with the usual
  columns, marked local; "busy monitor" if the object is also a monitor root of this thread,
  "blocked on" wording if that frame is the top non-native one. Below it: outgoing references.

## P4-02 details (`thread_details`)
Per thread: a property list (the overview columns as name/value), then the stack text when there
is one. JDK-specific request/task sections of MAT's plugins are left out.

## P4-03 stacks (`thread_stack`)
Text per thread: `class @ address : name`, then one indented frame line each, blank line after.
No trace for the selected thread, or an empty one in a dump where no thread has a frame (observed,
old hprof agent): MAT says the stack is unavailable; we show "not available".

Several heaps: a file's stack records are shared by its heaps and MAT keeps the last one, so
with heap 1 it shows the stacks of a later dump (observed on two-heaps: line 26 for 19). We keep
those read up to the chosen heap (QB4).

6. **Next actions:** from a thread: details, stack, references, paths to roots; from a local:
   the usual object actions.
7. **Headless:** `-command="thread_overview"`, `-command="thread_details java.lang.Thread"`,
   `-command="thread_stack java.lang.Thread"`, `-format=txt -unzip` (`leaks.mat_pages`).
   Tree rows below the threads are not printed; compare frames and locals with the
   `<prefix>.threads` file MAT writes on parse (per thread address: frame lines, then
   `objectId=..., line=<frame index>`). MAT writes it only if the dump has stack traces.
8. **Acceptance** (observed):
   - generated-compressed: 19 threads, retained total 55,016; `parity-worker` first (50,272,
     state `[alive, sleeping, waiting, waiting with timeout]`, 0xe1, priority 5); `main` 472.
     `.threads`: 7 traces, 30 frames, 48 locals.
   - oracle_jdk8_05_x64: 5 threads, 78,016; `.threads` 5 / 12 / 22. `main` top frame
     `at java.io.FileInputStream.readBytes([BII)I ((Native Method))`.
   - openjdk_jdk11_04_x64: 9 threads, 5,398,568; `.threads` 6 / 46 / 113.
   - sun_jdk6_18_x64: 15 threads, 129,592; `.threads` 14 / 128 / 360.
9. **Better:** JSON with frames and locals; the signature shown readably in the UI (raw text
   kept for compare). Today's `analysis/thread.rs` has no signature, priority or state and
   counts "thread-local bytes" its own way: replace it for these queries.
