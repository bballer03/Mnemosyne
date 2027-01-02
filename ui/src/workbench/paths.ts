/** The paths to GC roots of one object (P2-17): which rows are open, and the words of the run. */
import type { QueryBridge } from "./query-client";
import { CHUNK, keyOf, levelOf, rowsInput, type Selected, type Table } from "./table";

export const PATHS = "path2gc";
export const MERGED = "merge_shortest_paths";

/** The ways merged paths are shown, and what `-groupBy` takes for each. */
export const MERGE_GROUPINGS = [
  { value: undefined, label: "Objects", title: undefined },
  { value: "FROM_GC_ROOTS_BY_CLASS", label: "Classes from roots", title: "by class" },
  { value: "FROM_OBJECTS_BY_CLASS", label: "Classes from objects", title: "by class from objects" },
] as const;

/** `command` with `words` in place of what it says after each `-name`. */
export function withArguments(command: string[], name: string, words: string[]): string[] {
  const rest = command.filter((word, at) => word !== `-${name}` && command[at - 1] !== `-${name}`);
  return [...rest, ...words];
}

/** Levels opened without being asked; a longer path opens by hand from there. */
const OPEN_LEVELS = 200;

/** The value of the argument `-name` of a run, if it has one. */
function argument(command: string[], name: string): string | undefined {
  const at = command.indexOf(`-${name}`);
  return at < 0 ? undefined : command[at + 1];
}

/** `command` asking for `paths` paths at most. */
export function withPaths(command: string[], paths: number): string[] {
  const at = command.indexOf("-numberOfPaths");
  const rest = at < 0 ? command : command.filter((_, place) => place !== at && place !== at + 1);
  return [...rest, "-numberOfPaths", String(paths)];
}

/** A run from a row or the palette starts with one path, which is found fast. */
export function firstRun(command: string[]): string[] {
  return command[0] === PATHS && argument(command, "numberOfPaths") === undefined ? withPaths(command, 1) : command;
}

/** Weak references, and the two lists the JVM keeps of objects to finalize. */
const WEAK =
  "java.lang.ref.WeakReference:referent java.lang.ref.Finalizer:unfinalized java.lang.Runtime:<Unfinalized>";
const SOFT = "java.lang.ref.SoftReference:referent";
const PHANTOM = "java.lang.ref.PhantomReference:referent";

export type Preset = {
  label: string;
  /** What `-excludes` takes; none where the query's own default is meant. */
  excludes?: string;
  /** What the footer says of it, and the title of the tab. */
  words: string;
  title?: string;
};

/** The exclusions offered by name. The one without `excludes` is what G runs. */
export const PRESETS: Preset[] = [
  { label: "With all references", excludes: "", words: "all references followed", title: "all references" },
  { label: "Exclude weak references", excludes: WEAK, words: "weak references excluded", title: "no weak" },
  { label: "Exclude soft references", excludes: SOFT, words: "soft references excluded", title: "no soft" },
  { label: "Exclude phantom references", excludes: PHANTOM, words: "phantom references excluded", title: "no phantom" },
  { label: "Exclude soft and weak references", excludes: `${WEAK} ${SOFT}`, words: "soft and weak references excluded", title: "no soft or weak" },
  { label: "Exclude phantom and weak references", excludes: `${WEAK} ${PHANTOM}`, words: "phantom and weak references excluded", title: "no phantom or weak" },
  { label: "Exclude phantom and soft references", excludes: `${SOFT} ${PHANTOM}`, words: "phantom and soft references excluded", title: "no phantom or soft" },
  { label: "Exclude phantom, weak and soft", words: "weak, soft and phantom references excluded" },
  {
    label: "Exclude all Reference subclasses",
    excludes: "java.lang.ref.Reference:referent",
    words: "referents of all Reference subclasses excluded",
    title: "no Reference",
  },
];

/** The values of `-excludes` in a run. */
function excludesOf(command: string[]): string[] {
  return command.filter((_, at) => command[at - 1] === "-excludes");
}

function presetOf(command: string[]): Preset | undefined {
  const excludes = excludesOf(command);
  if (excludes.length > 1) return undefined;
  return PRESETS.find((preset) => preset.excludes === excludes[0]);
}

/** What the search left out, in words. */
export function excludedWords(command: string[]): string {
  return presetOf(command)?.words ?? `excluding ${excludesOf(command).join(" ")}`;
}

/** The words of a run for the title of its tab: the exclusion, if not the default. */
export function pathsTitle(command: string[]): string[] {
  const preset = presetOf(command);
  const said = preset ? preset.title : "custom excludes";
  const words = command.filter(
    (word, at) => !word.startsWith("-") && !["-excludes", "-numberOfPaths", "-groupBy"].includes(command[at - 1]!),
  );
  const grouped = MERGE_GROUPINGS.find((grouping) => grouping.value === argument(command, "groupBy"))?.title;
  return [...words, ...(grouped ? [grouped] : []), ...(said ? [`(${said})`] : [])];
}

/** The arguments that ask for `preset`. */
export function presetArguments(preset: Preset): string[] {
  return preset.excludes === undefined ? [] : ["-excludes", preset.excludes];
}

/**
 * `table` with every path open, and the end of a path selected. What was shut
 * in `before`, an earlier result of the same paths, stays shut, and the end of
 * a path that `before` does not have is the one selected.
 */
export async function openPaths(
  bridge: QueryBridge,
  table: Table,
  before?: Table,
): Promise<{ table: Table; selected?: Selected }> {
  const levels = { ...table.levels };
  const open: Table["open"] = {};
  let end: Selected | undefined;
  let fetched = 0;
  // Levels still to look at, in the order of the paths.
  const waiting: number[][] = [[]];
  for (let next = 0; next < waiting.length; next += 1) {
    const path = waiting[next]!;
    const known = new Set(before?.levels[keyOf(path)]?.chunks[0]?.map((row) => row.id));
    for (const row of levels[keyOf(path)]!.chunks[0] ?? []) {
      const here = [...path, row.id];
      const key = keyOf(here);
      if (!row.hasChildren) {
        if (!end || (before && !known.has(row.id))) {
          end = { key, path: here, cells: row.cells, subject: row.subject, name: row.name, about: row.about };
        }
        continue;
      }
      const shut = before?.levels[key] !== undefined && !before.open[key];
      if (shut || fetched >= OPEN_LEVELS) continue;
      fetched += 1;
      levels[key] = levelOf(await bridge.getQueryRows(rowsInput(table, table, here, 0, CHUNK)));
      open[key] = true;
      waiting.push(here);
    }
  }
  return { table: { ...table, levels, open }, selected: end };
}
