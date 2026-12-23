import { describe, expect, it } from "vitest";
import { clampChips } from "./chips";

describe("clampChips", () => {
  it("drops fractions so only whole chips are sent", () => {
    expect(clampChips(150.5, 20, 1000)).toBe(150);
    expect(clampChips(999.99, 20, 1000)).toBe(999);
  });

  it("keeps the amount within the allowed range", () => {
    expect(clampChips(5, 20, 1000)).toBe(20);
    expect(clampChips(5000, 20, 1000)).toBe(1000);
    expect(clampChips(20.5, 20, 20)).toBe(20);
  });

  it("falls back to the minimum for something that isn't a number", () => {
    expect(clampChips(Number.NaN, 20, 1000)).toBe(20);
    expect(clampChips(0, 20, 1000)).toBe(20);
  });
});
