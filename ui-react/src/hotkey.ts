// Mêmes règles que l'interface actuelle (ui/app.js), format compris par
// tauri-plugin-global-shortcut : « Ctrl+Shift+KeyA », « Numpad1 », « F9 »…

const MODIFIERS = ["Control", "Shift", "Alt", "Meta"];

export function hotkeyFromEvent(e: KeyboardEvent): string | undefined {
  if (MODIFIERS.includes(e.key)) return undefined;
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Super");
  parts.push(e.code);
  return parts.join("+");
}

const TYPING_KEY =
  /^(Key|Digit)|^(Space|Enter|Backspace|Backquote|Minus|Equal|BracketLeft|BracketRight|Backslash|Semicolon|Quote|Comma|Period|Slash|IntlBackslash)$/;

/** Une touche d'écriture seule serait bloquée dans toutes les applis. */
export function blocksTyping(e: KeyboardEvent): boolean {
  return !(e.ctrlKey || e.altKey || e.metaKey) && TYPING_KEY.test(e.code);
}

export const TYPING_MSG =
  "Ajoute Ctrl ou Alt : une touche d'écriture seule serait bloquée partout (pavé numérique et F1 à F12 OK).";

/** « Ctrl+Shift+KeyA » → « Ctrl + Maj + A ». */
export function hotkeyLabel(hk: string): string {
  return hk
    .split("+")
    .map((p) =>
      p === "Shift"
        ? "Maj"
        : p === "Super"
          ? "Win"
          : p
              .replace(/^Key/, "")
              .replace(/^Digit/, "")
              .replace(/^Numpad/, "Pavé "),
    )
    .join(" + ");
}
