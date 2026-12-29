<script setup>
import { computed, reactive, ref } from "vue";
import { useLoad, can, canApp, state } from "../lib/store.js";
import { act, post, put, del } from "../lib/api.js";
import { ask } from "../lib/ask.js";
import { ago, when } from "../lib/format.js";
const { data, load } = useLoad("accounts"), { data: log } = useLoad("audit"), { data: sure } = useLoad("audit/check"), { data: apps } = useLoad("apps");
const names = { apps: "Applications", files: "Files", storage: "Storage", backups: "Backups", network: "Network", sites: "Sites, deployments and mail", home: "Home, sound and routines", ai: "AI", system: "System and settings", logs: "Logs", updates: "Updates", users: "Users", terminal: "Terminal" };
const about = { apps: "Whoever changes apps can also read their passwords.", backups: "Backups contain the passwords and data of every app.", users: "Can only give permissions they have themselves.", terminal: "Commands on the server." };
const words = { apps: ["nothing", "see", "install and change"], files: ["nothing", "open", "add and delete"], ai: ["nothing", "ask", "set up"], terminal: ["no", "", "use"] };
const word = (a, n) => (words[a] || ["nothing", "see", "change"])[n];
const group = (id) => data.value?.groups.find((g) => g.id === id);
const user = ref(null), edit = ref(null);
const change = computed(() => can("users", 2));
function open(u) { user.value = u ? { ...u, groups: [...u.groups], password: "", fresh: false } : { name: "", groups: data.value.groups.filter((g) => g.kind === "member").map((g) => g.id), password: "", must_change: true, fresh: true }; }
async function save(close) {
  const u = user.value, b = { name: u.name, groups: u.groups };
  if (u.reset) b.reset_second = true;
  if (u.password) Object.assign(b, { password: u.password, must_change: u.fresh ? u.must_change : true });
  if (!u.fresh) b.disabled = u.disabled;
  if (await act(() => (u.fresh ? post("accounts", b) : put("accounts/" + u.id, b)), u.fresh ? "Account added" : "Saved")) { close(); load(); }
}
async function drop(path, title, text) { if (await ask({ title, text, ok: "Remove" })) { await act(() => del(path), "Removed"); load(); } }
async function leave(u) {
  const files = await ask({ title: `Remove ${u.name}?`, text: "The account, its sessions and its tokens are gone at once. What happens to its private files?", choices: { mine: "Move them into my files", delete: "Delete them for good" }, ok: "Remove" });
  if (files && (await act(() => del(`accounts/${u.id}?files=${files}`), "Removed"))) load();
}
function openGroup(g) {
  const r = g?.rights || { areas: {}, apps: {} };
  edit.value = reactive({ id: g?.id, name: g?.name || "", kind: g?.kind || "", second: !!g?.second, areas: Object.fromEntries(data.value.areas.map((a) => [a, r.areas[a] || 0])), apps: { ...r.apps }, add: "" });
}
async function saveGroup(close) {
  const g = edit.value, b = { name: g.name, second: g.second, rights: { areas: Object.fromEntries(Object.entries(g.areas).filter(([, n]) => n)), apps: g.apps } };
  if (await act(() => (g.id ? put("groups/" + g.id, b) : post("groups", b)), "Saved")) { close(); load(); }
}
const appName = (id) => apps.value?.find((a) => a.id === id)?.name || id;
const more = computed(() => (apps.value || []).filter((a) => canApp(a.id) && !(a.id in (edit.value?.apps || {}))));
const sum = (r) => (r.owner ? ["everything"] : [...data.value.areas.filter((a) => r.areas[a]).map((a) => `${names[a]}: ${word(a, r.areas[a])}`), ...Object.entries(r.apps).map(([a, n]) => `${appName(a)}: ${word("apps", n)}`)]);
</script>
<template>
  <div class="page"><h1>Users</h1>
    <Panel title="Accounts" note="What an account can do comes from its groups. With several groups, the highest permission counts."><template v-if="change" #actions><button class="btn primary" :disabled="!data" @click="open()">Add an account</button></template>
      <ul class="list"><li v-for="u in data?.users" :key="u.id"><div class="grow"><strong translate="no">{{ u.name }}</strong> <span v-if="u.name === state.me.user" class="small dim">you</span><p class="small dim"><template v-for="(g, i) in u.groups" :key="g">{{ i ? ", " : "" }}<span :translate="group(g)?.kind ? 'yes' : 'no'">{{ group(g)?.name }}</span></template><template v-if="!u.groups.length">no group, so nothing is allowed</template></p></div>
        <span v-if="u.second" class="pill plain">second step</span><span v-if="u.disabled" class="pill bad">switched off</span><span v-else-if="u.must_change" class="pill warn">chooses a new password</span>
        <template v-if="change && u.yours"><button class="btn" @click="open(u)">Change</button><button v-if="u.name !== state.me.user" class="btn danger" @click="leave(u)">Remove</button></template></li></ul></Panel>
    <Panel title="Groups" note="Owners can do everything. The other groups can be adjusted, and you can add your own."><template v-if="change" #actions><button class="btn" :disabled="!data" @click="openGroup()">Add a group</button></template>
      <ul class="list"><li v-for="g in data?.groups" :key="g.id"><div class="grow" style="min-width: 60%"><strong :translate="g.kind ? 'yes' : 'no'">{{ g.name }}</strong> <span v-if="g.second" class="pill plain">second step</span><p class="tags"><span v-for="x in sum(g.rights)" :key="x" class="pill plain">{{ x }}</span><span v-if="!sum(g.rights).length" class="small dim">only the overview</span></p></div>
        <template v-if="change && g.yours"><button class="btn" @click="openGroup(g)">Change</button><button v-if="!g.kind" class="btn danger" @click="drop('groups/' + g.id, `Remove ${g.name}?`, 'Its members lose what this group allowed.')">Remove</button></template></li></ul></Panel>
    <Panel title="Signed-in browsers"><ul class="list"><li v-for="s in data?.sessions" :key="s.id"><div class="grow" style="min-width: 60%"><strong translate="no">{{ s.user }}</strong> <span class="small dim">from {{ s.address }}, {{ s.current ? "this browser" : "seen " + ago(s.seen) }}</span><p class="small dim break">{{ s.agent }}</p></div><button v-if="change && !s.current" class="btn" @click="drop('sessions/' + s.id, 'Sign this browser out?')">Sign out</button></li></ul></Panel>
    <Panel v-if="data?.tokens.length" title="Tokens"><ul class="list"><li v-for="x in data.tokens" :key="x.id"><div class="grow"><strong translate="no">{{ x.name }}</strong> <span class="small dim">{{ x.user }}</span></div><span class="pill plain">{{ x.scope }}</span><button v-if="change" class="btn danger" @click="drop('tokens/' + x.id, `Remove ${x.name}?`, 'Whatever uses it stops working.')">Remove</button></li></ul></Panel>
    <Panel title="Changes" note="Who changed what, newest first."><p v-if="sure?.altered_at" class="note">This log was altered from outside, from entry {{ sure.altered_at }} on. Somebody may have hidden what they did. Change the passwords, and look at who has access.</p><p v-else-if="sure" class="small dim" style="margin-bottom: 0.6rem">The log is complete. Checksums, of which the system keeps a copy, would show changes to it.</p><div class="scroll log"><table><thead><tr><th>Time</th><th>Who</th><th>From</th><th>Request</th><th class="r">Result</th></tr></thead><tbody><tr v-for="(a, i) in log" :key="i"><td class="nowrap">{{ when(a.time) }}</td><td>{{ a.who }}</td><td class="mono">{{ a.address }}</td><td class="mono break">{{ a.action }}</td><td class="r">{{ a.status }}</td></tr></tbody></table></div></Panel>
    <Modal v-if="user" v-slot="{ close }" :title="user.fresh ? 'Add an account' : user.name" @close="user = null"><form class="stack" @submit.prevent="save(close)">
      <label class="field"><span>User name</span><input v-model="user.name" required maxlength="32" pattern="[A-Za-z0-9._\-]+" autocomplete="off" spellcheck="false" /></label>
      <fieldset class="stack tight"><legend>Groups</legend><label v-for="g in data.groups" :key="g.id" class="check"><input v-model="user.groups" type="checkbox" :value="g.id" :disabled="!g.yours" /><span>{{ g.name }}</span></label></fieldset>
      <label v-if="user.name !== state.me.user" class="field"><span>{{ user.fresh ? "First password" : "New password" }}</span><input v-model="user.password" type="password" :required="user.fresh" minlength="10" autocomplete="new-password" /><small v-if="!user.fresh">Leave it empty to keep the old one. A new one signs the person out everywhere.</small></label>
      <label v-if="user.fresh" class="check"><input v-model="user.must_change" type="checkbox" /><span>The person chooses their own password at the first sign-in</span></label>
      <label v-else-if="user.name !== state.me.user" class="check"><input v-model="user.disabled" type="checkbox" /><span>Switched off: cannot sign in, and tokens do not work</span></label>
      <label v-if="!user.fresh && user.second && user.name !== state.me.user" class="check"><input v-model="user.reset" type="checkbox" /><span>Take the second step away, because the phone or passkey is lost</span></label>
      <button class="btn primary">Save</button></form></Modal>
    <Modal v-if="edit" v-slot="{ close }" :title="edit.id ? edit.name : 'Add a group'" wide @close="edit = null"><form class="stack" @submit.prevent="saveGroup(close)">
      <template v-if="edit.kind !== 'owner'"><label class="field"><span>Name</span><input v-model="edit.name" required maxlength="40" /></label>
      <div class="areas"><label v-for="a in data.areas" :key="a" class="field"><span>{{ names[a] }}</span><select v-model.number="edit.areas[a]"><template v-for="n in [0, 1, 2]" :key="n"><option v-if="word(a, n)" :value="n" :disabled="n > 0 && !can(a, n)">{{ word(a, n) }}</option></template></select><small v-if="about[a]">{{ about[a] }}</small></label></div>
      <fieldset class="stack tight"><legend>Single apps</legend><p class="small dim">On top of what the group may do with all applications.</p>
        <div v-for="(n, a) in edit.apps" :key="a" class="row"><strong class="grow">{{ appName(a) }}</strong><select v-model.number="edit.apps[a]" :aria-label="appName(a)" style="width: auto"><option :value="1">{{ word("apps", 1) }}</option><option :value="2" :disabled="!canApp(a, 2)">{{ word("apps", 2) }}</option></select><button type="button" class="btn" @click="delete edit.apps[a]">Remove</button></div>
        <select v-model="edit.add" aria-label="Add an app" @change="edit.add && (edit.apps[edit.add] = 1); edit.add = ''"><option value="">Add an app…</option><option v-for="a in more" :key="a.id" :value="a.id">{{ a.name }}</option></select></fieldset></template>
      <p v-else class="dim">Owners can always do everything.</p>
      <label class="check"><input v-model="edit.second" type="checkbox" /><span>Members need a passkey or a code from an app to sign in</span></label>
      <button class="btn primary">Save</button></form></Modal></div>
</template>
<style scoped>.tags { display: flex; flex-wrap: wrap; gap: 0.35rem; margin-top: 0.4rem; } .areas { display: grid; gap: 0.9rem; align-items: start; grid-template-columns: repeat(auto-fill, minmax(14rem, 1fr)); } .log { max-height: 26rem; overflow: auto; }</style>
