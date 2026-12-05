import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import Media from "@/views/Media.vue";

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Media library", () => {
  it("removes an item from the library card", async () => {
    const items = [
      {
        id: "item-1",
        tmdb_id: 42,
        media_type: "movie",
        title: "Show",
        year: "2020",
        rating: 8.1,
        tags: "",
      },
    ];
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url.startsWith("/api/v1/media") && !init?.method) return json(items);
      if (url === "/api/v1/media/item-1" && init?.method === "DELETE") {
        items.length = 0;
        return new Response(null, { status: 204 });
      }
      return json([]);
    });
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("confirm", vi.fn(() => true));

    const w = mount(Media, {
      global: { stubs: { RouterLink: { template: "<a><slot /></a>" } } },
    });
    await flushPromises();

    await w.find('button[aria-label="Remove Show from library"]').trigger("click");
    await flushPromises();

    const remove = fetchMock.mock.calls.find(
      ([url, init]) => url === "/api/v1/media/item-1" && (init as RequestInit)?.method === "DELETE",
    );
    expect(remove).toBeDefined();
    expect(w.find('button[aria-label="Remove Show from library"]').exists()).toBe(false);
    expect(w.text()).toContain("No items in library.");
    w.unmount();
  });

  it("keeps the item when removal is cancelled", async () => {
    const items = [
      {
        id: "item-1",
        tmdb_id: 42,
        media_type: "movie",
        title: "Show",
        year: "2020",
        rating: 8.1,
        tags: "",
      },
    ];
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url.startsWith("/api/v1/media") && !init?.method) return json(items);
      return json([]);
    });
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("confirm", vi.fn(() => false));

    const w = mount(Media, {
      global: { stubs: { RouterLink: { template: "<a><slot /></a>" } } },
    });
    await flushPromises();

    await w.find('button[aria-label="Remove Show from library"]').trigger("click");
    await flushPromises();

    expect(
      fetchMock.mock.calls.some(
        ([url, init]) => url === "/api/v1/media/item-1" && (init as RequestInit)?.method === "DELETE",
      ),
    ).toBe(false);
    expect(w.find('button[aria-label="Remove Show from library"]').exists()).toBe(true);
    w.unmount();
  });
});
