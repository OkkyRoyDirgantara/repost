// node icon.mjs <out.png>: draws the icon of the app, 1024 x 1024.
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
const cover = (distance) => Math.min(1, Math.max(0, 0.5 - distance));

function tile(x, y) {
  const half = (TILE.to - TILE.from) / 2;
  const middle = (TILE.to + TILE.from) / 2;
  const dx = Math.abs(x - middle) - half + TILE.radius;
  const dy = Math.abs(y - middle) - half + TILE.radius;
  return cover(Math.hypot(Math.max(dx, 0), Math.max(dy, 0)) + Math.min(Math.max(dx, dy), 0) - TILE.radius);
}

const rows = Buffer.alloc(SIZE * (SIZE * 4 + 1));
for (let row = 0; row < SIZE; row++) {
  for (let column = 0; column < SIZE; column++) {
    const [x, y] = [column + 0.5, row + 0.5];
    let color = TILE.color;
    for (const arrow of [upper, lower]) {
      const near = Math.min(toBend(x, y, arrow.bend), ...arrow.lines.map((line) => toLine(x, y, line)));
      const part = cover(near - STROKE / 2);
      color = color.map((below, i) => below + (arrow.color[i] - below) * part);
    }
    const at = row * (SIZE * 4 + 1) + 1 + column * 4;
    rows.set([...color.map(Math.round), Math.round(tile(x, y) * 255)], at);
  }
}

function chunk(kind, data) {
  const body = Buffer.concat([Buffer.from(kind, 'latin1'), data]);
  const [length, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
  length.writeUInt32BE(data.length);
  sum.writeUInt32BE(crc32(body));
  return Buffer.concat([length, body, sum]);
}

const head = Buffer.alloc(13);
head.writeUInt32BE(SIZE, 0);
head.writeUInt32BE(SIZE, 4);
head.set([8, 6, 0, 0, 0], 8);
writeFileSync(
  process.argv[2],
  Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', head),
    chunk('IDAT', deflateSync(rows, { level: 9 })),
    chunk('IEND', Buffer.alloc(0)),
  ]),
);
