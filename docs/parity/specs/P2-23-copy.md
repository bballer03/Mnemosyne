# P2-23: copy and save value

Labels: **derived** (`CopyActions`, `SaveValueAsQuery`, `copy` help page), **inferred**. Keys: `design/README.md`; menu: `design/Menu.png`.

1. **Question:** how do I take this somewhere else?
2. **Input:** one or more selected rows. No arguments, except the file to save to.
3. **Output:**
   - Copy address: `0x` + lower-case hex, one object per line
   - Copy class name: one full name per line, repeats kept; a class row gives its own name
   - Copy value: the text MAT would show for the object (string content, boxed number); without one, `Class @ 0x…`
   - Copy OQL: a query selecting exactly the selected objects (our `Selection.oql`)
   - Copy selection (Ctrl C): the selected rows with the header, tab-separated, cells as shown
   - Save value to file: one primitive array is written as its elements in binary, big-endian; strings, `char[]`, `StringBuilder`, `StringBuffer` as UTF-8 text; anything else as its value or name; several objects give one per line
4. **Rules:**
   - a menu item that cannot work for the selection is disabled with the reason
   - no OQL for a set the language cannot name, or one too large to write out: say so; never a partial query
   - saving over a file asks first; the browser build downloads instead (the local server writes no files, P1-10) (inferred)
   - a value cut short on screen is copied and saved whole
5. **Next:** paste into the OQL view or the palette.
6. **Headless:** none: UI actions only. Values: `oql "SELECT toString(s) FROM ..."`.
7. **Acceptance** (`generated-compressed.hprof`): copy value of a `String` with text `main` (observed: three exist, shallow 24) gives `main`; copy address of the object at `0xf0b8c598` gives that text; saving its `byte[]` value field gives a file of exactly the array's length; a browser test reads the clipboard for each item.
8. **Better than MAT:** tab-separated selection pastes into a spreadsheet as columns.
9. **Source:** `ui/snapshot/actions/CopyActions.java`, `CopyOQL.java`, `SaveValueAsQuery.java`; help `reference/inspections/copy.html` (derived).
