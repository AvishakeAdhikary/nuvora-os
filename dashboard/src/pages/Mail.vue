<script setup>
import { computed, reactive, ref } from "vue";
import { useLoad, busy } from "../lib/store.js";
import { act, get, post, put } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { bytes } from "../lib/format.js";
const { data: m, load } = useLoad("mail"), { data: sites, load: ls } = useLoad("sites");
const f = reactive({ domain: "", host: "" }), box = reactive({ address: "", name: "" }), made = ref(null), dns = ref(null), checking = ref(false);
const setup = () => act(() => post("mail", { do: "setup", domain: f.domain, host: f.host || "mail." + f.domain }));
async function add() { const r = await act(() => post("mail", { do: "add", ...box })); if (r) { made.value = { address: `${box.address}@${m.value.domain}`, password: r.password }; box.address = box.name = ""; load(); } }
async function renew(b) { if (await ask({ title: `New password for ${b.address}?`, text: "Mail programs that use the old one stop working.", ok: "Make a new password" })) { const r = await act(() => post("mail", { do: "password", id: b.id })); if (r) made.value = { address: b.address, password: r.password }; } }
async function drop(b) { if (await ask({ title: `Delete ${b.address}?`, text: "All mail in this mailbox is deleted. This cannot be undone.", word: "delete", ok: "Delete" })) { await act(() => post("mail", { do: "remove", id: b.id }), "Deleted"); load(); } }
async function check() { checking.value = true; dns.value = (await act(() => get("mail/dns"))) || null; checking.value = false; }
const site = computed(() => sites.value?.sites.find((s) => s.host === m.value?.host));
async function addSite() { if (await act(() => put("sites", { email: sites.value.email || "", sites: [...sites.value.sites, { host: m.value.host, path: "", target: "port:8825", tls: "public", lan_only: false }] }), "Site added")) ls(); }
const cert = () => act(() => post("mail", { do: "certificate" }), "The mail server uses the web server's certificate").then(load);
const missing = computed(() => dns.value?.records.filter((r) => r.needed && !r.ok).length);
</script>
<template>
  <div class="page"><h1>Mail</h1>
    <p v-if="m && !m.installed" class="note">Install <RouterLink to="/apps/stalwart">Stalwart Mail</RouterLink> first.</p><p v-if="m?.error" class="note">{{ m.error }}</p>
    <Panel v-if="m?.installed && !m.domain" title="Set up your mail server" note="You need a domain of your own, access to its DNS records, a fixed public address, and an internet line that allows port 25."><form class="grid" style="align-items: end" @submit.prevent="setup"><label class="field"><span>Domain</span><input v-model.trim="f.domain" class="mono" placeholder="example.com" required pattern="[a-z0-9.\-]+" /></label><label class="field"><span>Name of the server</span><input v-model.trim="f.host" class="mono" :placeholder="f.domain ? 'mail.' + f.domain : 'mail.example.com'" pattern="[a-z0-9.\-]*" /></label><button class="btn primary" :disabled="!!busy('stalwart')">Set up</button></form></Panel>
    <template v-if="m?.domain">
      <Panel title="Mailboxes"><ul class="list"><li v-for="b in m.mailboxes" :key="b.id"><div class="grow" style="min-width: 50%"><strong class="break">{{ b.address }}</strong><p class="small dim">{{ b.name }}{{ b.admin ? " · administrator" : "" }}</p></div><span class="small dim num">{{ bytes(b.used) }}</span><button class="btn" @click="renew(b)">New password</button><button v-if="!b.admin" class="btn danger" @click="drop(b)">Delete</button></li></ul>
        <form class="grid" style="align-items: end; margin-top: 1rem" @submit.prevent="add"><label class="field"><span>Address before the @</span><input v-model.trim="box.address" class="mono" required pattern="[a-z0-9._\-]+" /></label><label class="field"><span>Name</span><input v-model="box.name" /></label><button class="btn primary">Add mailbox</button></form></Panel>
      <Panel title="DNS records" note="Enter these where your domain is managed. The check asks a public name server, so new records can take up to a day to show."><template #actions><button class="btn primary" :disabled="checking" @click="check">{{ checking ? "Checking" : "Check" }}</button></template>
        <template v-if="dns"><p class="row"><span class="pill" :class="missing ? 'warn' : 'good'">{{ missing ? `${missing} needed records are missing or different` : "All needed records are right" }}</span><span class="pill" :class="dns.address.length ? 'good' : 'warn'">{{ m.host }}: {{ dns.address.join(", ") || "no address" }}</span><span class="pill" :class="dns.reverse_ok ? 'good' : 'warn'">{{ dns.reverse_ok ? "The address points back to the name" : "The address does not point back to the name. Ask your internet provider" }}</span><span class="pill" :class="dns.port25 ? 'good' : 'bad'">{{ dns.port25 ? "Port 25 is open for sending" : "Port 25 is blocked for sending" }}</span></p>
          <div class="scroll" style="margin-top: 1rem"><table><thead><tr><th>State</th><th>Name</th><th>Type</th><th>Value</th></tr></thead><tbody><tr v-for="r in dns.records" :key="r.name + r.type + r.value"><td class="nowrap"><span class="pill" :class="r.ok ? 'good' : r.needed ? 'bad' : ''">{{ r.ok ? "right" : r.found.length ? "different" : r.needed ? "missing" : "optional" }}</span></td><td class="mono break">{{ r.name }}</td><td class="mono">{{ r.type }}</td><td class="mono break">{{ r.value }}</td></tr></tbody></table></div></template>
        <details v-else><summary>Show the records</summary><pre class="out">{{ m.zone }}</pre></details></Panel>
      <Panel title="Certificate" note="Mail programs and other servers expect a public certificate for the mail name. The web server can get and renew one."><p class="row"><span class="pill" :class="m.certificate ? 'good' : 'warn'">{{ m.certificate ? "The mail server uses the web server's certificate" : "Only a self-made certificate so far" }}</span></p><div class="row" style="margin-top: 0.8rem"><RouterLink v-if="!sites?.caddy" class="btn" to="/apps/caddy">Install the web server</RouterLink><button v-else-if="!site" class="btn" @click="addSite">Add {{ m.host }} to the sites</button><button v-else class="btn" @click="cert">Use its certificate now</button></div></Panel>
      <Panel title="Settings for mail programs"><dl class="facts"><dt>Incoming (IMAP)</dt><dd class="mono">{{ m.host }}, 993, TLS</dd><dt>Outgoing (SMTP)</dt><dd class="mono">{{ m.host }}, 465, TLS</dd><dt>User name</dt><dd>The whole address</dd></dl></Panel>
    </template>
    <Modal v-if="made" :title="made.address" @close="made = null"><p class="dim">Copy the password now. It is not shown again.</p><pre class="out">{{ made.password }}</pre></Modal></div>
</template>
