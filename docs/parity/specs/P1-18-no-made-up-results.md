# P1-18: no made-up places or names

Labels: **observed** (run here), **derived** (read in our code). MAT has no
source mapping, fix or policy check, so there are no MAT numbers.

1. **Question:** where is the code, what should change, and did the policy pass?
2. **Input and arguments:** unchanged for `map`, `fix`, `ci-check` and the UI dominator page.
3. **Rules:**
   - **map:** with no matching file, return no location. Text says `not available: no source file for <class or leak id> under <root>`; JSON and MCP return an empty `locations` list. Today `fallback_location` (`mapper/source.rs`) returns `.mnemosyne/unmapped/<id>.txt:1`, a file that does not exist (observed). Keep exit code 0.
   - **fix:** use the same default severity as `leaks`; `--leak-id` may still name a lower one. With no suspect, say so and give no patch. Today `propose_fix_with_config` asks for `Low` (derived), so a heap where `leaks` says "No leak suspects detected." still gets a template patch for `java/lang/Class.java` (observed). A template patch needs a source file found under `--project-root`; without one, say `not available` and why (Q38).
   - **ci-check:** a deep-only rule under `--mode overview` names its predicate, not its rule id, and shows no empty comparison. Today: `deep-only predicate `no-dups` cannot run` and `(actual=null, expected <= null)` (observed; `policy/eval.rs`). JUnit prints `actual: null` the same way; leave those lines out. JSON keeps `null`. Exit code 4 stays.
   - **UI dominator page:** say how many top-level dominators the heap has (`graph.dominator_root_count`), not only the rows in the file. The artifact parser drops that field and the panel counts its own rows (derived, `analysis-types.ts`, `DominatorExplorerPanel.tsx`). Without the field, say the total is not available. This part is a UI change: it needs a browser test and a screenshot. The panel is replaced in phase 2, so keep the change to one line of text.
4. **Next:** unchanged.
5. **Acceptance** (`generated-compressed.hprof`):
   - `map x --class com.example.Foo --project-root <empty dir> --no-git`: no path in the output
   - `fix <dump>`: no patch, no suspect
   - `ci-check` with a `classloader_leak_count <= 0` rule and `--mode overview`: text, JUnit and GitHub output name `classloader_leak_count`; no `null` in text or JUnit
   - UI, artifact of the same dump: the page says 12 of 9515 (the `analyze` numbers)
