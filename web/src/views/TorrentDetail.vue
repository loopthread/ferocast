<template>
  <div v-if="error" class="card notice-error">
    {{ error }}
    <button @click="load" class="btn btn-secondary btn-sm ml-3">Retry</button>
  </div>
  <div v-else-if="t">
    <div class="flex items-center justify-between mb-6 gap-4">
      <h1 class="text-2xl font-bold truncate">{{ t.title }}</h1>
      <RouterLink to="/torrents" class="link-accent text-sm shrink-0">← Torrents</RouterLink>
    </div>

    <div class="card mb-6">
      <div class="grid grid-cols-2 md:grid-cols-4 gap-4 text-sm">
        <div><div class="help">Hash</div><div class="font-mono text-xs mt-1 break-all">{{ t.hash }}</div></div>
        <div><div class="help">Size</div><div class="mt-1">{{ formatBytes(t.size) }}</div></div>
        <div><div class="help">Cached</div><div class="mt-1">{{ formatBytes(t.downloaded) }} ({{ percent(t.downloaded, t.size) }}%)</div></div>
        <div><div class="help">Category</div><div class="mt-1">{{ t.category || '—' }}</div></div>
      </div>
    </div>

    <div class="glass rounded-2xl overflow-hidden">
      <table class="w-full text-sm">
        <thead>
          <tr>
            <th class="th">Video file</th>
            <th class="th">Size</th>
            <th class="th">Cached</th>
            <th class="th"></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="f in videos" :key="f.id" class="border-t border-white/5">
            <td class="td break-all">{{ fileName(f.path) }}</td>
            <td class="td text-slate-400 whitespace-nowrap">{{ formatBytes(f.length) }}</td>
            <td class="td">
              <div class="flex items-center gap-2">
                <div class="h-1.5 w-24 rounded bg-white/10 overflow-hidden">
                  <div class="h-full bg-brand-500" :style="{ width: percent(f.downloaded, f.length) + '%' }" />
                </div>
                <span class="text-xs text-slate-400">{{ percent(f.downloaded, f.length) }}%</span>
              </div>
            </td>
            <td class="td text-right">
              <div class="flex gap-2 justify-end">
                <button @click="preload(f)" :disabled="preloading === f.id" class="btn btn-secondary btn-sm">
                  {{ preloading === f.id ? "Preloading." : "Preload" }}
                </button>
                <button @click="toggleWatched(f)" class="btn btn-secondary btn-sm">
                  {{ isWatched(f.id) ? "Mark unwatched" : "Mark watched" }}
                </button>
                <button @click="play(f)" class="btn btn-accent btn-sm">Play</button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="!videos.length" class="p-6 text-slate-400 text-sm">No video files in this torrent.</div>
      <div v-if="hiddenCount" class="px-4 py-3 help border-t border-white/5">
        {{ hiddenCount }} non-video {{ hiddenCount === 1 ? "file is" : "files are" }} hidden.
      </div>
      <p v-if="watchError" class="notice-error px-4 pb-3">{{ watchError }}</p>
    </div>

    <PlayerModal
      v-if="playing"
      :hash="t.hash"
      :file-id="playing.id"
      :path="playing.path"
      :playlist="videos"
      @play-next="play"
      @close="closePlayer"
    />
  </div>
  <div v-else class="text-slate-400">Loading…</div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useRoute } from "vue-router";
import { api, type Torrent } from "@/api";
import PlayerModal from "@/components/PlayerModal.vue";
import { fileName, formatBytes, isVideo, percent, streamPath } from "@/lib/media";

const route = useRoute();
const t = ref<Torrent | null>(null);
const playing = ref<{ id: number; path: string } | null>(null);
const preloading = ref<number | null>(null);
const watchedFiles = ref<Set<number>>(new Set());
const watchError = ref("");
const error = ref("");
const POLL_MS = 5000;
let pollTimer: ReturnType<typeof setInterval> | null = null;

const videos = computed(() => (t.value?.files || []).filter((f) => isVideo(f.path)));
const hiddenCount = computed(() => (t.value?.files.length || 0) - videos.value.length);

// Refreshes in place; the last loaded data stays on screen until the next response.
async function load() {
  error.value = "";
  try {
    t.value = await api<Torrent>(`/api/v1/torrents/${route.params.hash}`);
  } catch (e: any) {
    error.value = e.message || "Failed to load";
  }
}

function play(f: { id: number; path: string }) {
  playing.value = { id: f.id, path: f.path };
}

function closePlayer() {
  playing.value = null;
  void loadProgress();
}

async function loadProgress() {
  if (!t.value) return;
  try {
    const entries = await api<{ file_index: number; watched?: boolean }[]>(
      `/viewed/${t.value.hash}`,
    );
    watchedFiles.value = new Set(
      entries.filter((e) => e.watched).map((e) => e.file_index),
    );
  } catch {
    watchedFiles.value = new Set();
  }
}

function isWatched(fileId: number): boolean {
  return watchedFiles.value.has(fileId);
}

async function toggleWatched(f: { id: number }) {
  if (!t.value) return;
  watchError.value = "";
  try {
    if (isWatched(f.id)) {
      await api(`/viewed/${t.value.hash}/${f.id}`, { method: "DELETE" });
    } else {
      await api("/viewed", {
        method: "POST",
        body: JSON.stringify({
          hash: t.value.hash,
          file_index: f.id,
          time_code: 0,
          duration: 0,
          watched: true,
        }),
      });
    }
    await loadProgress();
  } catch (e: any) {
    watchError.value = e.message || "Failed to update watched state";
  }
}

async function preload(f: { id: number; path: string }) {
  if (!t.value || preloading.value !== null) return;
  preloading.value = f.id;
  const controller = new AbortController();
  try {
    // The server warms the cache before responding; we can drop the body.
    const res = await fetch(`${streamPath(t.value.hash, f.id)}?preload=1`, {
      credentials: "same-origin",
      signal: controller.signal,
    });
    if (!res.ok) throw new Error(`Preload failed (${res.status})`);
  } catch (e: any) {
    if (e?.name !== "AbortError") {
      // Best-effort: surface nothing fatal; the cache may still have warmed.
    }
  } finally {
    controller.abort();
    preloading.value = null;
  }
}

onMounted(async () => {
  await load();
  await loadProgress();
  pollTimer = setInterval(() => {
    if (document.visibilityState === "visible") load();
  }, POLL_MS);
});

onBeforeUnmount(() => {
  if (pollTimer) clearInterval(pollTimer);
});
</script>
