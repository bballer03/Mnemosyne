/**
 * Transport for local server mode (`mnemosyne-web`): the page is served by the
 * process that runs the desktop host's commands, and calls them over HTTP.
 */
const HOST_META = 'meta[name="mnemosyne-host"][content="local"]';
const TOKEN_KEY = "mnemosyne.localToken";

/** The run's token, or undefined when this page is not served by the local server. */
export function localHostToken(): string | undefined {
  if (!globalThis.document?.querySelector(HOST_META)) {
    return undefined;
  }
  // The router drops the query on navigation, and a reload must still work.
  const fromUrl = new URLSearchParams(globalThis.location.search).get("token");
  if (fromUrl) {
    globalThis.sessionStorage.setItem(TOKEN_KEY, fromUrl);
  }
  return fromUrl ?? globalThis.sessionStorage.getItem(TOKEN_KEY) ?? undefined;
}

/**
 * Run one command. The response is JSON lines: any number of `{"progress":…}`,
 * then `{"ok":…}` or `{"error":…}`. Errors reject with the host's message, as
 * Tauri's `invoke` does.
 */
export async function localInvoke<T>(
  token: string,
  command: string,
  args: Record<string, unknown> | undefined,
  onProgress: (payload: unknown) => void,
): Promise<T> {
  const response = await fetch(`/invoke/${command}`, {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Mnemosyne-Token": token },
    body: JSON.stringify(args ?? {}),
  });
  if (!response.ok || !response.body) {
    throw `local host answered ${response.status}`;
  }

  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let pending = "";
  for (;;) {
    const { value, done } = await reader.read();
    const lines = (pending + (value ?? "")).split("\n");
    pending = lines.pop() ?? "";
    for (const line of lines) {
      const message = JSON.parse(line) as { progress?: unknown; ok?: T; error?: string };
      if ("progress" in message) {
        onProgress(message.progress);
      } else if ("error" in message) {
        throw message.error;
      } else {
        return message.ok as T;
      }
    }
    if (done) {
      throw "local host closed the connection without an answer";
    }
  }
}
