import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import MediaDetails from "@/views/MediaDetails.vue";

const replace = vi.fn();
vi.mock("vue-router", () => ({
  useRoute: () => ({ params: { id: "item-1" }, fullPath: "/media/item-1" }),
  useRouter: () => ({ replace }),
}));

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  replace.mockReset();
});

describe("MediaDetails with TMDB unavailable", () => {
  it("shows a library item from its saved details", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url === "/api/v1/media/item-1") {
          return json({
            id: "item-1",
            tmdb_id: 42,
            media_type: "movie",
            title: "Saved Title",
            overview: "Saved overview",
            year: "1999",
            rating: 6.5,
            tags: "",
            linked_torrents: [],
          });
        }
        if (url.startsWith("/api/v1/tmdb/details")) {
          return json({ error: "TMDB API key not configured" }, 400);
        }
        return json([]);
      }),
    );
    const w = mount(MediaDetails);
    await flushPromises();

    expect(w.text()).toContain("Saved Title");
    expect(w.text()).toContain("Saved overview");
    expect(w.text()).toContain("TMDB details are unavailable (TMDB API key not configured)");
    expect(w.text()).not.toContain("Retry");
    w.unmount();
  });
});

describe("MediaDetails linking progress", () => {
  it("shows linking state while the request is pending", async () => {
    let finish: (r: Response) => void = () => {};
    const pending = new Promise<Response>((resolve) => (finish = resolve));
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url === "/api/v1/media/item-1") {
          return json({ id: "item-1", tmdb_id: 42, media_type: "movie", title: "Saved", tags: "", linked_torrents: [] });
        }
        if (url === "/api/v1/media/item-1/torrents" && init?.method === "POST") {
          return pending;
        }
        if (url.startsWith("/api/v1/tmdb/details")) {
          return json({ error: "TMDB API key not configured" }, 400);
        }
        return json([]);
      }),
    );
    const w = mount(MediaDetails);
    await flushPromises();

    await w.find('input[placeholder="magnet:, hash, or URL"]').setValue("magnet:?xt=urn:btih:abc");
    const button = () => w.findAll("button").find((b) => b.text().includes("Link torrent") || b.text() === "Linking…")!;
    await button().trigger("click");
    await flushPromises();

    expect(button().text()).toBe("Linking…");
    expect(button().attributes("disabled")).toBeDefined();
    expect(w.text()).toContain("can take up to a minute");

    finish(json({ hash: "abc" }, 201));
    await flushPromises();
    expect(button().text()).toBe("Link torrent");
    expect(button().attributes("disabled")).toBeUndefined();
    w.unmount();
  });
});

const libraryItem = {
  id: "item-1",
  tmdb_id: 42,
  media_type: "movie",
  title: "Saved Title",
  overview: "Saved overview",
  year: "1999",
  rating: 6.5,
  tags: "classic",
  linked_torrents: [],
};

const tmdbDetails = {
  id: 42,
  media_type: "movie",
  title: "Saved Title",
  overview: "Saved overview",
  poster: "",
  backdrop: "",
  year: "1999",
  rating: 6.5,
  runtime: 0,
  genres: [],
  cast: [],
  trailer_key: "",
};

describe("MediaDetails library management", () => {
  it("removes the item from the library and returns to the TMDB page", async () => {
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/media/item-1" && !init?.method) return json(libraryItem);
      if (url === "/api/v1/media/item-1" && init?.method === "DELETE") {
        return new Response(null, { status: 204 });
      }
      if (url.startsWith("/api/v1/tmdb/details")) return json(tmdbDetails);
      return json([]);
    });
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("confirm", vi.fn(() => true));

    const w = mount(MediaDetails);
    await flushPromises();

    await w.find('button[aria-label="Remove from library"]').trigger("click");
    await flushPromises();

    expect(
      fetchMock.mock.calls.some(
        ([url, init]) =>
          url === "/api/v1/media/item-1" && (init as RequestInit | undefined)?.method === "DELETE",
      ),
    ).toBe(true);
    expect(replace).toHaveBeenCalledWith("/media/tmdb/movie/42");
    expect(w.find('button[aria-label="Remove from library"]').exists()).toBe(false);
    w.unmount();
  });

  it("marks a linked file watched and unwatched", async () => {
    let viewed: any[] = [];
    const tracked = {
      ...libraryItem,
      linked_torrents: [
        {
          hash: "h",
          title: "Tracked",
          size: 100,
          downloaded: 100,
          finished: true,
          files: [{ id: 1, path: "a.mkv", length: 100, downloaded: 100 }],
        },
      ],
    };
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/media/item-1" && !init?.method) return json(tracked);
      if (url === "/viewed/h") return json(viewed);
      if (url === "/viewed" && init?.method === "POST") {
        viewed = [{ file_index: 1, time_code: 0, duration: 0, watched: true }];
        return new Response(null, { status: 204 });
      }
      if (url === "/viewed/h/1" && init?.method === "DELETE") {
        viewed = [];
        return new Response(null, { status: 204 });
      }
      if (url.startsWith("/api/v1/tmdb/details")) return json(tmdbDetails);
      return json([]);
    });
    vi.stubGlobal("fetch", fetchMock);

    const w = mount(MediaDetails);
    await flushPromises();

    await w.findAll("button").find((b) => b.text().includes("complete"))!.trigger("click");
    await w.findAll("button").find((b) => b.text() === "Mark watched")!.trigger("click");
    await flushPromises();

    const mark = fetchMock.mock.calls.find(
      ([url, init]) => url === "/viewed" && (init as RequestInit | undefined)?.method === "POST",
    );
    expect(mark).toBeDefined();
    expect(JSON.parse((mark![1] as RequestInit).body as string)).toEqual({
      hash: "h",
      file_index: 1,
      time_code: 0,
      duration: 0,
      watched: true,
    });
    expect(w.text()).toContain("Mark unwatched");

    await w.findAll("button").find((b) => b.text() === "Mark unwatched")!.trigger("click");
    await flushPromises();
    expect(
      fetchMock.mock.calls.some(
        ([url, init]) =>
          url === "/viewed/h/1" && (init as RequestInit | undefined)?.method === "DELETE",
      ),
    ).toBe(true);
    expect(w.text()).toContain("Mark watched");
    w.unmount();
  });

  it("saves edited title, overview, and tags", async () => {
    const updated = { ...libraryItem, title: "New Title", overview: "New overview", tags: "a, b" };
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/v1/media/item-1" && !init?.method) return json(libraryItem);
      if (url === "/api/v1/media/item-1" && init?.method === "PUT") return json(updated);
      if (url.startsWith("/api/v1/tmdb/details")) return json(tmdbDetails);
      return json([]);
    });
    vi.stubGlobal("fetch", fetchMock);

    const w = mount(MediaDetails);
    await flushPromises();

    await w.findAll("button").find((b) => b.text() === "Edit")!.trigger("click");
    await w.find("#edit-title").setValue("New Title");
    await w.find("#edit-overview").setValue("New overview");
    await w.find("#edit-tags").setValue("a, b");
    await w.findAll("button").find((b) => b.text() === "Save details")!.trigger("click");
    await flushPromises();

    const update = fetchMock.mock.calls.find(
      ([url, init]) =>
        url === "/api/v1/media/item-1" && (init as RequestInit | undefined)?.method === "PUT",
    );
    expect(update).toBeDefined();
    expect(JSON.parse((update![1] as RequestInit).body as string)).toEqual({
      title: "New Title",
      overview: "New overview",
      tags: "a, b",
    });
    expect(w.text()).toContain("New Title");
    expect(w.text()).toContain("New overview");
    expect(w.text()).toContain("a");
    expect(w.text()).toContain("b");
    w.unmount();
  });
});
