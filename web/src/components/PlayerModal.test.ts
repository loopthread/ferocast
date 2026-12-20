import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import PlayerModal from "@/components/PlayerModal.vue";

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
beforeEach(() => localStorage.clear());

describe("PlayerModal copy link", () => {
  it("copies a token link minted for this file", async () => {
    const fetchMock = vi.fn(async (url: string, _init?: RequestInit) => {
      if (url === "/api/v1/stream-tokens") {
        return json({ url: "/stream/h/1?token=t", expires_in_secs: 43200 });
      }
      return json({ peers: 0, seeds: 0 });
    });
    vi.stubGlobal("fetch", fetchMock);
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });

    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await w.find("button.btn-primary").trigger("click");
    await flushPromises();

    const mint = fetchMock.mock.calls.find(([url]) => url === "/api/v1/stream-tokens");
    expect(JSON.parse((mint![1] as RequestInit).body as string)).toEqual({
      hash: "h",
      file_id: 1,
    });
    expect(writeText).toHaveBeenCalledWith(`${window.location.origin}/stream/h/1?token=t`);
    expect(w.text()).toContain("12 hours");
    w.unmount();
  });

  it("shows an error when the link can't be created", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) =>
        url === "/api/v1/stream-tokens"
          ? json({ error: "not found" }, 404)
          : json({ peers: 0, seeds: 0 }),
      ),
    );
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 9, path: "a.mp4" } });
    await w.find("button.btn-primary").trigger("click");
    await flushPromises();

    expect(w.text()).toContain("not found");
    w.unmount();
  });
});

describe("PlayerModal progress", () => {
  it("records the playback position when paused", async () => {
    const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) =>
      json({ peers: 0, seeds: 0 }),
    );
    vi.stubGlobal("fetch", fetchMock);

    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();
    const video = w.find("video");
    Object.defineProperty(video.element, "currentTime", { value: 42, configurable: true });
    await video.trigger("pause");
    await flushPromises();

    const call = fetchMock.mock.calls.find(([url]) => url === "/viewed");
    expect(call).toBeDefined();
    expect(JSON.parse((call![1] as RequestInit).body as string)).toEqual({
      hash: "h",
      file_index: 1,
      time_code: 42,
      duration: 0,
      watched: false,
    });
    w.unmount();
  });
});

describe("PlayerModal playback controls", () => {
  it("applies and remembers the playback speed", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => json({ peers: 0, seeds: 0 })));
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();

    await w.find("#speed-h-1").setValue("1.5");
    await flushPromises();

    expect((w.find("video").element as HTMLVideoElement).playbackRate).toBe(1.5);
    expect(localStorage.getItem("ferocast_playback_rate")).toBe("1.5");
    w.unmount();
  });

  it("seeks with the arrow keys", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => json({ peers: 0, seeds: 0 })));
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();

    const video = w.find("video").element as HTMLVideoElement;
    let time = 10;
    Object.defineProperty(video, "currentTime", {
      get: () => time,
      set: (value) => (time = value),
      configurable: true,
    });
    Object.defineProperty(video, "duration", { value: 100, configurable: true });

    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
    expect(time).toBe(15);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft" }));
    expect(time).toBe(10);
    w.unmount();
  });
});

describe("PlayerModal progress on close", () => {
  it("saves with keepalive when the page is hidden or closing", async () => {
    const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) =>
      json({ peers: 0, seeds: 0 }),
    );
    vi.stubGlobal("fetch", fetchMock);

    const w = mount(PlayerModal, { props: { hash: "h", fileId: 2, path: "a.mp4" } });
    await flushPromises();
    const video = w.find("video");
    Object.defineProperty(video.element, "currentTime", { value: 90, configurable: true });
    window.dispatchEvent(new Event("pagehide"));
    await flushPromises();

    const call = fetchMock.mock.calls.find(([url]) => url === "/viewed");
    expect(call).toBeDefined();
    const init = call![1] as RequestInit;
    expect(init.keepalive).toBe(true);
    expect(JSON.parse(init.body as string)).toEqual({
      hash: "h",
      file_index: 2,
      time_code: 90,
      duration: 0,
      watched: false,
    });
    w.unmount();
  });
});

function fakeTime(video: HTMLVideoElement, duration: number, readyState: number) {
  let current = 0;
  Object.defineProperty(video, "duration", { value: duration, configurable: true });
  Object.defineProperty(video, "readyState", { value: readyState, configurable: true });
  Object.defineProperty(video, "currentTime", {
    get: () => current,
    set: (v: number) => {
      current = v;
    },
    configurable: true,
  });
  return () => current;
}

describe("PlayerModal resume", () => {
  function stubWithSavedPosition(timeCode: number) {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url === "/viewed/h") {
          return json([{ hash: "h", file_index: 1, time_code: timeCode }]);
        }
        return json({ peers: 0, seeds: 0 });
      }),
    );
  }

  it("seeks to the saved position once metadata loads", async () => {
    stubWithSavedPosition(120);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    const video = w.find("video").element as HTMLVideoElement;
    const current = fakeTime(video, 600, 0);
    await flushPromises();

    expect(current()).toBe(0);
    Object.defineProperty(video, "readyState", { value: 1, configurable: true });
    await w.find("video").trigger("loadedmetadata");

    expect(current()).toBe(120);
    expect(w.text()).toContain("Resumed at 2:00");
    w.unmount();
  });

  it("seeks when the saved position arrives after metadata", async () => {
    stubWithSavedPosition(75);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    const video = w.find("video").element as HTMLVideoElement;
    const current = fakeTime(video, 600, 1);
    await w.find("video").trigger("loadedmetadata");
    await flushPromises();

    expect(current()).toBe(75);
    w.unmount();
  });

  it("starts from the beginning when the saved position is near the end", async () => {
    stubWithSavedPosition(90);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    const video = w.find("video").element as HTMLVideoElement;
    const current = fakeTime(video, 100, 1);
    await w.find("video").trigger("loadedmetadata");
    await flushPromises();

    expect(current()).toBe(0);
    expect(w.text()).not.toContain("Resumed at");
    w.unmount();
  });

  it("ignores a saved position for a different file", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) =>
        url === "/viewed/h"
          ? json([{ hash: "h", file_index: 2, time_code: 300 }])
          : json({ peers: 0, seeds: 0 }),
      ),
    );
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    const video = w.find("video").element as HTMLVideoElement;
    const current = fakeTime(video, 600, 1);
    await w.find("video").trigger("loadedmetadata");
    await flushPromises();

    expect(current()).toBe(0);
    w.unmount();
  });
});

describe("PlayerModal stats", () => {
  it("says stats are unavailable instead of showing zeros", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => json({ error: "not found" }, 404)),
    );
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();

    expect(w.text()).toContain("Stats unavailable");
    expect(w.text()).not.toContain("Peers:");
    w.unmount();
  });
});

describe("PlayerModal progress before the saved position loads", () => {
  it("doesn't overwrite the saved position with an early pause", async () => {
    let release: (r: Response) => void = () => {};
    const viewed = new Promise<Response>((resolve) => (release = resolve));
    const fetchMock = vi.fn(async (url: string, _init?: RequestInit) =>
      url === "/viewed/h" ? viewed : json({ peers: 0, seeds: 0 }),
    );
    vi.stubGlobal("fetch", fetchMock);

    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    const video = w.find("video");
    Object.defineProperty(video.element, "currentTime", { value: 3, configurable: true });
    await video.trigger("pause");
    await flushPromises();
    expect(fetchMock.mock.calls.some(([url]) => url === "/viewed")).toBe(false);

    release(json([]));
    await flushPromises();
    await video.trigger("pause");
    await flushPromises();
    expect(fetchMock.mock.calls.some(([url]) => url === "/viewed")).toBe(true);
    w.unmount();
  });
});

describe("PlayerModal subtitles", () => {
  const tracks = [
    {
      index: 2,
      name: "movie.eng.srt",
      title: "movie.eng.srt",
      lang: "en",
      format: "srt",
      url: "/subs/h/1?track=2",
    },
    {
      index: 3,
      name: "movie.rus.srt",
      title: "movie.rus.srt",
      lang: "ru",
      format: "srt",
      url: "/subs/h/1?track=3",
    },
  ];

  function stubTracks(body: unknown) {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url === "/subs/h/1") return json(body);
        if (url === "/viewed/h") return json([]);
        return json({ peers: 0, seeds: 0 });
      }),
    );
  }

  // happy-dom recreates TextTrack wrappers on each `video.textTracks` access,
  // so use a stable stand-in to observe mode changes.
  function stubTextTracks(w: ReturnType<typeof mount>) {
    const modes = [{ mode: "disabled" }, { mode: "disabled" }];
    Object.defineProperty(w.find("video").element, "textTracks", {
      value: modes,
      configurable: true,
    });
    return modes;
  }

  it("renders discovered tracks and a selector", async () => {
    stubTracks(tracks);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();

    const select = w.find("select");
    expect(select.exists()).toBe(true);
    expect(select.findAll("option").map((o) => o.text())).toEqual([
      "Off",
      "EN · movie.eng.srt",
      "RU · movie.rus.srt",
    ]);
    const elements = w.findAll("track");
    expect(elements).toHaveLength(2);
    expect(elements[0].attributes("kind")).toBe("subtitles");
    expect(elements[0].attributes("srclang")).toBe("en");
    expect(elements[0].attributes("src")).toBe("/subs/h/1?track=2");
    expect(elements[1].attributes("srclang")).toBe("ru");
    w.unmount();
  });

  it("shows the chosen track, disables the others, and remembers it", async () => {
    stubTracks(tracks);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    const modes = stubTextTracks(w);
    await flushPromises();

    await w.find("select").setValue("2");
    await flushPromises();

    expect(modes.map((m) => m.mode)).toEqual(["showing", "disabled"]);
    expect(localStorage.getItem("ferocast_subtitle:h:1")).toBe("2");
    w.unmount();
  });

  it("restores a saved track and turns subtitles off on request", async () => {
    localStorage.setItem("ferocast_subtitle:h:1", "3");
    stubTracks(tracks);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    const modes = stubTextTracks(w);
    await flushPromises();

    expect((w.find("select").element as HTMLSelectElement).value).toBe("3");
    expect(modes.map((m) => m.mode)).toEqual(["disabled", "showing"]);

    await w.find("select").setValue("off");
    await flushPromises();

    expect(modes.map((m) => m.mode)).toEqual(["disabled", "disabled"]);
    expect(localStorage.getItem("ferocast_subtitle:h:1")).toBeNull();
    w.unmount();
  });

  it("ignores a saved track that is no longer in the torrent", async () => {
    localStorage.setItem("ferocast_subtitle:h:1", "99");
    stubTracks(tracks);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();

    expect((w.find("select").element as HTMLSelectElement).value).toBe("off");
    w.unmount();
  });

  it("hides the selector when the listing fails or is not a track list", async () => {
    stubTracks({ error: "not found" });
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();

    expect(w.find("#subtitles-h-1").exists()).toBe(false);
    expect(w.find("track").exists()).toBe(false);
    expect(w.text()).not.toContain("Subtitles");
    w.unmount();
  });

  it("does not request subtitles for a non-video file", async () => {
    const fetchMock = vi.fn(async (_url: string) => json({ peers: 0, seeds: 0 }));
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "notes.txt" } });
    await flushPromises();

    expect(fetchMock.mock.calls.some(([url]) => url === "/subs/h/1")).toBe(false);
    expect(w.find("#subtitles-h-1").exists()).toBe(false);
    w.unmount();
  });
});

describe("PlayerModal up next", () => {
  const playlist = [
    { id: 1, path: "Show.S01E01.mkv" },
    { id: 2, path: "Show.S01E02.mkv" },
  ];

  async function mountFinished(props: Record<string, unknown> = {}) {
    const fetchMock = vi.fn(async (url: string, _init?: RequestInit) =>
      url === "/viewed/h" ? json([]) : json({ peers: 0, seeds: 0 }),
    );
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(PlayerModal, {
      props: { hash: "h", fileId: 1, path: playlist[0].path, playlist, ...props },
    });
    await flushPromises();
    const video = w.find("video");
    Object.defineProperty(video.element, "ended", { value: true, configurable: true });
    await video.trigger("ended");
    return { w, fetchMock };
  }

  it("offers the next file and emits it when selected", async () => {
    const { w } = await mountFinished();
    expect(w.text()).toContain("Up next in");
    expect(w.text()).toContain("Show.S01E02.mkv");

    await w.findAll("button").find((b) => b.text() === "Play now")!.trigger("click");
    expect(w.emitted("play-next")).toEqual([[playlist[1]]]);
    expect(w.text()).not.toContain("Up next in");
    w.unmount();
  });

  it("cancels the suggestion", async () => {
    const { w } = await mountFinished();
    await w.findAll("button").find((b) => b.text() === "Cancel")!.trigger("click");
    expect(w.text()).not.toContain("Up next in");
    expect(w.emitted("play-next")).toBeUndefined();
    w.unmount();
  });

  it("auto-advances when the countdown expires", async () => {
    vi.useFakeTimers();
    const { w } = await mountFinished();
    await vi.advanceTimersByTimeAsync(10000);
    expect(w.emitted("play-next")).toEqual([[playlist[1]]]);
    w.unmount();
  });

  it("clears the saved position when a file finishes", async () => {
    const { w, fetchMock } = await mountFinished();
    const call = fetchMock.mock.calls.find(([url]) => url === "/viewed");
    expect(call).toBeDefined();
    expect(JSON.parse((call![1] as RequestInit).body as string)).toEqual({
      hash: "h",
      file_index: 1,
      time_code: 0,
      duration: 0,
      watched: true,
    });
    w.unmount();
  });

  it("shows no suggestion for the last file", async () => {
    const { w } = await mountFinished({ fileId: 2, path: playlist[1].path });
    expect(w.text()).not.toContain("Up next in");
    w.unmount();
  });
});

describe("PlayerModal file switching", () => {
  function fakeVideo(video: HTMLVideoElement, duration: number) {
    let current = 0;
    let readyState = 0;
    Object.defineProperty(video, "duration", { value: duration, configurable: true });
    Object.defineProperty(video, "readyState", {
      get: () => readyState,
      set: (value: number) => {
        readyState = value;
      },
      configurable: true,
    });
    Object.defineProperty(video, "currentTime", {
      get: () => current,
      set: (value: number) => {
        current = value;
      },
      configurable: true,
    });
    return {
      time: () => current,
      reset: () => {
        current = 0;
        readyState = 0;
      },
      setReadyState: (value: number) => {
        readyState = value;
      },
    };
  }

  it("resets the previous file's error and ready state when switching files", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url === "/viewed/h") return json([]);
        if (url.startsWith("/subs/")) return json([]);
        return json({ peers: 0, seeds: 0 });
      }),
    );
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();
    const video = w.find("video");
    Object.defineProperty(video.element, "error", { value: { code: 4 }, configurable: true });
    await video.trigger("error");
    expect(w.text()).toContain("Your browser can't play this format");

    await w.setProps({ fileId: 2, path: "b.mp4" });
    await flushPromises();
    expect(w.text()).not.toContain("Your browser can't play this format");

    await video.trigger("error");
    expect(w.text()).toContain("Your browser can't play this format");
    await video.trigger("canplay");
    expect(w.text()).not.toContain("Your browser can't play this format");
    w.unmount();
  });

  it("loads the next file's saved position, subtitles, and stats", async () => {
    let peers = 1;
    const fetchMock = vi.fn(async (url: string) => {
      if (url === "/viewed/h") {
        return json([
          { hash: "h", file_index: 1, time_code: 120 },
          { hash: "h", file_index: 2, time_code: 300 },
        ]);
      }
      if (url === "/subs/h/1") {
        return json([{ index: 2, name: "a.eng.srt", lang: "en", url: "/subs/h/1?track=2" }]);
      }
      if (url === "/subs/h/2") {
        return json([{ index: 5, name: "b.eng.srt", lang: "en", url: "/subs/h/2?track=5" }]);
      }
      return json({ peers, seeds: 0 });
    });
    vi.stubGlobal("fetch", fetchMock);
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();
    const video = w.find("video");
    const state = fakeVideo(video.element as HTMLVideoElement, 600);
    state.setReadyState(1);
    await video.trigger("loadedmetadata");
    expect(state.time()).toBe(120);
    expect(w.text()).toContain("Resumed at 2:00");
    expect(w.text()).toContain("Peers: 1");
    expect(w.find("select").findAll("option").map((o) => o.text())).toEqual([
      "Off",
      "EN · a.eng.srt",
    ]);

    peers = 2;
    state.reset();
    await w.setProps({ fileId: 2, path: "b.mp4" });
    await flushPromises();
    expect(state.time()).toBe(0);
    expect(w.text()).not.toContain("Resumed at");
    expect(w.text()).toContain("Peers: 2");
    expect(w.find("select").findAll("option").map((o) => o.text())).toEqual([
      "Off",
      "EN · b.eng.srt",
    ]);
    expect(fetchMock.mock.calls.filter(([url]) => url === "/viewed/h")).toHaveLength(2);
    expect(fetchMock.mock.calls.some(([url]) => url === "/subs/h/2")).toBe(true);

    state.setReadyState(1);
    await video.trigger("loadedmetadata");
    expect(state.time()).toBe(300);
    expect(w.text()).toContain("Resumed at 5:00");
    w.unmount();
  });

  it("ignores a stale saved position response from the previous file", async () => {
    let resolveFirst: (r: Response) => void = () => {};
    const firstViewed = new Promise<Response>((resolve) => (resolveFirst = resolve));
    let viewedCalls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url === "/viewed/h") {
          viewedCalls += 1;
          if (viewedCalls === 1) return firstViewed;
          return json([{ hash: "h", file_index: 2, time_code: 300 }]);
        }
        if (url.startsWith("/subs/")) return json([]);
        return json({ peers: 0, seeds: 0 });
      }),
    );
    const w = mount(PlayerModal, { props: { hash: "h", fileId: 1, path: "a.mp4" } });
    await flushPromises();
    const video = w.find("video");
    const state = fakeVideo(video.element as HTMLVideoElement, 600);
    state.setReadyState(1);
    await w.setProps({ fileId: 2, path: "b.mp4" });
    await flushPromises();
    await video.trigger("loadedmetadata");
    expect(state.time()).toBe(300);

    resolveFirst(json([{ hash: "h", file_index: 1, time_code: 120 }]));
    await flushPromises();
    expect(state.time()).toBe(300);
    w.unmount();
  });
});
