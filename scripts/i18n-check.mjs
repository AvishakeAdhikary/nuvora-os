// Checks that every language has every text, with the same placeholders: node scripts/i18n-check.mjs
import fs from "node:fs";
import { all } from "./i18n-keys.mjs";
const dir = new URL("../dashboard/src/lang/", import.meta.url), want = new Set(all);
const slots = (s) => (s.match(/\{\d+\}/g) || []).sort().join();
let bad = 0;
for (const f of fs.readdirSync(dir)) {
  const d = JSON.parse(fs.readFileSync(new URL(f, dir), "utf8"));
  const missing = all.filter((k) => !d[k]), broken = Object.keys(d).filter((k) => slots(k) !== slots(d[k])), old = Object.keys(d).filter((k) => !want.has(k) && !/^\{0\} (d \{1\} )?h$/.test(k));
  console.log(`${missing.length + broken.length ? "FAIL" : "PASS"}  ${f}: ${Object.keys(d).length} texts, ${missing.length} missing, ${broken.length} with other placeholders, ${old.length} no longer used`);
  for (const k of [...missing, ...broken].slice(0, 20)) console.log("      " + k);
  bad += missing.length + broken.length;
}
process.exit(bad ? 1 : 0);
