# P1-07: one query registry

Labels: **derived** (`QueryRegistry`, `ArgumentDescriptor`, annotations), **observed**.

1. **Question:** what can I run, on what, with which settings?
2. **A query declares** (derived): command name, title, category (grouped in menus), one-line and long help, optional preset menu entries, and its arguments.
3. **An argument declares:** flag (or none, for the positional one), type, required or not, default, help, and a hint: heap objects, class name pattern, a second snapshot, directory, file to write. Types used: boolean switch, integer, string, regex, choice, file, object set, snapshot (filled in, never typed). Arguments can repeat (lists).
4. **Accepted input:** a query with an object-set argument is offered on any row selection; one with only a snapshot is offered globally.
5. **Edge cases:** an unknown argument is an error that names the query and the flag (observed: `Query 'Show As Histogram' has no argument 'include_subclasses'` when the flag came before the value). A missing required argument is an error before any work starts.
6. **Headless:** `-command="<name> [flags] <values>"` with `org.eclipse.mat.api:query`.
7. **Acceptance:** `histogram` and `dominator_tree` run through the registry from the CLI with the same numbers as before; MCP tool list and CLI help are generated from the same declarations; a test fails when a registered query lacks help or a result type.
8. **Better than MAT:** flags in any position; `--json` schema per query, so MCP and the UI dialog need no hand-written code; our own names and help texts (copy none of MAT's). Existing CLI commands and MCP tools keep their names and shapes.
