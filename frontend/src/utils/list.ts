/**
 * True when both lists hold equal entries in the same order. Each state message
 * brings fresh arrays and objects, and the server drops the oldest entry once a
 * list is full, so neither identity nor length shows whether a list changed.
 */
export function sameEntries<T>(a: readonly T[], b: readonly T[], equal: (x: T, y: T) => boolean = Object.is): boolean {
  return a.length === b.length && a.every((entry, i) => equal(entry, b[i]));
}
