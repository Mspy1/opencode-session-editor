// Generates the OpenCode Session Editor app icon (PNG + Windows ICO) with
// signed-distance shapes, so the asset can be rebuilt without external tools.
const fs = require("fs");
const path = require("path");
const zlib = require("zlib");

const outDir = path.join(__dirname, "..", "assets");
fs.mkdirSync(outDir, { recursive: true });

const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
const mix = (a, b, t) => a + (b - a) * t;
const smoothstep = (e0, e1, x) => {
  const t = clamp((x - e0) / (e1 - e0), 0, 1);
  return t * t * (3 - 2 * t);
};

function sdRoundedRect(px, py, cx, cy, hw, hh, r) {
  const qx = Math.abs(px - cx) - (hw - r);
  const qy = Math.abs(py - cy) - (hh - r);
  const ox = Math.max(qx, 0);
  const oy = Math.max(qy, 0);
  return Math.hypot(ox, oy) + Math.min(Math.max(qx, qy), 0) - r;
}

function sdCircle(px, py, cx, cy, r) {
  return Math.hypot(px - cx, py - cy) - r;
}

function sdSegment(px, py, ax, ay, bx, by) {
  const pax = px - ax;
  const pay = py - ay;
  const bax = bx - ax;
  const bay = by - ay;
  const h = clamp((pax * bax + pay * bay) / (bax * bax + bay * bay), 0, 1);
  return Math.hypot(pax - bax * h, pay - bay * h);
}

// Color helper: r,g,b in 0..255, a in 0..1.
function over(dst, src) {
  const sa = src[3];
  const da = dst[3];
  const oa = sa + da * (1 - sa);
  if (oa <= 0) return [0, 0, 0, 0];
  return [
    (src[0] * sa + dst[0] * da * (1 - sa)) / oa,
    (src[1] * sa + dst[1] * da * (1 - sa)) / oa,
    (src[2] * sa + dst[2] * da * (1 - sa)) / oa,
    oa,
  ];
}

function paint(dst, color, coverage) {
  if (coverage <= 0) return dst;
  return over(dst, [color[0], color[1], color[2], color[3] * clamp(coverage, 0, 1)]);
}

// Render one pixel (x,y in 0..1 coordinates) with anti-aliasing handled by caller.
function shade(x, y, px) {
  // px = pixel size in normalized units, used for AA falloff.
  const aa = px * 0.85;
  let col = [0, 0, 0, 0];
  const cov = (d) => 1 - smoothstep(-aa, aa, d);

  // Icon tile with soft drop shadow.
  const tileD = sdRoundedRect(x, y, 0.5, 0.485, 0.445, 0.445, 0.205);
  const shadow = 1 - smoothstep(-0.055, 0.06, sdRoundedRect(x, y, 0.5, 0.52, 0.445, 0.445, 0.205));
  col = paint(col, [20, 24, 60, 0.28 * shadow * (1 - cov(tileD))], 1);
  if (tileD > aa) return col;

  // Indigo to blue diagonal gradient.
  const t = clamp((x + y) * 0.5, 0, 1);
  const top = [96, 84, 232];
  const bottom = [37, 99, 235];
  let tile = [mix(top[0], bottom[0], t), mix(top[1], bottom[1], t), mix(top[2], bottom[2], t), 1];

  // Soft radial highlight upper-left and vignette bottom-right.
  const hl = clamp(1 - Math.hypot(x - 0.30, y - 0.22) / 0.75, 0, 1);
  tile = paint(tile, [255, 255, 255, 0.20 * hl * hl], 1);
  const vig = clamp((x + y - 1.15) / 0.85, 0, 1);
  tile = paint(tile, [20, 20, 80, 0.20 * vig], 1);

  // Thin top inner highlight for a polished tile edge.
  const inner = sdRoundedRect(x, y, 0.5, 0.485, 0.437, 0.437, 0.198);
  const innerBand = Math.exp(-Math.pow((inner + 0.012) / 0.012, 2));
  tile = paint(tile, [255, 255, 255, 0.16 * innerBand * (1 - y)], 1);

  col = over(col, tile);

  // Chat bubble (rounded body + tail), with subtle shadow.
  const bubbleBody = sdRoundedRect(x, y, 0.46, 0.445, 0.265, 0.195, 0.085);
  const tw = 0.105;
  const tail = sdSegment(x, y, 0.315, 0.615, 0.295, 0.745) - tw;
  const tailClip = Math.max(tail, -(y - 0.635));
  const bubble = Math.min(bubbleBody, Math.max(tailClip, -(x - 0.53)));
  const bubbleShadow = 1 - smoothstep(-0.03, 0.05, bubble);
  col = paint(col, [18, 22, 74, 0.30 * bubbleShadow], 1);

  const bubbleCov = cov(bubble);
  if (bubbleCov > 0) {
    const bubbleCol = paint([255, 255, 255, 1], [225, 231, 255, 0.55], clamp((y - 0.36) / 0.36, 0, 1));
    col = paint(col, bubbleCol, bubbleCov);
  }

  // Text lines inside the bubble.
  const lineColor = [79, 70, 229, 0.92];
  const lines = [
    [0.29, 0.385, 0.575],
    [0.29, 0.465, 0.64],
    [0.29, 0.545, 0.505],
  ];
  for (const [x0, ly, x1] of lines) {
    const d = sdSegment(x, y, x0, ly, x1, ly) - 0.022;
    col = paint(col, [67, 56, 202, 0.30], 1 - smoothstep(-aa, aa, d));
  }

  // Edit pencil: white outline, amber body, dark tip and eraser band.
  const ax = 0.655, ay = 0.725, bx = 0.845, by = 0.475;
  const pencilD = sdSegment(x, y, ax, ay, bx, by) - 0.062;
  const pencilOutline = pencilD - 0.032;
  col = paint(col, [18, 22, 74, 0.26], 1 - smoothstep(-0.03, 0.045, pencilOutline));
  col = paint(col, [255, 255, 255, 1], 1 - smoothstep(-aa, aa, pencilOutline));
  col = paint(col, [250, 204, 21, 1], 1 - smoothstep(-aa, aa, pencilD));

  // Pencil tip near (ax, ay) and eraser near (bx, by).
  const tip = sdCircle(x, y, mix(ax, bx, 0.08), mix(ay, by, 0.08), 0.036);
  col = paint(col, [30, 41, 59, 1], 1 - smoothstep(-aa, aa, tip));
  const tipWood = sdCircle(x, y, mix(ax, bx, 0.16), mix(ay, by, 0.16), 0.040);
  col = paint(col, [248, 226, 178, 1], 1 - smoothstep(-aa, aa, tipWood));
  const eraser = sdCircle(x, y, mix(ax, bx, 0.93), mix(ay, by, 0.93), 0.045);
  col = paint(col, [244, 114, 182, 1], 1 - smoothstep(-aa, aa, eraser));
  // White band separating eraser.
  const band = Math.abs(sdSegment(x, y, ax, ay, bx, by) - 0.0);
  const along = ((x - ax) * (bx - ax) + (y - ay) * (by - ay)) / ((bx - ax) ** 2 + (by - ay) ** 2);
  const bandD = Math.max(band - 0.012, Math.abs(along - 0.78) * 0.34 - 0.018);
  col = paint(col, [255, 255, 255, 0.95], 1 - smoothstep(-aa, aa, bandD));

  return col;
}

function render(size) {
  const off = 3; // supersampling grid
  const data = Buffer.alloc(size * size * 4);
  const px = 1 / size;
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      let r = 0, g = 0, b = 0, a = 0;
      for (let sy = 0; sy < off; sy++) {
        for (let sx = 0; sx < off; sx++) {
          const ux = (x + (sx + 0.5) / off) / size;
          const uy = (y + (sy + 0.5) / off) / size;
          const c = shade(ux, uy, px);
          r += c[0] * c[3];
          g += c[1] * c[3];
          b += c[2] * c[3];
          a += c[3];
        }
      }
      const n = off * off;
      const alpha = a / n;
      const i = (y * size + x) * 4;
      if (alpha > 0.0001) {
        data[i] = Math.round(clamp(r / a, 0, 255));
        data[i + 1] = Math.round(clamp(g / a, 0, 255));
        data[i + 2] = Math.round(clamp(b / a, 0, 255));
      }
      data[i + 3] = Math.round(clamp(alpha * 255, 0, 255));
    }
  }
  return data;
}

// ---- PNG encoder ----
const crcTable = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, payload) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(payload.length);
  const typeBuf = Buffer.from(type, "ascii");
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([typeBuf, payload])));
  return Buffer.concat([len, typeBuf, payload, crc]);
}

function encodePng(size, rgba) {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const raw = Buffer.alloc((size * 4 + 1) * size);
  for (let y = 0; y < size; y++) {
    raw[y * (size * 4 + 1)] = 0;
    rgba.copy(raw, y * (size * 4 + 1) + 1, y * size * 4, (y + 1) * size * 4);
  }
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", zlib.deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

// ---- ICO encoder (32-bit BMP/DIB entries; works with rc.exe and Windows shell) ----
function dibEntry(size, rgba) {
  const header = Buffer.alloc(40);
  header.writeUInt32LE(40, 0);
  header.writeInt32LE(size, 4);
  header.writeInt32LE(size * 2, 8); // height includes XOR + AND masks
  header.writeUInt16LE(1, 12);
  header.writeUInt16LE(32, 14);
  header.writeUInt32LE(0, 16);
  const xorSize = size * size * 4;
  const andRow = Math.ceil(size / 32) * 4;
  header.writeUInt32LE(xorSize + andRow * size, 20);
  const pixels = Buffer.alloc(xorSize);
  for (let y = 0; y < size; y++) {
    const srcRow = (size - 1 - y) * size * 4;
    for (let x = 0; x < size; x++) {
      const s = srcRow + x * 4;
      const d = (y * size + x) * 4;
      pixels[d] = rgba[s + 2];
      pixels[d + 1] = rgba[s + 1];
      pixels[d + 2] = rgba[s];
      pixels[d + 3] = rgba[s + 3];
    }
  }
  const mask = Buffer.alloc(andRow * size);
  return Buffer.concat([header, pixels, mask]);
}

function encodeIco(images) {
  const count = images.length;
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(count, 4);
  const entries = [];
  const blobs = [];
  let offset = 6 + 16 * count;
  for (const { size, blob } of images) {
    const entry = Buffer.alloc(16);
    entry[0] = size === 256 ? 0 : size;
    entry[1] = size === 256 ? 0 : size;
    entry[2] = 0;
    entry[3] = 0;
    entry.writeUInt16LE(1, 4);
    entry.writeUInt16LE(32, 6);
    entry.writeUInt32LE(blob.length, 8);
    entry.writeUInt32LE(offset, 12);
    entries.push(entry);
    blobs.push(blob);
    offset += blob.length;
  }
  return Buffer.concat([header, ...entries, ...blobs]);
}

const icoSizes = [256, 64, 48, 32, 16];
const icoBlobs = [];
let png256 = null;
for (const size of [...icoSizes, 512]) {
  const rgba = render(size);
  if (size === 512) {
    fs.writeFileSync(path.join(outDir, "icon-512.png"), encodePng(size, rgba));
    continue;
  }
  if (size === 256) png256 = encodePng(size, rgba);
  icoBlobs.push({ size, blob: dibEntry(size, rgba) });
}
fs.writeFileSync(path.join(outDir, "icon.png"), png256);
fs.writeFileSync(path.join(outDir, "icon.ico"), encodeIco(icoBlobs));
console.log("wrote assets/icon.png, assets/icon.ico, assets/icon-512.png");
