<script setup>
// The owner's wake words: which, how easily they are heard, and what a voice of the house sounds like.
import { reactive, ref, watch } from "vue";
import { useLoad } from "../lib/store.js";
import { act, post } from "../lib/api.js";
import { ago } from "../lib/format.js";
const { data: w, load } = useLoad("voice/wake", 5), f = reactive({ wake: "", wake_words: "", wake_level: "" }), recording = ref("");
let filled = false;
watch(w, (v) => { if (v?.settings && !filled) { filled = true; Object.assign(f, v.settings); } });
const save = () => act(() => post("apps/voice/settings", { settings: { ...f } }), "Saved. The voice assistant restarts and learns new words. This can take several minutes.").then(load);
async function teach(word) { recording.value = word; await act(() => post("voice/wake/teach", { word }), "Learned"); recording.value = ""; load(); }
const forget = (word) => act(() => post("voice/wake/forget", { word }), "Forgotten").then(load);
const levels = { strict: "Strict: hardly ever by mistake", normal: "Normal", easy: "Easy: also from far away, more often by mistake" };
const built = { okay_nabu: "Okay Nabu", hey_jarvis: "Hey Jarvis", hey_home_assistant: "Hey Home Assistant", okay_computer: "Okay Computer", hey_mycroft: "Hey Mycroft", alexa: "Alexa" };
</script>
<template>
  <Panel v-if="w?.installed" title="Wake words" note="They are recognised on this server. Nothing is recorded or sent before one is heard."><p v-if="!w.running" class="note">The voice assistant is not running.</p>
    <form class="stack" @submit.prevent="save"><label class="field"><span>Your own wake words</span><input v-model="f.wake_words" placeholder="Hey Nuvora, শোনো বন্ধু" maxlength="300" /><small>Up to eight, with commas between them, in English, Hindi or Bengali. Two or three words work best.</small></label>
      <div class="grid"><label class="field"><span>How easily they are heard</span><select v-model="f.wake_level"><option v-for="(n, l) in levels" :key="l" :value="l">{{ n }}</option></select></label><label class="field"><span>Built-in wake word</span><select v-model="f.wake"><option v-for="(n, l) in built" :key="l" :value="l" translate="no">{{ n }}</option><option value="none">None, only my own</option></select></label></div><button class="btn primary" style="justify-self: end">Save</button></form>
    <template v-if="w.words?.length"><ul class="list" style="margin-top: 1rem"><li v-for="x in w.words" :key="x.word"><strong class="grow" translate="no">{{ x.word }}</strong><span class="pill" :class="{ good: x.own }">{{ x.own ? "knows your voice" : "learned from the built-in voices" }}</span><button class="btn" :disabled="!!recording || !w.running" @click="teach(x.word)">{{ recording === x.word ? "Say it now…" : x.own ? "Record again" : "Teach my voice" }}</button><button v-if="x.own" class="btn" @click="forget(x.word)">Forget</button></li></ul>
      <p class="small dim" style="margin-top: 0.8rem">Teaching makes a word much more reliable. Press the button, then say it once near the microphone. Only the order of the sounds is kept, not the recording.</p><p class="small dim">{{ w.listening ? "Listening." : "Not listening: no microphone, or the words are still being learned." }} {{ w.practising ? "Still practising new words, so it hears them better in a few minutes." : "" }} <template v-if="w.last">Last heard: <span translate="no">{{ w.last.word }}</span>, <span>{{ ago(w.last.at) }}</span></template></p></template><p v-if="w.error" class="note">{{ w.error }}</p></Panel>
</template>
