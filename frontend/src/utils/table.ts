/** What the server issues as a table code; App's route matches the same pattern. */
export const TABLE_CODE_PATTERN = "[A-Za-z0-9]{4,8}";
const TABLE_CODE = new RegExp(`^${TABLE_CODE_PATTERN}$`);

/**
 * Turns what was typed or pasted into the join box into a code: a whole invite link
 * becomes the code inside it, anything else is normalized as typed.
 */
export function joinCodeFromInput(input: string): string {
  const fromLink = input.match(/\/table\/([^/?#\s]+)/);
  return normalizeTableCode(fromLink ? fromLink[1] : input);
}

/** Whether a code could name a table, so a typo is reported instead of navigating nowhere. */
export function isTableCode(code: string): boolean {
  return TABLE_CODE.test(code);
}

/** Table codes are stored and shared in upper case, but users type them in any case. */
export function normalizeTableCode(code: string): string {
  return code.trim().toUpperCase();
}

/** In-app route for a table. */
export function tablePath(code: string): string {
  return `/table/${normalizeTableCode(code)}`;
}

/** Absolute link that can be shared with other players. */
export function tableInviteUrl(code: string): string {
  return `${location.origin}${tablePath(code)}`;
}

/** Whether links built from this page only work on this computer. */
export function isLocalHost(hostname: string): boolean {
  return hostname === "localhost" || hostname === "[::1]" || hostname.startsWith("127.") || hostname.endsWith(".localhost");
}
