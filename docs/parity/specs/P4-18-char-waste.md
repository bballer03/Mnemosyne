# P4-18 waste in char arrays

Labels as in P3-01. Source: `inspections/WasteInCharArraysQuery` (derived); help
reference/inspections/component_report.

1. **Question:** which `char[]` are much longer than the Strings that use them
   (old `substring` sharing)?
2. **Input:** the whole heap.
3. **Arguments:** `minimumWaste` 50 (`-minimumWaste N`), in characters.
4. **Output:** object list of the arrays, rows opening along **incoming** references.
5. **Rules:** only `char[]` of length at least N. If anything that refers to it is not a
   `java.lang.String`, leave it. A String uses `offset` (0 if it has no such field) and
   `count` (else length - offset). If any one String leaves fewer than N unused, leave it.
   One referrer: report. Several: join the used ranges that touch or overlap; report when
   length minus the joined lengths is **more than** N. A `char[]` with no referrer at all is
   reported when longer than N (MAT does so on scripts/parity/shared_chars.py's dump).
   JDK 9+: Strings hold `byte[]` and never share it, so the question does not arise. When no
   String has a `char[]` and no unused `char[]` is long enough, answer "not available" with
   that reason (QB9). Such a dump can hold an unused one, which MAT lists (observed on
   names.hprof with unreachable objects kept).
6. **Next actions:** the Strings (incoming), paths to GC roots.
7. **Headless:** `-command="waste_in_char_arrays -minimumWaste 1"`.
8. **Acceptance** (observed): default 50: 0 entries on generated-compressed and
   sun_jdk6_18_x64. Minimum 1: sun_jdk6_18_x64 one, `char[43] @ 0x5343798` (112 / 112);
   sun_jdk6_31_hprofagent_compressedOops one, `char[38] @ 0x500008f7`; sun_jdk5_13_x32
   none. Minimum 10: none on jdk5_13, jdk7_21_x64, jdk11. Few dumps have waste: BUILD
   needs a hand-written dump (scripts/parity) with shared arrays and `offset`/`count` (shared_chars.py).
9. **Better:** says why it is empty on a compact-strings dump.
