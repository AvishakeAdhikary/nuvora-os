import { createRouter, createWebHistory } from "vue-router";
import { Activity, Bot, Boxes, CalendarClock, Clapperboard, Cog, Cpu, Database, Download, FolderOpen, Gauge, Globe, HardDrive, House, Inbox, KeyRound, Mail, Network, Rocket, ScrollText, Send, Server, Speaker, SquareTerminal, Archive, Wrench } from "@lucide/vue";

// `view` pages are open to read-only accounts too.
export const pages = [
  { path: "/", name: "Overview", icon: Gauge, view: true, file: () => import("./pages/Overview.vue"), words: "home status" },
  { path: "/health", name: "System health", icon: Activity, view: true, file: () => import("./pages/Health.vue"), words: "cpu gpu npu memory temperature hardware video acceleration" },
  { group: "Storage" },
  { path: "/storage", name: "Storage", icon: HardDrive, file: () => import("./pages/Storage.vue"), words: "drives usb shares samba nfs smart" },
  { path: "/files", name: "Files", icon: FolderOpen, file: () => import("./pages/Files.vue"), words: "upload download library" },
  { path: "/backups", name: "Backups", icon: Archive, file: () => import("./pages/Backups.vue"), words: "restore schedule" },
  { group: "Apps" },
  { path: "/apps", name: "Applications", icon: Boxes, view: true, file: () => import("./pages/Apps.vue"), words: "install update catalogue" },
  { path: "/media", name: "Media", icon: Clapperboard, file: () => import("./pages/Media.vue"), words: "jellyfin radarr sonarr films shows" },
  { path: "/home", name: "Home automation", icon: House, file: () => import("./pages/Home.vue"), words: "cameras home assistant mqtt node-red wake word voice" },
  { path: "/sound", name: "Sound", icon: Speaker, file: () => import("./pages/Sound.vue"), words: "bluetooth speaker microphone volume group audio" },
  { path: "/ai", name: "AI", icon: Bot, file: () => import("./pages/Ai.vue"), words: "chat model llama npu vision mcp agent tools commands" },
  { path: "/routines", name: "Routines", icon: CalendarClock, file: () => import("./pages/Routines.vue"), words: "briefing schedule feeds" },
  { group: "Network" },
  { path: "/network", name: "Network", icon: Network, file: () => import("./pages/Network.vue"), words: "firewall port forward ip address dns ping wake on lan ddns" },
  { path: "/sites", name: "Sites", icon: Globe, file: () => import("./pages/Sites.vue"), words: "domains https caddy request log proxy" },
  { path: "/deployments", name: "Deployments", icon: Rocket, file: () => import("./pages/Deployments.vue"), words: "git node python webhook" },
  { path: "/mail", name: "Mail", icon: Mail, file: () => import("./pages/Mail.vue"), words: "stalwart mailbox domain dkim spf dns" },
  { path: "/share", name: "Direct share", icon: Send, file: () => import("./pages/Share.vue"), words: "send file browser" },
  { group: "System" },
  { path: "/performance", name: "Performance", icon: Cpu, file: () => import("./pages/Performance.vue"), words: "device npu gpu cpu video runs where speed governor frequency kernel swappiness tuning advanced" },
  { path: "/services", name: "Services", icon: Wrench, view: true, file: () => import("./pages/Services.vue"), words: "systemd restart" },
  { path: "/logs", name: "Logs", icon: ScrollText, file: () => import("./pages/Logs.vue"), words: "journal errors diagnostics" },
  { path: "/data", name: "Databases", icon: Database, file: () => import("./pages/Data.vue"), words: "sqlite documents" },
  { path: "/cluster", name: "Cluster", icon: Server, file: () => import("./pages/Cluster.vue"), words: "other servers nodes" },
  { path: "/terminal", name: "Terminal", icon: SquareTerminal, file: () => import("./pages/Terminal.vue"), words: "shell command" },
  { path: "/inbox", name: "Inbox", icon: Inbox, file: () => import("./pages/Inbox.vue"), words: "notifications alerts" },
  { path: "/security", name: "Security", icon: KeyRound, file: () => import("./pages/Security.vue"), words: "password accounts sessions tokens ssh keys audit" },
  { path: "/updates", name: "Updates", icon: Download, file: () => import("./pages/Updates.vue"), words: "version rollback slot" },
  { path: "/settings", name: "Settings", icon: Cog, file: () => import("./pages/Settings.vue"), words: "theme light dark layout time zone name notifications governor restart shut down" },
];
const router = createRouter({
  history: createWebHistory(),
  scrollBehavior: (to, _from, saved) => saved || { top: 0 },
  routes: [
    ...pages.filter((p) => p.path).map((p) => ({ path: p.path, component: p.file, meta: p })),
    { path: "/apps/:id", component: () => import("./pages/AppPage.vue"), meta: { name: "Application" } },
    { path: "/join/:code", component: () => import("./pages/Join.vue"), meta: { name: "Direct share", open: true } },
    { path: "/:rest(.*)", component: () => import("./pages/Missing.vue"), meta: { name: "Not found", view: true } },
  ],
});
router.afterEach((to) => (document.title = `${to.meta.name} · NuvoraOS`));
export default router;
