/** Where the window keeps, per session, the newest image the user closed the
 * strip on: `{ version: 1, closed: { [session key]: tool call } }`. */
const KEY = "twapp-closed-images";
const VERSION = 1;

export function loadClosedImages(): Record<string, string> {
  try {
    const parsed = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (!parsed || parsed.version !== VERSION || typeof parsed.closed !== "object" || Array.isArray(parsed.closed)) return {};
    return Object.fromEntries(Object.entries(parsed.closed).filter((e): e is [string, string] => typeof e[1] === "string"));
  } catch {
    return {};
  }
}

export function saveClosedImages(closed: Record<string, string>) {
  try {
    localStorage.setItem(KEY, JSON.stringify({ version: VERSION, closed }));
  } catch {
    // Without storage the strip stays closed for this run only.
  }
}
