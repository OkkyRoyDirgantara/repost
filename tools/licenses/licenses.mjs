// Makes crates/app/assets/licenses.json: the licences of everything that the app is made of and
// that others wrote (NFR-08). Settings > About shows it.
//
//   node tools/licenses/licenses.mjs
//
// Run it again after every change of Cargo.lock; a test of api-app compares the hash. It needs the
// sources of all crates (`cargo fetch`) and no network. It stops when a licence text is missing.

import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
const TARGETS = [
  'aarch64-apple-darwin',
  'x86_64-apple-darwin',
  'aarch64-pc-windows-msvc',
  'x86_64-pc-windows-msvc',
  'aarch64-unknown-linux-gnu',
  'x86_64-unknown-linux-gnu',
]
const PROGRAMS = ['desktop', 'script-host', 'web-host']
const FILE = /^(licen[cs]e|copying|notice|unlicense|copyright)/i

const read = (path) => readFileSync(path, 'utf8').replace(/\r/g, '').replace(/^\uFEFF?\n*/, '').trimEnd()
const stop = (why) => {
  console.error(why)
  process.exit(1)
}

/** Crates that the programs contain, for all systems. Those of build scripts and tests are not in it. */
function crates() {
  const found = new Map()
  const all = new Map()
  for (const target of TARGETS) {
    const args = ['metadata', '--format-version', '1', '--locked', '--offline', '--filter-platform', target]
    const options = { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] }
    const metadata = JSON.parse(execFileSync('cargo', args, options))
    const packages = new Map(metadata.packages.map((p) => [p.id, p]))
    for (const p of metadata.packages) all.set(p.id, p)
    const nodes = new Map(metadata.resolve.nodes.map((n) => [n.id, n]))
    const open = metadata.packages.filter((p) => !p.source && PROGRAMS.includes(p.name)).map((p) => p.id)
    const seen = new Set(open)
    while (open.length > 0) {
      for (const dep of nodes.get(open.pop()).deps) {
        if (seen.has(dep.pkg) || !dep.dep_kinds.some((kind) => kind.kind === null)) continue
        seen.add(dep.pkg)
        open.push(dep.pkg)
      }
    }
    for (const id of seen) {
      const p = packages.get(id)
      if (p.source || p.manifest_path.includes('/vendor/')) found.set(id, p)
    }
  }
  return { crates: [...found.values()], all: [...all.values()] }
}

const files = (p) => {
  const folder = dirname(p.manifest_path)
  return readdirSync(folder)
    .filter((name) => FILE.test(name) && statSync(join(folder, name)).isFile())
    .sort()
    .map((name) => ({ name, text: read(join(folder, name)) }))
    .filter((file) => file.text !== '')
}

/** With a choice of licences the app takes MIT, whose text is the shortest. Notices always count. */
function chosen(p, found) {
  const licence = p.license ?? ''
  const isChoice = / OR |\//.test(licence) && !/ AND /.test(licence)
  const mit = found.filter((file) => /mit/i.test(file.name))
  if (!isChoice || mit.length === 0) return found
  return found.filter((file) => /mit|notice|copyright/i.test(file.name))
}

const MIT = `Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`

const { crates: found, all } = crates()
const same = (a, b) => a && b && a.replace(/\.git$/, '') === b.replace(/\.git$/, '')
/** The text of a licence as another crate has it, for licences whose text names nobody. */
const standard = (licence, start) => {
  for (const p of all.filter((p) => p.license === licence)) {
    const file = files(p).find((file) => start.test(file.text))
    if (file) return file.text
  }
  return null
}

/** For a crate without a licence file. Its Cargo.toml still names the licence and the authors. */
function substitute(p) {
  const relative = all.find((other) => same(other.repository, p.repository) && files(other).length > 0)
  if (relative) return chosen(p, files(relative)).map((file) => file.text)
  const authors = p.authors.length > 0 ? p.authors.join(', ') : `the authors of ${p.name}`
  const note = `The package has no licence file. Its description names the licence ${p.license}`
  if (/\bMIT\b/.test(p.license)) return [`${note}.\n\nCopyright (c) ${authors}\n\n${MIT}`]
  const others = {
    'Apache-2.0': standard('Apache-2.0', /^\s*Apache License\s+Version 2\.0/),
    'BSL-1.0': standard('BSL-1.0', /Boost Software License/),
    'BSD-3-Clause': standard('BSD-3-Clause', /Redistribution and use/)?.replace(/^.*?(?=Redistribution)/s, ''),
    // Asks for nothing.
    'CC0-1.0': 'https://creativecommons.org/publicdomain/zero/1.0/legalcode',
  }
  const text = others[p.license]
  if (!text) stop(`${p.name} ${p.version}: there is no licence text for ${p.license}`)
  return [`${note}, by ${authors}.\n\n${text}`]
}

const texts = []
const places = new Map()
/** The place of a text in the list. Texts that differ only in their line breaks are one. */
function place(text) {
  const key = text.replace(/\s+/g, ' ')
  if (!places.has(key)) {
    places.set(key, texts.length)
    texts.push(text)
  }
  return places.get(key)
}

const entries = []
const add = (group, name, version, licence, link, all) =>
  entries.push({ group, name, version, licence, link, texts: [...new Set(all.map(place))] })
const own = (path) => read(join(root, path))
const crate = (name) => all.find((p) => p.name === name) ?? stop(`There is no crate ${name} any more`)
const inside = (name, path) => read(join(dirname(crate(name).manifest_path), path))

const fonts = 'crates/ui-kit/assets/licenses/'
add('Fonts and icons', 'Inter', '', 'OFL-1.1', 'https://github.com/rsms/inter', [own(`${fonts}Inter-OFL.txt`)])
add('Fonts and icons', 'JetBrains Mono', '', 'OFL-1.1', 'https://github.com/JetBrains/JetBrainsMono', [
  own(`${fonts}JetBrainsMono-OFL.txt`),
])
add('Fonts and icons', 'Lucide', '', 'ISC', 'https://github.com/lucide-icons/lucide', [own(`${fonts}Lucide-ISC.txt`)])

const openssl = crate('openssl-src').version.split('+')[1]
add('Libraries', 'OpenSSL', openssl, 'Apache-2.0', 'https://www.openssl.org', [
  inside('openssl-src', 'openssl/LICENSE.txt'),
])
add('Libraries', 'SQLite', '', 'Public domain', 'https://www.sqlite.org/copyright.html', [
  'SQLite is in the public domain and does not require a licence.\n\nhttps://www.sqlite.org/copyright.html',
])
add('Libraries', 'Zstandard', crate('zstd-sys').version.split('zstd.')[1], 'BSD-3-Clause', 'https://github.com/facebook/zstd', [
  inside('zstd-sys', 'zstd/LICENSE'),
])
add('Libraries', 'Public Suffix List', '', 'MPL-2.0', 'https://publicsuffix.org/list/', [
  'The list is subject to the terms of the Mozilla Public License, v. 2.0. A copy of the licence is at ' +
    'https://mozilla.org/MPL/2.0/. The list itself is at https://publicsuffix.org/list/public_suffix_list.dat ' +
    'and https://github.com/publicsuffix/list. It is part of the crate psl and of the script sandbox.',
])
add('Libraries', 'Sublime Text packages', '', 'Permissive', 'https://github.com/sublimehq/Packages', [
  'The syntax definitions in the crate syntect come from these packages.\n\n' +
    'Permission to copy, use, modify, sell and distribute this software is granted. This software is ' +
    'provided "as is" without express or implied warranty, and with no claim as to its suitability for ' +
    'any purpose.',
])
add('Libraries', 'QuickJS and the script sandbox', '', 'MIT, Apache-2.0 and others', '', [
  own('bins/script-host/THIRD-PARTY.md'),
])
add('Libraries', 'faker.js, postman-collection and postman-url-encoder', '', 'MIT, Apache-2.0', '', [
  own('crates/core/THIRD-PARTY.md'),
])

for (const p of found.sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version))) {
  const there = chosen(p, files(p)).map((file) => file.text)
  add('Rust', p.name, p.version, p.license ?? 'See the text', p.repository ?? '', there.length > 0 ? there : substitute(p))
}

const lock = createHash('sha256').update(readFileSync(join(root, 'Cargo.lock'))).digest('hex')
const out = join(root, 'crates/app/assets/licenses.json')
writeFileSync(out, `${JSON.stringify({ lock, entries, texts }, null, 1)}\n`)
console.log(`${entries.length} entries, ${texts.length} texts, ${statSync(out).size} bytes`)
