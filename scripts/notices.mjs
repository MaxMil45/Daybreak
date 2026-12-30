// Writes the licences of the libraries built into Daybreak, to go in the download. Usage: node notices.mjs <output file>
import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const cargo = (...args) => execFileSync('cargo', args, { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28 });
const target = 'x86_64-pc-windows-msvc';
const used = new Set(cargo('tree', '--workspace', '--locked', '--target', target, '-e', 'normal,build', '--prefix', 'none', '-f', '{p}')
  .split('\n').map(line => line.trim().split(' ').slice(0, 2).join(' ')));
const packages = JSON.parse(cargo('metadata', '--format-version', '1', '--locked', '--filter-platform', target)).packages
  .filter(p => p.source && used.has(`${p.name} v${p.version}`))
  .map(p => ({ name: p.name, version: p.version, licence: p.license ?? 'see below', from: p.repository ?? '', dir: dirname(p.manifest_path) }));
const api = join(root, 'ui/node_modules/@tauri-apps/api');
const { version, license } = JSON.parse(readFileSync(join(api, 'package.json'), 'utf8'));
packages.push({ name: '@tauri-apps/api', version, licence: license, from: 'https://github.com/tauri-apps/tauri', dir: api });

const texts = new Map();
for (const p of packages) {
  const files = readdirSync(p.dir, { withFileTypes: true }).filter(f => f.isFile() && /^(licen[sc]e|copying|notice|unlicense)/i.test(f.name));
  for (const f of files) {
    const text = readFileSync(join(p.dir, f.name), 'utf8').replace(/\r\n/g, '\n').trim();
    texts.set(text, [...texts.get(text) ?? [], `${p.name} ${p.version}`]);
  }
}
const line = '-'.repeat(72);
writeFileSync(process.argv[2], [
  'Daybreak is built with these libraries.', '',
  ...packages.map(p => `${p.name} ${p.version} (${p.licence}) ${p.from}`.trim()),
  ...[...texts].flatMap(([text, names]) => ['', line, names.join(', '), line, '', text]), '',
].join('\n'));
console.log(`${packages.length} libraries, ${texts.size} licence texts`);
