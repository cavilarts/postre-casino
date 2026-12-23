import { describe, expect, it } from "vitest";
import { isTableCode, joinCodeFromInput } from "./table";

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
