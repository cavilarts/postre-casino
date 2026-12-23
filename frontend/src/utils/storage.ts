import { createSignal } from "solid-js";

/**
 * localStorage that never throws. Reading it throws a SecurityError when the browser
 * blocks site data, and writing throws when storage is full, so values fall back to
 * memory for this page load and `storageBlocked()` reports that they won't persist.
 */
const memory = new Map<string, string>();
/** Keys whose latest write didn't reach storage, so storage may hold an older value. */
const unsaved = new Set<string>();
// The first failure can come from a read during a component's first render.
const [blocked, setBlocked] = createSignal(false, { ownedWrite: true });

export function readStored(key: string): string | null {
  if (unsaved.has(key)) return memory.get(key) ?? null;
  try {
    const value = localStorage.getItem(key);
    if (value !== null) return value;
  } catch {
    setBlocked(true);
  }
  return memory.get(key) ?? null;
}

export function writeStored(key: string, value: string): void {
  memory.set(key, value);
  try {
    localStorage.setItem(key, value);
    unsaved.delete(key);
  } catch {
    unsaved.add(key);
    setBlocked(true);
  }
}

/**
 * Reactive: whether a read or write has failed, so the player's details may last only
 * until the page closes. It can turn true later, e.g. when a save hits a full storage.
 */
export const storageBlocked = blocked;
