import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

async function load() {
  return await import("./storage");
}

describe("stored values", () => {
  it("uses localStorage when it works", async () => {
    const data = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => data.get(k) ?? null,
      setItem: (k: string, v: string) => void data.set(k, v),
    });
    const { readStored, writeStored, storageBlocked } = await load();
    writeStored("a", "1");
    expect(data.get("a")).toBe("1");
    expect(readStored("a")).toBe("1");
    expect(storageBlocked()).toBe(false);
  });

  it("falls back to memory when storage is blocked", async () => {
    const denied = () => {
      throw new DOMException("Access is denied for this document", "SecurityError");
    };
    vi.stubGlobal("localStorage", { getItem: denied, setItem: denied });
    const { readStored, writeStored, storageBlocked } = await load();
    expect(readStored("a")).toBeNull();
    writeStored("a", "1");
    expect(readStored("a")).toBe("1");
    expect(storageBlocked()).toBe(true);
  });

  it("keeps a value that didn't fit in storage", async () => {
    vi.stubGlobal("localStorage", {
      getItem: () => null,
      setItem: () => {
        throw new DOMException("full", "QuotaExceededError");
      },
    });
    const { readStored, writeStored, storageBlocked } = await load();
    writeStored("a", "1");
    expect(readStored("a")).toBe("1");
    expect(storageBlocked()).toBe(true);
  });
});
