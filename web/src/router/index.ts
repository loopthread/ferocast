import { createRouter, createWebHistory } from "vue-router";

const routes = [
  { path: "/login", name: "login", component: () => import("@/views/Login.vue") },
  { path: "/", name: "dashboard", component: () => import("@/views/Dashboard.vue") },
  { path: "/torrents", name: "torrents", component: () => import("@/views/Torrents.vue") },
  { path: "/torrents/:hash", name: "torrent", component: () => import("@/views/TorrentDetail.vue"), props: true },
  // Torrent search now lives at the top of the torrents page; keep old links working.
  { path: "/search", redirect: "/torrents" },
  { path: "/media", name: "media", component: () => import("@/views/Media.vue") },
  { path: "/media/:id", name: "mediaDetail", component: () => import("@/views/MediaDetails.vue"), props: true },
  { path: "/media/tmdb/:type/:id", name: "mediaTmdb", component: () => import("@/views/MediaDetails.vue"), props: true },
  { path: "/settings", name: "settings", component: () => import("@/views/Settings.vue") },
  { path: "/admin", name: "admin", component: () => import("@/views/Admin.vue"), meta: { requiresAdmin: true } },
  { path: "/:pathMatch(.*)*", name: "notFound", redirect: "/" },
];

const router = createRouter({
  history: createWebHistory(),
  routes,
});

router.beforeEach((to) => {
  const username = localStorage.getItem("ferocast_username");
  const role = localStorage.getItem("ferocast_role");
  if (to.path !== "/login" && !username) {
    return "/login";
  }
  if (to.meta.requiresAdmin && role !== "admin") {
    return "/";
  }
  if (to.path === "/login" && username) {
    return role === "admin" ? "/admin" : "/";
  }
});

export default router;