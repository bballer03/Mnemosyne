/** The registry queries of the open heap, as the host answers them (P2-25). */
export type QueryColumn = {
  name: string;
  type: "address" | "text" | "count" | "bytes" | "share";
};

export type QueryInfo = {
  name: string;
  category: string;
  help: string;
  objects: "none" | "optional" | "required" | "one";
  /** The arguments. One with a `default` takes a value; the others are on or off. */
  flags: { name: string; help: string; default?: string | null }[];
  /** Menu entries that run the query with fixed arguments. */
  presets?: { label: string; arguments: string[] }[];
};

export type QueryCell = string | number | boolean | null | [part: number, whole: number];

/** What is said of a row of an object list besides its cells. */
export type About = {
  /** The fields that make the link to the row above. */
  field?: string;
  roots?: string[];
  /** How many rows the row opens to. */
  children: number;
};

/** `id` names the row within its level, however the level is sorted and filtered. */
/** `atLeast`: the row's retained size is a lower bound. */
/** `subject`: the address of the one object or class the row stands for. */
export type QueryRow = {
  id: number;
  cells: QueryCell[];
  hasChildren: boolean;
  atLeast?: boolean;
  /** What the object is called beside its class and address. */
  name?: string;
  about?: About;
  subject?: string;
};

/** The retained size of the row at `path`. */
export type RetainedRow = { path: number[]; bytes: number; atLeast: boolean };

export type QueryPage = {
  resultId: string;
  columns: QueryColumn[];
  tree: boolean;
  /** The rows are objects that open to their references. */
  objects?: boolean;
  /** What a second set of a row is called, where rows have two. */
  otherSet?: string | null;
  /** The rows of the level that pass the filters. */
  totalRows: number;
  /** Sums over those rows, of the columns that can be summed. */
  totals: Record<string, number>;
  rows: QueryRow[];
  /** Set if the file holds several heaps: the one read, from 1, and when each starts. */
  heaps?: Heaps | null;
  /** What a result of `path2gc` holds. */
  paths?: PathsFound;
};

export type Heaps = { read: number; seconds: number[] };

/** `more`: there is at least one path more. */
/** `of` is set for the merged paths of a set: `count` of its `of` objects have a path. */
export type PathsFound = { count: number; more: boolean; excluding: boolean; of?: number };

/** Rows of an earlier result, each by its path of row ids. */
/** `dominated`: the rows' second sets, called `otherSet`. */
export type SelectedRows = { resultId: string; rows: number[][]; dominated?: boolean };

export type RowsInput = {
  resultId: string;
  /** The ids of the row whose level is asked for; empty for the top level. */
  path: number[];
  /** `column:asc` or `column:desc`. */
  sort?: string;
  /** `column=criteria`. */
  filters: string[];
  offset: number;
  limit: number;
};

export type QueryBridge = {
  listQueries: () => Promise<QueryInfo[]>;
  /** `from`: rows whose objects the query takes. */
  runQuery: (command: string[], from?: SelectedRows) => Promise<QueryPage>;
  /** `operationId`: what to cancel it by. */
  getQueryRows: (input: RowsInput, operationId?: string) => Promise<QueryPage>;
  /** `histogram` of the heap, to find classes in, beside any running query. */
  heapClasses: () => Promise<QueryPage>;
  /** `object_info` of the object at `address`, beside any running query. */
  inspect: (address: string) => Promise<QueryPage>;
  /** `precise`: measure each retained set, else a quick lower bound. */
  calculateRetained: (resultId: string, rows: number[][], precise: boolean) => Promise<RetainedRow[]>;
  closeQueryResult: (resultId: string) => Promise<void>;
  /** What the selected rows stand for, with an OQL select of it if there is one. */
  getSelection: (from: SelectedRows) => Promise<{ objects: number; oql: string | null }>;
  /** `object_values` of the selected rows' objects, beside any running query. */
  objectValues: (from: SelectedRows, limit: number) => Promise<QueryPage>;
  /** `reference_fields` of a set (objects as typed, or selected rows), beside any running query. */
  referenceFields: (args: string[], from: SelectedRows | undefined, limit: number) => Promise<QueryPage>;
};

declare global {
  interface Window {
    __MNEMOSYNE_QUERY_BRIDGE__?: QueryBridge;
  }
}

export function queryBridge(): QueryBridge | undefined {
  return globalThis.window?.__MNEMOSYNE_QUERY_BRIDGE__;
}
