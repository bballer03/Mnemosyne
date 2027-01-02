# P4-22 select objects by field

Labels as in P3-01. Source: `SelectObjectsByFieldQuery.java`,
`AbstractObjectImpl.resolveValue` (derived).

1. **Question:** what do all these objects hold in one field?
2. **Input:** a set of objects. 3. **Arguments:** `-field NAME` (required), may be a path
   `a.b.c`.
4. **Output:** object list (outgoing) of the distinct objects found. No order of its own in
   MAT, so compare as sets; ours is object order.
5. **Rules:** for each object follow the path. Skipped silently: no such field, null, and a
   last value that is a primitive. A class object's fields are its statics; inherited fields
   count; with a name declared twice the most derived class wins (inferred). MAT stops with an
   error when a middle step is a primitive, or the last reference names an object the dump does
   not hold. Ours skips both and says how many in the note (a result beats an error; QB12).
6. **Next:** as any object row.
7. **Headless:** `-command="select_objects_by_field java.util.HashMap -field table"`.
8. **Acceptance** (observed, generated-compressed): `java.util.HashMap -field table`: 272
   objects; `java.util.HashMap$Node -field key.value`: 492;
   `java.lang.String -field value`: at least 500 (MAT's page stops there).
9. **Better:** the note on what was skipped.
