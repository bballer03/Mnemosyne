---
name: systematic-debugging
description: Use when a Mnemosyne test fails, a number differs from MAT, something panics, or a result looks wrong. Reproduce, isolate, fix, verify, in that order.
---

# Systematic debugging

Shortened from this repo's own .github/skills/systematic-debugging, without the
steps for separate agents and GitNexus.

1. **Reproduce.** Write the smallest test that fails for the real reason. For a
   wrong number, use a small Java program, its dump, and MAT's answer for it. No
   fix before this. If it cannot be reproduced, record that and stop.
2. **Isolate.** Find the first place where the value is wrong, going from the
   dump bytes to the parser, graph, query and UI. Look at real values. Change one
   thing at a time, and write down each idea you ruled out.
3. **Fix the cause.** Not the symptom, not the test, and no special case for one
   dump. Search for the same mistake elsewhere.
4. **Verify.** The new test passes, the full suite passes, and the comparison with
   MAT passes on every reference dump, with an empty cache.

After two different failed fixes, stop and record what you know. The next idea is
probably wrong too, because the cause is not understood yet.
