<script setup>
import { ref, onUnmounted } from "vue";
import { get } from "../lib/api.js";
const u = navigator.userAgent, print = ref(""), trusted = ref(false);
const kind = ref(/iPhone|iPad/.test(u) || (/Macintosh/.test(u) && navigator.maxTouchPoints > 1) ? "ios" : /Android/.test(u) ? "android" : /Windows/.test(u) ? "windows" : /Macintosh/.test(u) ? "mac" : "linux");
const names = { windows: "Windows", mac: "Mac", ios: "iPhone or iPad", android: "Android", linux: "Linux or Firefox" };
const steps = {
  windows: ["Open the downloaded file and choose “Install Certificate”.", "Choose “Current User”, then “Place all certificates in the following store” and “Trusted Root Certification Authorities”.", "Confirm the question, close the browser completely and open it again."],
  mac: ["Open the downloaded file. The Keychain app opens and adds it to “login”.", "Open the entry “NuvoraOS local authority”, unfold “Trust” and choose “Always Trust”.", "Close the browser completely and open it again."],
  ios: ["Open this page in Safari, download the certificate and allow it.", "Open the Settings app, tap “Profile Downloaded” and install it.", "In Settings, go to General, About, Certificate Trust Settings, and switch it on."],
  android: ["Open the Settings app and search for “CA certificate”.", "Choose “Install anyway” and pick the downloaded file.", "Open this page again. Firefox needs its own setting for this."],
  linux: ["Open the certificate settings of the browser and go to “Authorities”.", "Import the downloaded file and allow it for websites."],
};
const to = `https://${location.hostname}${location.pathname}`;
get("health").then((h) => (print.value = h.authority.slice(0, 47))).catch(() => {});
// The request only succeeds once this device trusts the certificate. The answer itself stays hidden.
const look = () => document.visibilityState === "visible" && fetch(`https://${location.hostname}/api/health`, { mode: "no-cors", cache: "no-store" }).then(() => (trusted.value = true)).catch(() => {});
look(); const timer = setInterval(look, 4000); onUnmounted(() => clearInterval(timer));
</script>
<template>
  <main><section class="panel stack">
    <div class="stack tight"><Mark class="mark" /><h1>Secure connection</h1><p class="dim">You sign in over an encrypted connection, so that nobody on the network can read your password.</p></div>
    <template v-if="trusted"><p class="pill good">This device trusts your server.</p><a class="btn primary" :href="to">Continue</a></template>
    <template v-else>
      <p>Your server makes its own certificate. Install it once on each device, and passkeys work as well.</p>
      <a class="btn primary" href="/nuvora-ca.crt" download="nuvora-ca.crt">Download the certificate</a>
      <label class="field"><span>This device</span><select v-model="kind"><option v-for="(n, k) in names" :key="k" :value="k">{{ n }}</option></select></label>
      <ol><li v-for="x in steps[kind]" :key="x">{{ x }}</li></ol>
      <p v-if="print" class="small dim">The screen of the server shows the same fingerprint: <code class="break" translate="no">{{ print }}</code></p>
      <p class="small dim">The certificate can only be used for names and addresses in your own network.</p>
      <a class="btn" :href="to">Continue without it</a><p class="small dim">The browser will warn you. The connection is encrypted, but the browser cannot tell whether it is really your server.</p>
    </template>
  </section></main>
</template>
<style scoped>main { min-height: 100dvh; display: grid; place-items: center; padding: 1rem; } section { width: min(32rem, 100%); } .mark { width: 3.6rem; margin-bottom: 0.4rem; } ol { padding-inline-start: 1.2rem; display: grid; gap: 0.5rem; } .btn { justify-content: center; }</style>
