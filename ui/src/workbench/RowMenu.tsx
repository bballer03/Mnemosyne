import {
  createContext,
  useContext,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type Dispatch,
  type ReactNode,
  type SetStateAction,
} from "react";

import { addresses, classNames, copyText, copyValues, MOST_VALUES, saveValues, selectionCopier } from "./copy";
import { count, sentenceCase } from "./format";
import { Menu, type At } from "./Menu";
import { PATHS, presetArguments, PRESETS } from "./paths";
import { queryBridge, type QueryInfo } from "./query-client";
import { message, type Selected, type Table } from "./table";

/** The queries that take one set of the selected rows, in the registry's order. */
type Group = { label?: string; queries: QueryInfo[]; dominated: boolean };

type Props = {
  at: At;
  /** One group, or one for each set where the rows have two. */
  groups: Group[];
  busy: boolean;
  onRun: (query: string, flags: string[], dominated: boolean) => void;
  /** Ask for the fields that paths to GC roots are not to follow. */
  /** Asks for the arguments of `query` first. */
  onCustom: (query: string, dominated: boolean) => void;
  onClose: () => void;
  /** Absent where the menu is not of the rows. */
  copy?: CopySource;
};

/** Which submenu of the menu is open: one at a time. */
const OpenSubmenu = createContext<[string | undefined, Dispatch<SetStateAction<string | undefined>>]>([
  undefined,
  () => {},
]);

/** What can be run on the selected rows, grouped by set and category. */
export function RowMenu({ at, groups, busy, onRun, onCustom, onClose, copy }: Props) {
  const submenu = useState<string>();
  return (
    <OpenSubmenu.Provider value={submenu}>
    <Menu at={at} label="Queries for the selected rows" onClose={onClose}>
      {groups.map((set, place) => (
        <div key={set.label ?? ""} role="group" aria-label={set.label} style={{ display: "contents" }}>
          {place > 0 ? <div role="separator" /> : null}
          {set.label ? <div className="wb-menu-heading">{set.label}</div> : null}
          <Queries
            queries={set.queries}
            busy={busy}
            onRun={(query, flags) => onRun(query, flags, set.dominated)}
            onCustom={(query) => onCustom(query, set.dominated)}
            onClose={onClose}
          />
        </div>
      ))}
      {copy ? (
        <>
          <div role="separator" />
          <CopyMenu {...copy} onClose={onClose} />
        </>
      ) : null}
    </Menu>
    </OpenSubmenu.Provider>
  );
}

type QueriesProps = Pick<Props, "busy" | "onClose"> & {
  queries: QueryInfo[];
  onRun: (query: string, flags: string[]) => void;
  onCustom: (query: string) => void;
};

type PathsMenuProps = {
  busy: boolean;
  /** The arguments of the chosen exclusions. */
  onPick: (flags: string[]) => void;
  onCustom: () => void;
};

/** The choices of which references paths to GC roots follow. */
export function PathChoices({ busy, onPick, onCustom }: PathsMenuProps) {
  return (
    <>
      {PRESETS.map((preset) => (
        <button key={preset.label} type="button" role="menuitem" disabled={busy} onClick={() => onPick(presetArguments(preset))}>
          {preset.label}
          {preset.excludes === undefined ? <span className="wb-mono wb-muted">G</span> : null}
        </button>
      ))}
      <div role="separator" />
      <button type="button" role="menuitem" disabled={busy} onClick={onCustom}>
        Exclude custom fields…
      </button>
    </>
  );
}

type SubmenuProps = { label: string; disabled?: boolean; children: ReactNode; onOpen?: () => void };

/** An entry that opens the choices beside it, on a click or the right arrow. */
function Submenu({ label, disabled, children, onOpen }: SubmenuProps) {
  const id = useId();
  const [shown, setShown] = useContext(OpenSubmenu);
  const [placed, setAt] = useState<At>();
  const at = shown === id ? placed : undefined;
  // Opened by the keyboard, the choices take the focus.
  const keyed = useRef(false);
  const choices = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (at && keyed.current) choices.current?.querySelector<HTMLButtonElement>("button:enabled")?.focus();
  }, [at]);
  const open = (entry: HTMLElement) => {
    const { right, left, top } = entry.getBoundingClientRect();
    // Beside the menu, on the side that has the room.
    const width = 290;
    setShown(id);
    setAt({ x: right + width > window.innerWidth ? left - width : right, y: Math.min(top, window.innerHeight - 320) });
    onOpen?.();
  };
  return (
    <div style={{ display: "contents" }}>
      <button
        type="button"
        role="menuitem"
        aria-haspopup="menu"
        aria-expanded={at !== undefined}
        disabled={disabled}
        onClick={(event) => {
          // Enter and Space click without a pointer.
          keyed.current = event.detail === 0;
          if (at) setAt(undefined);
          else open(event.currentTarget);
        }}
        onKeyDown={(event) => {
          if (event.key !== "ArrowRight") return;
          keyed.current = true;
          open(event.currentTarget);
        }}
      >
        {label}<span aria-hidden="true">›</span>
      </button>
      {at ? (
        <div
          ref={choices}
          className="wb-menu wb-submenu"
          role="menu"
          aria-label={label}
          style={{ left: at.x, top: at.y }}
          onKeyDown={(event) => {
            if (event.key !== "ArrowLeft") return;
            const entry = event.currentTarget.previousElementSibling as HTMLElement;
            setAt(undefined);
            entry.focus();
          }}
        >
          {children}
        </div>
      ) : null}
    </div>
  );
}

/** The copy entries of the selected rows of a result. */
export type CopySource = {
  table: Table;
  rows: Selected[];
  command: string[];
  /** How many objects the rows stand for. */
  objects: number;
  /** Says why something could not be done. */
  said: (message: string) => void;
};

function CopyMenu({ table, rows, command, objects, said, onClose }: CopySource & { onClose: () => void }) {
  const from = { resultId: table.resultId, rows: rows.map((row) => row.path) };
  // Asked for when the entries are shown: a null is a set the language cannot name.
  const [oql, setOql] = useState<{ text: string | null } | { error: string }>();
  function ask() {
    queryBridge()!
      .getSelection(from)
      .then(
        (selection) => setOql({ text: selection.oql }),
        (error: unknown) => setOql({ error: message(error) }),
      );
  }
  const address = addresses(table, rows);
  const named = classNames(table, rows, command);
  const tooMany = objects > MOST_VALUES ? `More than ${count(MOST_VALUES)} objects are selected` : undefined;
  const none = objects === 0 ? "The rows stand for no object" : tooMany;
  const noOql = !oql
    ? "Looking for a query…"
    : "error" in oql
      ? oql.error
      : oql.text === null
        ? "The query language cannot name this set, or it is too large to write out"
        : undefined;
  const entry = (label: string, reason: string | undefined, run: () => void, key?: string) => (
    <button
      type="button"
      role="menuitem"
      disabled={reason !== undefined}
      title={reason}
      onClick={() => {
        onClose();
        run();
      }}
    >
      {label}
      {key ? <span className="wb-mono wb-muted">{key}</span> : null}
    </button>
  );
  return (
    <Submenu label="Copy" onOpen={ask}>
      {entry("Address", address === undefined ? "A selected row stands for no one object" : undefined, () =>
        void copyText(address!, said),
      )}
      {entry("Class name", named === undefined ? "A selected row has no class name" : undefined, () =>
        void copyText(named!, said),
      )}
      {entry("Value", none, () => void copyValues(from, said))}
      {entry("OQL query", noOql, () => void copyText((oql as { text: string }).text, said))}
      {entry("Selection", selectionCopier.run ? undefined : "These rows cannot be copied as shown", () => selectionCopier.run!(), "Ctrl C")}
      <div role="separator" />
      {entry("Save value to file…", none, () => void saveValues(from, said))}
    </Submenu>
  );
}

function Queries({ queries, busy, onRun, onCustom, onClose }: QueriesProps) {
  const categories = [...new Set(queries.map((query) => query.category))];

  return (
    <>
      {categories.map((category, group) => (
        <div key={category} role="group" aria-label={category} style={{ display: "contents" }}>
          {group > 0 ? <div role="separator" /> : null}
          {queries
            .filter((query) => query.category === category)
            // A list of objects opens to what they point at, or to what points at them.
            .flatMap((query) =>
              query.flags.some((flag) => flag.name === "inbound")
                ? [
                    { query, label: `${sentenceCase(query.name)}: outgoing references`, flags: [] },
                    { query, label: `${sentenceCase(query.name)}: incoming references`, flags: ["-inbound"] },
                  ]
                : [{ query, label: sentenceCase(query.name), flags: [] }],
            )
            .map(({ query, label, flags }) =>
              query.name === PATHS ? (
                <Submenu key={label} label="Paths to GC roots" disabled={busy}>
                  <PathChoices
                    busy={busy}
                    onPick={(chosen) => {
                      onClose();
                      onRun(query.name, chosen);
                    }}
                    onCustom={() => {
                      onClose();
                      onCustom(query.name);
                    }}
                  />
                </Submenu>
              ) : (
              <button
                key={label}
                type="button"
                role="menuitem"
                disabled={busy}
                title={query.help}
                onClick={() => {
                  onClose();
                  // Without exclusions it is the plain retained set, so they are asked for.
                  if (query.name === "customized_retained_set") onCustom(query.name);
                  else onRun(query.name, flags);
                }}
              >
                {query.name === "customized_retained_set" ? `${label}…` : label}
              </button>
              ),
            )}
        </div>
      ))}
    </>
  );
}
