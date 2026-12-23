/**
 * Copies text to the clipboard, reporting whether it worked instead of throwing.
 * `navigator.clipboard` only exists in secure contexts (https or localhost), so on
 * a plain-http LAN address this falls back to the older `execCommand("copy")`.
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Denied or unavailable: try the fallback below.
  }
  return legacyCopy(text);
}

/** Copies through a temporary off-screen textarea, keeping focus where it was. */
function legacyCopy(text: string): boolean {
  if (typeof document === "undefined") return false;
  const previous = document.activeElement as HTMLElement | null;
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.top = "0";
  area.style.left = "-9999px";
  document.body.appendChild(area);
  try {
    area.select();
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    area.remove();
    previous?.focus?.();
  }
}
