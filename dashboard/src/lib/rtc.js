// Direct share: a WebRTC data channel between two browsers. The server passes on setup messages only.
import { reactive } from "vue";
const CHUNK = 64 * 1024;

export function room(code, host) {
  const s = reactive({ state: "waiting", items: [], error: "" });
  const pc = new RTCPeerConnection({ iceServers: [] });
  const ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/share/join/${encodeURIComponent(code)}`);
  const say = (kind, v) => ws.readyState === 1 && ws.send(JSON.stringify({ kind, v }));
  let ch, incoming, queue = Promise.resolve(), early = [];
  const fail = (m) => { if (s.state !== "closed") { s.error = m; s.state = "closed"; } };
  function use(c) {
    ch = c; ch.binaryType = "arraybuffer"; ch.bufferedAmountLowThreshold = 1 << 20;
    ch.onopen = () => (s.state = "open");
    ch.onclose = () => fail("The other browser left.");
    ch.onmessage = ({ data }) => {
      if (typeof data === "string") {
        const m = JSON.parse(data);
        if (m.text != null) return void s.items.unshift({ dir: "in", text: m.text });
        s.items.unshift({ dir: "in", name: m.name, size: m.size, got: 0, url: "" });
        incoming = { item: s.items[0], parts: [], type: m.type };
        if (!m.size) finish();
      } else if (incoming) {
        incoming.parts.push(data); incoming.item.got += data.byteLength;
        if (incoming.item.got >= incoming.item.size) finish();
      }
    };
  }
  function finish() { incoming.item.url = URL.createObjectURL(new Blob(incoming.parts, { type: "application/octet-stream" })); incoming = null; }
  pc.onicecandidate = (e) => e.candidate && say("ice", e.candidate);
  pc.onconnectionstatechange = () => pc.connectionState === "failed" && fail("The two browsers could not reach each other. Both have to be on the same network.");
  pc.ondatachannel = (e) => use(e.channel);
  ws.onmessage = async ({ data }) => {
    const { kind, v } = JSON.parse(data);
    if (kind === "joined" && host && !ch) { use(pc.createDataChannel("files")); await pc.setLocalDescription(); say("sdp", pc.localDescription); }
    if (kind === "sdp") { await pc.setRemoteDescription(v); for (const c of early) await pc.addIceCandidate(c); early = []; if (v.type === "offer") { await pc.setLocalDescription(); say("sdp", pc.localDescription); } }
    if (kind === "ice") { if (pc.remoteDescription) await pc.addIceCandidate(v); else early.push(v); }
  };
  ws.onclose = () => s.state === "waiting" && fail("This share is no longer open.");
  s.send = (file) => (queue = queue.then(async () => {
    s.items.unshift({ dir: "out", name: file.name, size: file.size, got: 0 });
    const item = s.items[0];
    ch.send(JSON.stringify({ name: file.name, size: file.size }));
    for (let at = 0; at < file.size; at += CHUNK) {
      if (ch.readyState !== "open") return;
      if (ch.bufferedAmount > 8 << 20) await new Promise((r) => { ch.onbufferedamountlow = r; });
      ch.send(await file.slice(at, at + CHUNK).arrayBuffer());
      item.got = Math.min(file.size, at + CHUNK);
    }
  }));
  s.text = (t) => { ch.send(JSON.stringify({ text: t })); s.items.unshift({ dir: "out", text: t }); };
  s.close = () => { s.state = "closed"; ch?.close(); pc.close(); ws.close(); };
  return s;
}
