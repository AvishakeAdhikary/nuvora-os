import { reactive, ref, onUnmounted, computed } from "vue";
import { get } from "./api.js";

export const state = reactive({ plain: false, me: null, live: null, over: null, points: [], jobs: [], alerts: [], online: true, toasts: [] });
/** An ordinary PC: no pins, no Rockchip chip and no memory card. */
export const pc = computed(() => !!state.over?.pc);
export const npu = computed(() => state.over?.npu !== false);
export const owner = computed(() => !!state.me?.rights?.owner);
/** Whether this account may see (1) or change (2) an area. The server decides again on every request. */
export const can = (area, level = 1) => owner.value || (state.me?.rights?.areas?.[area] || 0) >= level;
/** The same for one app. */
export const canApp = (id, level = 1) => can("apps", level) || (state.me?.rights?.apps?.[id] || 0) >= level;
/** The address of an app's page, or nothing if this account cannot open it. With the dashboard's sign-in in front, it uses HTTPS. */
export const appLink = (a) => (!a?.port || a.local || !a.installed || !canApp(a.id, a.installed.gate || 0) ? "" : `${a.installed.gate ? "https" : "http"}://${location.hostname}:${a.port}${a.path || ""}`);
export const someApp = () => can("apps") || Object.values(state.me?.rights?.apps || {}).some((n) => n > 0);

let n = 0;
export function toast(text, kind = "good") {
  const t = { id: ++n, text, kind };
  state.toasts.push(t);
  setTimeout(() => (state.toasts = state.toasts.filter((x) => x.id !== t.id)), kind === "bad" ? 9000 : 4000);
}

let source, wanted = false;
const listeners = new Set();
// Browsers allow six connections per server, and every event stream holds one. Without this, a
// seventh tab would hang. A tab in the background gives its connection back and catches up later.
document.addEventListener("visibilitychange", () => {
  if (!wanted) return;
  if (document.visibilityState === "visible") { if (!source) { open(); for (const f of listeners) f(); } } else shut();
});
export function connect() { wanted = true; if (document.visibilityState === "visible") open(); else refresh(); }
export function disconnect() { wanted = false; shut(); }
function shut() { source?.close(); source = null; }
function open() {
  if (source) return;
  source = new EventSource("/api/events");
  source.onopen = () => { state.online = true; refresh(); };
  source.onerror = () => {
    state.online = false;
    // The browser gives up after a refused connection, for example once the session ended.
    if (source?.readyState === EventSource.CLOSED) {
      shut();
      setTimeout(async () => { const who = state.me, me = await get("me").catch(() => who); if (state.me !== who) return; state.me = me; if (state.me?.user) connect(); }, 4000);
    }
  };
  source.addEventListener("live", (e) => {
    state.online = true;
    const v = JSON.parse(e.data);
    if (!v) return;
    state.live = v;
    if (v.point && v.point.time !== state.points.at(-1)?.time) {
      state.points.push(v.point);
      if (state.points.length > 900) state.points.shift();
    }
  });
  source.addEventListener("job", (e) => {
    const j = JSON.parse(e.data), i = state.jobs.findIndex((x) => x.id === j.id);
    const before = state.jobs[i]?.state;
    if (i < 0) state.jobs.unshift(j); else state.jobs[i] = j;
    if (j.state !== "running" && before !== j.state) {
      toast(j.state === "done" ? `${j.title}: done` : `${j.title}: ${j.message}`, j.state === "done" ? "good" : "bad");
      for (const f of listeners) f(j);
      refresh();
    }
  });
}
export async function refresh() {
  const quiet = (p) => get(p).catch(() => null);
  const [over, alerts, points, jobs] = await Promise.all([quiet("overview"), quiet("alerts"), quiet("history"), quiet("jobs")]);
  if (over) state.over = over;
  if (alerts) state.alerts = alerts;
  if (points) state.points = points;
  if (jobs) state.jobs = jobs;
}
/** Newest running job for a subject such as an app id. */
export const busy = (subject) => state.jobs.find((j) => j.subject === subject && j.state === "running");

/** Load a path now, after every finished job, and every `every` seconds while the page is visible. */
export function useLoad(path, every = 0) {
  const data = ref(null), error = ref("");
  let live = true;
  const load = async () => {
    const p = typeof path === "function" ? path() : path;
    if (!p) return;
    try {
      const v = await get(p);
      if (live) { data.value = v; error.value = ""; }
    } catch (e) { if (live) error.value = e.message; }
  };
  load();
  listeners.add(load);
  const timer = every && setInterval(() => document.visibilityState === "visible" && load(), every * 1000);
  onUnmounted(() => { live = false; listeners.delete(load); clearInterval(timer); });
  return { data, error, load };
}
