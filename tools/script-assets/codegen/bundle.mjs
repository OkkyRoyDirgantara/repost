// Bundles the generators into one script. The same input gives the same bytes.
import { build } from 'esbuild';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import patches from './patches.mjs';

const here = import.meta.dirname;
const root = path.join(here, '../node_modules/postman-code-generators/codegens');

/** Puts the patches in while esbuild reads the files, so nothing in node_modules is changed. */
const patch = {
  name: 'patches',
  setup (run) {
    const open = new Set(patches);
    run.onLoad({ filter: /postman-code-generators\/codegens\/.*\.js$/ }, async ({ path: file }) => {
      let contents = await readFile(file, 'utf8');
      for (const p of patches.filter((p) => path.join(root, p.file) === file)) {
        const found = contents.split(p.find).length - 1;
        if (found !== (p.times ?? 1)) throw new Error(`${p.file}: found ${found} times: ${p.find}`);
        contents = contents.replaceAll(p.find, () => p.replace);
        open.delete(p);
      }
      return { contents, loader: 'js' };
    });
    run.onEnd(() => {
      if (open.size) throw new Error(`patches for files that are not used: ${[...open].map((p) => p.file)}`);
    });
  }
};

/** Returns the script and the names of the packages in it. */
export async function bundle () {
  const result = await build({
    entryPoints: [path.join(here, 'entry.js')],
    absWorkingDir: path.join(here, '..'),
    bundle: true,
    write: false,
    metafile: true,
    format: 'iife',
    platform: 'browser',
    target: 'es2022',
    minify: true,
    legalComments: 'eof',
    define: { global: 'globalThis', 'process.env.NODE_ENV': '"production"' },
    alias: {
      path: 'path-browserify',
      url: path.join(here, 'url.js'),
      buffer: 'buffer/',
      string_decoder: 'string_decoder/'
    },
    inject: [path.join(here, 'buffer.js')],
    plugins: process.env.NO_PATCHES ? [] : [patch]
  });
  const used = Object.entries(Object.values(result.metafile.outputs)[0].inputs)
    .filter(([, part]) => part.bytesInOutput > 0)
    .map(([file]) => /^node_modules\/((?:@[^/]+\/)?[^/]+)/.exec(file)?.[1])
    .filter(Boolean);
  return { code: Buffer.from(result.outputFiles[0].contents), packages: [...new Set(used)].sort() };
}
