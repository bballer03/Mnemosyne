# P2-25: run any registry query from the UI

Labels: **derived** (our `core/src/query/registry.rs`, `core/src/mcp/server.rs`, `tauri/session-ops`), **inferred**. MAT has no equivalent: nothing to compare beyond `run`.

1. **Question:** none for the user: it is what every screen calls.
2. **Today** (derived): the registry gives `run_query`, `arrange`, `expand`, `page`, `has_children`, `selection`, `open_row`, used by CLI `run` and MCP. Neither the desktop host nor the local server can call them.
3. **Operations** (in the shared handler layer, so desktop and server match):
   - list the queries: name, category, help, whether objects are needed, arguments, columns, tree or not
   - run: command words as in `run`; returns a result id, columns, row count, totals and the first page
   - rows of a result: tree path, sort, filters, offset, limit; each row has cells, `has_children`, and "more" with its sums
   - selection of rows of a result: count and description; run a query on them without sending object lists to the UI
   - close a result
4. **Rules** (inferred):
   - results are kept in the session by id and dropped on close, tab close and heap unload; a row is addressed by its path of row ids, one for each level; an id is the row's place before sorting and filtering, so it keeps naming the same row (P2-02)
   - several selected rows give the union of their sets
   - progress and cancel as P1-13; a cancelled run keeps nothing
   - an unknown query, argument or closed id is a plain error; no cut result without saying so
   - rows are converted only for the page asked for; a page of 500 rows of the 1 GB dump's largest result answers in under 1 s
5. **Headless:** `mnemosyne-cli run <dump> <query>` must give the same rows.
6. **Acceptance:** session tests on `generated-compressed.hprof`: `histogram`, `dominator_tree` with one level opened, a sort, a filter, page 2, and `list_objects` on a selected row equal the CLI; cancel stops a run; a browser test calls it through the local server.
7. **Better than MAT:** one path for CLI, MCP and UI.
8. **Source:** our files above (derived).
