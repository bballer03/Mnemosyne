# P1-10: local server mode

Labels: **derived** (read in our code), **inferred**. MAT has no equivalent, so there is nothing to compare.

1. **Question:** can the real UI be run and tested in a normal browser on a real dump?
2. **Input:** one dump path given on the command line. **Arguments:** port (default: a free one), UI build directory.
3. **Output:** the built UI and an HTTP endpoint that answers the same requests as the desktop host, with the same JSON and the same progress and cancel (P1-13). The start-up line prints the URL with the token.
4. **Rules** (inferred, safety):
   - bind 127.0.0.1 only; no option for another address
   - a random token per run, required on every request; compared in constant time
   - reject a `Host` or `Origin` other than our own (DNS rebinding, cross-site requests); no CORS headers
   - only the dump given at start, or ones opened under its directory, can be read; no file listing
   - `mnemosyne serve` is already MCP stdio (derived), so this needs another subcommand name: an addition, not a change
   - desktop host and server call one shared handler layer (`tauri` session crate), so they cannot drift. The UI chooses its transport in one place (`ui/src/host/`, derived)
5. **Next:** used by every UI row's browser test.
6. **Headless:** not in MAT.
7. **Acceptance:** start on `generated-compressed.hprof`; a browser test opens the printed URL and sees 54,059 objects; a request without the token, with a wrong token or with a foreign `Origin` gets 401/403; the port is not reachable on a non-loopback address.
8. **Better than MAT:** MAT's UI cannot be driven from a browser at all.
