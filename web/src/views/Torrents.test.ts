import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import Torrents from "@/views/Torrents.vue";

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const torrent = {
  title: "Show.S01E01.1080p.mkv",
  link: "http://indexer.example/torrent/1",
  size: 104857600,
  seeders: 12,
  peers: 3,
  indexer: "Test indexer",
};

const tmdbItem = {
  id: 42,
  title: "Show",
  overview: "A show",
  poster: "poster.jpg",
  backdrop: "backdrop.jpg",
  year: "2020",
  rating: 8.1,
  media_type: "movie",
};

function stubFetch(library: unknown[] = [{ id: "item-1", title: "Show", year: "2020" }]) {
  const calls: Array<{ url: string; init?: RequestInit }> = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      calls.push({ url, init });
      if (url === "/api/v1/media" && !init?.method) return json(library);
      if (url.startsWith("/api/v1/torznab/search")) return json([torrent]);
      if (url.startsWith("/api/v1/tmdb/search")) return json([tmdbItem]);
      if (url === "/api/v1/media" && init?.method === "POST") return json({ id: "new-item" }, 201);
      if (url.startsWith("/api/v1/media/")) return json({ hash: "abc" }, 201);
      return json([]);
    }),
  );
  return calls;
}

function button(text: string, w: ReturnType<typeof mount>) {
  const found = w.findAll("button").find((b) => b.text().trim() === text);
  if (!found) throw new Error(`button not found: ${text}`);
  return found;
}

async function searchFor(w: ReturnType<typeof mount>) {
  await w.find('input[placeholder="search indexers"]').setValue("show");
  await button("Search", w).trigger("click");
  await flushPromises();
}

function mountTorrents() {
  return mount(Torrents, { global: { stubs: { RouterLink: { template: "<a><slot /></a>" } } } });
}

afterEach(() => vi.unstubAllGlobals());

describe("Torrents view indexer search", () => {
  it("shows indexer search above the torrent list", async () => {
    stubFetch();
    const w = mountTorrents();
    await flushPromises();

    expect(w.text()).toContain("Torrents");
    expect(w.find('input[placeholder="search indexers"]').exists()).toBe(true);
    expect(w.find("table").exists()).toBe(true);
    w.unmount();
  });

  it("shows indexer results for a query", async () => {
    stubFetch();
    const w = mountTorrents();
    await flushPromises();
    await searchFor(w);

    expect(w.text()).toContain(torrent.title);
    expect(w.text()).toContain("Test indexer");
    w.unmount();
  });

  it("links a result to an existing library item without adding a standalone torrent", async () => {
    const calls = stubFetch();
    const w = mountTorrents();
    await flushPromises();
    await searchFor(w);

    await button("Add to library", w).trigger("click");
    await button("Link here", w).trigger("click");
    await flushPromises();

    const link = calls.find(
      (c) => c.url === "/api/v1/media/item-1/torrents" && c.init?.method === "POST",
    );
    expect(link).toBeDefined();
    expect(JSON.parse(link!.init!.body as string)).toEqual({
      link: torrent.link,
      title: torrent.title,
    });
    expect(calls.some((c) => c.url === "/api/v1/torrents" && c.init?.method === "POST")).toBe(false);
    expect(w.text()).toContain("Linked to Show.");
    expect(w.find('[role="dialog"]').exists()).toBe(false);
    w.unmount();
  });

  it("creates a library item first when adding a result", async () => {
    const calls = stubFetch();
    const w = mountTorrents();
    await flushPromises();
    await searchFor(w);

    await button("Add to library", w).trigger("click");
    await button("New item", w).trigger("click");
    expect((w.find('input[placeholder="search TMDB"]').element as HTMLInputElement).value).toBe("Show");
    await w.find('input[placeholder="search TMDB"]').trigger("keyup.enter");
    await flushPromises();
    await button("Use this", w).trigger("click");
    await flushPromises();

    const create = calls.find((c) => c.url === "/api/v1/media" && c.init?.method === "POST");
    expect(create).toBeDefined();
    expect(JSON.parse(create!.init!.body as string)).toEqual({
      tmdb_id: 42,
      media_type: "movie",
      title: "Show",
      overview: "A show",
      poster: "poster.jpg",
      backdrop: "backdrop.jpg",
      year: "2020",
      rating: 8.1,
    });
    const link = calls.find(
      (c) => c.url === "/api/v1/media/new-item/torrents" && c.init?.method === "POST",
    );
    expect(link).toBeDefined();
    expect(JSON.parse(link!.init!.body as string)).toEqual({
      link: torrent.link,
      title: torrent.title,
    });
    expect(w.text()).toContain("Added Show to your library");
    w.unmount();
  });

  it("offers to create an item when the library is empty", async () => {
    stubFetch([]);
    const w = mountTorrents();
    await flushPromises();
    await searchFor(w);
    await button("Add to library", w).trigger("click");

    expect(w.find('input[placeholder="search TMDB"]').exists()).toBe(true);
    expect(w.findAll("button").some((b) => b.text().trim() === "Link here")).toBe(false);
    w.unmount();
  });

  it("shows an indexer failure", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url === "/api/v1/media" && !init?.method) return json([]);
        if (url.startsWith("/api/v1/torznab/search")) {
          return json({ error: "every indexer failed" }, 502);
        }
        return json([]);
      }),
    );
    const w = mountTorrents();
    await flushPromises();
    await searchFor(w);

    expect(w.text()).toContain("every indexer failed");
    w.unmount();
  });
});
