<template>
  <div>
    <h1 class="page-title">Admin Console</h1>
    <p v-if="notices.load" class="notice-error mb-4">{{ notices.load.text }}</p>
    <div class="flex gap-2 mb-6 flex-wrap">
      <button v-for="t in tabs" :key="t" @click="tab = t"
        class="btn btn-sm"
        :aria-pressed="tab === t"
        :class="tab===t ? 'btn-primary' : 'btn-secondary'">{{ t }}</button>
    </div>

    <div v-if="tab==='Cache'" class="card max-w-2xl space-y-4">
      <div class="flex items-center gap-2">
        <input v-model="s.cache.use_disk" type="checkbox" id="disk" />
        <label for="disk" class="text-sm">Store torrent data on disk</label>
      </div>
      <p class="help">Files are kept in the cache folder under the data directory. When off, data is kept in memory and is lost on restart. Applies to torrents added from now on.</p>
      <div>
        <label class="field-label" for="cache-size">Cache limit (MB, 0 = no limit)</label>
        <input id="cache-size" v-model.number="s.cache.size_mb" type="number" min="0" step="1" class="w-full input mt-1" />
        <p class="help mt-1">When the limit is exceeded, the least recently used torrents are unloaded and their cached data is removed. They stay in your library and reload when opened; active streams are left loaded.</p>
      </div>
      <div>
        <label class="field-label" for="read-ahead">Read-ahead buffer (MB, 0 = disabled)</label>
        <input id="read-ahead" v-model.number="s.cache.read_ahead_mb" type="number" min="0" step="1" class="w-full input mt-1" />
        <p class="help mt-1">How much of a file is downloaded ahead of playback. Larger values smooth playback on slow peers but use more memory per active stream.</p>
      </div>
      <button @click="saveCache" :disabled="settingsSaving" class="btn btn-primary">Save</button>
      <p v-if="notices.cache" :class="notices.cache.ok ? 'notice-ok' : 'notice-error'">{{ notices.cache.text }}</p>
    </div>

    <div v-if="tab==='Users'" class="card max-w-2xl space-y-4">
      <div class="flex items-center gap-2">
        <input v-model="s.allow_signup" type="checkbox" id="signup" />
        <label for="signup" class="text-sm">Allow users to sign up</label>
      </div>
      <p class="help">When off, only admins can create accounts. Applies immediately.</p>
      <div class="flex items-center gap-3">
        <button @click="saveSignup" :disabled="settingsSaving" class="btn btn-primary">Save</button>
        <p v-if="notices.signup" :class="notices.signup.ok ? 'notice-ok' : 'notice-error'">{{ notices.signup.text }}</p>
      </div>

      <h2 class="section-title pt-2">Accounts</h2>
      <ul class="divide-y divide-white/5">
        <li v-for="u in users" :key="u.username" class="py-2 flex flex-wrap items-center justify-between gap-2">
          <div class="flex items-center gap-2 min-w-0">
            <span class="truncate">{{ u.username }}</span>
            <span class="chip text-[10px]" :class="u.role === 'admin' ? 'text-brand-200' : ''">
              {{ u.role === "admin" ? "admin" : "user" }}
            </span>
          </div>
          <div class="flex items-center gap-2">
            <select
              :value="u.role"
              :aria-label="`Role for ${u.username}`"
              class="input select !py-1 !text-xs"
              @change="onRoleChange(u, $event)"
            >
              <option value="user">user</option>
              <option value="admin">admin</option>
            </select>
            <button @click="resetPassword(u.username)" class="btn btn-secondary btn-sm">Reset password</button>
            <button @click="removeUser(u.username)" class="btn btn-danger btn-sm">Remove</button>
          </div>
        </li>
      </ul>
      <form class="flex flex-wrap gap-2" @submit.prevent="addUser">
        <input v-model="newUser.username" placeholder="username" autocomplete="off" autocapitalize="none" class="input" />
        <input v-model="newUser.password" placeholder="password" type="password" autocomplete="new-password" class="input" />
        <button type="submit" class="btn btn-accent">Add</button>
      </form>
      <p v-if="notices.users" :class="notices.users.ok ? 'notice-ok' : 'notice-error'">{{ notices.users.text }}</p>
    </div>

    <div v-if="tab==='Torznab'" class="card max-w-3xl space-y-4">
      <p class="help">Torznab search is enabled automatically when at least one indexer is configured. Changes take effect after Save.</p>
      <div v-for="(u,i) in tz.urls" :key="i" class="bg-white/5 rounded-lg p-3 text-sm space-y-2">
        <div class="flex justify-between items-center gap-3">
          <div class="min-w-0">
            <div class="font-medium truncate">{{ u.name || u.host }}</div>
            <div class="text-slate-400 text-xs truncate">{{ u.host }}</div>
          </div>
          <div class="flex gap-2 shrink-0">
            <button @click="testTz(i)" class="btn btn-secondary btn-sm">Test</button>
            <button @click="removeTz(i)" class="btn btn-danger btn-sm">Remove</button>
          </div>
        </div>
        <p v-if="tzResults[i]" :class="tzResults[i].ok ? 'notice-ok' : 'notice-error'">{{ tzResults[i].text }}</p>
      </div>
      <div class="grid grid-cols-1 md:grid-cols-3 gap-2">
        <input v-model="newTz.host" placeholder="Host URL" class="input" />
        <input v-model="newTz.key" placeholder="API Key" type="password" autocomplete="off" class="input" />
        <input v-model="newTz.name" placeholder="Name" class="input" />
      </div>
      <button @click="addTz" class="btn btn-accent">Add indexer</button>
      <div class="flex gap-2">
        <button @click="saveTz" :disabled="settingsSaving" class="btn btn-primary">Save</button>
      </div>
      <p v-if="notices.tz" :class="notices.tz.ok ? 'notice-ok' : 'notice-error'">{{ notices.tz.text }}</p>
    </div>

    <div v-if="tab==='TMDB'" class="card max-w-2xl space-y-4">
      <div>
        <label class="field-label" for="tmdb-key">API Key</label>
        <input id="tmdb-key" v-model="tmdb.api_key" type="password" autocomplete="off" placeholder="Enter TMDB API key (required for metadata)" class="w-full input mt-1" />
      </div>
      <div>
        <label class="field-label" for="tmdb-api">API URL</label>
        <input id="tmdb-api" v-model="tmdb.api_url" placeholder="https://api.themoviedb.org" class="w-full input mt-1" />
      </div>
      <div>
        <label class="field-label" for="tmdb-image">Image URL</label>
        <input id="tmdb-image" v-model="tmdb.image_url" placeholder="https://image.tmdb.org" class="w-full input mt-1" />
      </div>
      <div>
        <label class="field-label" for="tmdb-cache">Cache TMDB responses for (hours, 0 = off)</label>
        <input id="tmdb-cache" v-model.number="tmdb.cache_hours" type="number" min="0" max="8760" step="1" class="w-full input mt-1" />
        <p class="help mt-1">Titles, search results, and lists are kept in the database for this long, so repeat views don't call TMDB. Up to 8760 hours (one year).</p>
      </div>
      <div class="flex items-center gap-3">
        <button @click="saveTmdb" :disabled="settingsSaving" class="btn btn-primary">Save</button>
        <button @click="clearTmdbCache" class="btn btn-secondary">Clear cached TMDB data</button>
      </div>
      <p v-if="notices.tmdb" :class="notices.tmdb.ok ? 'notice-ok' : 'notice-error'">{{ notices.tmdb.text }}</p>
    </div>

    <div v-if="tab==='Network'" class="card max-w-2xl space-y-4">
      <p class="text-xs text-amber-300">Changes on this tab take effect after restarting ferocast.</p>

      <h2 class="section-title">Proxy</h2>
      <div>
        <label class="field-label" for="proxy-url">Proxy URL</label>
        <input id="proxy-url" v-model="s.proxy.url" placeholder="socks5://host:port" class="w-full input mt-1" />
      </div>
      <div>
        <label class="field-label" for="proxy-mode">Proxy mode</label>
        <select id="proxy-mode" v-model="s.proxy.mode" class="w-full input select mt-1">
          <option value="peers">Torrent peers only</option>
          <option value="all">All outbound traffic (torrents, TMDB, Torznab)</option>
        </select>
      </div>

      <h2 class="section-title pt-2">HTTPS</h2>
      <div class="flex items-center gap-2">
        <input v-model="s.https.enabled" type="checkbox" id="https" />
        <label for="https" class="text-sm">Enable HTTPS listener</label>
      </div>
      <div>
        <label class="field-label" for="https-port">HTTPS port</label>
        <input id="https-port" v-model.number="s.https.port" type="number" min="1" max="65535" step="1" class="w-full input mt-1" />
      </div>
      <div>
        <label class="field-label" for="cert-path">Certificate path</label>
        <input id="cert-path" v-model="s.https.cert_path" placeholder="Blank = generate a self-signed certificate" class="w-full input mt-1" />
      </div>
      <div>
        <label class="field-label" for="key-path">Private key path</label>
        <input id="key-path" v-model="s.https.key_path" class="w-full input mt-1" />
      </div>
      <div class="flex items-center gap-2">
        <input v-model="s.https.redirect_http" type="checkbox" id="redirect" />
        <label for="redirect" class="text-sm">Redirect HTTP to HTTPS</label>
      </div>
      <div v-if="s.https.redirect_http" class="flex items-center gap-2 pl-6">
        <input v-model="s.https.keep_media_http" type="checkbox" id="keepmedia" />
        <label for="keepmedia" class="text-sm">Keep streams and playlists on HTTP</label>
      </div>

      <button @click="saveNetwork" :disabled="settingsSaving" class="btn btn-primary">Save</button>
      <p v-if="notices.net" :class="notices.net.ok ? 'notice-ok' : 'notice-error'">{{ notices.net.text }}</p>
    </div>

    <div v-if="tab==='System'" class="card max-w-2xl space-y-4">
      <div class="text-sm">Version: {{ version }}</div>
      <div class="text-sm">Uptime: {{ formatUptime(uptime) }}</div>
      <div class="text-sm">Status: <span class="text-emerald-400">online</span></div>

      <div class="border-t border-white/5 pt-4 space-y-3">
        <h2 class="section-title !mb-1">Updates</h2>
        <p class="help">
          Checks the configured update URL for a newer release on this build's channel (stable or
          unstable). Applying one still requires stopping ferocast and running
          <code>ferocast --update</code>.
        </p>
        <div class="flex gap-2 flex-wrap">
          <button @click="checkForUpdates" :disabled="updateChecking" class="btn btn-primary">
            {{ updateChecking ? "Checking…" : "Check for updates" }}
          </button>
          <button @click="downloadBackup" class="btn btn-secondary">Download backup</button>
        </div>
        <div v-if="updateStatus" class="text-sm space-y-1">
          <div>
            Channel: {{ updateStatus.channel }} · Current: {{ updateStatus.current }} · Latest:
            {{ updateStatus.latest }}
          </div>
          <div v-if="updateStatus.available" class="notice-warn">
            Update available: {{ updateStatus.asset_name || updateStatus.latest }}. Stop ferocast and
            run <code>ferocast --update</code>.
          </div>
          <div v-else class="notice-ok">You're up to date.</div>
          <div class="help">Last checked {{ formatCheckedAt(updateStatus.checked_at) }}.</div>
        </div>
        <div class="border-t border-white/5 pt-3 space-y-2">
          <h2 class="section-title !mb-1">Restore</h2>
          <p class="help">
            Upload a backup downloaded from this page. It is validated and staged; restart ferocast
            to apply it. The current database is kept as a fallback.
          </p>
          <input type="file" accept=".db,.sqlite,.sqlite3" class="input w-full" @change="onRestoreFile" />
          <button @click="uploadRestore" :disabled="restoreUploading" class="btn btn-secondary">
            {{ restoreUploading ? "Uploading…" : "Stage restore" }}
          </button>
        </div>
        <p v-if="notices.update" :class="notices.update.ok ? 'notice-ok' : 'notice-error'">
          {{ notices.update.text }}
        </p>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import { api, type UpdateStatus } from "@/api";

const tabs = ["Cache", "Users", "Torznab", "TMDB", "Network", "System"];
const tab = ref("Cache");
const s = ref<any>({
  allow_signup: false,
  proxy: { url: "", mode: "peers" },
  https: { enabled: false, port: 8091, cert_path: "", key_path: "", redirect_http: false, keep_media_http: false },
  cache: { use_disk: true, size_mb: 0, read_ahead_mb: 32 },
});
const version = ref("unknown");
const uptime = ref(0);
const updateStatus = ref<UpdateStatus | null>(null);
const updateChecking = ref(false);
const restoreFile = ref<File | null>(null);
const restoreUploading = ref(false);

function formatCheckedAt(secs: number): string {
  return new Date(secs * 1000).toLocaleString();
}

const tz = ref<{ urls: any[] }>({ urls: [] });
const newTz = ref<any>({ host: "", key: "", name: "" });
const tzResults = ref<Record<number, { ok: boolean; text: string }>>({});

const tmdb = ref<any>({ api_key: "", api_url: "", image_url: "" });

const users = ref<any[]>([]);
const newUser = ref({ username: "", password: "" });

// One notice per area. Successes fade out; errors stay until the next action in that area.
type Notice = { text: string; ok: boolean };
const notices = ref<Record<string, Notice>>({});
const NOTICE_MS = 2500;

function notify(key: string, text: string, ok: boolean, ms = NOTICE_MS) {
  notices.value[key] = { text, ok };
  if (ok) {
    setTimeout(() => {
      if (notices.value[key]?.text === text) delete notices.value[key];
    }, ms);
  }
}

function clearNotice(key: string) {
  delete notices.value[key];
}

const settingsSaving = ref(false);
let pendingSettingsSaves = 0;
let settingsSaveQueue: Promise<void> = Promise.resolve();

function queueSettingsSave(
  key: string,
  operation: () => Promise<void>,
  success: string,
  ms = NOTICE_MS,
) {
  clearNotice(key);
  pendingSettingsSaves += 1;
  settingsSaving.value = true;
  // Keep each refetch/update/write sequence atomic with respect to other sections.
  settingsSaveQueue = settingsSaveQueue.then(async () => {
    try {
      await operation();
      notify(key, success, true, ms);
    } catch (e: any) {
      notify(key, e.message || "Failed", false);
    } finally {
      pendingSettingsSaves -= 1;
      settingsSaving.value = pendingSettingsSaves > 0;
    }
  });
  return settingsSaveQueue;
}

function formatUptime(s: number) {
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  if (h) return `${h}h ${m}m ${sec}s`;
  if (m) return `${m}m ${sec}s`;
  return `${sec}s`;
}

onMounted(async () => {
  try {
    const full = await api("/api/v1/settings");
    s.value = full;
    tz.value = { urls: full.torznab_urls || [] };
    tmdb.value = full.tmdb || tmdb.value;
    users.value = await api("/api/v1/auth/users");
    const echo = await api("/echo");
    if (echo?.version) version.value = echo.version;
    if (echo?.uptime != null) uptime.value = echo.uptime;
    void loadUpdateStatus();
  } catch (e: any) {
    notify("load", e.message || "Failed to load", false);
  }
});

async function saveCache() {
  const size = s.value.cache.size_mb;
  const readAhead = s.value.cache.read_ahead_mb ?? 32;
  // A cleared number field arrives as "", which must not quietly become "no limit".
  if (typeof size !== "number" || !Number.isInteger(size) || size < 0) {
    notify("cache", "Cache limit must be a whole number of MB, or 0 for no limit.", false);
    return;
  }
  if (typeof readAhead !== "number" || !Number.isInteger(readAhead) || readAhead < 0) {
    notify("cache", "Read-ahead buffer must be a whole number of MB, or 0 to disable.", false);
    return;
  }
  await queueSettingsSave("cache", async () => {
    const full = await api("/api/v1/settings");
    full.cache = { ...s.value.cache, size_mb: size, read_ahead_mb: readAhead };
    await api("/api/v1/settings", { method: "PUT", body: JSON.stringify(full) });
  }, "Saved");
}

async function saveNetwork() {
  const port = s.value.https.port;
  if (typeof port !== "number" || !Number.isInteger(port) || port < 1 || port > 65535) {
    notify("net", "HTTPS port must be a whole number from 1 to 65535.", false);
    return;
  }
  await queueSettingsSave("net", async () => {
    const full = await api("/api/v1/settings");
    full.proxy = s.value.proxy;
    full.https = s.value.https;
    await api("/api/v1/settings", { method: "PUT", body: JSON.stringify(full) });
  }, "Saved. Restart ferocast to apply.", 5000);
}

function addTz() {
  clearNotice("tz");
  if (!newTz.value.host.trim()) {
    notify("tz", "Enter the indexer's host URL.", false);
    return;
  }
  tz.value.urls.push({ ...newTz.value, categories: "", cat_type: "default" });
  newTz.value = { host: "", key: "", name: "" };
}

function removeTz(i: number) {
  tz.value.urls.splice(i, 1);
  // Row indexes shift after a removal, so drop the stale results.
  tzResults.value = {};
}

async function testTz(i: number) {
  try {
    const r = await api("/api/v1/torznab/test", { method: "POST", body: JSON.stringify(tz.value.urls[i]) });
    tzResults.value = { ...tzResults.value, [i]: { ok: !!r.ok, text: r.ok ? "OK" : "Failed: " + r.message } };
  } catch (e: any) {
    tzResults.value = { ...tzResults.value, [i]: { ok: false, text: e.message || "Test failed" } };
  }
}

async function saveTz() {
  await queueSettingsSave("tz", async () => {
    const full = await api("/api/v1/settings");
    full.torznab_urls = tz.value.urls;
    await api("/api/v1/settings", { method: "PUT", body: JSON.stringify(full) });
  }, "Saved");
}

async function saveTmdb() {
  const hours = tmdb.value.cache_hours;
  if (typeof hours !== "number" || !Number.isInteger(hours) || hours < 0 || hours > 8760) {
    notify("tmdb", "Cache time must be a whole number of hours from 0 to 8760.", false);
    return;
  }
  await queueSettingsSave("tmdb", async () => {
    await api("/api/v1/tmdb/settings", { method: "PUT", body: JSON.stringify(tmdb.value) });
  }, "Saved");
}

async function clearTmdbCache() {
  clearNotice("tmdb");
  try {
    await api("/api/v1/tmdb/cache", { method: "DELETE" });
    notify("tmdb", "Cached TMDB data cleared", true);
  } catch (e: any) {
    notify("tmdb", e.message || "Failed to clear cache", false);
  }
}

async function saveSignup() {
  await queueSettingsSave("signup", async () => {
    const full = await api("/api/v1/settings");
    full.allow_signup = s.value.allow_signup;
    await api("/api/v1/settings", { method: "PUT", body: JSON.stringify(full) });
  }, "Saved");
}

async function addUser() {
  clearNotice("users");
  const username = newUser.value.username.trim();
  try {
    await api("/api/v1/auth/users", { method: "POST", body: JSON.stringify({ username, password: newUser.value.password }) });
    users.value = await api("/api/v1/auth/users");
    newUser.value = { username: "", password: "" };
    notify("users", `Added ${username}`, true);
  } catch (e: any) {
    notify("users", e.message || "Failed to add user", false);
  }
}

async function onRoleChange(user: any, event: Event) {
  const role = (event.target as HTMLSelectElement).value;
  clearNotice("users");
  try {
    const updated = await api(`/api/v1/auth/users/${encodeURIComponent(user.username)}`, {
      method: "PATCH",
      body: JSON.stringify({ role }),
    });
    users.value = users.value.map((u: any) => (u.username === updated.username ? updated : u));
    notify("users", `${user.username} is now ${role === "admin" ? "an admin" : "a user"}`, true);
  } catch (e: any) {
    notify("users", e.message || "Failed to change role", false);
    // Re-read the list so the select reflects the server's real state.
    users.value = await api("/api/v1/auth/users");
  }
}

async function resetPassword(username: string) {
  clearNotice("users");
  const password = prompt(`New password for ${username}`);
  if (password === null) return;
  if (!password) {
    notify("users", "Password cannot be empty.", false);
    return;
  }
  if (!confirm(`Reset ${username}'s password? Their active sessions will be signed out.`)) return;
  try {
    await api(`/api/v1/auth/users/${encodeURIComponent(username)}/password`, {
      method: "PUT",
      body: JSON.stringify({ password }),
    });
    notify("users", `Password reset for ${username}`, true);
  } catch (e: any) {
    notify("users", e.message || "Failed to reset password", false);
  }
}

async function removeUser(u: string) {
  if (!confirm(`Remove user ${u}?`)) return;
  clearNotice("users");
  try {
    await api(`/api/v1/auth/users/${encodeURIComponent(u)}`, { method: "DELETE" });
    users.value = await api("/api/v1/auth/users");
    notify("users", `Removed ${u}`, true);
  } catch (e: any) {
    notify("users", e.message || "Failed to remove user", false);
  }
}

async function loadUpdateStatus() {
  try {
    updateStatus.value = await api<UpdateStatus>("/api/v1/updates/check");
  } catch {
    // Automatic checks are best effort; the manual button reports errors.
  }
}

async function checkForUpdates() {
  if (updateChecking.value) return;
  updateChecking.value = true;
  clearNotice("update");
  try {
    updateStatus.value = await api<UpdateStatus>("/api/v1/updates/check?force=true");
  } catch (e: any) {
    notify("update", e.message || "Update check failed", false);
  } finally {
    updateChecking.value = false;
  }
}

async function downloadBackup() {
  clearNotice("update");
  try {
    const res = await fetch("/api/v1/admin/backup", { credentials: "same-origin" });
    if (!res.ok) {
      const text = await res.text();
      let message = text;
      try {
        message = JSON.parse(text).error || text;
      } catch {
        // not JSON; show the raw error
      }
      throw new Error(message || "Backup failed");
    }
    const url = URL.createObjectURL(await res.blob());
    const link = document.createElement("a");
    link.href = url;
    link.download = "ferocast-backup.db";
    link.click();
    URL.revokeObjectURL(url);
    notify("update", "Backup downloaded", true);
  } catch (e: any) {
    notify("update", e.message || "Failed to download backup", false);
  }
}

function onRestoreFile(e: Event) {
  restoreFile.value = (e.target as HTMLInputElement).files?.[0] || null;
}

async function uploadRestore() {
  if (!restoreFile.value || restoreUploading.value) {
    notify("update", "Choose a backup file first.", false);
    return;
  }
  restoreUploading.value = true;
  clearNotice("update");
  try {
    const form = new FormData();
    form.append("file", restoreFile.value);
    const res = await fetch("/api/v1/admin/restore", {
      method: "POST",
      credentials: "same-origin",
      body: form,
    });
    if (!res.ok) {
      const text = await res.text();
      let message = text;
      try {
        message = JSON.parse(text).error || text;
      } catch {
        // not JSON; show the raw text
      }
      throw new Error(message || "Restore failed");
    }
    restoreFile.value = null;
    notify("update", "Backup staged. Restart ferocast to apply it.", true, 8000);
  } catch (e: any) {
    notify("update", e.message || "Failed to stage restore", false);
  } finally {
    restoreUploading.value = false;
  }
}
</script>
