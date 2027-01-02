# P2-06: keyboard, find, open by address

Labels: **observed**, **derived** (`OpenObjectByIdAction`), **inferred**. Keys: the table in `design/README.md` "Keyboard".

1. **Question:** can I do it all without a mouse, and go straight to an address from a log?
2. **Input:** the focused table or tree; an address typed into the top-bar box. **Arguments:** the address, `0x` and hex digits.
3. **Output:** moved selection, opened rows, copied text, or a tab listing that one object.
4. **Rules:**
   - arrows move, Right and Left open and close, Enter lists the row's objects, Ctrl F focuses the filter, Ctrl C copies the selected rows as tab-separated text with the header (copying other forms is P2-23)
   - letter keys (G, D, T, R) act only while a table or tree has focus, and only when their query is registered and fits the selection; before that they do nothing
   - an address that is not `0x` hex: said at the box; one that no object has: "no object at <address>", no tab (derived; observed: MAT says `Object 0x1 not found`)
   - the address of an unreachable object that was removed is "no object" unless the dump was read with unreachable objects kept (inferred)
   - a class object's address opens the class
   - focus is always visible and returns to where it was after a menu or dialog
5. **Next:** the inspector follows the selection (P2-13).
6. **Headless:** `-command="list_objects 0x<address>"`.
7. **Acceptance** (observed, `generated-compressed.hprof`): `0xf0800000` gives one row, `class DumpSet`, shallow 8, retained 3,673,656; `0x1` gives the message and no tab. A browser test reaches histogram → list objects → back using keys only.
8. **Better than MAT:** MAT asks in a modal dialog; here it is one box, and row actions have keys.
9. **Source:** `org.eclipse.mat.ui/.../snapshot/actions/OpenObjectByIdAction.java` (derived).
