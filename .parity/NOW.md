STATE: RUN
NEXT: BUILD phase=5 HARD

# Now

**Loop B.** Current row: none. Last: P4-502 verified (`names_jdk.rs`, names.hprof; a full
diff.py run of 28 dumps, list in target/dumps-p4-502.txt). Next: BUILD P5-01 (spec
P5-01-oql-expressions.md; P5-500 and P5-501 share it). MAT has no `sample_objects`
(QB12). MAT does answer `delta_histogram`, `simplecomparison`, `find_leaks2` and `leakhunter2`
headless with `-baseline PATH`.
**UI tests fail on parity/b** (`bash target/merge-b/browser.sh ''`), 7 of 25, so commits here say WIP (build mnemosyne-web
first, in tauri/: `cargo build --release -p mnemosyne-desktop-session --bin mnemosyne-web`):
three read rows by place and need the new `name` column (row P4-503, loop A's), the row menu test
has an older query order, and three want variables the script does not set.
diff.py: a table's lines leave out the `name` cell (`LAST.rows` has it). Check scripts must split
`serve` replies at "\n" only: a name can hold U+2028.
A full run: `diff.py --jobs 2` with the dumps named in the `== ` lines of the last run's log.
Finalizers: `core/src/query/finalizers.rs`, `scripts/parity/finalizers.py`, finalizers.hprof.
Reference statistics: `core/src/query/reference_statistics.rs`,
`scripts/parity/reference_statistics.py`.
A full diff.py run has one expected difference: "object sets" on shared-chars.hprof (P1-06
counts a String named twice once, MAT twice; see P4-18's notes). Char waste:
`collections/char_waste.rs`, `scripts/parity/char_waste.py`.
Strings: `collections/strings.rs`, check `scripts/parity/string_queries.py`; constant arrays:
`collections/constant_arrays.rs`, `scripts/parity/constant_arrays.py`. In diff.py,
`LAST.rows` holds the JSON rows of the last `our_rows` call (text with line breaks is safe there).
lists.hprof (scripts/parity/Lists.java) has each list, queue, set and map view.
Values of lists and sets: `collections/values.rs`.
**Specs:** MAT's answers in target/spec34/ (get more with show.py; an `oql` command works
headless, its files overwrite each other when the first 60 characters match).
**Collections:** `core/src/query/collections.rs` (the class table, `Reader`, the five queries);
check `scripts/parity/collection_queries.py`. Which
classes are maps is `Reader::collision_as` and `Reader::entries_as`. MAT quirks handled are listed in the P4-06 and
P4-11 specs. Per class collision differences: target/spec34/percls3.py DUMP.
**Names:** `core/src/query/names.rs` gives an object MAT's name for it (P4-13, P4-14 and P4-17
will need it; P4-501 uses it elsewhere). Map entries: `collections/entries.rs`; compare per
map with target/p4-12/percls.py DUMP... (MAT's CSV in target/p4-12/he/); every object's name:
target/p4-12/names_cmp.py (needs the temporary test in target/p4-12/names_with_test.rs, and its
rules are older than names.rs).
Only these sections:
target/p4-run.py DUMP... (KEEP=1: unreachable kept); MAT's raw answers: target/spec34/matcsv.py
DUMP COMMAND...; per class differences: target/spec34/percls.py DUMP.
MAT's acceptance runs for P4-05 to P4-12: target/spec34/*.txt.
P3-500 needs P4-15 for its last section (P4-09 and P4-11 are done). P3-502 is blocked on
P3-01 (suspect detail only), which is not in loop B's list.
MAT's answers for the specs and its `.threads` files: target/spec34/ (show.py DUMP COMMAND...).
For P3-500: the six sections are the names in `NOT_YET`; a new one is a function of
`Report` like `duplicate_text`. MAT's pages for them are read by nobody yet
(components.py skips them).
Thread queries: `core/src/query/threads.rs`, checks in `scripts/parity/threads.py`
(all three on some dumps: target/th.py DUMP...).
`duplicate_classes` is in `loaders.rs`; its dump is duplicates.hprof (scripts/parity/Duplicates.java).
**MAT's Java:** see Tools.
A query returns a `Body`: `Body::Made(rows)` for ready rows, `Body::Objects` for an
object list. Use `table.len()`, `table.row(..)`. Make a `Source` with `Source::new` unless
it needs `threshold`, `skip` or `part`. Tree levels go through `QueryTable::below`, row
objects through `objects_of`: a new `RowOf` kind needs both. `Row::subject` too
(the one object a row stands for; the inspector uses it). `RowOf::Heading` is a fold of
`object_info`; `RowOf::Section` is a row with a set of objects. P3-501 (ui): inputs for
arguments with a value; until then list_queries sends only on/off ones.
Session tests, in tauri/: `cargo test -p mnemosyne-desktop-session --features
test-fixtures` (the desktop crate needs WebKit libraries this machine lacks).
Browser tests: target/merge-b/browser.sh PATTERN.
Run a new diff.py section with `--keep-unreachable` too before `verified`.
A query that can have no answer is made in `run_query_on` (`basics.rs`): it returns why.
Check of P3-09 and P3-10: scripts/parity/basics.py; of P4-04: scripts/parity/loaders.py
(its query is `core/src/query/loaders.rs`).
**Blocked:** P3-500, P3-502. **Waiting for:** nothing (QB2, QB4, QB6 are open questions).

**Merge of parity/auto repaired:** diff.py had run a target/release/mnemosyne-cli built
before the merge ("no argument 'by_class'"); the merged code was right. diff.py now builds
that binary first, unless MNEMOSYNE_BIN names another (same change as 74e9e2f on parity/auto).
It then showed a fault of its own (leaky.hprof of this worktree only, path2gc): links.rs cut
long lists of field names with "..."; MAT cuts only array places. Fixed, with a test.
diff.py is slow here while MAT answers new questions: target/join-b/seed.py copies the kept
answers loop A already has (same dump, MAT build and question), after checking that all
shared ones agree but for the path and time in MAT's log. Run it before a full diff.py.

## Tools
- One section of diff.py on some dumps: target/p3-run.py module.function DUMP...;
  the component reports alone: target/p3-05/run.py DUMP... (KEEP=1: unreachable kept).
- MAT's pages for one question: target/p3-05/show.py DUMP "COMMAND".
- component.hprof (scripts/parity/Component.java) has one small holder class for each
  kind of waste; MAT samples 100 arrays of a class at random, so keep them under 100.
- `Section` rows can hold `rows`: a tree of sets (the package tree uses it).
- MAT needs Java 21 and the default is 17. diff.py finds 21 in /usr/lib/jvm itself;
  only your own MAT runs need /usr/lib/jvm/java-21-openjdk/bin first on PATH.
- MAT reports give many pages (`*_Query/pages/*.txt`, titles in toc.html); leaks.py's
  `mat_pages` reads them all. Peak and time: target/p3-05/measure.py DUMP "QUERY"...
- A full diff.py run of all 27 dumps takes about 25 minutes with --jobs 2. The loops share
  ../heavy.lock and loop A holds it for its whole diff.py run: do not wait on it for small
  dumps. One section with unreachable objects kept: KEEP=1 target/p3-run.py ...
- Background commands stop after 10 minutes unless given a longer timeout.
