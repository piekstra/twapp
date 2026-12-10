/** Where the window keeps, per session, the turn whose images the user closed. */
export const CLOSED_IMAGE_TURNS_KEY = "twapp-closed-image-turns";

export function loadClosedTurns(): Record<string, string> {
  try {
    const parsed = JSON.parse(localStorage.getItem(CLOSED_IMAGE_TURNS_KEY) ?? "{}");
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    return Object.fromEntries(Object.entries(parsed).filter((e): e is [string, string] => typeof e[1] === "string"));
  } catch {
    return {};
  }
}
