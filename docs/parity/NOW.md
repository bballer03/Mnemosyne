STATE: RUN
NEXT: BUILD phase=0

# Now

**Phase:** 0 Truth
**Current row:** P0-03 (differential harness against MAT)
**Next three rows:** P0-04, P0-01, P0-02
**Blocked:** none

## Last session
- SETUP done: claims A to D reproduced on JDK 21 (ledger notes), docs archived, rules in CLAUDE.md.
- Not re-checked: the 213,680 to 1,670 figure and the 78.6 GB figure (they need the P0-01/02 fixes).
- MAT headless works: `../mat-app/ParseHeapDump.sh <copy of dump> -data <tmp dir> -command=histogram -format=csv -unzip org.eclipse.mat.api:query` (writes index files beside the dump).
