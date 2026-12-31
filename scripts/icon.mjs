// Draws roomferry.ico and roomferry.icns in crates/app/icons: the tray icon (see tray.rs)
// in the sizes that Windows and macOS ask for. Run with `node scripts/icon.mjs` after changing the design.
import { writeFileSync } from "node:fs";
import { crc32, deflateSync } from "node:zlib";

const COLOR = [0x3b, 0x82, 0xf6];
const SAMPLES = 8;

function glyph(x, y) {
  const dy = Math.abs(y - 16);
  const r = Math.hypot(x - 16, y - 16);
  return (
    (x >= 8 && x < 12 && dy < 3.5) ||
    (x >= 11 && x < 17 && dy < 3.5 + (x - 11) * 0.75) ||
    (x > 18 && dy < (x - 16) * 0.9 && ((r >= 3.8 && r < 5.6) || (r >= 7.6 && r < 9.4)))
  );
}
const tile = (x, y) =>
  Math.hypot(Math.max(Math.abs(x - 16) - 8, 0), Math.max(Math.abs(y - 16) - 8, 0)) < 7.5;

function rgba(size) {
  const out = Buffer.alloc(size * size * 4);
  for (let i = 0; i < size * size; i++) {
    let covered = 0;
    let white = 0;
    for (let s = 0; s < SAMPLES * SAMPLES; s++) {
      const x = (((i % size) + ((s % SAMPLES) + 0.5) / SAMPLES) * 32) / size;
      const y = ((Math.floor(i / size) + (Math.floor(s / SAMPLES) + 0.5) / SAMPLES) * 32) / size;
      covered += tile(x, y);
      white += glyph(x, y);
    }
    const mix = Math.min(white / Math.max(covered, 1), 1);
    COLOR.forEach((c, j) => (out[i * 4 + j] = c + (255 - c) * mix));
    out[i * 4 + 3] = (covered * 255) / (SAMPLES * SAMPLES);
  }
  return out;
}

function bmp(size) {
  const pixels = rgba(size);
  const header = Buffer.alloc(40);
  header.writeUInt32LE(40, 0);
  header.writeInt32LE(size, 4);
  header.writeInt32LE(size * 2, 8); // colour and mask
  header.writeUInt16LE(1, 12);
  header.writeUInt16LE(32, 14);
  const rows = [];
  for (let y = size - 1; y >= 0; y--) {
    const row = Buffer.from(pixels.subarray(y * size * 4, (y + 1) * size * 4));
    for (let x = 0; x < size; x++) [row[x * 4], row[x * 4 + 2]] = [row[x * 4 + 2], row[x * 4]];
    rows.push(row);
  }
  const mask = Buffer.alloc(Math.ceil(size / 32) * 4 * size);
  return Buffer.concat([header, ...rows, mask]);
}

function png(size) {
  const pixels = rgba(size);
  const rows = [];
  for (let y = 0; y < size; y++)
    rows.push(Buffer.of(0), pixels.subarray(y * size * 4, (y + 1) * size * 4));
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const out = Buffer.alloc(body.length + 8);
    out.writeUInt32BE(data.length, 0);
    body.copy(out, 4);
    out.writeUInt32BE(crc32(body), body.length + 4);
    return out;
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(size, 0);
  header.writeUInt32BE(size, 4);
  header.set([8, 6, 0, 0, 0], 8);
  return Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(Buffer.concat(rows), { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const sizes = [16, 20, 24, 32, 40, 48, 64, 256];
const images = sizes.map((s) => (s === 256 ? png(s) : bmp(s)));
const directory = Buffer.alloc(6 + 16 * sizes.length);
directory.writeUInt16LE(1, 2);
directory.writeUInt16LE(sizes.length, 4);
let offset = directory.length;
images.forEach((image, i) => {
  const at = 6 + 16 * i;
  directory[at] = directory[at + 1] = sizes[i] % 256;
  directory.writeUInt16LE(1, at + 4);
  directory.writeUInt16LE(32, at + 6);
  directory.writeUInt32LE(image.length, at + 8);
  directory.writeUInt32LE(offset, at + 12);
  offset += image.length;
});
writeFileSync(
  new URL("../crates/app/icons/roomferry.ico", import.meta.url),
  Buffer.concat([directory, ...images]),
);

const mac = { ic07: 128, ic08: 256, ic09: 512, ic10: 1024 };
const chunk = (type, data) => {
  const head = Buffer.from(type + "size");
  head.writeUInt32BE(data.length + 8, 4);
  return Buffer.concat([head, data]);
};
writeFileSync(
  new URL("../crates/app/icons/roomferry.icns", import.meta.url),
  chunk("icns", Buffer.concat(Object.entries(mac).map(([type, size]) => chunk(type, png(size))))),
);
