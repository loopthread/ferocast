<template>
  <div>
    <h1 class="page-title">Settings</h1>
    <div class="card max-w-2xl space-y-4">
      <h2 class="section-title">Change password</h2>
      <div>
        <label class="field-label" for="current-password">Current password</label>
        <input id="current-password" v-model="current" type="password" autocomplete="current-password" class="w-full input mt-1" />
      </div>
      <div>
        <label class="field-label" for="new-password">New password</label>
        <input id="new-password" v-model="next" type="password" autocomplete="new-password" class="w-full input mt-1" />
      </div>
      <div>
        <label class="field-label" for="confirm-password">Confirm new password</label>
        <input id="confirm-password" v-model="confirm" type="password" autocomplete="new-password" class="w-full input mt-1" @keyup.enter="changePassword" />
      </div>
      <p class="help text-sm">Changing your password signs out your other sessions. This session stays signed in.</p>
      <button @click="changePassword" :disabled="saving" class="btn btn-primary">
        {{ saving ? "Saving…" : "Change password" }}
      </button>
      <p v-if="err" class="notice-error">{{ err }}</p>
      <p v-if="msg" class="notice-ok">{{ msg }}</p>
    </div>

    <div class="card max-w-2xl space-y-4 mt-6">
      <h2 class="section-title">Active sessions</h2>
      <p class="help text-sm">Devices signed in to your account. This session is kept when you sign out the others.</p>
      <ul v-if="sessions.length" class="divide-y divide-white/5">
        <li v-for="s in sessions" :key="s.prefix" class="py-2 flex items-center justify-between gap-3">
          <div class="min-w-0 text-sm">
            <span class="font-mono">{{ s.prefix }}…</span>
            <span v-if="s.current" class="text-emerald-300 text-xs ml-2">this device</span>
            <div class="help">
              Started {{ formatSessionDate(s.created_at) }}
              <template v-if="s.expires_at"> · Expires {{ formatSessionDate(s.expires_at) }}</template>
            </div>
          </div>
          <button
            v-if="!s.current"
            @click="revokeSession(s.prefix)"
            :disabled="sessionsSaving"
            class="btn btn-danger btn-sm shrink-0"
          >
            Revoke
          </button>
        </li>
      </ul>
      <p v-else class="help">No active sessions.</p>
      <button @click="revokeOtherSessions" :disabled="sessionsSaving" class="btn btn-secondary">
        {{ sessionsSaving ? "Signing out…" : "Sign out other devices" }}
      </button>
      <p v-if="sessionErr" class="notice-error">{{ sessionErr }}</p>
      <p v-if="sessionMsg" class="notice-ok">{{ sessionMsg }}</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import { api, type SessionView } from "@/api";

const current = ref("");
const next = ref("");
const confirm = ref("");
const saving = ref(false);
const err = ref("");
const msg = ref("");
const sessions = ref<SessionView[]>([]);
const sessionsSaving = ref(false);
const sessionErr = ref("");
const sessionMsg = ref("");

function formatSessionDate(secs: number): string {
  return new Date(secs * 1000).toLocaleString();
}

async function loadSessions() {
  try {
    const data = await api<unknown>("/api/v1/auth/sessions");
    if (Array.isArray(data)) sessions.value = data as SessionView[];
  } catch {
    // Session listing is informational; password changes still work.
  }
}

onMounted(() => {
  void loadSessions();
});

async function revokeOtherSessions() {
  if (sessionsSaving.value) return;
  sessionsSaving.value = true;
  sessionErr.value = "";
  sessionMsg.value = "";
  try {
    await api("/api/v1/auth/sessions/revoke", { method: "POST" });
    await loadSessions();
    sessionMsg.value = "Other devices signed out.";
  } catch (e: any) {
    sessionErr.value = e.message || "Failed to sign out other devices";
  } finally {
    sessionsSaving.value = false;
  }
}

async function revokeSession(prefix: string) {
  if (sessionsSaving.value || !window.confirm?.(`Sign out the session ${prefix}…?`)) return;
  sessionsSaving.value = true;
  sessionErr.value = "";
  sessionMsg.value = "";
  try {
    await api(`/api/v1/auth/sessions/${encodeURIComponent(prefix)}`, { method: "DELETE" });
    await loadSessions();
    sessionMsg.value = `Session ${prefix}… signed out.`;
  } catch (e: any) {
    sessionErr.value = e.message || "Failed to sign out that session";
  } finally {
    sessionsSaving.value = false;
  }
}

async function changePassword() {
  if (saving.value) return;
  err.value = "";
  msg.value = "";
  if (!current.value || !next.value) {
    err.value = "Enter your current password and a new one.";
    return;
  }
  if (next.value !== confirm.value) {
    err.value = "The new passwords don't match.";
    return;
  }
  if (next.value === current.value) {
    err.value = "The new password must be different from the current one.";
    return;
  }
  saving.value = true;
  try {
    await api("/api/v1/auth/password", {
      method: "PUT",
      body: JSON.stringify({ current_password: current.value, new_password: next.value }),
    });
    current.value = "";
    next.value = "";
    confirm.value = "";
    msg.value = "Password changed. Other sessions were signed out.";
  } catch (e: any) {
    err.value = e.message || "Failed to change password";
  } finally {
    saving.value = false;
  }
}
</script>
