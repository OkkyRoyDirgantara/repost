// Writes uvm's bridge-client source (unchanged) so the Rust host can embed it.
import { createRequire } from 'node:module';
import { writeFileSync } from 'node:fs';
const require = createRequire(import.meta.url);
writeFileSync(new URL('../assets/uvm-bridge-client.js', import.meta.url), require('uvm/lib/bridge-client')());
