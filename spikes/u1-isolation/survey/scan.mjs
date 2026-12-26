// Counts script features in the collected collections. Scripts are parsed, never executed.
import { readFileSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "acorn";
import { full } from "acorn-walk";

const here = dirname(fileURLToPath(import.meta.url));
const index = JSON.parse(readFileSync(join(here, "index.json"), "utf8"));
const CDN = /<(?:script|link)\b[^>]*?\b(?:src|href)\s*=\s*\\?["']?\s*(?:https?:)?\/\/([^\/"'\s>\\]+)/gi;

function* scripts(node, path = [], depth = 0) {
  if (!node || typeof node !== "object" || depth > 60) return;
  for (const ev of Array.isArray(node.event) ? node.event : []) {
    const x = ev?.script?.exec;
    const text = Array.isArray(x) ? x.join("\n") : typeof x === "string" ? x : "";
    if (text.trim()) yield { listen: ev.listen, text, where: path.join(" / ") };
  }
  for (const it of Array.isArray(node.item) ? node.item : []) yield* scripts(it, [...path, String(it?.name ?? "")], depth + 1);
}

const name = (n) => (n?.type === "Identifier" ? n.name : null);
const prop = (n) => n?.type === "MemberExpression"
  ? (n.computed ? (n.property.type === "Literal" ? String(n.property.value) : null) : name(n.property)) : null;
const dotted = (n) => {
  if (n?.type === "Identifier") return n.name;
  if (n?.type === "ChainExpression") return dotted(n.expression);
  if (n?.type === "MemberExpression") { const o = dotted(n.object), p = prop(n); return o && p ? `${o}.${p}` : null; }
  return null;
};

function parseScript(text) {
  // The sandbox wraps scripts in an async function, so top-level await and return are legal.
  const o = { ecmaVersion: "latest", allowReturnOutsideFunction: true, allowAwaitOutsideFunction: true, allowHashBang: true };
  try { return parse(text, { ...o, sourceType: "script" }); } catch { try { return parse(text, { ...o, sourceType: "module" }); } catch { return null; } }
}

function features(text) {
  const f = new Set(), libs = new Set(), hosts = new Set();
  const ast = parseScript(text);
  if (!ast) {
    // Does not parse (also in Postman). Fall back to text, marked separately.
    f.add("(does not parse)");
    if (/\bIntl\s*\./.test(text)) f.add("Intl.*");
    if (/\.toLocale\w+\s*\(/.test(text)) f.add("toLocale* any");
    if (/\bcrypto\s*\.\s*subtle/.test(text)) f.add("crypto.subtle");
    if (/RegExp\s*\.\s*\$[1-9]/.test(text)) f.add("RegExp.$1");
    if (/\bpm\s*\.\s*require\s*\(/.test(text)) f.add("pm.require");
    if (/\bpm\s*\.\s*vault\b/.test(text)) f.add("pm.vault");
    if (/\bpm\s*\.\s*visualizer\s*\.\s*set/.test(text)) f.add("pm.visualizer.set");
  } else {
    full(ast, (n) => {
      if (n.type === "MemberExpression") {
        const d = dotted(n), p = prop(n);
        if (d === "RegExp.$1" || (name(n.object) === "RegExp" && /^(\$[1-9&_`'+]|lastMatch|lastParen|leftContext|rightContext|input)$/.test(p ?? ""))) f.add("RegExp.$1");
        if (d && /^((globalThis|window|self|global)\.)?Intl\./.test(d)) f.add("Intl.*");
        if (d && /(^|\.)crypto\.subtle(\.|$)/.test(d)) f.add("crypto.subtle");
        if (d && /^pm\.vault\b/.test(d)) f.add("pm.vault");
        if (d && /^(postman)\./.test(d)) f.add("legacy postman.*");
        if (d === "pm.iterationData" || d?.startsWith("pm.iterationData.")) f.add("pm.iterationData");
        for (const u of ["runRequest", "datasets", "message", "mock", "state"]) if (d === `pm.${u}` || d === `pm.execution.${u}`) f.add(`pm …${u}`);
      }
      if (n.type === "CallExpression" || n.type === "NewExpression") {
        const d = dotted(n.callee), p = prop(n.callee);
        if (p && /^toLocale(Date|Time)?String$/.test(p)) {
          f.add("toLocale* any");
          f.add(n.arguments.length ? "toLocale* with locale or options" : "toLocale* without arguments");
        }
        if (p === "toLocaleUpperCase" || p === "toLocaleLowerCase") f.add("toLocaleUpper/LowerCase");
        if (p === "localeCompare") f.add("localeCompare");
        if (d === "pm.require") { f.add("pm.require"); libs.add("pm.require:" + String(n.arguments[0]?.value ?? "?")); }
        if (d === "require") { f.add("require()"); libs.add(String(n.arguments[0]?.value ?? "?")); }
        if (d === "eval" || d === "Function") f.add("eval / Function");
        if (d === "pm.sendRequest") f.add("pm.sendRequest");
        if (d === "pm.visualizer.set") f.add("pm.visualizer.set");
        if (d === "fetch") f.add("fetch");
        if (d && /^(pm\.execution|postman)\.setNextRequest$/.test(d)) f.add("setNextRequest");
      }
      if (n.type === "ImportExpression") f.add("import()");
      if (n.type === "Identifier" && ["CryptoJS", "cheerio", "tv4", "xml2Json", "structuredClone"].includes(n.name)) f.add(`global ${n.name}`);
      if (n.type === "Literal" && n.regex && /\(\?<[=!]/.test(n.regex.pattern)) f.add("regex lookbehind");
    });
  }
  if (f.has("pm.visualizer.set")) {
    for (const m of text.matchAll(CDN)) hosts.add(m[1].toLowerCase());
    if (hosts.size) f.add("Visualize with library from a CDN");
  }
  return { f, libs, hosts };
}

// Self-test: every watched feature must be found in code and ignored in comments and strings.
const POSITIVE = {
  "Intl.*": "new Intl.NumberFormat('id-ID').format(1)", "toLocale* any": "new Date().toLocaleDateString('en-US')",
  "crypto.subtle": "await crypto.subtle.digest('SHA-256', d)", "RegExp.$1": "/(a)/.test(s); x = RegExp.$1",
  "pm.require": "const j = pm.require('npm:jsrsasign@11.1.0')", "pm.vault": "await pm.vault.get('k')",
  "Visualize with library from a CDN": "const t = `<script src=\"https://cdnjs.cloudflare.com/c.js\"></script>`; pm.visualizer.set(t, {})",
};
for (const [k, code] of Object.entries(POSITIVE)) {
  if (!features(code).f.has(k)) throw new Error("detector misses " + k);
  if (features("// " + code.replaceAll("\n", " ") + "\nlet a = 1;").f.has(k)) throw new Error("detector counts a comment for " + k);
}
const batch = process.argv[2] ?? "general";
const all = index.filter((e) => batch === "all" || (e.batch ?? "general") === batch);

const perCollection = new Map(), perScript = new Map(), libs = new Map(), hosts = new Map(), hits = {};
const bump = (m, k) => m.set(k, (m.get(k) ?? 0) + 1);
const WATCH = ["Intl.*", "toLocale* any", "crypto.subtle", "RegExp.$1", "pm.require", "pm.vault", "Visualize with library from a CDN"];
let scripted = 0, total = 0, bad = 0;
const reposScripted = new Set(), perRepo = new Map(), licences = new Map();
for (const e of all) {
  let c;
  try { c = JSON.parse(readFileSync(join(here, "corpus", e.file), "utf8").replace(/^\uFEFF/, "")); } catch { bad++; continue; }
  if (c.collection?.info) c = c.collection;
  bump(licences, e.licence);
  const seen = new Set(), l = new Set(), h = new Set();
  let n = 0;
  for (const s of scripts(c)) {
    n++; total++;
    const r = features(s.text);
    for (const k of r.f) {
      seen.add(k); bump(perScript, k);
      if (WATCH.includes(k)) (hits[k] ??= []).push({ repo: e.repo, path: e.path, request: s.where, listen: s.listen });
    }
    r.libs.forEach((x) => l.add(x)); r.hosts.forEach((x) => h.add(x));
  }
  e.scripts = n;
  if (n) { scripted++; reposScripted.add(e.repo); }
  for (const k of seen) { bump(perCollection, k); if (!perRepo.has(k)) perRepo.set(k, new Set()); perRepo.get(k).add(e.repo); }
  l.forEach((x) => bump(libs, x)); h.forEach((x) => bump(hosts, x));
}
const sorted = (m) => [...m].sort((a, b) => b[1] - a[1]);
const table = sorted(perCollection).map(([k, v]) => ({ feature: k, collections: v, pctOfScripted: +(100 * v / scripted).toFixed(1), repos: perRepo.get(k).size, scripts: perScript.get(k) }));
for (const w of WATCH) if (!perCollection.has(w)) table.push({ feature: w, collections: 0, pctOfScripted: 0, repos: 0, scripts: 0 });
const result = { batch, collections: all.length - bad, unreadable: bad, repos: new Set(all.map((e) => e.repo)).size, withScripts: scripted, reposWithScripts: reposScripted.size, scripts: total, licences: Object.fromEntries(sorted(licences)), table, require: sorted(libs), cdnHosts: sorted(hosts), hits };
writeFileSync(join(here, `scan-${batch}.json`), JSON.stringify(result, null, 1));
writeFileSync(join(here, "index.json"), JSON.stringify(index, null, 1));
const { hits: _, ...show } = result;
console.log(JSON.stringify({ ...show, table: undefined }, null, 0)); console.table(table);
