/** The paths to GC roots of one object (P2-17): which rows are open, and the words of the run. */
import type { QueryBridge } from "./query-client";
import { CHUNK, keyOf, levelOf, rowsInput, type Selected, type Table } from "./table";

export const PATHS = "path2gc";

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

/** What the search left out, in words. */
export function excludedWords(command: string[]): string {
  const excludes = argument(command, "excludes");
  if (excludes === undefined) return "weak, soft and phantom references excluded";
  return excludes === "" ? "all references followed" : `excluding ${excludes}`;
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
          end = { key, path: here, cells: row.cells, subject: row.subject };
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
