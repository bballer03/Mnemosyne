# P3-10 system properties

Labels as in P3-01. Source: `inspections/SystemPropertiesQuery`, `HashEntriesQuery` (derived);
help "system_properties".

1. **Question:** how was the JVM that wrote the dump configured?
2. **Input:** the whole heap. 3. **Arguments:** none.
4. **Output:** columns Collection (the Properties object, class @ address), Key, Value; one row
   per entry; no totals beyond the row count.
5. **Rules:** take class `java.lang.System` (bootstrap), static field `props`, else
   `systemProperties`. No class, field or object: "not available". List the entries of that
   map: up to JDK 8 `java.util.Properties` is a Hashtable (`table` array, chains through
   `next`); from JDK 9 it holds a ConcurrentHashMap in field `map` (`table`, `next`, `val`;
   tree bins possible). Key and value are the text of the Strings (compact strings from JDK 9);
   a non-String value shows as class @ address. Entries in the map only: `defaults` are not
   followed. Order is table order (bucket, then chain); the UI may sort.
6. **Next actions:** on a row, inspect the key or value object.
7. **Headless:** `-command=system_properties -format=csv -unzip`.
8. **Acceptance** (observed): entries generated-compressed 47 (`java.version` 21.0.13.1);
   openjdk_jdk11_04_x64 50 (11.0.4); oracle_jdk8_05_x64 56 (`java.version` 1.8.0_05);
   sun_jdk6_18_x64 53 (1.6.0_16, `user.dir` C:\temp). All rows equal on every reference dump.
9. **Better:** JSON; sortable and filterable by key; the same reader gives the overview's JVM
   version. The general map reader belongs to P4-06/P4-12: keep this one small, in a form they
   can take over.
