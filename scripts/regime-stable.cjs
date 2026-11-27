// Régime d'une partie, d'après son journal (%LOCALAPPDATA%\victory\logs\foxhound-*.log) :
//   node scripts/regime-stable.cjs <journal> [minutes]
// Compte à partir du moment où plus aucun pipeline n'est en fabrication (« (N being made) » <= 5 pendant 30 s),
// sur [minutes] au plus, les relevés à 2 000 draws ou plus. « attente carte » est l'attente du fil d'envoi pour la
// carte (le champ « on the GPU » de la ligne fps), pas un temps de carte.
const fs = require('fs');
const [file, minutes = '999'] = process.argv.slice(2);
if (!file) { console.log('usage : node regime-stable.cjs <journal> [minutes]'); process.exit(1); }
const RE = /^(\S+)\s.*?([\d.]+) fps, ([\d.]+) ms\/frame \(([\d.]+) preparing:.*?; ([\d.]+) on the GPU; ([\d.]+) copying back.*?(\d+) draws\/frame, dropped (\d+) without a host pipeline \((\d+) being made\) and (\d+) indirect/;
const s = [];
for (const l of fs.readFileSync(file, 'utf8').split('\n')) {
  const m = l.match(RE);
  if (m) s.push({ t: Date.parse(m[1]), fps: +m[2], ms: +m[3], prep: +m[4], gpu: +m[5], back: +m[6], draws: +m[7], dropped: +m[8], making: +m[9], indirect: +m[10] });
}
const world = s.filter(x => x.draws >= 2000);
let start = null;
for (let i = 0; i < world.length; i++) {
  const w = world.filter(x => x.t >= world[i].t && x.t < world[i].t + 30000);
  if (w.length >= 3 && w.every(x => x.making <= 5)) { start = world[i].t; break; }
}
if (start === null) { console.log('pas encore stable (pipelines en fabrication)'); process.exit(0); }
const w = world.filter(x => x.t >= start && x.t < start + Number(minutes) * 60000);
const avg = k => w.reduce((a, x) => a + x[k], 0) / w.length;
const sorted = w.map(x => x.fps).sort((a, b) => a - b);
const pct = p => sorted[Math.min(w.length - 1, Math.floor(w.length * p))];
const share = f => Math.round(100 * w.filter(f).length / w.length);
console.log(`stable depuis ${new Date(start).toISOString().slice(11, 19)} UTC, ${w.length} relevés sur ${((w[w.length - 1].t - start) / 60000).toFixed(1)} min`);
console.log(`fps moy ${avg('fps').toFixed(1)}, médian ${pct(0.5).toFixed(1)}, 10e centile ${pct(0.1).toFixed(1)}, max ${sorted[w.length - 1].toFixed(1)} | ${avg('ms').toFixed(0)} ms | prépa ${avg('prep').toFixed(0)} | attente carte ${avg('gpu').toFixed(0)} | retour ${avg('back').toFixed(0)} | ${avg('draws').toFixed(0)} draws | sautés ${avg('dropped').toFixed(0)} + ${avg('indirect').toFixed(0)} indirects | < 10 fps : ${share(x => x.fps < 10)} % | < 6 fps : ${share(x => x.fps < 6)} %`);
const b = {};
for (const x of w) { const k = Math.min(5, Math.floor(x.draws / 2000)); (b[k] ||= []).push(x); }
for (const k of Object.keys(b).sort((p, q) => p - q)) {
  const a = b[k], av = key => a.reduce((t, x) => t + x[key], 0) / a.length;
  console.log(`  ${k * 2000}-${k * 2000 + 1999} draws : ${a.length} relevés | ${av('fps').toFixed(1)} fps | ${av('ms').toFixed(0)} ms | prépa ${av('prep').toFixed(0)} | carte ${av('gpu').toFixed(0)} | retour ${av('back').toFixed(0)}`);
}
