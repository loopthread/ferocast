<template>
  <div class="relative">
    <button @click="scroll(-1)" :disabled="!canLeft" aria-label="Scroll left"
      class="absolute left-1 top-1/2 -translate-y-1/2 z-10 w-8 h-8 rounded-full glass flex items-center justify-center text-lg shadow-lg disabled:opacity-30 disabled:cursor-not-allowed transition">
      ‹
    </button>
    <div ref="scroller" class="flex gap-4 overflow-x-auto pb-2 no-scrollbar scroll-smooth" @scroll="update">
      <slot />
    </div>
    <button @click="scroll(1)" :disabled="!canRight" aria-label="Scroll right"
      class="absolute right-1 top-1/2 -translate-y-1/2 z-10 w-8 h-8 rounded-full glass flex items-center justify-center text-lg shadow-lg disabled:opacity-30 disabled:cursor-not-allowed transition">
      ›
    </button>
  </div>
</template>

<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";

const scroller = ref<HTMLElement | null>(null);
const canLeft = ref(false);
const canRight = ref(true);

function update() {
  const el = scroller.value;
  if (!el) return;
  canLeft.value = el.scrollLeft > 4;
  canRight.value = el.scrollLeft + el.clientWidth < el.scrollWidth - 4;
}

function scroll(dir: number) {
  const el = scroller.value;
  if (!el) return;
  el.scrollBy({ left: dir * (el.clientWidth * 0.8), behavior: "smooth" });
  setTimeout(update, 350);
}

let ro: ResizeObserver | null = null;
let mo: MutationObserver | null = null;

onMounted(() => {
  const el = scroller.value;
  if (!el) return;
  el.addEventListener("scroll", update, { passive: true });
  // Capture, because load events don't bubble; catches images that load after mount.
  el.addEventListener("load", update, true);
  ro = new ResizeObserver(update);
  ro.observe(el);
  // Items can arrive after mount (fetched data), so recompute when children change.
  mo = new MutationObserver(update);
  mo.observe(el, { childList: true, subtree: true });
  update();
  setTimeout(update, 100);
  setTimeout(update, 500);
});

onUnmounted(() => {
  const el = scroller.value;
  if (el) {
    el.removeEventListener("scroll", update);
    el.removeEventListener("load", update, true);
  }
  if (ro) ro.disconnect();
  if (mo) mo.disconnect();
});
</script>

<style scoped>
.no-scrollbar::-webkit-scrollbar { display: none; }
.no-scrollbar { -ms-overflow-style: none; scrollbar-width: none; }
</style>