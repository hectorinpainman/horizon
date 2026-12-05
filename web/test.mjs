// CI check for Milestone 2, run in Node (V8): every program must give the
// same result with and without the JIT, and the JIT must be at least 3x
// faster than the interpreter on the hot-loop benchmark.
//
//   node web/test.mjs dist
import { readFile } from 'node:fs/promises';
import { loadCore, Machine, STATUS } from './horizon.js';

const dir = process.argv[2] || 'dist';
const ex = await loadCore(await readFile(`${dir}/horizon_core.wasm`));
const programs = [
  ['fib', 1 << 20, null],
  ['primes', 2 << 20, 'Primes below 1,000,000: 78498\n'],
  ['bench', 1 << 20, 'Checksum: 17609137766154202583\n'],
  ['smc', 1 << 20, '1000\n2000\n3000\n'],
];

function runOnce(bin, ram, jit) {
  const m = new Machine(ex, { ram, jit });
  m.load(bin);
  const t = performance.now();
  let st = 0;
  while (st === 0) st = m.run(1000);
  const ms = performance.now() - t;
  return { st, ms, out: m.output, icount: m.icount(), regs: m.regs(), stats: m.stats };
}

let failed = false;
const rows = [];
for (const [name, ram, expect] of programs) {
  const bin = new Uint8Array(await readFile(`${dir}/programs/${name}.bin`));
  const a = runOnce(bin, ram, false);
  const b = runOnce(bin, ram, true);
  const problems = [];
  if (a.st !== 1 || b.st !== 1) problems.push(`status ${STATUS[a.st]} / ${STATUS[b.st]}`);
  if (a.out !== b.out) problems.push('output differs');
  if (expect && b.out !== expect) problems.push(`unexpected output ${JSON.stringify(b.out)}`);
  if (a.icount !== b.icount) problems.push(`icount ${a.icount} vs ${b.icount}`);
  if (a.regs.some((v, i) => v !== b.regs[i])) problems.push('registers differ');
  const mips = r => Number(r.icount) / r.ms / 1000;
  rows.push({
    program: name,
    instructions: Number(a.icount).toLocaleString('en'),
    'interp MIPS': mips(a).toFixed(0),
    'JIT MIPS': mips(b).toFixed(0),
    speedup: (a.ms / b.ms).toFixed(1) + 'x',
    blocks: b.stats.blocks,
    'compile ms': b.stats.compileMs.toFixed(1),
    result: problems.length ? 'FAIL: ' + problems.join('; ') : 'ok',
  });
  if (problems.length) failed = true;
  if (name === 'bench' && a.ms / b.ms < 3) {
    rows.at(-1).result += ' (below the 3x target)';
    failed = true;
  }
}
console.table(rows);

// ---- Milestone 3: boot the test OS from its disk, with and without the JIT
const disk = new Uint8Array(await readFile(`${dir}/os/disk.img`));
const os = [];
for (const jit of [false, true]) {
  const m = new Machine(ex, { ram: 16 << 20, jit });
  m.boot(disk);
  const t = performance.now();
  let st = 0;
  while (st === 0) st = m.run(1000);
  os.push({ st, ms: performance.now() - t, out: m.output, icount: m.icount(), regs: m.regs(), stats: m.stats });
}
const [oi, oj] = os;
const osProblems = [];
for (const r of os) if (r.st !== 1) osProblems.push('stopped with ' + STATUS[r.st]);
if (oi.out !== oj.out) osProblems.push('output differs');
if (oi.icount !== oj.icount) osProblems.push(`icount ${oi.icount} vs ${oj.icount}`);
if (oi.regs.some((v, i) => v !== oj.regs[i])) osProblems.push('registers differ');
for (const want of ['Hello from ring 3 on HORIZON!', 'Checksum: 17609137766154202583', '[killed: exception 14', '[killed: exception 13', 'All 8 programs finished'])
  if (!oj.out.includes(want)) osProblems.push('missing: ' + want);
if (oj.out.includes('SECURITY FAILURE')) osProblems.push('protection failed');
console.log(oj.out);
console.table([{
  'test OS': 'boot + 8 programs',
  instructions: Number(oi.icount).toLocaleString('en'),
  'interp MIPS': (Number(oi.icount) / oi.ms / 1000).toFixed(0),
  'JIT MIPS': (Number(oj.icount) / oj.ms / 1000).toFixed(0),
  speedup: (oi.ms / oj.ms).toFixed(1) + 'x',
  blocks: oj.stats.blocks,
  result: osProblems.length ? 'FAIL: ' + osProblems.join('; ') : 'ok',
}]);
if (osProblems.length) failed = true;

// ---- Milestone 5: Windows programs (level 1), with and without the JIT
const winRows = [];
for (const name of ['hello', 'basics', 'files', 'nbody', 'level2', 'level3']) {
  const exe = new Uint8Array(await readFile(`${dir}/win/${name}.exe`));
  let expected = null;
  try { expected = (await readFile(`${dir}/win/${name}.expected`, 'utf8')); } catch {}
  const runs = [];
  for (const jit of [false, true]) {
    const m = new Machine(ex, { ram: 64 << 20, jit });
    m.startWindows(exe);
    const t = performance.now();
    let st = 0;
    while (st === 0) st = m.run(1000);
    const info = m.winInfo();
    runs.push({ ms: performance.now() - t, out: m.output + `[exit ${info.exit_code}]\n`, info, icount: m.icount() });
  }
  const [a, b] = runs;
  const problems = [];
  if (a.out !== b.out || a.icount !== b.icount) problems.push('JIT and interpreter differ');
  if (expected !== null && a.out !== expected) problems.push('output differs from native: ' + JSON.stringify(a.out.slice(0, 200)));
  if (name === 'level3' && !(a.info.error || '').includes('DDRAW.dll!DirectDrawCreate')) problems.push('level-3 API not reported');
  if (name !== 'level3' && a.info.error) problems.push(a.info.error);
  winRows.push({
    program: name + '.exe', level: a.info.level, instructions: Number(a.icount).toLocaleString('en'),
    'interp ms': a.ms.toFixed(0), 'JIT ms': b.ms.toFixed(0), exit: a.info.exit_code,
    result: problems.length ? 'FAIL: ' + problems.join('; ') : 'ok',
  });
  if (problems.length) failed = true;
}
// level 2: the GUI program, driven with the same input in both modes
{
  const outs = [];
  for (const jit of [false, true]) {
    const m = new Machine(ex, { ram: 64 << 20, jit });
    m.startWindows(new Uint8Array(await readFile(`${dir}/win/window.exe`)));
    const settle = () => { let st; do st = m.run(1000); while (st === 0); return st; };
    settle();
    const [cx, cy] = [102, 74];
    for (const [x, y, b] of [[cx + 198, cy + 186, 1], [cx + 198, cy + 186, 0]]) m.mouse(x, y, b);
    m.keyVk(65, true, 65); m.keyVk(65, false, 0);
    settle();
    for (const [x, y, b] of [[cx + 70, cy + 135, 1], [cx + 70, cy + 135, 0]]) m.mouse(x, y, b);
    const st = settle();
    outs.push({ st, out: m.output, icount: m.icount(), info: m.winInfo() });
  }
  const problems = [];
  if (outs[0].out !== outs[1].out || outs[0].icount !== outs[1].icount) problems.push('JIT and interpreter differ');
  if (!outs[0].out.includes('button clicked') || outs[0].info.exit_code !== 7) problems.push('unexpected trace: ' + JSON.stringify(outs[0].out));
  winRows.push({ program: 'window.exe', level: outs[0].info.level, instructions: Number(outs[0].icount).toLocaleString('en'), 'interp ms': '-', 'JIT ms': '-', exit: outs[0].info.exit_code, result: problems.length ? 'FAIL: ' + problems.join('; ') : 'ok' });
  if (problems.length) failed = true;
}
console.table(winRows);
process.exit(failed ? 1 : 0);
