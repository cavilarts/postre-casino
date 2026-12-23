/**
 * Whole chips within [min, max]. The server only accepts whole-number amounts, so a
 * typed or pasted fraction (or anything that isn't a number) must never reach it.
 */
export function clampChips(value: number, min: number, max: number): number {
  const whole = Number.isFinite(value) ? Math.floor(value) : min;
  return Math.min(Math.max(whole, min), max);
}
