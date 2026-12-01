<template>
  <div class="min-h-screen flex items-center justify-center">
    <div class="card p-8 w-full max-w-md">
      <div class="flex items-center gap-3 text-3xl font-bold mb-2">
        <img src="/favicon.svg" alt="" class="h-10 w-10" />
        <span class="bg-gradient-to-r from-brand-400 to-brand-300 bg-clip-text text-transparent">ferocast</span>
      </div>
      <p class="help text-sm mb-6">{{ mode === "login" ? "Sign in to your account" : "Create an account" }}</p>

      <input v-model="username" placeholder="username" autocomplete="username" autocapitalize="none" spellcheck="false" class="w-full input mb-3" @keyup.enter="submit" />
      <input v-model="password" type="password" placeholder="password" :autocomplete="mode === 'login' ? 'current-password' : 'new-password'" class="w-full input mb-4" @keyup.enter="submit" />

      <button @click="submit" :disabled="submitting" class="w-full btn btn-primary mb-3 disabled:opacity-50">
        {{ mode === "login" ? "Sign in" : "Sign up" }}
      </button>
      <button v-if="allowSignup" @click="toggleMode" class="w-full text-sm text-slate-400 hover:text-white">
        {{ mode === "login" ? "Need an account? Sign up" : "Already have an account? Sign in" }}
      </button>
      <p v-if="err" class="notice-error mt-3">{{ err }}</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import { api } from "@/api";
import { setAuth } from "@/auth";
import { useRouter } from "vue-router";

const router = useRouter();
const mode = ref("login");
const username = ref("");
const password = ref("");
const err = ref("");
const submitting = ref(false);
const allowSignup = ref(false);

onMounted(async () => {
  try {
    allowSignup.value = (await api<{ allow_signup: boolean }>("/api/v1/auth/options")).allow_signup;
  } catch {
    allowSignup.value = false;
  }
});

function toggleMode() {
  mode.value = mode.value === "login" ? "signup" : "login";
  err.value = "";
}

async function submit() {
  if (submitting.value) return;
  err.value = "";
  submitting.value = true;
  try {
    const path = mode.value === "login" ? "/api/v1/auth/login" : "/api/v1/auth/signup";
    const res: any = await api(path, { method: "POST", body: JSON.stringify({ username: username.value, password: password.value }) });
    setAuth(res.token, res.role, res.username);
    router.push(res.role === "admin" ? "/admin" : "/");
  } catch (e: any) {
    err.value = (e.message || "Failed").replace(/[{}"]/g, " ").trim();
  } finally {
    submitting.value = false;
  }
}
</script>