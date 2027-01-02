# P1-17: `analyze` text output

Labels: **observed** (run here), **derived** (read in our code), **inferred**.

1. **Question:** what does this heap hold, in a report a person can read once?
2. **Input:** the whole heap. **Arguments:** unchanged.
3. **Output:** text on the terminal and in `-o`.
4. **Rules:**
   - Each section appears once. Today the terminal prints the plain Histogram, ClassLoader Report, Duplicate Classes and Top referenced sections, then the same data again as tables (observed). On the terminal keep the tables and leave the matching plain sections out; `-o` keeps the plain ones. Nothing may be lost: what only the plain form says (parent loader, the note about shown of total, leak candidates) still appears once.
   - One value is one row. Line breaks, tabs, NUL and other control characters in a string value, a thread name or a class name are written as escapes (`\n`, `\t`, `\u0000`), before the value is shortened. Today a thread name and a string with a newline split their table rows (observed). Stack headers (`Stack: <name>`) follow the same rule.
   - The thread column `Thread Locals` is the number of objects the thread dominates (derived, `dominated_descendants` in `analysis/thread.rs`; the ledger note "stack locals" was wrong). Head it `Dominated Objects`. JSON keeps `thread_local_count` and `thread_local_bytes` (Q38).
5. **Next:** unchanged.
6. **MAT:** `ParseHeapDump.sh <dump> -command=thread_overview -format=csv -unzip org.eclipse.mat.api:query`. It has one row per thread, writes a newline in a name as `\u000a`, and has no count of locals; it has the largest retained size of a local instead (observed). P4 threads rows cover that column.
7. **Acceptance:** a JDK dump with 500 copies of `"line one\nline two |pipe|"` and a thread named `"worker\nsecond line"`, run with `analyze --threads --strings --classloaders --by-referrer`:
   - `Histogram`, `ClassLoader Report`, `Duplicate Classes` and the referrer heading each occur once on the terminal
   - the thread table has one line for `worker\nsecond line`, the string table one line for the duplicated value
   - no byte below 32 except newline in stdout, `-o` text and `-o` Markdown (today the Markdown file holds 1302 such bytes, observed)
   - MAT for that thread: retained 6624 bytes, equal to ours (observed)
8. **Better than MAT:** one report with all sections, not one export per query.
