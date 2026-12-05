<template>
  <div v-if="error" class="card notice-error">
    {{ error }}
    <button @click="load" class="ml-3 btn btn-secondary btn-sm">Retry</button>
  </div>
  <div v-else-if="d" class="space-y-6">
    <p v-if="detailsNotice" class="help text-sm">{{ detailsNotice }}</p>
    <div class="relative rounded-2xl overflow-hidden glass">
      <img v-if="d.backdrop" :src="d.backdrop" alt="" aria-hidden="true" class="w-full h-64 object-cover opacity-40" />
      <div class="absolute inset-0 bg-gradient-to-t from-[#171b20] to-transparent" />
      <div class="relative p-6 flex gap-6">
        <img v-if="d.poster" :src="d.poster" :alt="`${d.title} poster`" class="w-40 rounded-xl shadow-2xl" />
        <div class="flex-1">
          <h1 class="text-3xl font-bold mb-2">{{ d.title }}</h1>
          <div class="help text-sm mb-3">
            {{ d.year }} · {{ d.rating }}★
            <span v-if="runtimeText"> · {{ runtimeText }}</span>
          </div>
          <div class="flex gap-2 mb-3 flex-wrap">
            <span v-for="g in d.genres" :key="g" class="chip">{{ g }}</span>
          </div>
          <p class="text-sm text-slate-300 max-w-2xl mb-4">{{ d.overview }}</p>
          <div class="flex gap-3">
            <button v-if="!inLibrary" @click="addToLibrary" :disabled="adding" class="btn btn-primary">
              {{ adding ? "Adding…" : "Add to library" }}
            </button>
            <button
              v-else
              type="button"
              class="group px-4 py-2 rounded-lg bg-emerald-500/20 text-emerald-300 text-sm hover:bg-red-500/20 hover:text-red-300 transition disabled:opacity-50"
              :disabled="removing"
              aria-label="Remove from library"
              @click="removeFromLibrary"
            >
              <span class="group-hover:hidden">{{ removing ? "Removing…" : "In library" }}</span>
              <span class="hidden group-hover:inline">{{ removing ? "Removing…" : "Remove from library" }}</span>
            </button>
          </div>
          <p v-if="addError" class="notice-error mt-3">{{ addError }}</p>
          <p v-if="removeError" class="notice-error mt-3">{{ removeError }}</p>
        </div>
      </div>
    </div>

    <div v-if="inLibrary && m" class="card">
      <div class="flex items-center justify-between gap-3 mb-3">
        <h2 class="section-title !mb-0">Library details</h2>
        <button v-if="!editing" type="button" @click="startEditing" class="btn btn-secondary btn-sm">Edit</button>
      </div>
      <div v-if="editing" class="space-y-3">
        <div>
          <label class="field-label" for="edit-title">Title</label>
          <input id="edit-title" v-model="editTitle" class="w-full input mt-1" />
        </div>
        <div>
          <label class="field-label" for="edit-overview">Overview</label>
          <textarea id="edit-overview" v-model="editOverview" rows="4" class="w-full input mt-1"></textarea>
        </div>
        <div>
          <label class="field-label" for="edit-tags">Tags</label>
          <input id="edit-tags" v-model="editTags" placeholder="comma-separated" class="w-full input mt-1" />
        </div>
        <div class="flex gap-2">
          <button type="button" @click="saveDetails" :disabled="savingDetails" class="btn btn-primary">
            {{ savingDetails ? "Saving…" : "Save details" }}
          </button>
          <button type="button" @click="cancelEditing" class="btn btn-secondary">Cancel</button>
        </div>
        <p v-if="detailsError" class="notice-error">{{ detailsError }}</p>
      </div>
      <div v-else>
        <div v-if="tagList(m).length" class="flex flex-wrap gap-1">
          <span v-for="t in tagList(m)" :key="t" class="chip">{{ t }}</span>
        </div>
        <p v-else class="help">No tags yet.</p>
      </div>
      <p v-if="detailsMsg" class="notice-ok mt-2">{{ detailsMsg }}</p>
    </div>

    <div v-if="d.trailer_key" class="card">
      <button @click="trailerOpen = !trailerOpen" class="section-title flex items-center gap-2 w-full text-left" :aria-expanded="trailerOpen">
        <span class="transition-transform" :class="trailerOpen ? 'rotate-0' : '-rotate-90'">▾</span>
        Trailer
      </button>
      <transition name="fade">
        <div v-if="trailerOpen" class="aspect-video mt-3">
          <iframe :src="`https://www.youtube.com/embed/${d.trailer_key}`" class="w-full h-full rounded-xl" frameborder="0" allowfullscreen loading="lazy" />
        </div>
      </transition>
    </div>

    <div v-if="d.cast && d.cast.length" class="card">
      <h2 class="section-title">Cast</h2>
      <HorizontalRow>
        <div v-for="c in d.cast" :key="c.name + c.character" class="min-w-[90px] flex-shrink-0 text-center">
          <img v-if="c.profile" :src="c.profile" :alt="c.name" loading="lazy" class="w-20 h-20 rounded-full object-cover mx-auto mb-2 bg-white/10" />
          <div v-else class="w-20 h-20 rounded-full mx-auto mb-2 bg-white/10 flex items-center justify-center text-xs">{{ c.name?.[0] || "?" }}</div>
          <div class="text-xs font-medium">{{ c.name }}</div>
          <div class="text-[10px] text-slate-400">{{ c.character }}</div>
        </div>
      </HorizontalRow>
    </div>

    <div v-if="inLibrary && m" class="card">
      <h2 class="section-title">Linked torrents</h2>
      <div class="space-y-3">
        <div v-for="t in (m.linked_torrents || [])" :key="t.hash" class="bg-white/5 rounded-xl p-3">
          <button @click="toggleTorrent(t.hash)" class="flex items-center justify-between w-full text-left">
            <div class="min-w-0">
              <div class="text-sm font-medium truncate">{{ t.title }}</div>
              <div class="help">{{ formatBytes(t.downloaded) }} of {{ formatBytes(t.size) }} · {{ torrentStatus(t) }}</div>
            </div>
            <div class="flex items-center gap-2 shrink-0 ml-2">
              <span class="help">{{ percent(t.downloaded, t.size) }}%</span>
              <span class="transition-transform" :class="expanded.has(t.hash) ? 'rotate-0' : '-rotate-90'">▾</span>
            </div>
          </button>
          <div v-if="t.size" class="mt-2 h-1.5 rounded bg-white/10 overflow-hidden">
            <div class="h-full bg-brand-500 transition-all" :style="{ width: percent(t.downloaded, t.size) + '%' }" />
          </div>
          <div v-show="expanded.has(t.hash)" class="mt-3 space-y-2">
            <div v-for="f in videoFiles(t)" :key="f.id" class="flex items-center justify-between gap-3 text-xs py-1 border-t border-white/5">
              <div class="min-w-0">
                <div class="truncate">{{ fileName(f.path) }}</div>
                <div v-if="stoppedAt(t.hash, f.id)" class="help">Stopped at {{ stoppedAt(t.hash, f.id) }}</div>
              </div>
              <div class="flex items-center gap-3 shrink-0">
                <span class="text-slate-400">{{ percent(f.downloaded, f.length) }}% · {{ formatBytes(f.length) }}</span>
                <button @click="preloadFile(t.hash, f)" :disabled="preloading === `${t.hash}:${f.id}`" class="btn btn-secondary btn-sm">
                  {{ preloading === `${t.hash}:${f.id}` ? "Preloading." : "Preload" }}
                </button>
                <button @click="toggleWatched(t, f)" class="btn btn-secondary btn-sm">
                  {{ isWatched(t.hash, f.id) ? "Mark unwatched" : "Mark watched" }}
                </button>
                <button @click="playFile(t.hash, f)" class="btn btn-accent btn-sm">Play</button>
              </div>
            </div>
            <div v-if="!videoFiles(t).length" class="help">No video files in this torrent.</div>
            <div v-if="hiddenFiles(t)" class="help">{{ hiddenFiles(t) }} non-video {{ hiddenFiles(t) === 1 ? "file is" : "files are" }} hidden.</div>
            <p v-if="watchError" class="notice-error mt-2">{{ watchError }}</p>
            <div class="flex justify-end mt-2">
              <button @click="unlink(t.hash)" class="btn btn-danger btn-sm">Unlink</button>
            </div>
          </div>
        </div>
      </div>
      <div v-if="!(m.linked_torrents && m.linked_torrents.length)" class="help text-sm">No torrents linked.</div>
      <div class="mt-4">
        <input v-model="link" aria-label="Torrent link" placeholder="magnet:, hash, or URL" class="w-full input mb-3" />
        <button @click="linkTorrent" :disabled="linking" class="btn btn-primary">
          {{ linking ? "Linking…" : "Link torrent" }}
        </button>
        <p v-if="linking" class="help mt-2">Linking… A new magnet link can take up to a minute while ferocast waits for peers to send the torrent info.</p>
        <p v-if="linkMsg" class="notice-ok mt-2">{{ linkMsg }}</p>
        <p v-if="linkError" class="notice-error mt-2">{{ linkError }}</p>
      </div>
    </div>

    <div v-if="inLibrary && m" class="card">
      <h2 class="section-title">Search torrents</h2>
      <div class="flex gap-2 mb-3">
        <input v-model="searchQuery" class="flex-1 input" @keyup.enter="runSearch" />
        <button @click="runSearch" :disabled="searching" class="btn btn-primary">
          {{ searching ? "Searching…" : "Search" }}
        </button>
      </div>
      <p v-if="searchError" class="notice-error mb-2">{{ searchError }}</p>
      <p v-if="linkingResult" class="help mb-2">Linking… A new magnet link can take up to a minute while ferocast waits for peers to send the torrent info.</p>
      <p v-if="searchLinkMsg" class="notice-ok mb-2">{{ searchLinkMsg }}</p>
      <p v-if="searchLinkError" class="notice-error mb-2">{{ searchLinkError }}</p>
      <ul class="divide-y divide-white/5">
        <li v-for="r in searchResults" :key="r.link || r.title" class="py-3 flex justify-between items-center">
          <div class="min-w-0">
            <div class="text-sm truncate">{{ r.title }}</div>
            <div class="help">{{ r.indexer }} · {{ r.size ? (r.size/1024/1024).toFixed(1)+' MB' : '—' }}</div>
          </div>
          <button @click="linkResult(r.link)" :disabled="!!linkingResult" class="btn btn-primary btn-sm shrink-0 ml-3">
            {{ linkingResult === r.link ? "Linking…" : "Link" }}
          </button>
        </li>
      </ul>
      <div v-if="searched && !searchResults.length && !searchError" class="help text-sm">No results.</div>
    </div>
  </div>
  <div v-else class="text-slate-400">Loading…</div>
  <PlayerModal
    v-if="playing"
    :hash="playing.hash"
    :file-id="playing.id"
    :path="playing.path"
    :playlist="playlist"
    @play-next="onPlayNext"
    @close="playing = null"
  />
</template>

<script setup lang="ts">
import { computed, ref, watch, type Ref } from "vue";
import { useRoute, useRouter } from "vue-router";
import { api } from "@/api";
import HorizontalRow from "@/components/HorizontalRow.vue";
import PlayerModal from "@/components/PlayerModal.vue";
import { fileName, formatBytes, formatTimecode, isVideo, percent, streamPath, type PlaylistFile } from "@/lib/media";

const route = useRoute();
const router = useRouter();
const d = ref<any>(null);
const m = ref<any>(null);
const inLibrary = ref(false);
const link = ref("");
const linkMsg = ref("");
const linkError = ref("");
const linking = ref(false);
const linkingResult = ref("");
const editing = ref(false);
const editTitle = ref("");
const editOverview = ref("");
const editTags = ref("");
const savingDetails = ref(false);
const detailsMsg = ref("");
const detailsError = ref("");
const removing = ref(false);
const removeError = ref("");
const searchQuery = ref("");
const expanded = ref<Set<string>>(new Set());
const playing = ref<{ hash: string; id: number; path: string } | null>(null);
const preloading = ref<string>("");
const searchResults = ref<any[]>([]);
const searching = ref(false);
const searched = ref(false);
const searchError = ref("");
const searchLinkMsg = ref("");
const searchLinkError = ref("");
const trailerOpen = ref(false);
const error = ref("");
const detailsNotice = ref("");
const addError = ref("");
const adding = ref(false);
// Saved playback positions in seconds, keyed by torrent hash and file id.
const positions = ref<Record<string, Record<number, number>>>({});
// Files explicitly marked watched, keyed by torrent hash.
const watchedFiles = ref<Record<string, Set<number>>>({});
const watchError = ref("");

// Next-episode candidates come from the torrent that is currently playing.
const playlist = computed<PlaylistFile[]>(() => {
  if (!playing.value) return [];
  const torrent = (m.value?.linked_torrents || []).find(
    (t: any) => t.hash === playing.value!.hash,
  );
  return (torrent?.files || []).filter((f: any) => isVideo(f.path));
});

let autoplayedPath = "";
// Continue Watching links straight to a file; the player restores its position.
function maybeAutoplay() {
  const raw = route.query?.play;
  if (typeof raw !== "string" || route.fullPath === autoplayedPath) return;
  autoplayedPath = route.fullPath;
  const [hash, idText] = raw.split("/");
  const fileId = Number(idText);
  if (!hash || !Number.isInteger(fileId)) return;
  const torrent = (m.value?.linked_torrents || []).find((t: any) => t.hash === hash);
  const file = torrent?.files?.find((f: any) => f.id === fileId && isVideo(f.path));
  if (file) playing.value = { hash, id: file.id, path: file.path };
}

const runtimeText = computed(() => {
  const rt = d.value?.runtime || 0;
  if (!rt) return "";
  const h = Math.floor(rt / 60);
  const min = rt % 60;
  return h ? `${h}h ${min}m` : `${min}m`;
});

function flash(target: Ref<string>, text: string) {
  target.value = text;
  setTimeout(() => (target.value = ""), 2000);
}

async function load() {
  error.value = "";
  detailsNotice.value = "";
  d.value = null;
  // Clear per-item state so a reused component doesn't show the previous item.
  m.value = null;
  inLibrary.value = false;
  link.value = "";
  linkMsg.value = "";
  linkError.value = "";
  linking.value = false;
  linkingResult.value = "";
  editing.value = false;
  editTitle.value = "";
  editOverview.value = "";
  editTags.value = "";
  savingDetails.value = false;
  detailsMsg.value = "";
  detailsError.value = "";
  removing.value = false;
  removeError.value = "";
  addError.value = "";
  searchResults.value = [];
  searched.value = false;
  searchError.value = "";
  searchLinkMsg.value = "";
  searchLinkError.value = "";
  expanded.value = new Set();
  playing.value = null;
  positions.value = {};
  watchedFiles.value = {};
  watchError.value = "";
  try {
    let type = route.params.type as string | undefined;
    let id = route.params.id as string;
    if (!type) {
      const item = await api(`/api/v1/media/${id}`);
      type = item.media_type;
      id = String(item.tmdb_id);
      m.value = item;
      inLibrary.value = true;
    }
    try {
      d.value = await api(`/api/v1/tmdb/details?query=${id}&media_type=${type}`);
    } catch (e: any) {
      // A library item can still be shown from its saved details when TMDB is unavailable.
      if (!m.value) throw e;
      d.value = detailsFromLibrary(m.value);
      detailsNotice.value = `TMDB details are unavailable (${e.message}). Showing the details saved in your library.`;
    }
    searchQuery.value = d.value.title;
    if (!inLibrary.value) {
      const existing = await api(`/api/v1/media/by_tmdb?query=${id}&media_type=${type}`);
      if (existing) {
        inLibrary.value = true;
        m.value = existing;
      }
    }
    trailerOpen.value = !inLibrary.value;
    await loadPositions();
    maybeAutoplay();
  } catch (e: any) {
    error.value = e.message || "Failed to load";
  }
}

function detailsFromLibrary(item: any) {
  return {
    id: item.tmdb_id,
    media_type: item.media_type,
    title: item.title,
    overview: item.overview,
    poster: item.poster,
    backdrop: item.backdrop,
    year: item.year,
    rating: item.rating,
    runtime: 0,
    genres: [],
    cast: [],
    trailer_key: "",
  };
}

// Reload when the route changes while this component instance is reused.
watch(() => route.fullPath, load, { immediate: true });

async function refreshMedia() {
  if (!m.value) return;
  m.value = await api(`/api/v1/media/${m.value.id}`);
  await loadPositions();
}

async function loadPositions() {
  const next: Record<string, Record<number, number>> = {};
  const nextWatched: Record<string, Set<number>> = {};
  await Promise.all(
    (m.value?.linked_torrents || []).map(async (t: any) => {
      try {
        const entries = await api<
          { file_index: number; time_code: number; watched?: boolean }[]
        >(`/viewed/${t.hash}`);
        next[t.hash] = Object.fromEntries(
          entries.filter((e) => e.time_code >= 5).map((e) => [e.file_index, e.time_code]),
        );
        nextWatched[t.hash] = new Set(
          entries.filter((e) => e.watched).map((e) => e.file_index),
        );
      } catch {
        next[t.hash] = {};
        nextWatched[t.hash] = new Set();
      }
    }),
  );
  positions.value = next;
  watchedFiles.value = nextWatched;
}

function stoppedAt(hash: string, fileId: number): string | null {
  if (isWatched(hash, fileId)) return null;
  const secs = positions.value[hash]?.[fileId];
  return secs ? formatTimecode(secs) : null;
}

function isWatched(hash: string, fileId: number): boolean {
  return watchedFiles.value[hash]?.has(fileId) ?? false;
}

async function toggleWatched(t: any, f: { id: number }) {
  watchError.value = "";
  try {
    if (isWatched(t.hash, f.id)) {
      await api(`/viewed/${t.hash}/${f.id}`, { method: "DELETE" });
    } else {
      await api("/viewed", {
        method: "POST",
        body: JSON.stringify({
          hash: t.hash,
          file_index: f.id,
          time_code: 0,
          duration: 0,
          watched: true,
        }),
      });
    }
    await loadPositions();
  } catch (e: any) {
    watchError.value = e.message || "Failed to update watched state";
  }
}

async function addToLibrary() {
  if (adding.value) return;
  adding.value = true;
  addError.value = "";
  try {
    const res = await api("/api/v1/media", {
      method: "POST",
      body: JSON.stringify({
        tmdb_id: d.value.id,
        media_type: d.value.media_type,
        title: d.value.title,
        overview: d.value.overview,
        poster: d.value.poster,
        backdrop: d.value.backdrop,
        year: d.value.year,
        rating: d.value.rating,
      }),
    });
    inLibrary.value = true;
    m.value = res;
  } catch (e: any) {
    addError.value = e.message || "Failed to add to library";
  } finally {
    adding.value = false;
  }
}

async function runSearch() {
  searching.value = true;
  searchError.value = "";
  searched.value = true;
  try {
    searchResults.value = await api(`/api/v1/torznab/search?query=${encodeURIComponent(searchQuery.value)}`);
  } catch (e: any) {
    searchError.value = e.message || "Search failed";
    searchResults.value = [];
  } finally {
    searching.value = false;
  }
}

async function linkResult(resultLink: string) {
  if (linkingResult.value) return;
  searchLinkError.value = "";
  linkingResult.value = resultLink;
  try {
    if (!inLibrary.value) {
      await addToLibrary();
      if (!m.value) return;
    }
    await api(`/api/v1/media/${m.value.id}/torrents`, {
      method: "POST",
      body: JSON.stringify({ link: resultLink }),
    });
    flash(searchLinkMsg, "Linked");
    await refreshMedia();
  } catch (e: any) {
    searchLinkError.value = e.message || "Failed to link torrent";
  } finally {
    linkingResult.value = "";
  }
}

async function linkTorrent() {
  if (!m.value || linking.value) return;
  linkError.value = "";
  linking.value = true;
  try {
    await api(`/api/v1/media/${m.value.id}/torrents`, {
      method: "POST",
      body: JSON.stringify({ link: link.value }),
    });
    link.value = "";
    flash(linkMsg, "Linked");
    await refreshMedia();
  } catch (e: any) {
    linkError.value = e.message || "Failed to link torrent";
  } finally {
    linking.value = false;
  }
}

function toggleTorrent(hash: string) {
  if (expanded.value.has(hash)) expanded.value.delete(hash);
  else expanded.value.add(hash);
  expanded.value = new Set(expanded.value);
}

function videoFiles(t: any) {
  return (t.files || []).filter((f: any) => isVideo(f.path));
}

function hiddenFiles(t: any) {
  return (t.files || []).length - videoFiles(t).length;
}

function torrentStatus(t: any) {
  if (t.finished) return "complete";
  if (t.downloaded) return "partly cached";
  return "not downloaded";
}

function playFile(hash: string, f: { id: number; path: string }) {
  playing.value = { hash, id: f.id, path: f.path };
}

async function preloadFile(hash: string, f: { id: number; path: string }) {
  const key = `${hash}:${f.id}`;
  if (preloading.value) return;
  preloading.value = key;
  const controller = new AbortController();
  try {
    const res = await fetch(`${streamPath(hash, f.id)}?preload=1`, {
      credentials: "same-origin",
      signal: controller.signal,
    });
    if (!res.ok) throw new Error(`Preload failed (${res.status})`);
  } catch (e: any) {
    // Best-effort: the server may still have warmed the cache.
  } finally {
    controller.abort();
    preloading.value = "";
  }
}

function onPlayNext(f: { id: number; path: string }) {
  if (!playing.value) return;
  playing.value = { hash: playing.value.hash, id: f.id, path: f.path };
  void loadPositions();
}

async function unlink(hash: string) {
  if (!m.value) return;
  if (
    !confirm(
      "Unlink this torrent? If nothing else links it and you own it (or it has no owner), it is deleted along with its cached data.",
    )
  )
    return;
  linkError.value = "";
  try {
    await api(`/api/v1/media/${m.value.id}/torrents/${hash}`, { method: "DELETE" });
    await refreshMedia();
  } catch (e: any) {
    linkError.value = e.message || "Failed to unlink torrent";
  }
}

function tagList(item: any): string[] {
  return (item?.tags || "")
    .split(",")
    .map((t: string) => t.trim())
    .filter(Boolean);
}

function startEditing() {
  if (!m.value) return;
  editTitle.value = m.value.title || d.value?.title || "";
  editOverview.value = m.value.overview || d.value?.overview || "";
  editTags.value = m.value.tags || "";
  detailsError.value = "";
  detailsMsg.value = "";
  editing.value = true;
}

function cancelEditing() {
  editing.value = false;
  detailsError.value = "";
}

async function saveDetails() {
  if (!m.value || savingDetails.value) return;
  if (!editTitle.value.trim()) {
    detailsError.value = "Title is required.";
    return;
  }
  savingDetails.value = true;
  detailsError.value = "";
  try {
    const saved = await api(`/api/v1/media/${m.value.id}`, {
      method: "PUT",
      body: JSON.stringify({
        title: editTitle.value.trim(),
        overview: editOverview.value,
        tags: editTags.value,
      }),
    });
    m.value = saved;
    if (d.value) {
      d.value.title = saved.title;
      d.value.overview = saved.overview;
    }
    editing.value = false;
    flash(detailsMsg, "Saved");
  } catch (e: any) {
    detailsError.value = e.message || "Failed to save details";
  } finally {
    savingDetails.value = false;
  }
}

async function removeFromLibrary() {
  if (!m.value || removing.value) return;
  const title = m.value.title || d.value?.title || "this item";
  if (
    !confirm(
      `Remove "${title}" from your library? Linked torrents that you own and that only this item uses will be deleted with their cached data.`,
    )
  )
    return;
  removing.value = true;
  removeError.value = "";
  try {
    await api(`/api/v1/media/${m.value.id}`, { method: "DELETE" });
    m.value = null;
    inLibrary.value = false;
    editing.value = false;
    if (typeof route.params.type !== "string" && d.value) {
      await router.replace(`/media/tmdb/${d.value.media_type}/${d.value.id}`);
    }
  } catch (e: any) {
    removeError.value = e.message || "Failed to remove from library";
  } finally {
    removing.value = false;
  }
}
</script>

<style scoped>
.fade-enter-active, .fade-leave-active { transition: opacity 0.2s; }
.fade-enter-from, .fade-leave-to { opacity: 0; }
</style>
