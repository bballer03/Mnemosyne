# P4-16 find strings, P4-17 group by value

Labels as in P3-01. Source: `inspections/{FindStrings,GroupByValue}Query` (derived); help
reference/inspections/{find_strings,group_by_value}.

## find_strings
The output also has a `value` column with the whole text; rows do not open to references.
1. **Question:** where is the string that says this?
2. **Input:** nothing (all instances of `java.lang.String`) or a set of objects.
3. **Arguments:** `pattern`, required: a regular expression that must match the **whole**
   text (observed: `java` finds only "java").
4. **Output:** object list (Class Name with text, Shallow, Retained) in object order.
5. **Rules:** the text is the object's name as in `core/src/query/names.rs`, so a set of
   `Integer` can be searched too (observed). Arrays, classes and class loaders in a given
   set are skipped. An object without text never matches. A dot matches line breaks too
   (observed). A pattern that cannot be
   compiled is an error. Rust's regex lacks back-references and look-around: say so.
7. **Headless:** `-command="find_strings java.lang.String -pattern \".*java.*\""`. Without
   a class this MAT build fails with a NullPointerException (observed).
   MAT's list cuts a name after 256 characters of its escaped CSV; Mnemosyne's `value` column is
   whole and the check compares the start. MAT also matches only the first 1024 characters
   (observed: a class path with `java` at 3479); Mnemosyne matches the whole text.
8. **Acceptance** (observed, generated-compressed): `java` on String: 1, 0xffe6cd30.
   `1..` on `java.lang.Integer`: 172. `.*java.*` on String: compare the CSV.

## group_by_value
1. **Question:** which values are repeated, and what do they cost?
2. **Input:** objects (required).
3. **Arguments:** `field` (`-field a.b`): group by what this field path holds.
4. **Output:** String Value, Objects, Shallow Heap, Avg. Retained Size (mean of each
   object's own retained size, whole bytes), Retained Heap (`>= n`, lower bound of the
   group's retained set). Shallow descending, ties by value ascending, by UTF-16 code units
   (observed: `1024` before `128`, `UTF-8` before `false`). Totals of Objects and Shallow.
5. **Rules:** key = the object's text; with `field`, the field's value: a number as
   itself, an object as its text. No text, null, or no such field: all in one group with
   an empty value (MAT shows it like the empty string; Mnemosyne shows null apart from "",
   which splits the row: note it). Observed: `elementData.@length` is not a field path. A path that goes on through a
   number is an error (observed).
6. **Next actions:** a row opens to its objects: list, paths, merged paths.
7. **Headless:** `-command="group_by_value java.lang.String"`. Text output stops at 500 rows.
8. **Acceptance** (observed, generated-compressed): String: first rows "" 8 / 192,
   `true` 6 / 144, `UTF-8` 4 / 96, `false` 4 / 96. Integer: first `1024` 6 / 96. HashMap:
   one row, 278 / 13,344, average 678, `>= 159,728`. `java.util.ArrayList -field size`:
   8 groups, 14 objects / 336 (`0` 5 / 120, `1` 3 / 72).
9. **Better:** null is written as `null`, apart from the empty string; no silent row limit.
10. **Seen in answers:** MAT writes a float that is whole without its point (`1`); Mnemosyne `1.0`.
