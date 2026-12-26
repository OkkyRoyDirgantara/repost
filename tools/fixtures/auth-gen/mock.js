// Replaces time and random sources with a counter-based stream that the Rust tests repeat.
const crypto = require('crypto');
const NOW = 1700000000123;
let state = 0;
const nextByte = () => { state = (Math.imul(state, 1103515245) + 12345) >>> 0; return (state >>> 16) & 255; };
const fill = (buf) => { for (let i = 0; i < buf.length; i++) { buf[i] = nextByte(); } return buf; };
const RealDate = Date;
let now = NOW;
global.Date = class extends RealDate {
    constructor (...a) { if (a.length) { super(...a); } else { super(now); } }
    static now () { return now; }
};
Math.random = () => fill(Buffer.alloc(4)).readUInt32LE(0) / 4294967296;
crypto.randomBytes = (n) => fill(Buffer.alloc(n));
// uuid takes 16 bytes at a time out of a pool: hand out a fresh pool each time.
const { v4 } = { v4: null };
crypto.randomFillSync = (buf) => fill(buf);
module.exports = { NOW, reset () { state = 0; }, get state () { return state; }, set state (v) { state = v; }, setNow (v) { now = v; }, fill };
