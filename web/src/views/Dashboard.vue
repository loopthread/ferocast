<template>
  <div>
    <div class="flex items-center justify-between gap-4 mb-6">
      <h1 class="page-title !mb-0">Dashboard</h1>
      <RouterLink to="/torrents" class="link-accent text-sm shrink-0">Find torrents →</RouterLink>
    </div>

    <div class="card mb-6">
      <div class="flex items-center justify-between mb-3">
        <h2 class="section-title !mb-0">Torrents</h2>
        <RouterLink v-if="torrents.length" to="/torrents" class="link-accent text-sm">View all</RouterLink>
      </div>
      <p v-if="torrentsError" class="notice-error mb-2">{{ torrentsError }}</p>
      <div v-else-if="!torrents.length" class="help text-sm">No torrents yet.</div>
      <ul class="divide-y divide-white/5">
        <li v-for="t in shownTorrents" :key="t.hash" class="py-3 flex justify-between gap-3">
          <RouterLink :to="`/torrents/${t.hash}`" class="min-w-0 truncate hover:text-brand-300">{{ t.title }}</RouterLink>
          <span class="help shrink-0">{{ formatBytes(t.size) }}</span>
        </li>
      </ul>
    </div>

    <section v-if="continueWatching.length" class="mb-8">
      <button @click="toggle('continue')" :aria-expanded="!collapsed.has('continue')" class="flex items-center gap-2 section-title w-full text-left">
        <span class="transition-transform" :class="collapsed.has('continue') ? '-rotate-90' : 'rotate-0'">▾</span>
        Continue Watching
      </button>
      <p v-if="continueError && !collapsed.has('continue')" class="notice-error mb-2">{{ continueError }}</p>
      <HorizontalRow v-show="!collapsed.has('continue')">
        <div v-for="m in continueWatching" :key="m.id"
          class="min-w-[150px] max-w-[150px] flex-shrink-0 relative group">
          <RouterLink :to="continueTarget(m)"
            class="block glass rounded-2xl overflow-hidden hover:scale-[1.02] transition">
            <img v-if="m.poster" :src="m.poster" :alt="m.title" loading="lazy" class="w-full aspect-[2/3] object-cover" />
            <div class="p-2">
              <div class="font-medium text-xs">{{ m.title }}</div>
            </div>
          </RouterLink>
          <button
            v-if="m.resume_hash && m.resume_file_id"
            type="button"
            class="btn btn-danger btn-sm absolute top-1 right-1 opacity-100 md:opacity-0 md:group-hover:opacity-100 focus:opacity-100"
            :aria-label="`Dismiss ${m.title} from Continue Watching`"
            @click="dismissContinue(m)"
          >
            Dismiss
          </button>
        </div>
      </HorizontalRow>
    </section>

    <template v-for="row in rows" :key="row.key">
      <section class="mb-8">
        <button @click="toggle(row.key)" :aria-expanded="!collapsed.has(row.key)" class="flex items-center gap-2 section-title w-full text-left">
          <span class="transition-transform" :class="collapsed.has(row.key) ? '-rotate-90' : 'rotate-0'">▾</span>
          {{ row.title }}
        </button>
        <p v-if="row.error && !collapsed.has(row.key)" class="notice-error mb-2">{{ row.error }}</p>
        <HorizontalRow v-show="!collapsed.has(row.key)">
          <RouterLink v-for="r in row.items" :key="r.id" :to="`/media/tmdb/${r.media_type}/${r.id}`"
            class="min-w-[150px] max-w-[150px] flex-shrink-0 glass rounded-2xl overflow-hidden hover:scale-[1.02] transition">
            <img v-if="r.poster" :src="r.poster" :alt="r.title" loading="lazy" class="w-full aspect-[2/3] object-cover" />
            <div class="p-2">
              <div class="font-medium text-xs">{{ r.title }}</div>
              <div class="text-[10px] text-slate-400">{{ r.year }} · {{ r.rating }}★</div>
            </div>
          </RouterLink>
        </HorizontalRow>
      </section>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import HorizontalRow from "@/components/HorizontalRow.vue";
import { api, type Torrent } from "@/api";
import { formatBytes } from "@/lib/media";

const torrents = ref<Torrent[]>([]);
const torrentsError = ref("");
// Newest first; fall back to title for legacy rows without a saved_at value.
const shownTorrents = computed(() =>
  [...torrents.value]
    .sort((a, b) => (b.saved_at ?? 0) - (a.saved_at ?? 0) || a.title.localeCompare(b.title))
    .slice(0, 8),
);
const continueWatching = ref<any[]>([]);
const continueError = ref("");

interface Row { key: string; title: string; items: any[]; error: string; }
const rows = ref<Row[]>([
  { key: "trending", title: "Trending", items: [], error: "" },
  { key: "popular", title: "Popular", items: [], error: "" },
  { key: "top_rated", title: "Top Rated", items: [], error: "" },
  { key: "now_playing", title: "Now Playing", items: [], error: "" },
  { key: "upcoming", title: "Upcoming", items: [], error: "" },
  { key: "airing", title: "Airing Today", items: [], error: "" },
]);

function loadCollapsed(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem("ferocast_collapsed") || "[]"));
  } catch {
    return new Set();
  }
}
const collapsed = ref<Set<string>>(loadCollapsed());

// Continue Watching opens the exact file so the player can resume immediately.
function continueTarget(m: any): string {
  if (!m.resume_hash || !m.resume_file_id) return `/media/${m.id}`;
  return `/media/${m.id}?play=${encodeURIComponent(m.resume_hash)}/${m.resume_file_id}`;
}

async function dismissContinue(m: any) {
  if (!m.resume_hash || !m.resume_file_id) return;
  continueError.value = "";
  try {
    await api(`/viewed/${m.resume_hash}/${m.resume_file_id}`, { method: "DELETE" });
    continueWatching.value = continueWatching.value.filter((item: any) => item.id !== m.id);
  } catch (e: any) {
    continueError.value = e.message || "Failed to dismiss";
  }
}

function toggle(key: string) {
  if (collapsed.value.has(key)) collapsed.value.delete(key);
  else collapsed.value.add(key);
  localStorage.setItem("ferocast_collapsed", JSON.stringify([...collapsed.value]));
}

const endpoints: Record<string, string> = {
  trending: "/api/v1/tmdb/trending?media_type=movie",
  popular: "/api/v1/tmdb/popular?media_type=movie",
  top_rated: "/api/v1/tmdb/top_rated?media_type=movie",
  now_playing: "/api/v1/tmdb/now_playing",
  upcoming: "/api/v1/tmdb/upcoming",
  airing: "/api/v1/tmdb/airing_today",
};

onMounted(async () => {
  try {
    torrents.value = await api<Torrent[]>("/api/v1/torrents");
  } catch (e: any) {
    torrentsError.value = e.message || "Failed to load torrents";
  }
  try {
    continueWatching.value = await api<any[]>("/api/v1/media/continue");
  } catch (e: any) {
    continueError.value = e.message || "Failed to load Continue Watching";
  }
  await Promise.allSettled(rows.value.map(async (row) => {
    try {
      row.items = await api<any[]>(endpoints[row.key]);
    } catch (e: any) {
      row.error = e.message || "Unavailable";
    }
  }));
});


</script>