import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import Admin from "@/views/Admin.vue";

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function deferredResponse() {
  let resolve!: (response: Response) => void;
  const promise = new Promise<Response>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

afterEach(() => vi.unstubAllGlobals());

describe("Admin user roles", () => {
  it("updates a user's role", async () => {
    const users = [
      { username: "admin", role: "admin" },
      { username: "bob", role: "user" },
    ];
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/settings" && !init?.method) {
        return json({
          allow_signup: false,
          cache: { use_disk: true, size_mb: 0 },
          proxy: { url: "", mode: "peers" },
          https: { enabled: false },
          torznab_urls: [],
        });
      }
      if (url === "/api/v1/auth/users" && !init?.method) return json(users);
      if (url === "/api/v1/auth/users/bob" && init?.method === "PATCH") {
        return json({ username: "bob", role: "admin" });
      }
      if (url === "/echo") return json({ version: "1.0.0", uptime: 5 });
      return json({});
    });
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(Admin);
    await flushPromises();

    await w.findAll("button").find((b) => b.text() === "Users")!.trigger("click");
    await w.find('[aria-label="Role for bob"]').setValue("admin");
    await flushPromises();

    const update = fetchMock.mock.calls.find(
      ([url, init]) =>
        url === "/api/v1/auth/users/bob" && (init as RequestInit | undefined)?.method === "PATCH",
    );
    expect(update).toBeDefined();
    expect(JSON.parse((update![1] as RequestInit).body as string)).toEqual({ role: "admin" });
    expect(w.text()).toContain("bob is now an admin");
    w.unmount();
  });
});

describe("Admin settings saves", () => {
  it("refuses a cleared limit instead of saving it as no limit", async () => {
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/settings" && !init?.method) {
        return json({
          allow_signup: false,
          cache: { use_disk: true, size_mb: 512 },
          proxy: { url: "", mode: "peers" },
          https: { enabled: false, port: 8091, cert_path: "", key_path: "", redirect_http: false, keep_media_http: false },
        });
      }
      if (url === "/api/v1/auth/users") return json([]);
      if (url === "/echo") return json({ version: "1.0.0", uptime: 5 });
      return json({});
    });
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(Admin);
    await flushPromises();

    await w.find("#cache-size").setValue("");
    await w.findAll("button").find((b) => b.text() === "Save")!.trigger("click");
    await flushPromises();

    expect(w.text()).toContain("whole number of MB");
    expect(fetchMock.mock.calls.some(([, init]) => (init as RequestInit | undefined)?.method === "PUT")).toBe(false);
    w.unmount();
  });

  it("serializes sectional saves and disables save buttons while saving", async () => {
    let settings = {
      allow_signup: false,
      cache: { use_disk: true, size_mb: 512 },
      proxy: { url: "", mode: "peers" },
      https: { enabled: false, port: 8091, cert_path: "", key_path: "", redirect_http: false, keep_media_http: false },
      torznab_urls: [],
    };
    const writes: any[] = [];
    let settingsReads = 0;
    const firstWrite = deferredResponse();
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/settings") {
        if (!init?.method) {
          settingsReads += 1;
          return json(settings);
        }
        const body = JSON.parse(String(init.body));
        writes.push(body);
        settings = { ...settings, ...body };
        if (writes.length === 1) return firstWrite.promise;
        return json(body);
      }
      if (url === "/api/v1/auth/users") return json([]);
      if (url === "/echo") return json({ version: "1.0.0", uptime: 5 });
      return json({});
    });
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(Admin);
    await flushPromises();

    const tabButton = (name: string) => w.findAll("button").find((b) => b.text() === name)!;
    const saveButton = () => w.findAll("button").find((b) => b.text() === "Save")!;

    await tabButton("Network").trigger("click");
    await w.find("#proxy-url").setValue("socks5://proxy.example:1080");
    await tabButton("Cache").trigger("click");
    await w.find("#cache-size").setValue("1024");

    const cacheButton = saveButton();
    const cacheSave = cacheButton.trigger("click");
    // Start another section while the first save is unresolved to exercise the queue.
    const networkSave = (w.vm as any).saveNetwork();
    await flushPromises();

    expect(writes).toHaveLength(1);
    expect(settingsReads).toBe(2); // Initial load plus the first save's refetch.
    expect(cacheButton.element.hasAttribute("disabled")).toBe(true);

    await tabButton("Network").trigger("click");
    expect(saveButton().element.hasAttribute("disabled")).toBe(true);
    expect(settingsReads).toBe(2); // The queued save has not started its refetch.

    firstWrite.resolve(json(settings));
    await networkSave;
    await cacheSave;
    await flushPromises();

    expect(writes).toHaveLength(2);
    expect(writes[1].cache.size_mb).toBe(1024);
    expect(writes[1].proxy.url).toBe("socks5://proxy.example:1080");
    expect(saveButton().element.hasAttribute("disabled")).toBe(false);
    w.unmount();
  });
});

describe("Admin system tab", () => {
  afterEach(() => vi.restoreAllMocks());

  function systemFetch(update: unknown) {
    return vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/settings" && !init?.method) {
        return json({ cache: { use_disk: true, size_mb: 0 }, proxy: {}, https: {} });
      }
      if (url === "/api/v1/auth/users") return json([]);
      if (url === "/echo") return json({ version: "1.0.0", uptime: 5 });
      if (url.startsWith("/api/v1/updates/check")) return json(update);
      if (url === "/api/v1/admin/backup") {
        return new Response(new Uint8Array([1, 2, 3]), { status: 200 });
      }
      if (url === "/api/v1/admin/restore" && init?.method === "POST") {
        return json({ staged: true, restart_required: true });
      }
      return json({});
    });
  }

  async function openSystem(w: ReturnType<typeof mount>) {
    await w.findAll("button").find((b) => b.text() === "System")!.trigger("click");
  }

  it("checks for updates from the web UI", async () => {
    vi.stubGlobal(
      "fetch",
      systemFetch({
        current: "1.0.0",
        latest: "2.0.0",
        available: true,
        asset_name: "ferocast-2.0.0.zip",
        checked_at: 1700000000,
      }),
    );
    const w = mount(Admin);
    await flushPromises();
    await openSystem(w);
    await w
      .findAll("button")
      .find((b) => b.text() === "Check for updates")!
      .trigger("click");
    await flushPromises();

    expect(w.text()).toContain("Current: 1.0.0 · Latest: 2.0.0");
    expect(w.text()).toContain("Update available: ferocast-2.0.0.zip");
    expect(w.text()).toContain("ferocast --update");
    w.unmount();
  });

  it("reports when the installed version is current", async () => {
    vi.stubGlobal(
      "fetch",
      systemFetch({
        current: "1.0.0",
        latest: "1.0.0",
        available: false,
        asset_name: null,
        checked_at: 1700000000,
      }),
    );
    const w = mount(Admin);
    await flushPromises();
    await openSystem(w);
    await w
      .findAll("button")
      .find((b) => b.text() === "Check for updates")!
      .trigger("click");
    await flushPromises();

    expect(w.text()).toContain("You're up to date.");
    w.unmount();
  });

  it("downloads a database backup", async () => {
    const fetchMock = systemFetch({});
    vi.stubGlobal("fetch", fetchMock);
    const createObjectURL = vi.fn(() => "blob:backup");
    const revokeObjectURL = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { value: createObjectURL, configurable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: revokeObjectURL, configurable: true });
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});

    const w = mount(Admin);
    await flushPromises();
    await openSystem(w);
    await w
      .findAll("button")
      .find((b) => b.text() === "Download backup")!
      .trigger("click");
    await flushPromises();

    expect(fetchMock.mock.calls.some(([url]) => url === "/api/v1/admin/backup")).toBe(true);
    expect(createObjectURL).toHaveBeenCalled();
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:backup");
    expect(w.text()).toContain("Backup downloaded");
    w.unmount();
  });

  it("stages an uploaded backup for restore", async () => {
    const fetchMock = systemFetch({
      current: "1.0.0",
      latest: "1.0.0",
      available: false,
      asset_name: null,
      checked_at: 1700000000,
    });
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(Admin);
    await flushPromises();
    await openSystem(w);

    const file = new File([new Uint8Array([1, 2, 3])], "backup.db", {
      type: "application/octet-stream",
    });
    const input = w.find('input[type="file"]').element as HTMLInputElement;
    Object.defineProperty(input, "files", { value: [file], configurable: true });
    input.dispatchEvent(new Event("change"));
    await flushPromises();
    await w
      .findAll("button")
      .find((b) => b.text() === "Stage restore")!
      .trigger("click");
    await flushPromises();

    const call = fetchMock.mock.calls.find(
      ([url, init]) => url === "/api/v1/admin/restore" && init?.method === "POST",
    );
    expect(call).toBeDefined();
    expect((call![1] as RequestInit).body).toBeInstanceOf(FormData);
    expect(w.text()).toContain("Backup staged. Restart ferocast to apply it.");
    w.unmount();
  });
});
