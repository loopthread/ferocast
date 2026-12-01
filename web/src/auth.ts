import { ref, computed } from "vue";
import { api } from "@/api";

const role = ref(localStorage.getItem("ferocast_role") || "");
const username = ref(localStorage.getItem("ferocast_username") || "");

export async function restoreSession() {
  try {
    const res = await api<{ username: string; role: string }>("/api/v1/auth/me");
    role.value = res.role;
    username.value = res.username;
    if (res.role) localStorage.setItem("ferocast_role", res.role);
    if (res.username) localStorage.setItem("ferocast_username", res.username);
  } catch {
    role.value = "";
    username.value = "";
    localStorage.removeItem("ferocast_role");
    localStorage.removeItem("ferocast_username");
  }
}

export function setAuth(_t: string, r: string, u: string) {
  role.value = r;
  username.value = u;
  if (r) localStorage.setItem("ferocast_role", r); else localStorage.removeItem("ferocast_role");
  if (u) localStorage.setItem("ferocast_username", u); else localStorage.removeItem("ferocast_username");
}

export function clearAuth() {
  setAuth("", "", "");
}

export function useAuth() {
  return {
    token: computed(() => ""),
    role: computed(() => role.value),
    username: computed(() => username.value),
    isAuthed: computed(() => !!username.value),
    isAdmin: computed(() => role.value === "admin"),
    setAuth,
    clearAuth,
    restoreSession,
  };
}