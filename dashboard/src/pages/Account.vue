<script setup>
import { reactive, ref } from "vue";
import { useLoad, state } from "../lib/store.js";
import { act, post, del } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import Second from "../ui/Second.vue";
import { ago, when } from "../lib/format.js";
const { data, load } = useLoad("mine");
const p = reactive({ current: "", new: "", again: "" }), t = reactive({ name: "", scope: "read", days: 90 }), token = ref("");
async function change() { if (p.new !== p.again) return void act(() => { throw new Error("The two new passwords are different."); }); if (await act(() => post("password", { current: p.current, new: p.new }), "Password changed")) Object.assign(p, { current: "", new: "", again: "" }); load(); }
async function make() { const r = await act(() => post("tokens", { ...t })); if (r) { token.value = r.token; t.name = ""; } load(); }
async function drop(path, title, text) { if (await ask({ title, text, ok: "Remove" })) { await act(() => del(path), "Removed"); load(); } }
const scopes = { read: "Read: readings and app states", admin: "Admin: everything the dashboard can do", ai: "AI: the local model API", "mcp-read": "MCP: an assistant may look", "mcp-act": "MCP: an assistant may also start, stop and restart apps" };
</script>
<template>
  <div class="page"><h1>{{ state.me.user }}</h1>
    <Panel title="Your password" note="Changing it signs out every other browser."><form class="grid" style="align-items: end" @submit.prevent="change"><label class="field"><span>Current</span><input v-model="p.current" type="password" required autocomplete="current-password" /></label><label class="field"><span>New, at least 10 characters</span><input v-model="p.new" type="password" required minlength="10" autocomplete="new-password" /></label><label class="field"><span>New again</span><input v-model="p.again" type="password" required autocomplete="new-password" /></label><button class="btn primary">Change</button></form></Panel>
    <Panel v-if="data" title="Second step for signing in" note="With a passkey you sign in by fingerprint, face or PIN, without a password. Codes from an app are asked after your password."><Second :second="data.second" @change="load" /></Panel>
    <Panel title="Signed-in browsers"><ul class="list"><li v-for="s in data?.sessions" :key="s.id"><div class="grow" style="min-width: 60%"><span class="small dim">from {{ s.address }}, {{ s.current ? "this browser" : "seen " + ago(s.seen) }}</span><p class="small dim break">{{ s.agent }}</p></div><button v-if="!s.current" class="btn" @click="drop('sessions/' + s.id, 'Sign this browser out?')">Sign out</button></li></ul></Panel>
    <Panel title="Tokens" note="For scripts, other servers and assistants. A token can never do more than you."><ul class="list"><li v-for="x in data?.tokens" :key="x.id"><strong class="grow">{{ x.name }}</strong><span class="pill plain">{{ x.scope }}</span><span class="small dim">used {{ ago(x.seen) }}</span><span v-if="x.expires && x.expires * 1000 < Date.now()" class="pill bad">has ended</span><span v-else-if="x.expires" class="small dim">ends {{ when(x.expires) }}</span><button class="btn danger" @click="drop('tokens/' + x.id, `Remove ${x.name}?`, 'Whatever uses it stops working.')">Remove</button></li></ul><form class="grid" style="align-items: end; margin-top: 1rem" @submit.prevent="make"><label class="field"><span>Name</span><input v-model="t.name" required maxlength="60" /></label><label class="field"><span>May do</span><select v-model="t.scope"><option v-for="(n, k) in scopes" :key="k" :value="k">{{ n }}</option></select></label><label class="field"><span>Ends</span><select v-model.number="t.days"><option :value="30">after 30 days</option><option :value="90">after 90 days</option><option :value="365">after a year</option><option :value="0">never</option></select></label><button class="btn">Make a token</button></form></Panel>
    <Modal v-if="token" title="Your new token" @close="token = ''"><p class="dim">Copy it now. It is not shown again.</p><pre class="out">{{ token }}</pre></Modal></div>
</template>
