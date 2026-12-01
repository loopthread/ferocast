import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import MediaDetails from "@/views/MediaDetails.vue";

vi.mock("vue-router", () => ({
  useRoute: () => ({ params: { id: "item-1" }, fullPath: "/media/item-1" }),
}));

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

afterEach(() => vi.unstubAllGlobals());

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
