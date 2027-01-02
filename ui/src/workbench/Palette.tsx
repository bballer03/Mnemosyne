import { Fragment, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";

import { count, sentenceCase } from "./format";
import { queryBridge, type QueryInfo } from "./query-client";
import type { From, Run } from "./store";

/** What can be run: a line of the palette. */
type Entry = {
  section: string;
  label: string;
  side?: string;
  help?: string;
  query?: QueryInfo;
  onRows?: boolean;
  run: () => void;
};

/** The words of a typed command line. Quotes keep spaces, and an OQL select runs to its `;`. */
export function words(line: string): string[] {
  const found = line.match(/select\s[^;]*;|"[^"]*"|\S+/gi) ?? [];
  return found.map((word) => (word.startsWith('"') ? word.slice(1, -1) : word));
}

const plain = (text: string) => text.trim().toLowerCase().replace(/_/g, " ");

/** The text with the typed part of it in bold. */
function marked(text: string, typed: string): ReactNode {
  const at = typed ? text.toLowerCase().indexOf(typed) : -1;
  if (at < 0) return text;
  return (
    <>
      {text.slice(0, at)}
      <b>{text.slice(at, at + typed.length)}</b>
      {text.slice(at + typed.length)}
    </>
  );
}

const CLASSES_SHOWN = 5;

type Classes =
  | { rows: { name: string; objects: number }[]; of: number }
  | { error: string }
  /** Asked for, and not answered yet. */
  | "looking";

/** Classes whose name holds the typed text, from a histogram held while the palette is open. */
function useClasses(text: string): Classes | undefined {
  const [found, setFound] = useState<Classes>();
  const held = useRef<Promise<string> | undefined>(undefined);
  useEffect(
    () => () => {
      const kept = held.current;
      held.current = undefined;
      void kept?.then((id) => queryBridge()?.closeQueryResult(id)).catch(() => undefined);
    },
    [],
  );
  useEffect(() => {
    let wanted = true;
    const typed = text.trim();
    const bridge = queryBridge();
    // An address is not looked for among the names.
    if (!bridge || typed.length < 2 || /\s/.test(typed) || /^0x/i.test(typed)) {
      setFound(undefined);
      return;
    }
    setFound("looking");
    held.current ??= bridge.heapClasses().then((page) => page.resultId);
    held.current
      .then((resultId) =>
        bridge.getQueryRows({
          resultId,
          path: [],
          sort: "objects:desc",
          filters: [`class=(?i)${typed.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`],
          offset: 0,
          limit: CLASSES_SHOWN,
        }),
      )
      .then((page) => {
        if (!wanted) return;
        const rows = page.rows.map((row) => ({ name: String(row.cells[0]), objects: Number(row.cells[1]) }));
        setFound({ rows, of: page.totalRows });
      })
      .catch((error: unknown) => {
        // Asked again at the next key.
        held.current = undefined;
        if (wanted) setFound({ error: error instanceof Error ? error.message : String(error) });
      });
    return () => {
      wanted = false;
    };
  }, [text]);
  return found;
}

/** Focus goes back to where it was when a layer over the page closes. */
function useReturnFocus() {
  // Read in the first render: `autoFocus` moves the focus before any effect runs.
  const [before] = useState(() => document.activeElement as HTMLElement | null);
  useLayoutEffect(() => {
    return () => {
      // It is gone where a failed run replaced the table: then the table takes the keys.
      const back = before?.isConnected && before !== document.body ? before : undefined;
      (back ?? document.querySelector<HTMLElement>(".wb-scroll"))?.focus();
    };
  }, [before]);
}

type PaletteProps = {
  queries: QueryInfo[];
  error?: string;
  /** An address that led nowhere, to be corrected. */
  initial?: { text: string; error: string };
  busy: boolean;
  /** The selected rows of the shown result, and how many objects they stand for. */
  selection?: { from: From; rows: number; objects: number };
  recent: Run[];
  onAddress: (address: string) => void;
  onRun: (command: string[], from?: From) => void;
  /** Ask for the arguments of a query first. */
  onArguments: (query: QueryInfo, from?: From) => void;
  onReopen: (run: Run) => void;
  onClose: () => void;
};

/** One search box for the queries, typed commands and classes. */
export function Palette(props: PaletteProps) {
  const { queries, error, busy, selection, recent, onClose } = props;
  const [text, setText] = useState(props.initial?.text ?? "");
  const [at, setAt] = useState(0);
  const typed = plain(text);
  const classes = useClasses(text);
  const listed = typeof classes === "object" && "rows" in classes ? classes : undefined;
  const list = useRef<HTMLDivElement>(null);
  useReturnFocus();

  /** A query with nothing left to ask runs at once. */
  const start = (query: QueryInfo, from?: From) =>
    query.objects === "required" && !from ? props.onArguments(query) : props.onRun([query.name], from);
  const entry = (section: string, query: QueryInfo, onRows: boolean): Entry => ({
    section,
    query,
    onRows,
    label: sentenceCase(query.name),
    side: query.category,
    help: query.help,
    run: () => start(query, onRows ? selection!.from : undefined),
  });
  // By the command's name, or by the one shown where that differs.
  const matching = queries.filter((query) =>
    [query.name, sentenceCase(query.name)].some((name) => plain(name).includes(typed)),
  );

  // What starts with 0x is an address, and nothing else is looked for.
  const address = /^0x/i.test(text.trim()) ? text.trim().toLowerCase() : undefined;
  const wrong =
    address !== undefined && !/^0x[0-9a-f]+$/.test(address)
      ? "Not an address: an address is 0x and hex digits."
      : text === props.initial?.text
        ? props.initial.error
        : undefined;

  const entries: Entry[] = [];
  if (address && /^0x[0-9a-f]+$/.test(address)) {
    entries.push({ section: "Address", label: `Open the object at ${address}`, run: () => props.onAddress(address) });
  }
  const line = words(text);
  if (line.length > 1 && queries.some((query) => query.name === line[0])) {
    entries.push({ section: "Command", label: text.trim(), run: () => props.onRun(line) });
  }
  if (!typed) {
    for (const run of recent) {
      entries.push({ section: "Recent", label: run.title, run: () => props.onReopen(run) });
    }
  }
  if (selection && selection.objects > 0) {
    const on = `Run on ${count(selection.rows)} selected ${selection.rows > 1 ? "rows" : "row"}`;
    entries.push(...matching.filter((query) => query.objects !== "none").map((query) => entry(on, query, true)));
  }
  entries.push(
    ...matching.filter((query) => query.objects !== "required").map((q) => entry("Run on the whole heap", q, false)),
  );
  // With nothing selected, a query that needs objects asks for them.
  if (!selection || selection.objects === 0) {
    const needing = matching.filter((query) => query.objects === "required");
    entries.push(...needing.map((query) => entry("Choose the objects first", query, false)));
  }
  for (const found of listed?.rows ?? []) {
    entries.push({
      section: "Classes",
      label: found.name,
      side: `${count(found.objects)} ${found.objects === 1 ? "object" : "objects"}`,
      help: "List the objects of this class",
      run: () => props.onRun(["list_objects", found.name]),
    });
  }
  // A query typed by its whole name comes first, before any that only holds it.
  const named = entries.findIndex((found) => found.query && plain(found.query.name) === typed);
  if (named > 0) entries.unshift(...entries.splice(named, 1));
  const chosen = entries[Math.min(at, entries.length - 1)];

  function run(picked: Entry, ask: boolean) {
    if (ask && picked.query) {
      onClose();
      props.onArguments(picked.query, picked.onRows ? selection!.from : undefined);
    } else if (!busy) {
      onClose();
      picked.run();
    }
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      const next = entries.length ? (Math.min(at, entries.length - 1) + step + entries.length) % entries.length : 0;
      setAt(next);
      list.current?.querySelectorAll('[role="option"]')[next]?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "Enter" && chosen) {
      event.preventDefault();
      run(chosen, event.shiftKey);
    } else if (event.key === "Tab") {
      // The search box is all there is to focus.
      event.preventDefault();
    }
  }

  return (
    <div className="wb-over" onPointerDown={(event) => event.target === event.currentTarget && onClose()}>
      <div className="wb-palette" role="dialog" aria-modal="true" aria-label="Command palette">
        <input
          autoFocus
          role="combobox"
          aria-expanded="true"
          aria-controls="wb-palette-list"
          aria-activedescendant={chosen ? `wb-option-${entries.indexOf(chosen)}` : undefined}
          aria-label="Search queries, commands and classes"
          placeholder="Run a query, type a command, or find a class"
          spellCheck={false}
          value={text}
          onChange={(event) => {
            setText(event.target.value);
            setAt(0);
          }}
          onKeyDown={onKey}
        />
        <div ref={list} id="wb-palette-list" role="listbox" aria-label="Matches">
          {error ? <p className="wb-bad">{error}</p> : null}
          {wrong ? (
            <p className="wb-bad" role="alert">
              {wrong}
            </p>
          ) : null}
          {entries.map((line, index) => (
            <div key={`${line.section} ${line.label} ${index}`} style={{ display: "contents" }}>
              {line.section !== entries[index - 1]?.section ? (
                <div role="presentation" className="wb-section">
                  {line.section}
                </div>
              ) : null}
              <div
                id={`wb-option-${index}`}
                role="option"
                aria-selected={line === chosen}
                aria-disabled={busy}
                className={["Classes", "Command", "Address"].includes(line.section) ? "wb-mono" : undefined}
                title={line.help}
                onPointerMove={() => setAt(index)}
                onClick={(event) => run(line, event.shiftKey)}
              >
                <span>{marked(line.label, typed)}</span>
                <span className="wb-muted">{line.side}</span>
                <span className="wb-mono wb-muted">{line === chosen ? "Enter" : ""}</span>
              </div>
            </div>
          ))}
          {listed && listed.of > listed.rows.length ? (
            <p className="wb-muted">
              {count(listed.rows.length)} of {count(listed.of)} classes. Type more of the name.
            </p>
          ) : null}
          {classes === "looking" ? <p className="wb-muted">Looking for classes…</p> : null}
          {typeof classes === "object" && "error" in classes ? (
            <p className="wb-bad">Classes are not available: {classes.error}</p>
          ) : null}
          {entries.length === 0 && !error && !wrong && (!classes || listed) ? (
            <p className="wb-muted">Nothing matches.</p>
          ) : null}
        </div>
        <p className="wb-muted">
          {chosen?.help ?? "Up and Down choose, Enter runs, Escape closes."}
          {chosen?.query ? <span> Shift Enter sets its arguments.</span> : null}
        </p>
      </div>
    </div>
  );
}

const NAMES_ASKED = 200;

/** The names the fields of a set's classes give to `-f`, or to `-x` with the class. */
function FieldNames({ flag, args, from, value, onChange }: {
  flag: "f" | "x";
  /** The set as the query takes it, after the command's name. */
  args: string[];
  from?: From;
  value: string;
  onChange: (value: string) => void;
}) {
  const [found, setFound] = useState<{ names: string[]; rows: number; of: number } | { error: string }>();
  const key = JSON.stringify([args, from]);
  useEffect(() => {
    let wanted = true;
    setFound(undefined);
    const bridge = queryBridge();
    if (!bridge || (!from && args.every((arg) => arg.startsWith("-")))) return;
    // The set may still be typed.
    const timer = setTimeout(() => {
      bridge.referenceFields(args, from, NAMES_ASKED).then(
        (page) => {
          void bridge.closeQueryResult(page.resultId).catch(() => undefined);
          if (!wanted) return;
          const names = page.rows.map((row) => (flag === "f" ? `${row.cells[1]}` : `${row.cells[0]}:${row.cells[1]}`));
          setFound({ names: [...new Set(names)], rows: page.rows.length, of: page.totalRows });
        },
        (error: unknown) => wanted && setFound({ error: error instanceof Error ? error.message : String(error) }),
      );
    }, 300);
    return () => {
      wanted = false;
      clearTimeout(timer);
    };
  }, [key, flag]);
  if (!found) return null;
  if ("error" in found) return <p className="wb-muted">Field names are not available: {found.error}</p>;
  if (found.names.length === 0) return <p className="wb-muted">The set's classes have no field that references.</p>;
  const chosen = value.split(flag === "f" ? /[,\s]+/ : /\s+/).filter(Boolean);
  const toggle = (name: string) =>
    onChange((chosen.includes(name) ? chosen.filter((other) => other !== name) : [...chosen, name]).join(" "));
  return (
    <>
      <div className="wb-names" role="group" aria-label={`Field names for -${flag}`}>
        {found.names.map((name) => (
          <button key={name} type="button" className="wb-mono" aria-pressed={chosen.includes(name)} onClick={() => toggle(name)}>
            {name}
          </button>
        ))}
      </div>
      {found.of > found.rows ? (
        <p className="wb-muted">
          Names from the first {count(found.rows)} of {count(found.of)} class fields. Any other can be typed.
        </p>
      ) : null}
    </>
  );
}

export type Asked = {
  /** The tab of paths to GC roots that the run takes the place of. */
  replaces?: string;
  query: QueryInfo;
  from?: From;
  /** Objects the selected rows stand for, and what the field calls them. */
  objects?: number;
  named?: string;
  /** As the user left them, after a run that failed. */
  values?: { text: string; flags: string[]; written?: Record<string, string> };
  error?: string;
};

type ArgumentsProps = {
  asked: Asked;
  busy: boolean;
  onRun: (command: string[], from: From | undefined, values: NonNullable<Asked["values"]>) => void;
  onClose: () => void;
};

/** One field for each argument the query declares. */
export function ArgumentDialog({ asked, busy, onRun, onClose }: ArgumentsProps) {
  const { query, from, error } = asked;
  const [text, setText] = useState(asked.values?.text ?? asked.named ?? "");
  const [flags, setFlags] = useState(asked.values?.flags ?? []);
  // The arguments with a value that were written over.
  const [written, setWritten] = useState(asked.values?.written ?? {});
  const form = useRef<HTMLFormElement>(null);
  useReturnFocus();
  // The first field, or Run where there is none.
  useLayoutEffect(() => {
    form.current?.querySelector<HTMLElement>("textarea, input, [type=submit]")?.focus();
  }, []);
  // The field names the selection until it is written over.
  const selected = from !== undefined && text === asked.named;
  const typed = text.split("\n").map((line) => line.trim()).filter(Boolean);
  // The flags that change what the set holds, which its field names follow.
  const setArguments = [...(selected ? [] : typed), ...flags.map((flag) => `-${flag}`)];

  function submit() {
    if (busy) return;
    const values = query.objects === "none" || selected ? [] : text.split("\n").map((line) => line.trim());
    const command = [
      query.name,
      ...values.filter(Boolean),
      ...flags.map((flag) => `-${flag}`),
      ...Object.entries(written).flatMap(([name, value]) => [`-${name}`, value]),
    ];
    onRun(command, selected ? from : undefined, { text, flags, written });
  }

  return (
    <div className="wb-over" onPointerDown={(event) => event.target === event.currentTarget && onClose()}>
      <form
        ref={form}
        className="wb-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={sentenceCase(query.name)}
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter" && event.ctrlKey) {
            event.preventDefault();
            submit();
          }
        }}
      >
        <header>
          <h2>{sentenceCase(query.name)}</h2>
          <p>{query.help}</p>
        </header>
        <div className="wb-fields">
          {query.objects === "none" ? null : (
            <>
              <label htmlFor="wb-objects">
                Objects{query.objects === "required" ? <span className="wb-muted"> (required)</span> : null}
              </label>
              <div>
                <textarea
                  id="wb-objects"
                  className="wb-mono"
                  rows={2}
                  spellCheck={false}
                  aria-required={query.objects === "required"}
                  value={text}
                  onChange={(event) => setText(event.target.value)}
                />
                <p className="wb-muted">
                  {selected
                    ? `${count(asked.objects ?? 0)} objects, from your selection`
                    : "Class name patterns, 0x addresses or OQL selects ending in ;, one a line"}
                  {query.objects === "optional" && !text ? ". Empty: the whole heap" : ""}
                </p>
              </div>
            </>
          )}
          {query.flags.map((flag) => typeof flag.default === "string" ? (
            <Fragment key={flag.name}>
              <label htmlFor={`wb-${flag.name}`}>{sentenceCase(flag.name)}</label>
              <div>
                <input
                  id={`wb-${flag.name}`}
                  className="wb-mono"
                  spellCheck={false}
                  value={written[flag.name] ?? flag.default}
                  onChange={(event) => setWritten({ ...written, [flag.name]: event.target.value })}
                />
                <p className="wb-muted">{sentenceCase(flag.help)}</p>
                {flag.name === "f" || flag.name === "x" ? (
                  <FieldNames
                    flag={flag.name}
                    args={setArguments}
                    from={selected ? from : undefined}
                    value={written[flag.name] ?? ""}
                    onChange={(value) => setWritten({ ...written, [flag.name]: value })}
                  />
                ) : null}
              </div>
            </Fragment>
          ) : (
            <label key={flag.name} className="wb-flag">
              <input
                type="checkbox"
                checked={flags.includes(flag.name)}
                onChange={(event) =>
                  setFlags(event.target.checked ? [...flags, flag.name] : flags.filter((name) => name !== flag.name))
                }
              />
              <span>{sentenceCase(flag.name)}</span>
              <span className="wb-muted">{flag.help}</span>
            </label>
          ))}
          {query.objects === "none" && query.flags.length === 0 ? (
            <p className="wb-muted">This query takes no arguments.</p>
          ) : null}
        </div>
        {error ? (
          <p className="wb-bad" role="alert">
            {error}
          </p>
        ) : null}
        <footer>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="wb-main" disabled={busy}>
            Run
          </button>
        </footer>
      </form>
    </div>
  );
}
