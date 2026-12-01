<template>
  <div class="min-h-screen md:flex md:h-screen md:overflow-hidden" v-if="auth.isAuthed.value && route.path !== '/login'">
    <header class="md:hidden flex items-center justify-between px-4 pt-4">
      <div class="flex items-center gap-2 text-xl font-bold">
        <img src="/favicon.svg" alt="" class="h-7 w-7" />
        <span class="bg-gradient-to-r from-brand-400 to-brand-300 bg-clip-text text-transparent">ferocast</span>
      </div>
      <button @click="menuOpen = !menuOpen" :aria-expanded="menuOpen" aria-controls="app-nav" class="btn btn-secondary btn-sm">
        {{ menuOpen ? "Close" : "Menu" }}
      </button>
    </header>
    <div v-if="menuOpen" class="fixed inset-0 bg-black/60 z-30 md:hidden" @click="menuOpen = false" />
    <aside id="app-nav"
      :class="menuOpen ? 'fixed inset-y-4 left-4 z-40 flex' : 'hidden'"
      class="w-64 glass rounded-2xl p-5 flex-col gap-2 md:flex md:static md:z-auto md:m-4 md:self-stretch md:shrink-0 md:overflow-y-auto">
      <div class="flex items-center gap-2 text-2xl font-bold">
        <img src="/favicon.svg" alt="" class="h-8 w-8" />
        <span class="bg-gradient-to-r from-brand-400 to-brand-300 bg-clip-text text-transparent">ferocast</span>
      </div>
      <p class="text-xs text-slate-400 mb-4">{{ auth.isAdmin.value ? 'admin console' : 'media suite' }}</p>
      <nav class="flex flex-col gap-1" @click="menuOpen = false">
        <RouterLink v-for="l in navLinks" :key="l.to" :to="l.to"
          class="px-3 py-2 rounded-lg text-sm hover:bg-white/10 transition"
          active-class="bg-white/10 text-brand-300">
          {{ l.label }}
        </RouterLink>
      </nav>
      <button @click="logout" class="mt-auto text-xs text-slate-500 hover:text-white">sign out</button>
    </aside>
    <main class="flex-1 min-w-0 p-6 overflow-auto md:h-full">
      <RouterView />
    </main>
  </div>
  <div v-else>
    <RouterView />
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useRoute } from "vue-router";
import { useAuth } from "@/auth";
import { api } from "@/api";

const route = useRoute();
const auth = useAuth();
const menuOpen = ref(false);
const userLinks = [
  { to: "/", label: "Dashboard" },
  { to: "/media", label: "Media" },
  { to: "/torrents", label: "Torrents" },
  { to: "/settings", label: "Settings" },
];
const navLinks = computed(() =>
  auth.isAdmin.value ? [...userLinks, { to: "/admin", label: "Admin" }] : userLinks,
);

watch(() => route.fullPath, () => (menuOpen.value = false));

async function logout() {
  try {
    await api("/api/v1/auth/logout", { method: "POST" });
  } catch {
    // ignore
  }
  auth.clearAuth();
  window.location.href = "/login";
}
</script>
