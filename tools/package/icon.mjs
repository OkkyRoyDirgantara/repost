// node icon.mjs <out.png>: draws the icon of the app, 1024 x 1024.
// node icon.mjs <out.ico>: the same in the sizes that Windows asks for. The one that the program
// contains is made this way: node tools/package/icon.mjs bins/desktop/icon.ico
//
// Two arrows that follow each other on a dark tile. The colours are those of the app
// (`docs/ui-spec.md` section 12); the shape is our own.
import { writeFileSync } from 'node:fs';
import { deflateSync, crc32 } from 'node:zlib';

const SIZE = 1024;
const TILE = { from: 100, to: 924, radius: 186, color: [0x17, 0x19, 0x1d] };
const STROKE = 62;
const BEND = 64;

/** The pieces of one arrow: a shaft with a bend, and a head. */
const upper = {
  color: [0xff, 0xff, 0xff],
  lines: [
    [318, 520, 318, 392 + BEND],
    [318 + BEND, 392, 706, 392],
    [706, 392, 618, 304],
    [706, 392, 618, 480],
  ],
  bend: { x: 318 + BEND, y: 392 + BEND, left: true, top: true },
};
/** The other arrow is the first one, turned by half a circle around the middle. */
const turn = (v) => SIZE - v;
const lower = {
  color: [0x8a, 0xb4, 0xf8],
  lines: upper.lines.map((line) => line.map(turn)),
  bend: { x: turn(upper.bend.x), y: turn(upper.bend.y), left: false, top: false },
};

function toLine(x, y, [ax, ay, bx, by]) {
  const [dx, dy] = [bx - ax, by - ay];
  const t = Math.min(1, Math.max(0, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)));
  return Math.hypot(x - ax - t * dx, y - ay - t * dy);
}

function toBend(x, y, { x: cx, y: cy, left, top }) {
  const inside = (left ? x <= cx : x >= cx) && (top ? y <= cy : y >= cy);
  return inside ? Math.abs(Math.hypot(x - cx, y - cy) - BEND) : Infinity;
}

/** How much of a pixel is covered, from its distance to the edge. */
const cover = (distance, pixel) => Math.min(1, Math.max(0, 0.5 - distance / pixel));

function tile(x, y, pixel) {
  const half = (TILE.to - TILE.from) / 2;
  const middle = (TILE.to + TILE.from) / 2;
  const dx = Math.abs(x - middle) - half + TILE.radius;
  const dy = Math.abs(y - middle) - half + TILE.radius;
  const distance = Math.hypot(Math.max(dx, 0), Math.max(dy, 0)) + Math.min(Math.max(dx, dy), 0) - TILE.radius;
  return cover(distance, pixel);
}

/** `size` x `size` pixels, each as red, green, blue and alpha. `edge` is left out on all sides. */
function draw(size, edge, stroke) {
  const pixel = (SIZE - 2 * edge) / size;
  const pixels = Buffer.alloc(size * size * 4);
  for (let row = 0; row < size; row++) {
    for (let column = 0; column < size; column++) {
      const [x, y] = [edge + (column + 0.5) * pixel, edge + (row + 0.5) * pixel];
      let color = TILE.color;
      for (const arrow of [upper, lower]) {
        const near = Math.min(toBend(x, y, arrow.bend), ...arrow.lines.map((line) => toLine(x, y, line)));
        const part = cover(near - stroke / 2, pixel);
        color = color.map((below, i) => below + (arrow.color[i] - below) * part);
      }
      pixels.set([...color.map(Math.round), Math.round(tile(x, y, pixel) * 255)], (row * size + column) * 4);
    }
  }
  return pixels;
}

function chunk(kind, data) {
  const body = Buffer.concat([Buffer.from(kind, 'latin1'), data]);
  const [length, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
  length.writeUInt32BE(data.length);
  sum.writeUInt32BE(crc32(body));
  return Buffer.concat([length, body, sum]);
}

function png(size, pixels) {
  const rows = Buffer.alloc(size * (size * 4 + 1));
  for (let row = 0; row < size; row++) {
    pixels.copy(rows, row * (size * 4 + 1) + 1, row * size * 4, (row + 1) * size * 4);
  }
  const head = Buffer.alloc(13);
  head.writeUInt32BE(size, 0);
  head.writeUInt32BE(size, 4);
  head.set([8, 6, 0, 0, 0], 8);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', head),
    chunk('IDAT', deflateSync(rows, { level: 9 })),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

/** A picture of an `.ico` file: from the bottom up, blue first, and an empty mask after it. */
function bitmap(size, pixels) {
  const head = Buffer.alloc(40);
  head.writeUInt32LE(40, 0);
  head.writeInt32LE(size, 4);
  head.writeInt32LE(size * 2, 8);
  head.writeUInt16LE(1, 12);
  head.writeUInt16LE(32, 14);
  const rows = Buffer.alloc(size * size * 4);
  for (let row = 0; row < size; row++) {
    for (let column = 0; column < size; column++) {
      const [r, g, b, a] = pixels.subarray((row * size + column) * 4);
      rows.set([b, g, r, a], ((size - 1 - row) * size + column) * 4);
    }
  }
  return Buffer.concat([head, rows, Buffer.alloc(Math.ceil(size / 32) * 4 * size)]);
}

function ico() {
  // Windows has no empty space around its icons, and thin lines would be lost in the small ones.
  const pictures = [16, 20, 24, 32, 40, 48, 64, 256].map((size) => {
    const pixels = draw(size, TILE.from - 20, size < 32 ? STROKE * 1.4 : size < 64 ? STROKE * 1.2 : STROKE);
    return { size, data: size < 256 ? bitmap(size, pixels) : png(size, pixels) };
  });
  const head = Buffer.alloc(6 + 16 * pictures.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(pictures.length, 4);
  let place = head.length;
  pictures.forEach(({ size, data }, i) => {
    const at = 6 + 16 * i;
    // 0 stands for 256.
    head.set([size % 256, size % 256, 0, 0, 1, 0, 32, 0], at);
    head.writeUInt32LE(data.length, at + 8);
    head.writeUInt32LE(place, at + 12);
    place += data.length;
  });
  return Buffer.concat([head, ...pictures.map(({ data }) => data)]);
}

const out = process.argv[2];
writeFileSync(out, out.endsWith('.ico') ? ico() : png(SIZE, draw(SIZE, 0, STROKE)));
