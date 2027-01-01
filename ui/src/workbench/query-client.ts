/** The registry queries of the open heap, as the host answers them (P2-25). */
export type QueryColumn = {
  name: string;
  type: "address" | "text" | "count" | "bytes" | "share";
};

export type QueryInfo = {
  name: string;
  category: string;
  help: string;
  objects: "none" | "optional" | "required";
  /** The on/off arguments. */
  flags: { name: string; help: string }[];
};

export type QueryCell = string | number | boolean | null | [part: number, whole: number];

/** `id` names the row within its level, however the level is sorted and filtered. */
/** `atLeast`: the row's retained size is a lower bound. */
export type QueryRow = { id: number; cells: QueryCell[]; hasChildren: boolean; atLeast?: boolean };

/** The retained size of the row at `path`. */
export type RetainedRow = { path: number[]; bytes: number; atLeast: boolean };

export type QueryPage = {
  resultId: string;
  columns: QueryColumn[];
  tree: boolean;
  /** The rows of the level that pass the filters. */
  totalRows: number;
  /** Sums over those rows, of the columns that can be summed. */
  totals: Record<string, number>;
  rows: QueryRow[];
  note: string | null;
};

/** Rows of an earlier result, each by its path of row ids. */
export type SelectedRows = { resultId: string; rows: number[][] };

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
  getQueryRows: (input: RowsInput) => Promise<QueryPage>;
  /** `precise`: measure each retained set, else a quick lower bound. */
  calculateRetained: (resultId: string, rows: number[][], precise: boolean) => Promise<RetainedRow[]>;
  closeQueryResult: (resultId: string) => Promise<void>;
};

declare global {
  interface Window {
    __MNEMOSYNE_QUERY_BRIDGE__?: QueryBridge;
  }
}

export function queryBridge(): QueryBridge | undefined {
  return globalThis.window?.__MNEMOSYNE_QUERY_BRIDGE__;
}
