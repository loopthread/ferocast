import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "@/api";

function stubFetch(status: number, body: string, contentType = "application/json") {
  const fn = vi.fn(
    async (_url: string, _init?: RequestInit) =>
      new Response(body, { status, headers: { "Content-Type": contentType } }),
  );
  vi.stubGlobal("fetch", fn);
  return fn;
}

afterEach(() => vi.unstubAllGlobals());

describe("api", () => {
  it("shows the server's error message instead of the JSON body", async () => {
    stubFetch(403, JSON.stringify({ error: "sign up is disabled" }));
    await expect(api("/api/v1/auth/signup", { method: "POST" })).rejects.toThrow(
      "sign up is disabled",
    );
  });

  it("passes plain-text error bodies through", async () => {
    stubFetch(403, "Forbidden", "text/plain");
    await expect(api("/api/v1/settings")).rejects.toThrow("Forbidden");
  });

  it("keeps the JSON content type when extra headers are given", async () => {
    const fn = stubFetch(200, "{}");
    await api("/x", { method: "POST", body: "{}", headers: { "X-Test": "1" } });
    const headers = (fn.mock.calls[0][1] as RequestInit).headers as Record<string, string>;
    expect(headers["Content-Type"]).toBe("application/json");
    expect(headers["X-Test"]).toBe("1");
  });
});
