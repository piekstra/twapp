import { useState } from "react";
import { copyText } from "./api";

/** Copies a command. The button keeps its name; a polite status region says
 * that it worked. */
export default function CopyButton({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false);
  const copy = () =>
    copyText(text)
      .then(() => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      })
      .catch(console.error);
  return (
    <>
      <button type="button" className="button ghost small" aria-label={`Copy command: ${label}`} onClick={copy}>
        {copied ? "Copied" : "Copy"}
      </button>
      <span className="sr-only" role="status">
        {copied ? "Copied" : ""}
      </span>
    </>
  );
}
