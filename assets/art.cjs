const { Resvg } = require('@resvg/resvg-js');
const fs = require('node:fs');
const path = require('node:path');
const asset = (name) => path.join(__dirname, name);
const render = (svg, width) => new Resvg(svg, { fitTo: { mode: 'width', value: width } }).render().asPng();
const logo = fs.readFileSync(asset('runeport.svg'), 'utf8');
const sizes = [16, 24, 32, 48, 64, 128, 256];
const images = sizes.map((w) => render(logo, w));
fs.writeFileSync(asset('runeport.png'), images.at(-1));
const header = Buffer.alloc(6 + 16 * sizes.length);
header[2] = 1;
header[4] = sizes.length;
let at = header.length;
images.forEach((img, i) => {
  const j = 6 + 16 * i;
  header[j] = header[j + 1] = sizes[i] % 256;
  header[j + 4] = 1;
  header[j + 6] = 32;
  header.writeUInt32LE(img.length, j + 8);
  header.writeUInt32LE(at, j + 12);
  at += img.length;
});
fs.writeFileSync(asset('runeport.ico'), Buffer.concat([header, ...images]));

// The night landscape is rendered once at build time, in a fixed coordinate system.
let seed = 728;
function r() {
  seed = (seed * 16807) % 2147483647;
  return seed / 2147483647;
}
function n(x) {
  return +x.toFixed(2);
}
const point = (x, y) => n(x) + ',' + n(y);
let s = '<svg xmlns="http://www.w3.org/2000/svg" width="960" height="280" viewBox="0 0 960 280"><defs>';
function grad(id, colors, radial = false, dir = 'x1="0" x2="0" y2="1"') {
  let type = radial ? 'radialGradient' : 'linearGradient';
  s += '<' + type + ' id="' + id + '" ' + (radial ? '' : dir) + '>';
  colors.forEach(
    ([o, c, a = 1]) => (s += '<stop offset="' + o + '" stop-color="' + c + '" stop-opacity="' + a + '"/>'),
  );
  s += '</' + type + '>';
}
grad('sky', [
  [0, '#101725'],
  [0.46, '#304356'],
  [0.74, '#b08a69'],
  [1, '#384256'],
]);
grad(
  'sun',
  [
    [0, '#fffada'],
    [0.22, '#ffdea4'],
    [0.47, '#ffa33e', 0.62],
    [0.75, '#bf5726', 0.18],
    [1, '#ffa04e', 0],
  ],
  true,
);
grad(
  'glow',
  [
    [0, '#ffc056', 0.9],
    [0.25, '#ffc056', 0.35],
    [1, '#ff8b38', 0],
  ],
  true,
);
grad('portal', [
  [0, '#4c4352'],
  [0.43, '#c27b44'],
  [0.72, '#ffca75'],
  [1, '#ffe9b7'],
]);
grad('gold', [
  [0, '#ffecb4'],
  [0.42, '#e1aa62'],
  [0.7, '#825336'],
  [1, '#ffcc7c'],
]);
grad('water', [
  [0, '#8a7770'],
  [0.17, '#414858'],
  [0.6, '#233243'],
  [1, '#151e2f'],
]);
grad(
  'shade',
  [
    [0, '#141921'],
    [0.27, '#141921', 0.99],
    [0.42, '#141921', 0.91],
    [0.59, '#111720', 0.38],
    [0.72, '#111720', 0],
    [0.96, '#131822', 0.05],
    [1, '#131822', 0.24],
  ],
  false,
  'x1="0" x2="1" y2="0"',
);
s += '<clipPath id="in"><circle cx="727" cy="132" r="75"/></clipPath></defs>';
function pathD(d, c, attr = '') {
  s += '<path d="' + d + '" fill="' + c + '" ' + attr + '/>';
}
function line(d, c, w = 0.7, a = 1) {
  pathD(d, 'none', 'stroke="' + c + '" stroke-width="' + w + '" opacity="' + a + '"');
}
function ellipse(x, y, rx, ry, c, a = 1) {
  s +=
    '<ellipse cx="' +
    n(x) +
    '" cy="' +
    n(y) +
    '" rx="' +
    n(rx) +
    '" ry="' +
    n(ry) +
    '" fill="' +
    c +
    '" opacity="' +
    n(a) +
    '"/>';
}
function glow(x, y, w, h, a = 1) {
  ellipse(x, y, w, h, 'url(#glow)', a);
}
function ring(radius, color, width, a = 1) {
  s +=
    '<circle cx="727" cy="132" r="' +
    radius +
    '" fill="none" stroke="' +
    color +
    '" stroke-width="' +
    width +
    '" opacity="' +
    a +
    '"/>';
}
function tree(x, y, h, c) {
  let d = 'M' + point(x, y - h);
  for (const dir of [1, -1]) {
    let pts = [];
    for (let j = 2; j <= 14; j++) {
      let w = h * (j / 14) * (0.07 + r() * 0.13),
        z = y - h + (j * h) / 14;
      pts.push(
        point(x + dir * w * 0.4, z - h * 0.08),
        point(x + dir * w, z + r() * h * 0.04),
        point(x + dir * w * 0.62, z - h * 0.015),
      );
    }
    d += ' ' + (dir < 0 ? pts.reverse() : pts).join(' ');
  }
  pathD(d + 'Z', c);
}
function ridge(coords, c, noise, trees = 0, light = '') {
  let pts = [];
  for (let j = 1; j < coords.length; j++) {
    const [x0, y0] = coords[j - 1],
      [x1, y1] = coords[j];
    for (let x = x0; x < x1; x += 2) {
      let t = (x - x0) / (x1 - x0),
        y = y0 * (1 - t) + y1 * t + (r() - 0.5) * noise + noise * 0.24 * Math.sin(x * 0.31);
      pts.push([x, y]);
      if (trees && r() < 0.72) tree(x, y + 3, trees * (0.12 + r()), c);
    }
  }
  pathD('M' + pts.map(([x, y]) => point(x, y)).join(' ') + ' V290 H' + coords[0][0] + 'Z', c);
  if (light)
    for (const [x, y] of pts) {
      if (r() < 0.48)
        pathD(
          'M' + point(x, y) + 'l' + point(r() * 10, 2) + ' -' + point(12 + r() * 20, 4 + r() * 25) + 'Z',
          light,
          'opacity=".32"',
        );
    }
}
pathD('M0 0H960V280H0Z', 'url(#sky)');
for (let i = 0; i < 560; i++) {
  let x = 350 + r() * 620,
    y = r() * 170;
  ellipse(x, y, 0.2 + r() * 0.7, 0.2 + r() * 0.6, '#deecff', r() * 0.85);
}
for (let i = 0; i < 65; i++)
  ellipse(560 + r() * 420, 35 + r() * 115, 12 + r() * 78, r() * 4, '#adbccc', r() * 0.065);
glow(726, 176, 327, 154, 0.54);
ridge(
  [
    [330, 180],
    [499, 72],
    [531, 127],
    [554, 94],
    [585, 123],
    [618, 107],
    [661, 151],
    [790, 137],
    [833, 115],
    [856, 130],
    [917, 66],
    [963, 115],
  ],
  '#455162',
  9,
  0,
  '#a4a0a0',
);
ridge(
  [
    [310, 129],
    [507, 98],
    [569, 161],
    [604, 144],
    [662, 167],
    [795, 183],
    [861, 135],
    [897, 154],
    [960, 92],
  ],
  '#303e50',
  5,
  9,
);
ridge(
  [
    [340, 80],
    [482, 89],
    [535, 160],
    [601, 174],
    [640, 190],
    [822, 193],
    [885, 158],
    [960, 118],
  ],
  '#212f42',
  3,
  21,
);
pathD('M300 190H960V280H300Z', 'url(#water)');
glow(727, 200, 192, 14, 0.62);
for (let i = 0; i < 1050; i++) {
  let x = 440 + r() * 542,
    y = 191 + r() * 89;
  ellipse(
    x,
    y,
    0.3 + r() * (1 + (y - 180) / 8),
    0.12 + r() * 0.6,
    r() > 0.65 ? '#bcbac2' : '#171e2a',
    0.1 + r() * 0.36,
  );
}
for (let i = 0; i < 260; i++) {
  let x = 727 + (r() - 0.5) * (45 + r() * 118),
    y = 195 + r() * 85;
  ellipse(x, y, 0.4 + r() * 14, 0.15 + r() * 0.85, '#ffc36d', r() * (0.9 - Math.abs(727 - x) * 0.01));
}
glow(727, 131, 166, 154);
ring(117, '#faca89', 0.55, 0.55);
ring(108, '#e5af62', 0.5, 0.67);
ring(104, '#fad599', 1, 0.84);
ring(93, '#131c2b', 19);
ring(98, '#8f7659', 0.9);
ring(85, '#b57e46', 1);
ring(80, '#281e1e', 8);
for (let i = 0; i < 48; i++) {
  const a = i * 7.5;
  s += '<g transform="rotate(' + a + ' 727 132)">';
  pathD('M721 32L733 32 732 44 722 44Z', ['#28313b', '#323641', '#252a36', '#46434a'][i % 4]);
  line('M722 34H732M721 31L722 45', '#f5b963', 0.6, 0.6);
  line(
    [
      'M725 36L729 41M729 36L725 41',
      'M725 41V36L729 38 726 40',
      'M724 37L727 41 730 37M727 36V42',
      'M727 35L730 39 727 42 724 39Z',
    ][Math.floor(r() * 4)],
    '#ffda83',
    0.85,
  );
  if (i % 6 === 0) {
    pathD('M727 9L734 28L731 45L727 52L723 45L720 28Z', '#19202a', 'stroke="#dba468" stroke-width="1"');
    pathD('M727 16L730 28L727 36L724 28Z', '#ffd98c');
    glow(727, 27, 17, 19, 0.68);
  }
  s += '</g>';
}
s += '<g clip-path="url(#in)">';
ellipse(727, 132, 76, 76, 'url(#portal)');
ellipse(727, 159, 94, 105, 'url(#sun)');
for (let i = 0; i < 140; i++) ellipse(649 + r() * 164, 66 + r() * 123, r(), r(), '#ffedb7', r());
ridge(
  [
    [640, 140],
    [665, 107],
    [683, 140],
    [695, 132],
    [734, 169],
    [756, 134],
    [760, 141],
    [787, 112],
    [820, 144],
  ],
  '#9b6141',
  5,
);
ridge(
  [
    [640, 115],
    [692, 159],
    [701, 150],
    [739, 185],
    [794, 127],
    [811, 148],
  ],
  '#5a3d37',
  3,
  8,
);
ridge(
  [
    [636, 135],
    [685, 172],
    [757, 186],
    [809, 133],
  ],
  '#302930',
  3,
  16,
);
glow(727, 164, 92, 102);
ellipse(727, 162, 44, 74, 'url(#sun)');
pathD('M727 48L728.2 185H725.8Z', '#fff2c2');
s += '</g>';
for (let j of [16, 9, 5, 2]) ring(76, '#ffc66d', j, 1.3 / j);
ring(75, '#fff2bf', 1.7);
glow(727, 112, 32, 62);
pathD('M727 72L737 107L727 136L717 107Z', '#593c30', 'stroke="#fff1b1" stroke-width="1.5"');
pathD('M727 74V106L735 107Z', '#ffd677');
pathD('M727 134V106L719 107Z', '#f0a550');
for (let dir of [-1, 1]) {
  s += '<g transform="translate(727 0) scale(' + dir + ' 1)">';
  pathD('M70 204L73 140L78 108L85 140L91 211Z', '#131e29');
  line('M72 201L75 143L78 113L79 190', '#ffc06c', 1);
  pathD('M85 207L97 164L104 194L126 179L123 213Z', '#222632');
  s += '</g>';
}
ridge(
  [
    [498, 236],
    [550, 227],
    [610, 203],
    [641, 213],
    [674, 184],
    [725, 181],
    [771, 181],
    [816, 204],
    [849, 200],
    [913, 229],
    [963, 229],
  ],
  '#131a25',
  7,
);
for (let i = 0; i < 10; i++) {
  const x = 727,
    y = 180 + i * 5,
    w = 40 + i * 3 + r() * 4;
  pathD('M' + point(x - w, y) + 'h' + 2 * w + 'l4 4h-' + (2 * w + 8) + 'Z', '#3d3638');
  ellipse(x, y, w, 0.8, '#da9a58', 0.9 - i * 0.067);
  ellipse(x, y, w * r() * 0.5, 1.1, '#ffd583', 1 - i * 0.083);
}
glow(727, 177, 71, 26, 0.76);
pathD('M300 234H960V280H300Z', '#1d2534');
for (let i = 0; i < 420; i++) {
  const x = 510 + r() * 421,
    y = 226 + r() * 57;
  ellipse(
    x,
    y,
    1 + r() * 17,
    0.13 + r() * 0.8,
    Math.abs(727 - x) < r() * 102 ? '#f7b762' : '#657183',
    r() * 0.52,
  );
}
ridge(
  [
    [330, 126],
    [504, 176],
    [551, 211],
    [590, 215],
    [657, 262],
    [674, 285],
  ],
  '#111a26',
  5,
  39,
);
ridge(
  [
    [777, 287],
    [823, 247],
    [878, 220],
    [908, 185],
    [966, 160],
  ],
  '#101722',
  5,
  47,
);
for (let [x, y, h] of [
  [532, 221, 141],
  [550, 244, 106],
  [580, 244, 84],
  [599, 260, 64],
  [876, 245, 74],
  [904, 239, 124],
  [934, 211, 154],
  [955, 184, 99],
])
  tree(x, y, h, '#101722');
for (let i = 0; i < 140; i++) {
  const x = 488 + r() * 450,
    y = 48 + r() * 222;
  if (r() < 0.3) glow(x, y, 6, 6, 0.45);
  ellipse(x, y, r() * 1.35, r() * 1.35, '#ffd28c', 0.4 + r() * 0.6);
}
pathD('M0 0H960V280H0Z', 'url(#shade)');
s += '</svg>';
fs.writeFileSync(asset('gate.png'), render(s, 1920));
