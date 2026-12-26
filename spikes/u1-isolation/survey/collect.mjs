// Collects openly licensed Postman collections from public GitHub repositories.
// Uses only the unauthenticated search API (max 10 calls a minute) and codeload tarballs.
// Tarballs are parsed in memory; nothing from them is ever executed.
import { gunzipSync } from "node:zlib";
import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync, existsSync, readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const out = join(here, "corpus");
mkdirSync(out, { recursive: true });
const UA = { "User-Agent": "corpus-survey", Accept: "application/vnd.github+json" };
const LICENCES = ["mit", "apache-2.0", "bsd-3-clause", "bsd-2-clause", "cc0-1.0", "unlicense", "isc", "mpl-2.0", "cc-by-4.0"];
const MAX_REPO_KB = process.argv[3] === "targeted" ? 10_000 : 30_000;
const MAX_TAR = 200 * 1024 * 1024;
const MAX_REPOS = Number(process.argv[2] ?? 260);
const BATCH = process.argv[3] ?? "general"; // "general" or "targeted"
const PER_REPO = 5; // no single repository may dominate the sample
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function search(q, page = 1) {
  const url = `https://api.github.com/search/repositories?per_page=100&page=${page}&sort=stars&q=${encodeURIComponent(q)}`;
  for (let i = 0; i < 4; i++) {
    const r = await fetch(url, { headers: UA });
    if (r.ok) return (await r.json()).items ?? [];
    const reset = Number(r.headers.get("x-ratelimit-reset") ?? 0) * 1000 - Date.now();
    console.error("search", r.status, "waiting");
    await sleep(Math.min(Math.max(reset, 10_000), 70_000));
  }
  return [];
}

// Minimal tar reader: yields regular files, understands pax "path" and GNU long names.
function* tarFiles(buf) {
  let off = 0, longName = null, commit = null;
  while (off + 512 <= buf.length) {
    const h = buf.subarray(off, off + 512);
    if (h[0] === 0) break;
    const str = (a, b) => h.subarray(a, b).toString("utf8").replace(/\0.*$/s, "");
    const size = parseInt(str(124, 136).trim() || "0", 8);
    if (!Number.isFinite(size) || size < 0) return;
    const type = String.fromCharCode(h[156]);
    const body = buf.subarray(off + 512, off + 512 + size);
    off += 512 + Math.ceil(size / 512) * 512;
    if (type === "g") { commit = /comment=([0-9a-f]{40})/.exec(body.toString())?.[1] ?? null; continue; }
    if (type === "x") { longName = /\d+ path=(.*)\n/.exec(body.toString())?.[1] ?? null; continue; }
    if (type === "L") { longName = body.toString().replace(/\0.*$/s, ""); continue; }
    const prefix = str(345, 500);
    const name = longName ?? (prefix ? prefix + "/" + str(0, 100) : str(0, 100));
    longName = null;
    if (type === "0" || type === "\0") yield { name, body, commit };
  }
}

function asCollection(body) {
  if (body.length > 25 * 1024 * 1024) return null;
  const head = body.subarray(0, 4096).toString("utf8") + body.subarray(Math.max(0, body.length - 4096)).toString("utf8");
  const text = body.toString("utf8");
  if (!/schema\.(getpostman|postman)\.com\/(json\/)?collection|schema\.getpostman\.com|schema\.postman\.com/.test(head) && !/schema\.(getpostman|postman)\.com/.test(text)) return null;
  try {
    let j = JSON.parse(text.replace(/^\uFEFF/, ""));
    if (j && j.collection && j.collection.info) j = j.collection;
    if (!j || !j.info || !Array.isArray(j.item)) return null;
    if (!/collection\/v2/.test(String(j.info.schema))) return null;
    return j;
  } catch { return null; }
}

const queries = [];
for (const l of LICENCES) {
  queries.push(`topic:postman-collection license:${l}`);
  queries.push(`topic:postman license:${l}`);
}
for (const l of ["mit", "apache-2.0", "bsd-3-clause", "cc0-1.0"]) queries.push(`"postman collection" in:name,description,readme license:${l}`);
queries.push(`postman tests in:name,description license:mit`, `newman in:name,description license:mit`, `newman in:name,description license:apache-2.0`);

if (BATCH === "targeted") {
  // Repositories that are more likely to hold real test scripts and Visualize templates.
  queries.length = 0;
  queries.push("postman visualizer", "postman visualize chart", "topic:postman-visualizer", "topic:postman-tests",
    "topic:postman-scripts", "topic:newman", "topic:postman topic:api-testing", "topic:postman topic:automation",
    "postman pre-request script", "postman scripts examples", "postman examples in:name", "postman collections in:name");
}
const repoFile = join(here, BATCH === "targeted" ? "repos-targeted.json" : "repos.json");
let repos;
if (existsSync(repoFile)) repos = JSON.parse(readFileSync(repoFile, "utf8"));
else {
  const seen = new Map();
  for (const q of queries) {
    const items = await search(q);
    for (const r of items) {
      if (r.fork || seen.has(r.full_name)) continue;
      const lic = r.license?.spdx_id;
      if (!lic || !LICENCES.includes(lic.toLowerCase())) continue;
      seen.set(r.full_name, { repo: r.full_name, licence: lic, sizeKb: r.size, stars: r.stargazers_count, query: q });
    }
    console.log(q, items.length, "total", seen.size);
    await sleep(6500);
  }
  repos = [...seen.values()];
  writeFileSync(repoFile, JSON.stringify(repos, null, 1));
}

const indexFile = join(here, "index.json");
const index = BATCH === "targeted" && existsSync(indexFile) ? JSON.parse(readFileSync(indexFile, "utf8")).filter((e) => e.batch !== "targeted") : [];
const hashes = new Set(index.map((e) => e.sha256)), names = new Set(index.map((e) => e.postmanId).filter(Boolean));
if (BATCH === "targeted") {
  const old = new Set(JSON.parse(readFileSync(join(here, "repos.json"), "utf8")).map((r) => r.repo));
  repos = repos.filter((r) => !old.has(r.repo));
}
const log = { tried: 0, tooBig: 0, failed: 0, none: 0, withCollections: 0 };
// Interleave the queries so that one licence or topic does not fill the sample.
const byQ = new Map();
for (const r of repos) { if (!byQ.has(r.query)) byQ.set(r.query, []); byQ.get(r.query).push(r); }
const order = [];
for (let i = 0; order.length < repos.length; i++) for (const l of byQ.values()) if (l[i]) order.push(l[i]);

for (const r of order) {
  if (log.tried >= MAX_REPOS) break;
  if (r.sizeKb > MAX_REPO_KB) { log.tooBig++; continue; }
  log.tried++;
  try {
    const res = await fetch(`https://codeload.github.com/${r.repo}/tar.gz/HEAD`, { headers: { "User-Agent": "corpus-survey" }, signal: AbortSignal.timeout(60_000) });
    if (!res.ok) { log.failed++; continue; }
    const tar = gunzipSync(Buffer.from(await res.arrayBuffer()), { maxOutputLength: MAX_TAR });
    let n = 0;
    for (const f of tarFiles(tar)) {
      if (!/\.json$/i.test(f.name) || /\/node_modules\//.test(f.name)) continue;
      const c = asCollection(f.body);
      if (!c) continue;
      const hash = createHash("sha256").update(f.body).digest("hex");
      const id = c.info._postman_id ?? hash;
      if (hashes.has(hash) || names.has(id)) continue; // same collection copied elsewhere
      hashes.add(hash); names.add(id);
      if (++n > PER_REPO) continue;
      const file = hash.slice(0, 16) + ".json";
      writeFileSync(join(out, file), f.body);
      index.push({ file, batch: BATCH, postmanId: id, repo: r.repo, licence: r.licence, stars: r.stars, commit: f.commit, path: f.name.split("/").slice(1).join("/"), sha256: hash, bytes: f.body.length });
    }
    if (n) log.withCollections++; else log.none++;
  } catch (e) { log.failed++; console.error(r.repo, e.message); }
  if (log.tried % 20 === 0) { console.log(JSON.stringify(log), "collections", index.length); writeFileSync(indexFile, JSON.stringify(index, null, 1)); }
  await sleep(400);
}
writeFileSync(indexFile, JSON.stringify(index, null, 1));
writeFileSync(join(here, `collect-log-${BATCH}.json`), JSON.stringify(log));
console.log("done", JSON.stringify(log), "collections", index.length);
