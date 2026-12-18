/**
 * Keyboard-accelerator and hint formatting, ported from `overlay.js`.
 */

/** "Ctrl+Alt+R" reads as "⌃⌥R" on a Mac. */
const KEY_NAMES: Record<string, string> = {
  BracketLeft: "[",
  BracketRight: "]",
  Period: ".",
  Comma: ",",
  Slash: "/",
};

/** "Ctrl+Alt+BracketLeft" reads as "Ctrl+Alt+[". */
function keyNames(value: string): string {
  return value.replace(
    /\b(BracketLeft|BracketRight|Period|Comma|Slash)\b/g,
    (key) => KEY_NAMES[key] ?? key,
  );
}

export function prettyKeys(text: unknown): string {
  const value = keyNames(String(text ?? ""));
  if (!/Mac/.test(navigator.platform)) {
    return value.replace(/CmdOrCtrl/g, "Ctrl");
  }
  const symbols: Record<string, string> = {
    CmdOrCtrl: "⌘",
    Cmd: "⌘",
    Command: "⌘",
    Control: "⌃",
    Ctrl: "⌃",
    Shift: "⇧",
    Alt: "⌥",
    Option: "⌥",
  };
  return value.replace(
    /\b(CmdOrCtrl|Command|Cmd|Control|Ctrl|Shift|Alt|Option)\+/g,
    (_match, key: string) => symbols[key] ?? key,
  );
}

/** Escape a string for safe insertion as HTML. */
export function escapeHtml(value: unknown): string {
  const div = document.createElement("div");
  div.textContent = value == null ? "" : String(value);
  return div.innerHTML;
}

/**
 * Render a hint that may contain `inline code` as escaped HTML: the keys are
 * prettified, everything is escaped, then backticked spans become `<code>`.
 */
export function hintHtml(text: unknown): string {
  return escapeHtml(prettyKeys(String(text ?? ""))).replace(
    /`([^`]+)`/g,
    "<code>$1</code>",
  );
}
