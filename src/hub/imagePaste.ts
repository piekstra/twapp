import type { AgentProvider } from "../types";

// xterm normally pastes text/plain. Let Codex read the original image from
// the system clipboard with its Ctrl-V binding, outside bracketed paste.
export function isCodexImagePaste(provider: AgentProvider | undefined, tab: string, data: DataTransfer) {
  return provider === "codex" && tab === "main" &&
    (Array.from(data.items).some((item) => item.kind === "file" && item.type.startsWith("image/")) ||
      Array.from(data.files).some((file) => file.type.startsWith("image/")));
}
