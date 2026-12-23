import { describe, expect, it } from "vitest";
import { clampChips } from "./chips";
import { errorMessage } from "./errors";
import { sameEntries } from "./list";
import { LOBBY_STAGE_LABELS, TABLE_STAGE_LABELS } from "./labels";
import { isLocalHost, normalizeTableCode, tablePath } from "./table";
import { remainingFraction, secondsRemaining } from "./time";

describe("secondsRemaining", () => {
  it("rounds partial seconds up", () => {
    expect(secondsRemaining(10_500, 0)).toBe(11);
    expect(secondsRemaining(10_000, 0)).toBe(10);
  });

  it("never goes below zero", () => {
    expect(secondsRemaining(1_000, 5_000)).toBe(0);
  });

  it("is null without a deadline", () => {
    expect(secondsRemaining(null, 0)).toBeNull();
  });
});

describe("remainingFraction", () => {
  it("is the share of the turn left", () => {
    expect(remainingFraction(15_000, 0, 30_000)).toBe(0.5);
  });

  it("clamps to 0..1", () => {
    expect(remainingFraction(60_000, 0, 30_000)).toBe(1);
    expect(remainingFraction(0, 5_000, 30_000)).toBe(0);
  });

  it("is null without a deadline", () => {
    expect(remainingFraction(null, 0, 30_000)).toBeNull();
  });
});

describe("table codes", () => {
  it("normalizes typed codes to trimmed upper case", () => {
    expect(normalizeTableCode("  abc12x ")).toBe("ABC12X");
  });

  it("builds the in-app route from a normalized code", () => {
    expect(tablePath(" xyz789")).toBe("/table/XYZ789");
  });
});

describe("errorMessage", () => {
  it("uses an Error's message", () => {
    expect(errorMessage(new Error("Table is full"), "fallback")).toBe("Table is full");
  });

  it.each(["oops", 42, null, { message: "not an Error" }])("falls back for %j", value => {
    expect(errorMessage(value, "fallback")).toBe("fallback");
  });
});

describe("stage labels", () => {
  it("label the same stages in the lobby and on the felt", () => {
    expect(Object.keys(LOBBY_STAGE_LABELS).sort()).toEqual(Object.keys(TABLE_STAGE_LABELS).sort());
  });
});

describe("sameEntries", () => {
  it("matches equal entries in order", () => {
    expect(sameEntries(["a", "b"], ["a", "b"])).toBe(true);
    expect(sameEntries([], [])).toBe(true);
  });

  it("sees a change when a capped list drops its oldest entry", () => {
    expect(sameEntries(["a", "b", "c"], ["b", "c", "d"])).toBe(false);
  });

  it("sees a repeated last entry as a change", () => {
    expect(sameEntries(["a", "b", "b"], ["b", "b", "b"])).toBe(false);
  });

  it("uses the given equality for objects", () => {
    const eq = (x: { t: string }, y: { t: string }) => x.t === y.t;
    expect(sameEntries([{ t: "hi" }], [{ t: "hi" }], eq)).toBe(true);
    expect(sameEntries([{ t: "hi" }], [{ t: "hi" }])).toBe(false);
  });
});

describe("isLocalHost", () => {
  it("flags addresses that only reach this computer", () => {
    for (const host of ["localhost", "127.0.0.1", "[::1]", "app.localhost"]) expect(isLocalHost(host)).toBe(true);
  });

  it("allows network addresses friends can reach", () => {
    for (const host of ["192.168.1.20", "poker.example.com", "10.0.0.5"]) expect(isLocalHost(host)).toBe(false);
  });
});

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
