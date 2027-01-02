# P5-01 OQL compared with the handbook (P5-01, P5-500, P5-501)

Labels as in P3-01. Source: help `bnfofoql`, `oqlsyntax*` (derived). Functions and `@`
attributes: P5-02. Ours today: `query/parser.rs`, `executor.rs`.

1. **Question:** any question about the heap the fixed queries do not ask.
4. **Output:** `SELECT *` or `OBJECTS x`: objects; a select list: a table, one column per
   item, headed by the item's text or its `AS` name.
7. **Headless:** `-command='oql "SELECT ..."'`.

**P5-01, values** (missing: all of it but bare field names and a few `@` names): an alias after
the class (`FROM java.lang.String s`), `s.field.field`, `[i]` and `[a:b]` (inclusive, negative
from the end, out of range null; arrays only at first, collections later), `@attribute`,
function calls, `AS "name"` on select items, `$` inside names (`this$0`, today refused).
Without an alias a bare name is a field of the current object.
**P5-500, WHERE** (today a flat AND/OR list of `field op literal`): expressions on both sides;
`or` below `and` below `=`/`!=` below `< > <= >=`, `LIKE`, `IN`, `implements`; `+ - * /`;
parentheses; `NOT LIKE`, `IN`/`NOT IN` (a list or sub-select), `implements ClassName`;
literals int, long (`L`), float, char, string, true, false, null; keywords in any case. `LIKE`
takes a Java regular expression in MAT (observed `"java\\..*"`); ours takes SQL `%`/`_`.
Take MAT's meaning; it changes the CLI's behaviour, so ask in QUESTIONS.md when built.
**P5-501, forms** (missing): `FROM` addresses or object ids (lists), `FROM OBJECTS <expr>`,
`SELECT AS RETAINED SET`, `SELECT DISTINCT` of any list, more than one `UNION (...)`,
sub-selects inside `WHERE`, `${snapshot}` (later, own row if wanted). `LIMIT`, `CONTAINS`,
`=~` are ours and stay.

8. **Acceptance** (observed, generated-compressed):
   - `SELECT s, s.value.@length, s.@retainedHeapSize FROM java.lang.String s WHERE
     s.value.@length > 100 AND (s.@usedHeapSize = 24 OR s.hash != 0)`: 69 rows.
   - `SELECT toString(s) AS text, classof(s), toHex(s.@objectAddress) FROM java.lang.String s
     WHERE toString(s) LIKE "java\\..*"`: 325 rows.
   - `SELECT toHex(s.@objectAddress), s.size FROM java.util.ArrayList s`: 6 rows.
9. **Better:** errors give the position and what was expected.
