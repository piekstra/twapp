import { expect, it } from "vitest";
import { isCodexImagePaste } from "./imagePaste";

const text = { kind: "string", type: "text/plain" };
const image = { kind: "file", type: "image/png" };
const clipboard = (...items: typeof text[]) => ({ items, files: [] } as unknown as DataTransfer);

it("routes an image once even when the clipboard offers text too", () => {
  expect(isCodexImagePaste("codex", "main", clipboard(text, image))).toBe(true);
  expect(isCodexImagePaste("codex", "main", { files: [image], items: [] } as unknown as DataTransfer)).toBe(true);
});

it("leaves text, other files, shells and other providers to xterm", () => {
  expect(isCodexImagePaste("codex", "main", clipboard(text))).toBe(false);
  expect(isCodexImagePaste("codex", "main", clipboard({ ...image, type: "application/pdf" }))).toBe(false);
  expect(isCodexImagePaste("codex", "shell", clipboard(image))).toBe(false);
  expect(isCodexImagePaste("claude", "main", clipboard(image))).toBe(false);
});
