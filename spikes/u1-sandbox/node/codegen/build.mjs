// Bundles the generators for script-host. Usage: node codegen/build.mjs
import { build } from 'esbuild';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
const here = path.dirname(fileURLToPath(import.meta.url));
const r = await build({
  entryPoints: [path.join(here, 'entry.js')], bundle: true, format: 'iife', platform: 'browser', target: 'es2022', minify: true, legalComments: 'eof',
  outfile: path.join(here, '../../assets/codegen.js'), define: { global: 'globalThis', 'process.env.NODE_ENV': '"production"' }, metafile: true, logLevel: 'info', alias: { path: 'path-browserify', url: path.join(here, 'url-shim.js'), buffer: 'buffer/', string_decoder: 'string_decoder/' }, inject: [path.join(here, 'buffer-shim.js')], nodePaths: [path.join(here, '../node_modules')]
});
const sizes = Object.entries(Object.values(r.metafile.outputs)[0].inputs).map(([f, v]) => [v.bytesInOutput, f]).sort((a, b) => b[0] - a[0]).slice(0, 8);
console.log(sizes);
