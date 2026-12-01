import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import Settings from "@/views/Settings.vue";

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

afterEach(() => vi.unstubAllGlobals());

async function fill(w: ReturnType<typeof mount>, current: string, next: string, confirm: string) {
  await w.find("#current-password").setValue(current);
  await w.find("#new-password").setValue(next);
  await w.find("#confirm-password").setValue(confirm);
}

describe("Settings change password", () => {
  it("rejects a confirmation that doesn't match without calling the API", async () => {
    const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) => json({}));
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(Settings);
    await fill(w, "old-pass", "new-pass", "typo");
    await w.find("button.btn-primary").trigger("click");
    await flushPromises();

    expect(w.text()).toContain("don't match");
    expect(
      fetchMock.mock.calls.some(
        ([, init]) => (init as RequestInit | undefined)?.method === "PUT",
      ),
    ).toBe(false);
    w.unmount();
  });

  it("sends the change and clears the form on success", async () => {
    const fetchMock = vi.fn(async (_url: string) => new Response(null, { status: 204 }));
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(Settings);
    await fill(w, "old-pass", "new-pass", "new-pass");
    await w.find("button.btn-primary").trigger("click");
    await flushPromises();

    const [url, init] = fetchMock.mock.calls.find(
      ([url]) => url === "/api/v1/auth/password",
    ) as unknown as [string, RequestInit];
    expect(url).toBe("/api/v1/auth/password");
    expect(init.method).toBe("PUT");
    expect(JSON.parse(init.body as string)).toEqual({
      current_password: "old-pass",
      new_password: "new-pass",
    });
    expect(w.text()).toContain("Other sessions were signed out");
    expect((w.find("#current-password").element as HTMLInputElement).value).toBe("");
    w.unmount();
  });

  it("shows the server's message when the current password is wrong", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_url: string) => json({ error: "current password is wrong" }, 403)),
    );
    const w = mount(Settings);
    await fill(w, "nope", "new-pass", "new-pass");
    await w.find("button.btn-primary").trigger("click");
    await flushPromises();

    expect(w.text()).toContain("current password is wrong");
    w.unmount();
  });
});

describe("Settings sessions", () => {
  it("lists sessions and revokes all but the current one", async () => {
    let sessions = [
      { prefix: "abcdefgh", created_at: 1700000000, expires_at: 0, current: true },
      { prefix: "other123", created_at: 1699999000, expires_at: 0, current: false },
    ];
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/auth/sessions") return json(sessions);
      if (url === "/api/v1/auth/sessions/revoke" && init?.method === "POST") {
        sessions = sessions.filter((s) => s.current);
        return new Response(null, { status: 204 });
      }
      if (url === "/api/v1/auth/sessions/other123" && init?.method === "DELETE") {
        sessions = sessions.filter((s) => s.prefix !== "other123");
        return new Response(null, { status: 204 });
      }
      return json({});
    });
    vi.stubGlobal("fetch", fetchMock);
    Object.defineProperty(window, "confirm", { value: () => true, configurable: true });
    const w = mount(Settings);
    await flushPromises();

    expect(w.text()).toContain("abcdefgh");
    expect(w.text()).toContain("this device");
    await w
      .findAll("button")
      .find((b) => b.text().includes("Sign out other devices"))!
      .trigger("click");
    await flushPromises();

    expect(
      fetchMock.mock.calls.some(
        ([url, init]) => url === "/api/v1/auth/sessions/revoke" && init?.method === "POST",
      ),
    ).toBe(true);
    expect(w.text()).toContain("Other devices signed out.");
    expect(w.text()).not.toContain("other123");
    w.unmount();
  });

  it("revokes a single session by its prefix", async () => {
    const sessions = [
      { prefix: "abcdefghijkl", created_at: 1700000000, expires_at: 0, current: true },
      { prefix: "other1234567", created_at: 1699999000, expires_at: 0, current: false },
    ];
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/auth/sessions") return json(sessions);
      if (url === "/api/v1/auth/sessions/other1234567" && init?.method === "DELETE") {
        return new Response(null, { status: 204 });
      }
      return json({});
    });
    vi.stubGlobal("fetch", fetchMock);
    Object.defineProperty(window, "confirm", { value: () => true, configurable: true });
    const w = mount(Settings);
    await flushPromises();

    await w
      .findAll("button")
      .find((b) => b.text().trim() === "Revoke")!
      .trigger("click");
    await flushPromises();

    expect(
      fetchMock.mock.calls.some(
        ([url, init]) => url === "/api/v1/auth/sessions/other1234567" && init?.method === "DELETE",
      ),
    ).toBe(true);
    w.unmount();
  });
});
