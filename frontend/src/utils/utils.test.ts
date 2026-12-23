import { describe, expect, it } from "vitest";
import { errorMessage } from "./errors";
import { sameEntries } from "./list";
import { LOBBY_STAGE_LABELS, TABLE_STAGE_LABELS } from "./labels";
import { isLocalHost, isTableCode, joinCodeFromInput, normalizeTableCode, tablePath } from "./table";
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

describe("join codes", () => {
  it("accepts the codes the server issues", () => {
    expect(isTableCode("ABCD")).toBe(true);
    expect(isTableCode("AB12CD34")).toBe(true);
  });

  it("rejects typos instead of navigating nowhere", () => {
    for (const code of ["", "ABC", "AB-CD", "ABCDEFGHI", "HTTPS://"]) expect(isTableCode(code)).toBe(false);
  });

  it("takes the code out of a pasted invite link", () => {
    expect(joinCodeFromInput("http://192.168.1.20:3000/table/abc123")).toBe("ABC123");
    expect(joinCodeFromInput("https://poker.example.com/table/ABC123/?x=1")).toBe("ABC123");
    expect(joinCodeFromInput("  abc123 ")).toBe("ABC123");
  });
});
