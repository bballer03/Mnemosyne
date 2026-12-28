STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-04 (reference dump set)
**Next three rows:** P0-01, P0-02, P0-05
**Blocked:** none

## Last session
- P0-03 verified: `scripts/parity/diff.py DUMP...` (needs `cargo build --release -p mnemosyne-cli`; exit 1 means differences).
- It reports many differences today; those are the P0 rows. P0-04 should give it a generated dump set (inheritance, statics, weak refs).
- MAT reuses its indexes, so extra queries on a parsed dump take seconds; `show_retained_set <class>` gives a class's retained size.
