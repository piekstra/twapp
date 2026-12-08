import { hubApi } from "./api";

/** Lines copied to the window's log per minute, so a loop of errors cannot fill it. */
const PER_MINUTE = 20;

/**
 * Copy the page's console errors and warnings to the window's log, where
 * they outlive the page. Tauri reports a terminal output message it failed
 * to fetch only on the console, and that is what explains a terminal whose
 * output stopped.
 */
export function copyConsoleToLog() {
  let windowStart = 0;
  let sent = 0;
  for (const level of ["error", "warn"] as const) {
    const original = console[level].bind(console);
    console[level] = (...args: unknown[]) => {
      original(...args);
      const now = Date.now();
      if (now - windowStart > 60_000) {
        windowStart = now;
        sent = 0;
      }
      if (++sent > PER_MINUTE) return;
      hubApi.log(`console.${level}: ${args.map(describe).join(" ")}`);
    };
  }
}

function describe(value: unknown): string {
  if (value instanceof Error) return `${value.name}: ${value.message}`;
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}
