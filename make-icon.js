'use strict';
const fs = require('fs');

const size = 256;
const radius = Math.round(size * 0.17);
const bg = [32, 120, 212];
const fg = [255, 255, 255];

function inRoundRect(x, y) {
  const cx = Math.min(Math.max(x, radius), size - 1 - radius);
  const cy = Math.min(Math.max(y, radius), size - 1 - radius);
  const dx = x - cx;
  const dy = y - cy;
  return dx * dx + dy * dy <= radius * radius;
}

function distToSegment(px, py, ax, ay, bx, by) {
  const dx = bx - ax;
  const dy = by - ay;
  const len2 = dx * dx + dy * dy || 1;
  const t = Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / len2));
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
}

// RGBA 像素（top-down）
const rgba = Buffer.alloc(size * size * 4);
const bar = Math.round(size * 0.105);
const leftX = Math.round(size * 0.27);
const rightX = Math.round(size * 0.73);
const top = Math.round(size * 0.27);
const bottom = Math.round(size * 0.73);

for (let y = 0; y < size; y++) {
  for (let x = 0; x < size; x++) {
    const i = (y * size + x) * 4;
    if (!inRoundRect(x, y)) continue;
    let isN = false;
    if (Math.abs(x - leftX) <= bar / 2 && y >= top && y <= bottom) isN = true;
    if (Math.abs(x - rightX) <= bar / 2 && y >= top && y <= bottom) isN = true;
    if (distToSegment(x, y, leftX, top, rightX, bottom) <= bar / 2) isN = true;
    const c = isN ? fg : bg;
    rgba[i] = c[0];
    rgba[i + 1] = c[1];
    rgba[i + 2] = c[2];
    rgba[i + 3] = 255;
  }
}

// BMP（BGRA，bottom-up）+ AND mask；windres 对 BMP 格式 ICO 兼容性最好
const bmp = Buffer.alloc(40 + size * size * 4 + (size * size) / 8);
bmp.writeUInt32LE(40, 0);
bmp.writeInt32LE(size, 4);
bmp.writeInt32LE(size * 2, 8);
bmp.writeUInt16LE(1, 12);
bmp.writeUInt16LE(32, 14);
bmp.writeUInt32LE(0, 16);
bmp.writeUInt32LE(size * size * 4, 20);

for (let y = 0; y < size; y++) {
  for (let x = 0; x < size; x++) {
    const src = ((size - 1 - y) * size + x) * 4;
    const dst = 40 + (y * size + x) * 4;
    bmp[dst] = rgba[src + 2];
    bmp[dst + 1] = rgba[src + 1];
    bmp[dst + 2] = rgba[src];
    bmp[dst + 3] = rgba[src + 3];
  }
}

const ico = Buffer.alloc(22 + bmp.length);
ico.writeUInt16LE(0, 0);
ico.writeUInt16LE(1, 2);
ico.writeUInt16LE(1, 4);
ico.writeUInt8(0, 6);
ico.writeUInt8(0, 7);
ico.writeUInt8(0, 8);
ico.writeUInt8(0, 9);
ico.writeUInt16LE(1, 10);
ico.writeUInt16LE(32, 12);
ico.writeUInt32LE(bmp.length, 14);
ico.writeUInt32LE(22, 18);
bmp.copy(ico, 22);

fs.writeFileSync('icon.ico', ico);
console.log(`icon.ico written: ${ico.length} bytes`);
