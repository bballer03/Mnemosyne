STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-05 (shallow sizes: headers, alignment, compressed oops; class objects too)
**Next three rows:** P0-07, P0-08, P0-09
**Blocked:** none

## Last session
- P0-02 and P0-06 verified: reachable objects per class equals MAT on the 15 dumps that build a graph.
- Histogram, retained sizes and dominators still differ everywhere: sizes (P0-05), group retained (P0-07).
- `diff.py $(dumps.py)` takes about 12 minutes; run it in the background with a timeout of at least 30 minutes.
