import { describe, expect, it } from "vitest";
import { boardSlotOffset } from "./board";

describe("boardSlotOffset", () => {
  it("spreads the flop around the centre", () => {
    expect([0, 1, 2].map(i => boardSlotOffset(i, 3, 78))).toEqual([-78, 0, 78]);
  });

  it("aims the turn and river at their slot in the final row", () => {
    expect(boardSlotOffset(3, 4, 78)).toBe(117);
    expect(boardSlotOffset(4, 5, 78)).toBe(156);
  });
});
