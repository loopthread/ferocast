import { mount } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import App from "@/App.vue";
import { clearAuth, setAuth } from "@/auth";

vi.mock("vue-router", () => ({
  useRoute: () => ({ path: "/", fullPath: "/" }),
}));

afterEach(() => {
  clearAuth();
  vi.unstubAllGlobals();
});

describe("App account identity", () => {
  it("shows the signed-in user and role in the navigation", async () => {
    setAuth("token", "admin", "alice");
    const w = mount(App, {
      global: {
        stubs: {
          RouterLink: { template: "<a><slot /></a>" },
          RouterView: true,
        },
      },
    });
    await w.vm.$nextTick();

    expect(w.text()).toContain("alice");
    expect(w.text()).toContain("administrator");
    expect(w.text()).toContain("sign out");
    w.unmount();
  });

  it("labels regular users as members", async () => {
    setAuth("token", "user", "bob");
    const w = mount(App, {
      global: {
        stubs: {
          RouterLink: { template: "<a><slot /></a>" },
          RouterView: true,
        },
      },
    });
    await w.vm.$nextTick();

    expect(w.text()).toContain("bob");
    expect(w.text()).toContain("member");
    expect(w.text()).not.toContain("Admin console");
    w.unmount();
  });
});
