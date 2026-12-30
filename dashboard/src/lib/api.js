// The only way the dashboard talks to the server.
import { toast, state } from "./store.js";
import { sure } from "./sure.js";

export class ApiError extends Error {
  constructor(status, message) { super(message); this.status = status; }
}
export async function api(method, path, body, opt = {}) {
  const raw = body instanceof Blob || body instanceof ArrayBuffer, who = state.me;
  let r;
  try {
    r = await fetch("/api/" + path, {
      method, signal: opt.signal,
      headers: body === undefined || raw ? {} : { "content-type": "application/json" },
      body: body === undefined ? undefined : raw ? body : JSON.stringify(body),
    });
  } catch (e) {
    if (e.name === "AbortError") throw e;
    throw new ApiError(0, "The server does not answer. Check that it is on and connected.");
  }
  const json = r.headers.get("content-type")?.includes("json");
  const v = json ? await r.json() : opt.text === false ? r : await r.text();
  if (r.ok) return v;
  // Only for the session that asked: after signing out and in again, a late answer must not end the new one.
  if (r.status === 401 && state.me?.user && state.me === who) state.me = { ...state.me, user: null };
  // The server wants to know that it is still the same person. Afterwards the request runs again.
  if (v?.confirm && !opt.again) {
    if (await sure()) return api(method, path, body, { ...opt, again: true });
    throw new ApiError(r.status, "Nothing was changed.");
  }
  if (v?.https) { state.plain = true; throw new ApiError(r.status, ""); }
  const e = new ApiError(r.status, v?.error || `The server answered with an error (${r.status}).`);
  e.more = v;
  throw e;
}
export const get = (p, o) => api("GET", p, undefined, o);
export const post = (p, b = {}, o) => api("POST", p, b, o);
export const put = (p, b, o) => api("PUT", p, b, o);
export const del = (p) => api("DELETE", p);

/** Run a change and tell the owner how it went. Returns undefined when it failed. */
export async function act(work, done) {
  try {
    const v = await work();
    if (done) toast(done);
    return v ?? true;
  } catch (e) {
    toast(e.message, "bad");
  }
}
/** Send a file with progress, which fetch cannot report. */
export function upload(method, path, file, progress) {
  return new Promise((ok, no) => {
    const x = new XMLHttpRequest();
    x.open(method, "/api/" + path);
    x.upload.onprogress = (e) => progress?.(e.total ? e.loaded / e.total : 0);
    x.onerror = () => no(new ApiError(0, "The upload was cut off."));
    x.onload = () => {
      let v = {};
      try { v = JSON.parse(x.responseText); } catch { /* not JSON */ }
      x.status < 300 ? ok(v) : no(new ApiError(x.status, v.error || `Upload failed (${x.status}).`));
    };
    x.send(file);
  });
}
