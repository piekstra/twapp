/**
 * For a field that takes search text or an identifier (a path, ticket, repo
 * or permission rule) rather than words: macOS spelling correction and
 * capitalization would rewrite the few characters typed.
 */
export const PLAIN_INPUT = { spellCheck: false, autoCorrect: "off", autoCapitalize: "off" } as const;
