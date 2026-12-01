

// Keep in sync with subs::is_video on the server.
const VIDEO_EXTENSIONS = [".mkv", ".mp4", ".avi", ".m4v", ".ts", ".mov", ".webm"];

// Containers that most browsers won't play, even when the codecs are fine.
const BROWSER_UNFRIENDLY = [".mkv", ".avi", ".ts", ".wmv", ".flv", ".mpg", ".mpeg"];

export function fileName(path: string): string {
  return path.split("/").pop() || path;
}

export function isVideo(path: string): boolean {
  const p = path.toLowerCase();
  return VIDEO_EXTENSIONS.some((ext) => p.endsWith(ext));
}

export function isBrowserUnfriendly(path: string): boolean {
  const p = path.toLowerCase();
  return BROWSER_UNFRIENDLY.some((ext) => p.endsWith(ext));
}

export function streamPath(hash: string, fileId: number): string {
  return `/stream/${hash}/${fileId}`;
}

export type PlaylistFile = { id: number; path: string };

function episodeInfo(path: string): { season: number; episode: number } | null {
  const name = fileName(path);
  let m = name.match(/\bs(\d{1,2})[ ._-]*e(\d{1,3})\b/i);
  if (m) return { season: Number(m[1]), episode: Number(m[2]) };
  m = name.match(/\b(\d{1,2})x(\d{1,3})\b/i);
  if (m) return { season: Number(m[1]), episode: Number(m[2]) };
  m = name.match(/\bep(?:isode)?[ ._-]*(\d{1,3})\b/i);
  if (m) return { season: 0, episode: Number(m[1]) };
  // Last standalone 1-3 digit token. Longer numbers (years, resolutions) are
  // deliberately ignored so they cannot be mistaken for episode numbers.
  const tokens = name.split(/[^0-9a-z]+/i).filter((t) => /^\d{1,3}$/.test(t));
  if (tokens.length) return { season: 0, episode: Number(tokens[tokens.length - 1]) };
  return null;
}

/// Orders numbered episodes by season and episode, keeping unnumbered files in
/// their original order at the end. Returns a new array.
export function episodeOrder<T extends PlaylistFile>(files: T[]): T[] {
  const indexed = files.map((file, order) => ({ file, order, info: episodeInfo(file.path) }));
  if (!indexed.some((e) => e.info)) return [...files];
  indexed.sort((a, b) => {
    if (!a.info && !b.info) return a.order - b.order;
    if (!a.info) return 1;
    if (!b.info) return -1;
    // Files without an explicit season sort after numbered seasons.
    const seasonOf = (info: { season: number }) =>
      info.season === 0 ? Number.MAX_SAFE_INTEGER : info.season;
    const season = seasonOf(a.info) - seasonOf(b.info);
    if (season !== 0) return season;
    const episode = a.info.episode - b.info.episode;
    return episode !== 0 ? episode : a.order - b.order;
  });
  return indexed.map((e) => e.file);
}

export function formatBytes(bytes: number | undefined): string {
  if (!bytes) return "0 MB";
  const mb = bytes / 1024 / 1024;
  if (mb >= 1024) return `${(mb / 1024).toFixed(2)} GB`;
  return `${mb.toFixed(1)} MB`;
}

export function percent(part: number | undefined, total: number | undefined): number {
  if (!total) return 0;
  return Math.min(100, Math.round(((part || 0) / total) * 100));
}

export function formatTimecode(secs: number): string {
  const total = Math.floor(secs);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}
