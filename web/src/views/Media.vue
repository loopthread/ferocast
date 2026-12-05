<template>
  <div>
    <div class="flex items-center justify-between mb-6">
      <h1 class="page-title !mb-0">Media Library</h1>
    </div>
    <div class="card mb-6 flex gap-2">
      <input v-model="q" aria-label="Search TMDB" placeholder="search TMDB" class="flex-1 input" @keyup.enter="search" />
      <select v-model="type" aria-label="Media type" class="input select">
        <option value="movie">Movie</option>
        <option value="tv">TV</option>
      </select>
      <button @click="search" :disabled="searching" class="btn btn-primary">Search</button>
    </div>
    <p v-if="searchError" class="notice-error mb-4">{{ searchError }}</p>

    <div v-if="searching" class="help text-sm mb-4">Searching…</div>
    <div class="grid grid-cols-2 md:grid-cols-4 gap-4 mb-8">
      <RouterLink v-for="r in results" :key="r.id" :to="`/media/tmdb/${r.media_type}/${r.id}`" class="glass rounded-2xl overflow-hidden hover:scale-[1.02] transition">
        <img v-if="r.poster" :src="r.poster" :alt="r.title" loading="lazy" class="w-full aspect-[2/3] object-cover" />
        <div class="p-3">
          <div class="font-medium text-sm">{{ r.title }}</div>
          <div class="help">{{ r.year }} · {{ r.rating }}★</div>
          <div v-if="ownedKeys.has(`${r.media_type}:${r.id}`)" class="text-xs text-emerald-300 mt-1">In library</div>
        </div>
      </RouterLink>
    </div>
    <div v-if="searched && !searching && !results.length && !searchError" class="help text-sm mb-8">No results.</div>

    <div class="flex gap-2 mb-4">
      <input v-model="libQuery" aria-label="Filter library" placeholder="filter library" class="input" @input="debouncedLoad" />
      <select v-model="libTag" aria-label="Filter by tag" class="input select" @change="loadLibrary">
        <option value="">All tags</option>
        <option v-for="t in allTags" :key="t" :value="t">{{ t }}</option>
      </select>
      <select v-model="libSort" aria-label="Sort library" class="input select" @change="loadLibrary">
        <option value="">Date added</option>
        <option value="title">Title</option>
        <option value="rating">Rating</option>
      </select>
    </div>
    <p v-if="libError" class="notice-error mb-4">{{ libError }}</p>

    <h2 class="section-title">My Library</h2>
    <div class="grid grid-cols-2 md:grid-cols-4 gap-4">
      <div v-for="m in library" :key="m.id" class="relative group">
        <RouterLink :to="`/media/${m.id}`" class="glass rounded-2xl overflow-hidden hover:scale-[1.02] transition block">
          <img v-if="m.poster" :src="m.poster" :alt="m.title" loading="lazy" class="w-full aspect-[2/3] object-cover" />
          <div class="p-3">
            <div class="font-medium text-sm">{{ m.title }}</div>
            <div class="help">{{ m.year }}<span v-if="m.rating"> · {{ m.rating }}★</span></div>
            <div v-if="tagList(m).length" class="flex flex-wrap gap-1 mt-2">
              <span v-for="t in tagList(m)" :key="t" class="chip text-[10px]">{{ t }}</span>
            </div>
          </div>
        </RouterLink>
        <button
          type="button"
          class="btn btn-danger btn-sm absolute top-2 right-2 opacity-100 md:opacity-0 md:group-hover:opacity-100 focus:opacity-100"
          :aria-label="`Remove ${m.title} from library`"
          :disabled="removingId === m.id"
          @click="removeFromLibrary(m)"
        >
          {{ removingId === m.id ? "Removing…" : "Remove" }}
        </button>
      </div>
    </div>
    <div v-if="libLoading" class="help text-sm mt-2">Loading…</div>
    <div v-else-if="!library.length && (libQuery || libTag)" class="help text-sm mt-2">No items match these filters.</div>
    <div v-else-if="!library.length" class="help text-sm mt-2">No items in library.</div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import { api } from "@/api";

const q = ref("");
const type = ref("movie");
const results = ref<any[]>([]);
const library = ref<any[]>([]);
const searchError = ref("");
const searching = ref(false);
const libQuery = ref("");
const libTag = ref("");
const libSort = ref("");
const allTags = ref<string[]>([]);
const libError = ref("");
const libLoading = ref(false);
const removingId = ref("");
const searched = ref(false);
// "media_type:tmdb_id" for every library item, from the last unfiltered load.
const ownedKeys = ref<Set<string>>(new Set());

let debounceTimer: ReturnType<typeof setTimeout> | null = null;
function debouncedLoad() {
  if (debounceTimer) clearTimeout(debounceTimer);
  debounceTimer = setTimeout(loadLibrary, 300);
}

async function loadLibrary() {
  libError.value = "";
  libLoading.value = true;
  try {
    const params = new URLSearchParams();
    if (libQuery.value) params.set("search", libQuery.value);
    if (libTag.value) params.set("tag", libTag.value);
    if (libSort.value) params.set("sort", libSort.value);
    library.value = await api(`/api/v1/media?${params.toString()}`);
    // Build the tag list and library keys only from unfiltered results, so filtering doesn't hide the others.
    if (!libQuery.value && !libTag.value) {
      const tags = new Set<string>();
      library.value.forEach((m: any) => tagList(m).forEach((t) => tags.add(t)));
      allTags.value = [...tags];
      ownedKeys.value = new Set(library.value.map((m: any) => `${m.media_type}:${m.tmdb_id}`));
    }
  } catch (e: any) {
    libError.value = e.message || "Failed to load library";
  } finally {
    libLoading.value = false;
  }
}
onMounted(loadLibrary);

async function removeFromLibrary(m: any) {
  if (removingId.value) return;
  const ok = confirm(
    `Remove "${m.title}" from your library? Linked torrents that you own and that only this item uses will be deleted with their cached data.`,
  );
  if (!ok) return;
  removingId.value = m.id;
  libError.value = "";
  try {
    await api(`/api/v1/media/${m.id}`, { method: "DELETE" });
    ownedKeys.value.delete(`${m.media_type}:${m.tmdb_id}`);
    await loadLibrary();
  } catch (e: any) {
    libError.value = e.message || "Failed to remove from library";
  } finally {
    removingId.value = "";
  }
}

function tagList(m: any): string[] {
  return (m.tags || "").split(",").map((t: string) => t.trim()).filter(Boolean);
}

async function search() {
  searchError.value = "";
  searched.value = true;
  searching.value = true;
  try {
    results.value = await api(`/api/v1/tmdb/search?query=${encodeURIComponent(q.value)}&media_type=${type.value}`);
  } catch (e: any) {
    searchError.value = e.message || "Search failed";
    results.value = [];
  } finally {
    searching.value = false;
  }
}
</script>
