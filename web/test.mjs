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
process.exit(failed ? 1 : 0);
