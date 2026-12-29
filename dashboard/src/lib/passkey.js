// Passkeys: the server speaks base64, the browser wants bytes.
import { post } from "./api.js";
const bytes = (s) => Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
const text = (b) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const list = (l) => (l || []).map((c) => ({ ...c, id: bytes(c.id) }));
/** Browsers offer passkeys only over HTTPS and with a name instead of a numeric address. */
export const possible = () => !!window.PublicKeyCredential && window.isSecureContext && !/^[\d.]+$|^\[/.test(location.hostname);
/** Closing the browser's own window is not a fault. Returns undefined then. */
async function ask(f) {
  try { return await f(); } catch (e) {
    if (["NotAllowedError", "AbortError"].includes(e.name)) return undefined;
    if (e.name === "InvalidStateError") throw new Error("This device already has a passkey for your account.");
    throw e;
  }
}
export async function create(name) {
  const { id, options } = await post("passkeys/start"), k = options.publicKey;
  const c = await ask(() => navigator.credentials.create({ publicKey: { ...k, challenge: bytes(k.challenge), user: { ...k.user, id: bytes(k.user.id) }, excludeCredentials: list(k.excludeCredentials) } }));
  if (!c) return false;
  await post("passkeys", { id, name, credential: { id: c.id, rawId: text(c.rawId), type: c.type, response: { attestationObject: text(c.response.attestationObject), clientDataJSON: text(c.response.clientDataJSON) } } });
  return true;
}
/** Show a passkey: to sign in, or to confirm. */
export async function show(start, finish) {
  const { id, options } = await post(start), k = options.publicKey;
  const c = await ask(() => navigator.credentials.get({ publicKey: { ...k, challenge: bytes(k.challenge), allowCredentials: list(k.allowCredentials) } }));
  if (!c) return false;
  const r = c.response;
  await post(finish, { id, credential: { id: c.id, rawId: text(c.rawId), type: c.type, response: { authenticatorData: text(r.authenticatorData), clientDataJSON: text(r.clientDataJSON), signature: text(r.signature), userHandle: r.userHandle ? text(r.userHandle) : null } } });
  return true;
}
