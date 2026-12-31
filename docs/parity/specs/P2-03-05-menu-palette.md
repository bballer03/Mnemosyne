# P2-03, P2-05: row menu, command palette, argument dialog

Labels: **observed**, **derived** (help `selectingqueries.dita`; `QueryRegistry`), **inferred**. Registry: `P1-07-query-registry.md`. Look: `design/Menu.png`, `Palette.png`, `Arguments.png`.

1. **Question:** what can I do with what I selected, or with the whole heap?
2. **Input:** palette: the current selection or nothing. Menu: the selected rows. **Arguments:** those the chosen query declares.
3. **Output:** menu entries grouped by category; a palette with a search box, recent commands, all queries by category and the chosen one's help; a dialog with one field per argument, required ones marked, then a new tab (P2-04).
4. **Rules:**
   - both are built only from the registry; a new query appears with no UI change, and a test fails if one does not
   - a query that needs objects is offered only when the selection stands for at least one; queries for the whole heap are not in the row menu (derived). Exactly one object is needed: not offered for several
   - the menu stands for the sets of all selected rows, joined (P1-06)
   - a query with nothing required runs at once; Shift+Enter in the palette opens the dialog anyway (derived)
   - the palette also takes a typed command line (`histogram ...`) and an address `0x...` (derived for MAT's selector; address: P2-06)
   - object arguments accept a class name pattern (regex), addresses or OQL, one per line, with the switches include_subclasses, include_class_instance, include_loaded_instances, retained (derived)
   - a missing or wrong argument is said before work starts, with the query's message
   - Ctrl K opens the palette, Shift F10 or the Menu key the row menu; Escape closes; all of it works by keyboard
   - "exclude references" entries under paths are P2-18, not here
5. **Next:** the result tab.
6. **Headless:** `ParseHeapDump.sh <dump> "-command=<name> <args>" -format=csv -unzip org.eclipse.mat.api:query`.
7. **Acceptance:** on `generated-compressed.hprof`: right-click the `java.lang.String` histogram row, choose list objects: 8,238 objects (observed, P1-09 histogram count). The menu of that row has every registry query that takes objects and no other. In the palette, `dominator_tree` opens a tab whose first row is `class DumpSet`, retained 3,673,656 (observed). A required argument left empty gives an error and no tab.
8. **Better than MAT:** one search box for queries, commands and addresses; each entry shows its keys.
9. **Source:** help `reference/selectingqueries.dita` (derived).
