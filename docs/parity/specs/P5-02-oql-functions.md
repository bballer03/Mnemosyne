# P5-02 OQL functions and attributes

Labels as in P3-01. Source: help `propertyaccessors`, `bnfofoql` (derived).

**Functions** (anywhere a value may stand, argument any expression): `toString(o)` (the
object's name, P4-501), `toHex(n)`, `classof(o)` (the class object), `outbounds(o)`,
`inbounds(o)` (lists of objects), `dominators(o)` (the objects `o` **immediately dominates**),
`dominatorof(o)` (its immediate dominator; null for a top-level one), `eval(x)` (returns x).
Ours differ: `dominators()` returns the chain of ancestors, and functions work only in `FROM`.
Take MAT's meaning (a changed CLI answer: note it in QUESTIONS.md and the user guide).
**Attributes:** any object `@objectId @objectAddress @class @clazz @usedHeapSize
@retainedHeapSize @technicalName @classSpecificName @displayName @outboundReferences` (each
reference has `@name`, `@objectAddress`, `@object`); arrays `@length`, primitive `@valueArray`,
object `@referenceArray`; class `@classLoaderId @definedClasses`(loaders) `@name
@hasSuperClass() @isArrayType()`; `getValueAt(i)`, `get(i)`. An attribute the object lacks is
null (inferred). Ours: a few by bare name (`objectId`, `shallowSize`...); those stay as
aliases. Any other Java method of MAT's objects is not supported and is refused by name.
**Output of lists:** MAT writes Java array hashes (`[I@5177e388`, observed), which say
nothing: ours writes the addresses, cut with a count.
`@objectId` is an index private to one tool: ours differs from MAT's; compare by address.
**Acceptance** (observed, generated-compressed): `SELECT OBJECTS dominators(m) FROM
java.util.HashMap m`: 274 objects; `SELECT dominatorof(m), outbounds(m), inbounds(m) FROM
java.util.HashMap m`: 278 rows. Command as in P5-01.
