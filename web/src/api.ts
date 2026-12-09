export const API_BASE = "";
export const API_TIMEOUT_MS = 30_000;

// Server errors are JSON like {"error": "..."}; show the message, not the body.
function errorMessage(body: string, fallback: string): string {
  try {
    const parsed = JSON.parse(body);
    if (typeof parsed?.error === "string" && parsed.error) return parsed.error;
  } catch {
    // not JSON; fall through to the raw text
  }
  return body || fallback;
}

export async function api<T = any>(path: string, init?: RequestInit): Promise<T> {
  const controller = new AbortController();
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, API_TIMEOUT_MS);
  const external = init?.signal;
  const forwardAbort = () => controller.abort();
  if (external) {
    if (external.aborted) controller.abort();
    else external.addEventListener("abort", forwardAbort, { once: true });
  }

  try {
    const res = await fetch(API_BASE + path, {
      ...init,
      signal: controller.signal,
      credentials: "same-origin",
      headers: {
        ...(init?.body ? { "Content-Type": "application/json" } : {}),
        ...(init?.headers || {}),
      },
    });
    if (!res.ok) {
      const text = await res.text();
      if (res.status === 401 && !path.includes("/auth/")) {
        localStorage.removeItem("ferocast_username");
        localStorage.removeItem("ferocast_role");
        window.location.href = "/login";
      }
      throw new Error(errorMessage(text, res.statusText));
    }
    if (res.status === 204) return undefined as T;
    return res.json() as Promise<T>;
  } catch (error) {
    if (timedOut) throw new Error("Request timed out");
    throw error;
  } finally {
    clearTimeout(timer);
    external?.removeEventListener("abort", forwardAbort);
  }
}

export type Torrent = {
  hash: string;
  title: string;
  category: string;
  poster: string;
  data: string;
  size: number;
  downloaded: number;
  owner?: string | null;
  saved_at?: number;
  files: { id: number; path: string; length: number; downloaded: number }[];
};

export type UpdateStatus = {
  current: string;
  latest: string;
  channel: string;
  available: boolean;
  asset_name: string | null;
  checked_at: number;
};

export type SessionView = {
  prefix: string;
  created_at: number;
  expires_at: number;
  current: boolean;
};

export type TorznabResult = {
  title: string;
  link: string;
  size: number | null;
  seeders: number | null;
  peers: number | null;
  indexer: string;
};

export type MediaSummary = {
  id: string;
  title: string;
  year?: string;
  poster?: string;
  media_type?: string;
};

export type TmdbSearchItem = {
  id: number;
  title: string;
  overview: string;
  poster: string;
  backdrop: string;
  year: string;
  rating: number;
  media_type: string;
};

export type SubtitleTrack = {
  index: number;
  name: string;
  title: string;
  lang: string;
  format: string;
  url: string;
};

export type TorrentStats = {
  hash: string;
  state: string;
  peers: number;
  seeds: number;
  download_speed_mbps: number;
  upload_speed_mbps: number;
  downloaded: number;
  total: number;
  progress: number;
  finished: boolean;
  error?: string;
};