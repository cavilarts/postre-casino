/**
 * localStorage that never throws. Reading it throws a SecurityError when the browser
 * blocks site data, and writing throws when storage is full, so values fall back to
 * memory for this page load and `storageBlocked()` reports that they won't persist.
 */
const memory = new Map<string, string>();
let blocked = false;

export function readStored(key: string): string | null {
  try {
    const value = localStorage.getItem(key);
    if (value !== null) return value;
  } catch {
    blocked = true;
  }
  return memory.get(key) ?? null;
}

export function writeStored(key: string, value: string): void {
  memory.set(key, value);
  try {
    localStorage.setItem(key, value);
  } catch {
    blocked = true;
  }
}

/** Whether a read or write failed, so the player's details last only until the page closes. */
export function storageBlocked(): boolean {
  return blocked;
}
