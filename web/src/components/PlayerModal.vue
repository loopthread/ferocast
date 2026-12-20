<template>
  <div class="fixed inset-0 bg-black/80 flex items-center justify-center z-50 p-4" @click.self="close">
    <div ref="dialogEl" role="dialog" aria-modal="true" :aria-label="fileName(path)" class="w-full max-w-4xl card space-y-3">
      <div class="flex items-center justify-between gap-4">
        <div class="min-w-0 font-medium truncate">{{ fileName(path) }}</div>
        <button ref="closeBtn" class="btn btn-secondary btn-sm shrink-0" @click="close">Close</button>
      </div>

      <video
        ref="videoEl"
        :src="src"
        controls
        autoplay
        class="w-full aspect-video rounded-xl bg-black"
        @loadedmetadata="applyResume"
        @canplay="onReady"
        @playing="onReady"
        @pause="saveProgress()"
        @volumechange="saveVolume"
        @ended="onEnded"
        @error="onError"
      >
        <track
          v-for="track in subtitleTracks"
          :key="track.index"
          kind="subtitles"
          :label="subtitleLabel(track)"
          :srclang="track.lang === 'und' ? undefined : track.lang"
          :src="track.url"
        />
      </video>

      <div v-if="subtitleTracks.length" class="flex items-center gap-3">
        <label :for="subtitleSelectId" class="help shrink-0">Subtitles</label>
        <select :id="subtitleSelectId" v-model="selectedTrack" class="select" @change="onSubtitleChange">
          <option value="off">Off</option>
          <option v-for="track in subtitleTracks" :key="track.index" :value="track.index">
            {{ subtitleLabel(track) }}
          </option>
        </select>
      </div>

      <div class="flex flex-wrap items-center gap-3">
        <label :for="speedSelectId" class="help shrink-0">Speed</label>
        <select :id="speedSelectId" v-model.number="playbackRate" class="select" @change="applyPlaybackRate">
          <option :value="0.75">0.75×</option>
          <option :value="1">1×</option>
          <option :value="1.25">1.25×</option>
          <option :value="1.5">1.5×</option>
          <option :value="2">2×</option>
        </select>
        <button v-if="pipSupported" type="button" class="btn btn-secondary btn-sm" @click="togglePip">
          Picture in picture
        </button>
        <span class="help">Space play/pause · ←/→ seek · F fullscreen · M mute</span>
      </div>

      <div v-if="upNextVisible && nextFile" class="flex items-center justify-between gap-3 rounded-xl bg-white/10 px-4 py-3">
        <div class="min-w-0">
          <div class="help">Up next in {{ upNextLeft }}s</div>
          <div class="text-sm font-medium truncate">{{ fileName(nextFile.path) }}</div>
        </div>
        <div class="flex gap-2 shrink-0">
          <button class="btn btn-secondary btn-sm" @click="clearUpNext">Cancel</button>
          <button class="btn btn-primary btn-sm" @click="playNext">Play now</button>
        </div>
      </div>

      <p v-if="resumedAt !== null" class="help text-sm flex items-center gap-3">
        <span>Resumed at {{ formatTimecode(resumedAt) }}.</span>
        <button class="btn btn-secondary btn-sm" @click="startOver">Start from beginning</button>
      </p>

      <p v-if="failed" class="notice-error">{{ failure }}</p>
      <p v-else-if="!ready && unfriendly" class="notice-warn">
        This format often doesn't play in browsers. If it doesn't start, copy the link and open it in VLC or another player.
      </p>
      <p v-else-if="!ready && slow" class="help">
        Still waiting for data. Files download on demand, so this can take a while when a torrent has few peers.
      </p>
      <p v-else-if="!ready" class="help">Loading…</p>

      <div v-if="statsFailed" class="help text-sm">Stats unavailable. Retrying…</div>
      <div v-else class="grid grid-cols-2 md:grid-cols-4 gap-2 text-sm help">
        <div>Peers: {{ stats?.peers ?? 0 }} ({{ stats?.seeds ?? 0 }} seeds)</div>
        <div>Down: {{ (stats?.download_speed_mbps ?? 0).toFixed(2) }} MiB/s</div>
        <div>Up: {{ (stats?.upload_speed_mbps ?? 0).toFixed(2) }} MiB/s</div>
        <div>{{ formatBytes(stats?.downloaded) }} / {{ formatBytes(stats?.total) }}</div>
      </div>
      <div class="w-full h-1.5 rounded bg-white/10 overflow-hidden">
        <div class="h-full transition-all" style="background: var(--accent)" :style="{ width: `${Math.min(100, (stats?.progress ?? 0) * 100)}%` }"></div>
      </div>
      <div class="flex flex-wrap items-center gap-3">
        <button class="btn btn-primary btn-sm" @click="copyLink">{{ copied ? "Copied" : "Copy link" }}</button>
        <span v-if="linkHours" class="help">Works for {{ linkHours }} hours, for this file only. Don't share it.</span>
        <span v-if="linkError" class="notice-error">{{ linkError }}</span>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { API_BASE, api } from "@/api";
import type { SubtitleTrack, TorrentStats } from "@/api";
import {
  episodeOrder,
  fileName,
  formatBytes,
  formatTimecode,
  isBrowserUnfriendly,
  isVideo,
  streamPath,
  type PlaylistFile,
} from "@/lib/media";

const props = defineProps<{ hash: string; fileId: number; path: string; playlist?: PlaylistFile[] }>();
const emit = defineEmits<{ close: []; "play-next": [file: PlaylistFile] }>();

const videoEl = ref<HTMLVideoElement | null>(null);
const dialogEl = ref<HTMLElement | null>(null);
const closeBtn = ref<HTMLButtonElement | null>(null);
const ready = ref(false);
const failed = ref(false);
const failure = ref("");
const slow = ref(false);
const copied = ref(false);
const linkHours = ref(0);
const linkError = ref("");
const stats = ref<TorrentStats | null>(null);
const statsFailed = ref(false);
const savedAt = ref<number | null>(null);
const resumedAt = ref<number | null>(null);
const subtitleTracks = ref<SubtitleTrack[]>([]);
const selectedTrack = ref<number | "off">("off");
const subtitleSelectId = computed(() => `subtitles-${props.hash}-${props.fileId}`);
const subtitleKey = computed(() => `ferocast_subtitle:${props.hash}:${props.fileId}`);
const speedSelectId = computed(() => `speed-${props.hash}-${props.fileId}`);
const playbackRate = ref(1);
const pipSupported = computed(() => !!document.pictureInPictureEnabled);
const PLAYBACK_RATE_KEY = "ferocast_playback_rate";
const VOLUME_KEY = "ferocast_volume";
const MUTED_KEY = "ferocast_muted";
const orderedPlaylist = computed(() => episodeOrder(props.playlist ?? []));
const nextFile = computed(() => {
  const index = orderedPlaylist.value.findIndex((f) => f.id === props.fileId);
  return index >= 0 ? orderedPlaylist.value[index + 1] ?? null : null;
});
const UP_NEXT_SECONDS = 10;
const upNextVisible = ref(false);
const upNextLeft = ref(UP_NEXT_SECONDS);
let upNextTimer: ReturnType<typeof setInterval> | null = null;
let copiedTimer: ReturnType<typeof setTimeout> | null = null;
let resumePending = true;
// Progress isn't saved until the saved position is known, so an early pause can't overwrite it.
let positionLoaded = false;
// Incremented whenever the component switches files so stale async responses are ignored.
let fileGeneration = 0;
let statsTimer: ReturnType<typeof setInterval> | null = null;
let progressTimer: ReturnType<typeof setInterval> | null = null;
let previousFocus: HTMLElement | null = null;

const src = computed(() => streamPath(props.hash, props.fileId));
const unfriendly = computed(() => isBrowserUnfriendly(props.path));

let slowTimer: ReturnType<typeof setTimeout> | null = null;

function close() {
  emit("close");
}

// Ignore positions this close to the end, so a finished file starts over.
const RESUME_MIN_SECS = 5;
const RESUME_END_MARGIN_SECS = 30;
// HTMLMediaElement.HAVE_METADATA; written out because not every DOM implements the constant.
const HAVE_METADATA = 1;

async function loadSavedPosition(generation: number) {
  try {
    const entries = await api<unknown>(`/viewed/${props.hash}`);
    if (generation !== fileGeneration || !Array.isArray(entries)) return;
    const entry = entries.find((e) => e?.file_index === props.fileId);
    if (entry && typeof entry.time_code === "number" && entry.time_code >= RESUME_MIN_SECS) {
      savedAt.value = entry.time_code;
      applyResume();
    }
  } catch {
    // no saved position; play from the start
  } finally {
    if (generation === fileGeneration) positionLoaded = true;
  }
}

// Seeks once both the saved position and the file's metadata are known.
function applyResume() {
  const v = videoEl.value;
  if (!resumePending || savedAt.value === null || !v || v.readyState < HAVE_METADATA) return;
  resumePending = false;
  const t = savedAt.value;
  if (!Number.isFinite(v.duration) || t < v.duration - RESUME_END_MARGIN_SECS) {
    v.currentTime = t;
    resumedAt.value = t;
  }
}

function startOver() {
  const v = videoEl.value;
  if (!v) return;
  v.currentTime = 0;
  resumedAt.value = null;
}

function clearUpNext() {
  if (upNextTimer) clearInterval(upNextTimer);
  upNextTimer = null;
  upNextVisible.value = false;
}

function playNext() {
  const next = nextFile.value;
  clearUpNext();
  if (next) emit("play-next", next);
}

function onEnded() {
  // A finished file is no longer "in progress"; mark it watched so it leaves
  // Continue Watching even when the player never reported a duration.
  postProgress(0, false, true);
  if (!nextFile.value) return;
  clearUpNext();
  upNextLeft.value = UP_NEXT_SECONDS;
  upNextVisible.value = true;
  upNextTimer = setInterval(() => {
    upNextLeft.value -= 1;
    if (upNextLeft.value <= 0) playNext();
  }, 1000);
}

function subtitleLabel(track: SubtitleTrack): string {
  const name = fileName(track.name);
  return track.lang && track.lang !== "und" ? `${track.lang.toUpperCase()} · ${name}` : name;
}

function savedSubtitleTrack(): number | "off" {
  try {
    const raw = localStorage.getItem(subtitleKey.value);
    if (!raw || raw === "off") return "off";
    const parsed = Number(raw);
    return Number.isInteger(parsed) ? parsed : "off";
  } catch {
    return "off";
  }
}

// Text tracks are in the same order as the <track> elements rendered above.
function applySubtitleSelection() {
  const tracks = videoEl.value?.textTracks;
  if (!tracks) return;
  for (let i = 0; i < tracks.length; i += 1) {
    const track = subtitleTracks.value[i];
    if (!track) continue;
    tracks[i].mode = track.index === selectedTrack.value ? "showing" : "disabled";
  }
}

function onSubtitleChange() {
  try {
    if (selectedTrack.value === "off") localStorage.removeItem(subtitleKey.value);
    else localStorage.setItem(subtitleKey.value, String(selectedTrack.value));
  } catch {
    // The preference is best effort; playback does not depend on it.
  }
  applySubtitleSelection();
}

async function loadSubtitles(generation = fileGeneration) {
  if (!isVideo(props.path)) return;
  try {
    const data = await api<unknown>(`/subs/${props.hash}/${props.fileId}`);
    if (generation !== fileGeneration || !Array.isArray(data)) return;
    const tracks = data.filter(
      (t): t is SubtitleTrack =>
        !!t &&
        typeof t === "object" &&
        Number.isInteger((t as SubtitleTrack).index) &&
        typeof (t as SubtitleTrack).name === "string" &&
        typeof (t as SubtitleTrack).lang === "string" &&
        typeof (t as SubtitleTrack).url === "string",
    );
    subtitleTracks.value = tracks;
    const saved = savedSubtitleTrack();
    selectedTrack.value = saved !== "off" && tracks.some((t) => t.index === saved) ? saved : "off";
    await nextTick();
    applySubtitleSelection();
  } catch {
    // Subtitles are optional; a missing or broken listing must not stop playback.
  }
}

function clearSlowTimer() {
  if (slowTimer) clearTimeout(slowTimer);
  slowTimer = null;
}

function armSlowTimer() {
  clearSlowTimer();
  slow.value = false;
  slowTimer = setTimeout(() => (slow.value = true), 15000);
}

function resetFileState() {
  const generation = ++fileGeneration;
  ready.value = false;
  failed.value = false;
  failure.value = "";
  copied.value = false;
  linkHours.value = 0;
  linkError.value = "";
  stats.value = null;
  statsFailed.value = false;
  savedAt.value = null;
  resumedAt.value = null;
  resumePending = true;
  positionLoaded = false;
  if (copiedTimer) clearTimeout(copiedTimer);
  copiedTimer = null;
  clearUpNext();
  armSlowTimer();
  subtitleTracks.value = [];
  selectedTrack.value = "off";
  void loadStats(generation);
  loadSavedPosition(generation);
  void loadSubtitles(generation);
}

// The parent reuses this component when the user moves to another file.
watch(
  () => [props.hash, props.fileId] as const,
  () => {
    resetFileState();
  },
);

// Keeps Tab focus inside the dialog while it is open.
function trapFocus(e: KeyboardEvent) {
  const dialog = dialogEl.value;
  if (e.key !== "Tab" || !dialog) return;
  const items = Array.from(
    dialog.querySelectorAll<HTMLElement>("button, video[controls], input, select, a[href], [tabindex]:not([tabindex='-1'])"),
  ).filter((el) => !el.hasAttribute("disabled"));
  if (!items.length) return;
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement as HTMLElement | null;
  const inside = !!active && dialog.contains(active);
  if (e.shiftKey && (!inside || active === first)) {
    e.preventDefault();
    last.focus();
  } else if (!e.shiftKey && (!inside || active === last)) {
    e.preventDefault();
    first.focus();
  }
}

function onReady() {
  ready.value = true;
  failed.value = false;
  failure.value = "";
  slow.value = false;
  clearSlowTimer();
  applyPlaybackRate();
  loadVolume();
}

function loadPlaybackRate() {
  try {
    const parsed = Number(localStorage.getItem(PLAYBACK_RATE_KEY));
    if (Number.isFinite(parsed) && parsed >= 0.5 && parsed <= 2) playbackRate.value = parsed;
  } catch {
    // Preferences are best effort.
  }
}

function applyPlaybackRate() {
  const v = videoEl.value;
  if (v) v.playbackRate = playbackRate.value;
  try {
    localStorage.setItem(PLAYBACK_RATE_KEY, String(playbackRate.value));
  } catch {
    // Preferences are best effort.
  }
}

function loadVolume() {
  const v = videoEl.value;
  if (!v) return;
  try {
    const parsed = Number(localStorage.getItem(VOLUME_KEY));
    if (Number.isFinite(parsed)) v.volume = Math.min(1, Math.max(0, parsed));
    v.muted = localStorage.getItem(MUTED_KEY) === "true";
  } catch {
    // Preferences are best effort.
  }
}

function saveVolume() {
  const v = videoEl.value;
  if (!v) return;
  try {
    localStorage.setItem(VOLUME_KEY, String(v.volume));
    localStorage.setItem(MUTED_KEY, String(v.muted));
  } catch {
    // Preferences are best effort.
  }
}

async function togglePip() {
  const v = videoEl.value;
  if (!v) return;
  try {
    if (document.pictureInPictureElement) await document.exitPictureInPicture();
    else await v.requestPictureInPicture();
  } catch {
    // The browser may reject PiP without a direct user gesture.
  }
}

async function toggleFullscreen() {
  const v = videoEl.value;
  if (!v) return;
  try {
    if (document.fullscreenElement) await document.exitFullscreen();
    else await v.requestFullscreen();
  } catch {
    // Fullscreen may be unavailable or blocked.
  }
}

function onError() {
  const code = videoEl.value?.error?.code;
  failed.value = true;
  if (code === 4) failure.value = "Your browser can't play this format. Copy the link and open it in VLC or another player.";
  else if (code === 2) failure.value = "The stream failed to load. Check that ferocast is reachable and try again.";
  else if (code === 3) failure.value = "Playback failed while decoding this file.";
  else failure.value = "Playback failed. Copy the link and try another player.";
}

// External players can't send the session cookie, so the link carries a
// short-lived token that only grants this file.
async function copyLink() {
  const generation = fileGeneration;
  linkError.value = "";
  let url: string;
  let expiresInSecs: number;
  try {
    const res = await api<{ url: string; expires_in_secs: number }>("/api/v1/stream-tokens", {
      method: "POST",
      body: JSON.stringify({ hash: props.hash, file_id: props.fileId }),
    });
    if (generation !== fileGeneration) return;
    url = `${window.location.origin}${res.url}`;
    expiresInSecs = res.expires_in_secs;
  } catch (e: any) {
    if (generation === fileGeneration) linkError.value = e.message || "Couldn't create a link";
    return;
  }
  linkHours.value = Math.round(expiresInSecs / 3600);
  try {
    await navigator.clipboard.writeText(url);
    if (generation !== fileGeneration) return;
    copied.value = true;
    if (copiedTimer) clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => (copied.value = false), 2000);
  } catch {
    if (generation === fileGeneration) window.prompt("Copy this link", url);
  }
}

async function loadStats(generation = fileGeneration) {
  try {
    const next = await api<TorrentStats>(`/api/v1/torrents/${props.hash}/stats`);
    if (generation !== fileGeneration) return;
    stats.value = next;
    statsFailed.value = false;
  } catch {
    if (generation === fileGeneration) statsFailed.value = true;
  }
}

// `keepalive` lets the request finish while the page is closing; a normal
// request would be cancelled on unload.
function postProgress(timeCode: number, keepalive = false, watched = false) {
  const v = videoEl.value;
  const duration = v && Number.isFinite(v.duration) ? v.duration : 0;
  fetch(`${API_BASE}/viewed`, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      hash: props.hash,
      file_index: props.fileId,
      time_code: timeCode,
      duration,
      watched,
    }),
    keepalive,
  }).catch(() => {
    // progress is best-effort; the next save will retry
  });
}

// Records how far the viewer got, so Continue Watching can offer the file again.
function saveProgress(keepalive = false) {
  const v = videoEl.value;
  if (!positionLoaded || !v || v.ended || !v.currentTime) return;
  postProgress(v.currentTime, keepalive);
}

function onPageHide() {
  saveProgress(true);
}

function onVisibilityChange() {
  if (document.visibilityState === "hidden") saveProgress(true);
}

function isTypingTarget(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable ||
      ["INPUT", "TEXTAREA", "SELECT", "BUTTON"].includes(target.tagName))
  );
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") {
    close();
    return;
  }
  trapFocus(e);
  const v = videoEl.value;
  if (!v || isTypingTarget(e.target)) return;
  switch (e.key) {
    case " ":
    case "k":
      e.preventDefault();
      if (v.paused) void v.play();
      else v.pause();
      break;
    case "ArrowLeft":
      e.preventDefault();
      v.currentTime = Math.max(0, v.currentTime - 5);
      break;
    case "ArrowRight":
      e.preventDefault();
      v.currentTime = Math.min(v.duration || Infinity, v.currentTime + 5);
      break;
    case "f":
      e.preventDefault();
      void toggleFullscreen();
      break;
    case "m":
      v.muted = !v.muted;
      break;
    case "p":
      if (pipSupported.value) void togglePip();
      break;
  }
}

onMounted(() => {
  previousFocus = document.activeElement as HTMLElement | null;
  closeBtn.value?.focus();
  window.addEventListener("keydown", onKey);
  loadPlaybackRate();
  loadVolume();
  resetFileState();
  statsTimer = setInterval(() => {
    if (document.visibilityState === "visible") loadStats();
  }, 2000);
  progressTimer = setInterval(() => saveProgress(), 15000);
  window.addEventListener("pagehide", onPageHide);
  document.addEventListener("visibilitychange", onVisibilityChange);
});

onBeforeUnmount(() => {
  clearUpNext();
  window.removeEventListener("keydown", onKey);
  if (previousFocus?.isConnected) previousFocus.focus();
  clearSlowTimer();
  if (copiedTimer) clearTimeout(copiedTimer);
  if (statsTimer) clearInterval(statsTimer);
  if (progressTimer) clearInterval(progressTimer);
  window.removeEventListener("pagehide", onPageHide);
  document.removeEventListener("visibilitychange", onVisibilityChange);
  saveProgress();
  // Stop the request so the server can stop downloading this file.
  const v = videoEl.value;
  if (v) {
    v.pause();
    v.removeAttribute("src");
    v.load();
  }
});
</script>
