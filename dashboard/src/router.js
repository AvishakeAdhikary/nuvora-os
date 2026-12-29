import { can, owner, someApp } from "./lib/store.js";
import { createRouter, createWebHistory } from "vue-router";
import { Activity, Bot, Boxes, CalendarClock, Clapperboard, Cog, Cpu, Database, Download, FolderOpen, Gauge, Globe, HardDrive, House, Inbox, KeyRound, Mail, Network, Rocket, ScrollText, Send, Server, Speaker, SquareTerminal, Archive, Wrench, Users, CircleUser } from "@lucide/vue";

// `area` is the permission a page needs: to see it, or with `level: 2` to change something there.
export const pages = [
  { path: "/", name: "Overview", icon: Gauge, file: () => import("./pages/Overview.vue"), words: "home status" },
  { path: "/health", name: "System health", icon: Activity, file: () => import("./pages/Health.vue"), words: "cpu gpu npu memory temperature hardware video acceleration" },
  { group: "Storage" },
  { path: "/storage", name: "Storage", icon: HardDrive, area: "storage", file: () => import("./pages/Storage.vue"), words: "drives usb shares samba nfs smart" },
  { path: "/files", name: "Files", icon: FolderOpen, area: "files", file: () => import("./pages/Files.vue"), words: "upload download library" },
  { path: "/backups", name: "Backups", icon: Archive, area: "backups", file: () => import("./pages/Backups.vue"), words: "restore schedule" },
  { group: "Apps" },
  { path: "/apps", name: "Applications", icon: Boxes, area: "apps", file: () => import("./pages/Apps.vue"), words: "install update catalogue" },
  { path: "/media", name: "Media", icon: Clapperboard, area: "apps", file: () => import("./pages/Media.vue"), words: "jellyfin radarr sonarr films shows" },
  { path: "/home", name: "Home automation", icon: House, area: "home", file: () => import("./pages/Home.vue"), words: "cameras home assistant mqtt node-red wake word voice" },
  { path: "/sound", name: "Sound", icon: Speaker, area: "home", file: () => import("./pages/Sound.vue"), words: "bluetooth speaker microphone volume group audio" },
  { path: "/ai", name: "AI", icon: Bot, area: "ai", file: () => import("./pages/Ai.vue"), words: "chat model llama npu vision mcp agent tools commands" },
  { path: "/routines", name: "Routines", icon: CalendarClock, area: "home", file: () => import("./pages/Routines.vue"), words: "briefing schedule feeds" },
  { group: "Network" },
  { path: "/network", name: "Network", icon: Network, area: "network", file: () => import("./pages/Network.vue"), words: "firewall port forward ip address dns ping wake on lan ddns" },
  { path: "/sites", name: "Sites", icon: Globe, area: "sites", file: () => import("./pages/Sites.vue"), words: "domains https caddy request log proxy" },
  { path: "/deployments", name: "Deployments", icon: Rocket, area: "sites", file: () => import("./pages/Deployments.vue"), words: "git node python webhook" },
  { path: "/mail", name: "Mail", icon: Mail, area: "sites", level: 2, file: () => import("./pages/Mail.vue"), words: "stalwart mailbox domain dkim spf dns" },
  { path: "/share", name: "Direct share", icon: Send, area: "files", file: () => import("./pages/Share.vue"), words: "send file browser" },
  { group: "System" },
  { path: "/performance", name: "Performance", icon: Cpu, area: "system", level: 2, file: () => import("./pages/Performance.vue"), words: "device npu gpu cpu video runs where speed governor frequency kernel swappiness tuning advanced" },
  { path: "/services", name: "Services", icon: Wrench, area: "system", file: () => import("./pages/Services.vue"), words: "systemd restart" },
  { path: "/logs", name: "Logs", icon: ScrollText, area: "logs", file: () => import("./pages/Logs.vue"), words: "journal errors diagnostics" },
  { path: "/data", name: "Databases", icon: Database, area: "system", level: 2, file: () => import("./pages/Data.vue"), words: "sqlite documents" },
  { path: "/cluster", name: "Cluster", icon: Server, area: "system", file: () => import("./pages/Cluster.vue"), words: "other servers nodes" },
  { path: "/terminal", name: "Terminal", icon: SquareTerminal, area: "terminal", level: 2, file: () => import("./pages/Terminal.vue"), words: "shell command" },
  { path: "/inbox", name: "Inbox", icon: Inbox, area: "home", file: () => import("./pages/Inbox.vue"), words: "notifications alerts" },
  { path: "/users", name: "Users", icon: Users, area: "users", file: () => import("./pages/Users.vue"), words: "accounts groups permissions roles sessions audit" },
  { path: "/security", name: "Security", icon: KeyRound, area: "owner", file: () => import("./pages/Security.vue"), words: "ssh keys recovery stored passwords" },
  { path: "/updates", name: "Updates", icon: Download, area: "updates", file: () => import("./pages/Updates.vue"), words: "version rollback slot" },
  { path: "/settings", name: "Settings", icon: Cog, area: "system", level: 2, file: () => import("./pages/Settings.vue"), words: "theme light dark layout time zone name notifications governor restart shut down" },
  { path: "/account", name: "Your account", icon: CircleUser, file: () => import("./pages/Account.vue"), words: "password sign out browsers tokens theme" },
];
/** What this account can open. A heading without pages goes away. */
export const visible = () => pages.filter((p, i) => (p.path ? allowed(p) : pages.slice(i + 1, pages.findIndex((x, j) => j > i && x.group) + 1 || undefined).some((x) => x.path && allowed(x))));
export const allowed = (p) => !p.area || (p.area === "owner" ? owner.value : p.path === "/apps" ? someApp() : can(p.area, p.level || 1));
const router = createRouter({
  history: createWebHistory(),
  scrollBehavior: (to, _from, saved) => saved || { top: 0 },
  routes: [
    ...pages.filter((p) => p.path).map((p) => ({ path: p.path, component: p.file, meta: p })),
    { path: "/apps/new", component: () => import("./pages/OwnApp.vue"), meta: { name: "Your own app", area: "apps", level: 2 } },
    { path: "/apps/:id/edit", component: () => import("./pages/OwnApp.vue"), meta: { name: "Your own app", area: "apps", level: 2 } },
    { path: "/apps/:id", component: () => import("./pages/AppPage.vue"), meta: { name: "Application" } },
    { path: "/open/:id", component: () => import("./pages/Open.vue"), meta: { name: "Application" } },
    { path: "/join/:code", component: () => import("./pages/Join.vue"), meta: { name: "Direct share", open: true } },
    { path: "/:rest(.*)", component: () => import("./pages/Missing.vue"), meta: { name: "Not found" } },
  ],
});
router.afterEach((to) => (document.title = `${to.meta.name} · NuvoraOS`));
export default router;
