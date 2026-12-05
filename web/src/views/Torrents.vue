<template>
  <div>
    <div class="flex items-center justify-between mb-6">
      <h1 class="page-title !mb-0">Torrents</h1>
      <button @click="showAdd = true" class="btn btn-primary">
        + Add torrent
      </button>
    </div>

    <div class="card mb-6 flex gap-2">
      <input v-model="query" aria-label="Search indexers" placeholder="search indexers" class="flex-1 input" @keyup.enter="runSearch" />
      <button class="btn btn-primary" :disabled="searching" @click="runSearch">
        {{ searching ? "Searching…" : "Search" }}
      </button>
    </div>
    <p v-if="searchError" class="notice-error mb-4">{{ searchError }}</p>

    <div v-if="searching" class="help text-sm mb-4">Searching…</div>
    <ul v-else-if="results.length" class="card divide-y divide-white/5 mb-6">
      <li v-for="(r, i) in results" :key="`${r.link}-${i}`" class="py-3 flex items-center justify-between gap-3">
        <div class="min-w-0">
          <div class="text-sm font-medium truncate">{{ r.title }}</div>
          <div class="help">
            {{ r.indexer }} · {{ r.size ? formatBytes(r.size) : "size unknown" }}
            <template v-if="r.seeders !== null"> · {{ r.seeders }} seeds</template>
          </div>
        </div>
        <button class="btn btn-primary btn-sm shrink-0" @click="chooseResult(r)">Add to library</button>
      </li>
    </ul>
    <div v-else-if="searched && !searchError" class="card help mb-6">No results.</div>

    <p v-if="notice" class="notice-ok mb-4">{{ notice }}</p>

    <div v-if="showAdd" class="card mb-6">
      <input v-model="link" aria-label="Torrent link or URL" placeholder="magnet:, hash, or http(s) .torrent URL"
        class="w-full input mb-3" @keyup.enter="add" />
      <div class="flex gap-2">
        <button @click="add" :disabled="adding" class="btn btn-accent">Add</button>
        <button @click="showAdd = false" class="btn btn-secondary">Cancel</button>
      </div>
      <p v-if="err" class="notice-error mt-2">{{ err }}</p>
    </div>
    <p v-if="addMsg" class="notice-ok mb-4">{{ addMsg }}</p>

    <div class="glass rounded-2xl overflow-hidden">
      <table class="w-full text-sm">
        <thead class="text-slate-400 text-left">
          <tr>
            <th class="th">Title</th>
            <th class="th">Category</th>
            <th class="th">Size</th>
            <th class="th">Cached</th>
            <th class="th"></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="t in torrents" :key="t.hash" class="border-t border-white/5 hover:bg-white/5">
            <td class="td">
              <RouterLink :to="`/torrents/${t.hash}`" class="hover:text-brand-300">{{ t.title }}</RouterLink>
            </td>
            <td class="td text-slate-400">{{ t.category || '—' }}</td>
            <td class="td help text-sm whitespace-nowrap">{{ formatBytes(t.size) }}</td>
            <td class="td help text-sm whitespace-nowrap">{{ percent(t.downloaded, t.size) }}%</td>
            <td class="td text-right">
              <button v-if="canRemove(t)" @click="remove(t.hash)" class="btn btn-danger btn-sm">Remove</button>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="loading" class="p-6 help text-sm">Loading…</div>
      <div v-else-if="!torrents.length" class="p-6 help text-sm">No torrents.</div>
    </div>
    <p v-if="loadError" class="notice-error mt-2">{{ loadError }}</p>
    <p v-if="removeErr" class="notice-error mt-2">{{ removeErr }}</p>

    <div v-if="target" class="fixed inset-0 bg-black/80 flex items-center justify-center z-50 p-4" @click.self="close">
      <div role="dialog" aria-modal="true" aria-label="Add to library" class="w-full max-w-2xl card space-y-4 max-h-[85vh] overflow-y-auto">
        <div class="flex items-center justify-between gap-3">
          <div class="min-w-0">
            <div class="font-medium">Add to library</div>
            <div class="help truncate">{{ target.title }}</div>
          </div>
          <button class="btn btn-secondary btn-sm shrink-0" @click="close">Close</button>
        </div>

        <div class="flex gap-2">
          <button
            class="btn btn-sm"
            :class="mode === 'existing' ? 'btn-primary' : 'btn-secondary'"
            @click="mode = 'existing'"
          >
            Existing item
          </button>
          <button
            class="btn btn-sm"
            :class="mode === 'new' ? 'btn-primary' : 'btn-secondary'"
            @click="mode = 'new'"
          >
            New item
          </button>
        </div>

        <div v-if="mode === 'existing'">
          <input v-model="libraryFilter" placeholder="filter library" class="w-full input mb-2" />
          <p v-if="libraryError" class="notice-error">{{ libraryError }}</p>
          <ul v-if="filteredLibrary.length" class="divide-y divide-white/5">
            <li v-for="m in filteredLibrary" :key="m.id" class="py-2 flex items-center justify-between gap-3">
              <div class="min-w-0 truncate text-sm">
                {{ m.title }} <span v-if="m.year" class="help">{{ m.year }}</span>
              </div>
              <button class="btn btn-accent btn-sm shrink-0" :disabled="linking" @click="linkTo(m.id)">
                {{ linking ? "Linking…" : "Link here" }}
              </button>
            </li>
          </ul>
          <p v-else class="help">No library items match. Create a new one instead.</p>
        </div>

        <div v-else>
          <div class="flex gap-2">
            <input v-model="tmdbQuery" placeholder="search TMDB" class="flex-1 input" @keyup.enter="searchTmdb" />
            <select v-model="tmdbType" class="input select">
              <option value="movie">Movie</option>
              <option value="tv">TV</option>
            </select>
            <button class="btn btn-primary" :disabled="tmdbSearching" @click="searchTmdb">
              {{ tmdbSearching ? "Searching…" : "Search" }}
            </button>
          </div>
          <p v-if="tmdbError" class="notice-error mt-2">{{ tmdbError }}</p>
          <ul v-if="tmdbResults.length" class="divide-y divide-white/5 mt-3">
            <li v-for="r in tmdbResults" :key="`${r.media_type}-${r.id}`" class="py-2 flex items-center justify-between gap-3">
              <div class="min-w-0">
                <div class="text-sm truncate">{{ r.title }}</div>
                <div class="help">{{ r.year }} · {{ r.rating }}★</div>
              </div>
              <button class="btn btn-accent btn-sm shrink-0" :disabled="linking" @click="createAndLink(r)">
                {{ linking ? "Adding…" : "Use this" }}
              </button>
            </li>
          </ul>
          <p v-else-if="tmdbSearched && !tmdbError" class="help mt-2">No matches.</p>
        </div>

        <p v-if="actionError" class="notice-error">{{ actionError }}</p>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { api, type MediaSummary, type TmdbSearchItem, type Torrent, type TorznabResult } from "@/api";
import { formatBytes, percent } from "@/lib/media";
import { useAuth } from "@/auth";

const auth = useAuth();
// Linked users can watch a torrent but only its owner (or an admin) can remove it.
function canRemove(t: Torrent) {
  return auth.isAdmin.value || t.owner === auth.username.value;
}

const torrents = ref<Torrent[]>([]);
const showAdd = ref(false);
const link = ref("");
const err = ref("");
const removeErr = ref("");
const adding = ref(false);
const loading = ref(false);
const loadError = ref("");
const addMsg = ref("");
const POLL_MS = 5000;
let pollTimer: ReturnType<typeof setInterval> | null = null;

// Refreshes in the background so the cached percentages stay current.
async function load(showSpinner = true) {
  if (showSpinner) loading.value = true;
  loadError.value = "";
  try {
    torrents.value = await api<Torrent[]>("/api/v1/torrents");
  } catch (e: any) {
    loadError.value = e.message || "Failed to load";
  } finally {
    loading.value = false;
  }
}

onMounted(() => {
  load();
  pollTimer = setInterval(() => {
    if (document.visibilityState === "visible") load(false);
  }, POLL_MS);
  void loadLibrary();
});

onBeforeUnmount(() => {
  if (pollTimer) clearInterval(pollTimer);
});

async function add() {
  err.value = "";
  if (!link.value.trim()) return;
  adding.value = true;
  try {
    await api("/api/v1/torrents", { method: "POST", body: JSON.stringify({ link: link.value }) });
    link.value = "";
    showAdd.value = false;
    addMsg.value = "Torrent added. Data downloads when a file is played.";
    setTimeout(() => (addMsg.value = ""), 4000);
    await load();
  } catch (e: any) {
    err.value = e.message;
  } finally {
    adding.value = false;
  }
}

async function remove(hash: string) {
  if (!confirm("Remove this torrent?")) return;
  removeErr.value = "";
  try {
    await api(`/api/v1/torrents/${hash}`, { method: "DELETE" });
    await load();
  } catch (e: any) {
    removeErr.value = e.message || "Failed to remove";
  }
}

// Indexer search, displayed above the torrent list like TMDB search on the media page.
const query = ref("");
const results = ref<TorznabResult[]>([]);
const searching = ref(false);
const searched = ref(false);
const searchError = ref("");
const notice = ref("");

const library = ref<MediaSummary[]>([]);
const libraryError = ref("");
const libraryFilter = ref("");
const filteredLibrary = computed(() => {
  const f = libraryFilter.value.trim().toLowerCase();
  return f ? library.value.filter((m) => m.title.toLowerCase().includes(f)) : library.value;
});

const target = ref<TorznabResult | null>(null);
const mode = ref<"existing" | "new">("existing");
const linking = ref(false);
const actionError = ref("");

const tmdbQuery = ref("");
const tmdbType = ref<"movie" | "tv">("movie");
const tmdbResults = ref<TmdbSearchItem[]>([]);
const tmdbSearched = ref(false);
const tmdbSearching = ref(false);
const tmdbError = ref("");

// Indexer titles carry episode numbers, codecs and release tags that hurt TMDB search.
function cleanTitle(title: string): string {
  return title
    .replace(/^\[[^\]]+\]\s*/, "")
    .replace(/\bS\d{1,2}\s*E\d{1,3}\b.*$/i, "")
    .replace(/\b(?:19|20)\d{2}\b.*$/, "")
    .replace(/[\[(].*$/, "")
    .replace(/\./g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

async function loadLibrary() {
  try {
    library.value = await api<MediaSummary[]>("/api/v1/media");
    libraryError.value = "";
  } catch (e: any) {
    libraryError.value = e.message || "Could not load your library";
  }
}

async function runSearch() {
  const q = query.value.trim();
  if (!q || searching.value) return;
  searching.value = true;
  searched.value = true;
  searchError.value = "";
  notice.value = "";
  results.value = [];
  try {
    results.value = await api<TorznabResult[]>(
      `/api/v1/torznab/search?query=${encodeURIComponent(q)}`,
    );
  } catch (e: any) {
    searchError.value = e.message || "Search failed";
  } finally {
    searching.value = false;
  }
}

function chooseResult(r: TorznabResult) {
  target.value = r;
  mode.value = library.value.length ? "existing" : "new";
  actionError.value = "";
  libraryFilter.value = "";
  tmdbQuery.value = cleanTitle(r.title);
  tmdbType.value = "movie";
  tmdbResults.value = [];
  tmdbSearched.value = false;
  tmdbError.value = "";
}

function close() {
  target.value = null;
}

async function linkTo(id: string) {
  if (!target.value || linking.value) return;
  linking.value = true;
  actionError.value = "";
  try {
    // The link endpoint adds the torrent and links it in one step, so a search
    // result can never leave an unlinked torrent behind.
    await api(`/api/v1/media/${id}/torrents`, {
      method: "POST",
      body: JSON.stringify({ link: target.value.link, title: target.value.title }),
    });
    notice.value = `Linked to ${library.value.find((m) => m.id === id)?.title || "library item"}.`;
    target.value = null;
    await load(false);
  } catch (e: any) {
    actionError.value = e.message || "Failed to link torrent";
  } finally {
    linking.value = false;
  }
}

async function searchTmdb() {
  const q = tmdbQuery.value.trim();
  if (!q || tmdbSearching.value) return;
  tmdbSearching.value = true;
  tmdbSearched.value = true;
  tmdbError.value = "";
  try {
    tmdbResults.value = await api<TmdbSearchItem[]>(
      `/api/v1/tmdb/search?query=${encodeURIComponent(q)}&media_type=${tmdbType.value}`,
    );
  } catch (e: any) {
    tmdbError.value = e.message || "TMDB search failed";
  } finally {
    tmdbSearching.value = false;
  }
}

async function createAndLink(r: TmdbSearchItem) {
  if (!target.value || linking.value) return;
  linking.value = true;
  actionError.value = "";
  try {
    const media = await api<{ id: string }>("/api/v1/media", {
      method: "POST",
      body: JSON.stringify({
        tmdb_id: r.id,
        media_type: r.media_type || tmdbType.value,
        title: r.title,
        overview: r.overview || "",
        poster: r.poster || "",
        backdrop: r.backdrop || "",
        year: r.year || "",
        rating: r.rating || 0,
      }),
    });
    await api(`/api/v1/media/${media.id}/torrents`, {
      method: "POST",
      body: JSON.stringify({ link: target.value.link, title: target.value.title }),
    });
    await loadLibrary();
    notice.value = `Added ${r.title} to your library and linked the torrent.`;
    target.value = null;
    await load(false);
  } catch (e: any) {
    actionError.value = e.message || "Failed to add to library";
  } finally {
    linking.value = false;
  }
}
</script>
