/** Copying the selected rows and saving a value (P2-23). */
import { NOT_AVAILABLE } from "./format";
import { queryBridge, type SelectedRows } from "./query-client";
import { message, type Selected, type Table } from "./table";

/** The most objects whose values are copied or saved at once. */
export const MOST_VALUES = 100_000;

/** Set by the view that shows the selected rows: it copies them as it shows them. */
export const selectionCopier: { run?: () => void } = {};

/** The address of the one object each row stands for, one to a line; none if a row has no one object. */
export function addresses(table: Table, rows: Selected[]): string | undefined {
  const at = table.columns.findIndex((column) => column.name === "address");
  const found = rows.map((row) => row.subject ?? (at < 0 ? null : row.cells[at]));
  return found.every((address) => typeof address === "string") ? found.join("\n") : undefined;
}

/** Each row's class, one to a line; none if a row stands for something else, such as a package. */
export function classNames(table: Table, rows: Selected[], command: string[]): string | undefined {
  const at = table.columns.findIndex((column) => column.name === "class");
  if (at < 0) return undefined;
  const grouping = (row: Selected) =>
    (command.includes("-by_package") && row.subject === undefined) ||
    ((command.includes("-by_class_loader") || command[0] === "gc_roots") && row.path.length === 1);
  if (rows.some((row) => typeof row.cells[at] !== "string" || grouping(row))) return undefined;
  return rows.map((row) => String(row.cells[at]).replace(/^class /, "")).join("\n");
}

type Value = { text: string; hex: string | null };

/** The whole text of each object the rows stand for. */
async function values(from: SelectedRows): Promise<Value[]> {
  const bridge = queryBridge()!;
  const page = await bridge.objectValues(from, MOST_VALUES);
  void bridge.closeQueryResult(page.resultId).catch(() => {});
  const value = page.columns.findIndex((column) => column.name === "value");
  const hex = page.columns.findIndex((column) => column.name === "bytes_hex");
  return page.rows.map((row) => ({ text: String(row.cells[value]), hex: row.cells[hex] as string | null }));
}

function unavailable(found: Value[]): string | undefined {
  const count = found.filter((value) => value.text === NOT_AVAILABLE).length;
  return count > 0 ? `${count} of ${found.length} values are ${NOT_AVAILABLE}.` : undefined;
}

function download(name: string, data: BlobPart) {
  const url = URL.createObjectURL(new Blob([data]));
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  link.click();
  // The download reads the URL after the click returns.
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/** Put `text` on the clipboard; `said` hears of a failure. */
export async function copyText(text: string, said: (message: string) => void) {
  try {
    await navigator.clipboard.writeText(text);
  } catch (error) {
    said(`Copy failed: ${message(error)}`);
  }
}

export async function copyValues(from: SelectedRows, said: (message: string) => void) {
  try {
    const found = await values(from);
    await copyText(found.map((value) => value.text).join("\n"), said);
    const missing = unavailable(found);
    if (missing) said(missing);
  } catch (error) {
    said(`Copy failed: ${message(error)}`);
  }
}

/** One primitive array as its bytes, big-endian as in the dump; else the values as UTF-8 text. */
export async function saveValues(from: SelectedRows, said: (message: string) => void) {
  try {
    const found = await values(from);
    const [only] = found;
    if (found.length === 1 && typeof only!.hex === "string") {
      const bytes = new Uint8Array(only!.hex.length / 2);
      for (let at = 0; at < bytes.length; at += 1) bytes[at] = parseInt(only!.hex.slice(2 * at, 2 * at + 2), 16);
      download("value.bin", bytes);
      return;
    }
    // An array whose elements the dump did not give has only its name to save.
    const missing = found.length === 1 && /^(boolean|byte|short|int|long|float|double)\[\] @ /.test(only!.text)
      ? `The array's elements are ${NOT_AVAILABLE}.`
      : unavailable(found);
    if (missing) said(missing);
    else download("value.txt", found.map((value) => value.text).join("\n"));
  } catch (error) {
    said(`Save failed: ${message(error)}`);
  }
}
