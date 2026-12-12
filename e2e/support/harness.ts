import { execFileSync, spawn, spawnSync, type ChildProcess } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync, openSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
export const ROOT = path.resolve(here, '..', '..');
export const STATE_FILE = path.resolve(here, '..', '.run-state.json');

export const KEYS = { operator: 'e2e-operator', voice: 'e2e-voice' };

export interface RunState {
  base: string;
  dataDir: string;
  pids: number[]; // server first, then descendants recorded after readiness
}

function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const s = createServer();
    s.once('error', reject);
    s.listen(0, '127.0.0.1', () => {
      const { port } = s.address() as { port: number };
      s.close(() => resolve(port));
    });
  });
}

/** All descendants of a pid (children, grandchildren...) via pgrep -P. */
export function descendants(pid: number): number[] {
  const out: number[] = [];
  const queue = [pid];
  while (queue.length) {
    const p = queue.shift()!;
    const r = spawnSync('pgrep', ['-P', String(p)], { encoding: 'utf8' });
    for (const line of (r.stdout ?? '').split('\n')) {
      const n = Number(line.trim());
      if (n > 0 && !out.includes(n)) {
        out.push(n);
        queue.push(n);
      }
    }
  }
  return out;
}

const alive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** SIGTERM, wait up to `ms`, then SIGKILL. Only ever signals the exact pid given. */
async function stopPid(pid: number, ms: number): Promise<void> {
  if (!alive(pid)) return;
  try { process.kill(pid, 'SIGTERM'); } catch { /* gone */ }
  const end = Date.now() + ms;
  while (Date.now() < end && alive(pid)) await sleep(100);
  if (alive(pid)) {
    try { process.kill(pid, 'SIGKILL'); } catch { /* gone */ }
    const end2 = Date.now() + 2000;
    while (Date.now() < end2 && alive(pid)) await sleep(50);
  }
}

export async function stopRecorded(pids: number[]): Promise<void> {
  // Server first, then the children recorded at start (the gateway may outlive it).
  for (const pid of pids) await stopPid(pid, 4000);
}

export async function startServer(): Promise<{ state: RunState; child: ChildProcess }> {
  const bin = path.join(ROOT, 'backend', 'target', 'debug', 'pecunia');
  if (!existsSync(bin)) throw new Error(`Missing ${bin}. Run: cd backend && cargo build`);
  const dist = path.join(ROOT, 'frontend', 'dist');
  // Always rebuild so the suite tests the current sources (about a second).
  execFileSync('npm', ['run', 'build'], { cwd: path.join(ROOT, 'frontend'), stdio: 'ignore' });
  if (!existsSync(path.join(dist, 'index.html'))) throw new Error('frontend build produced no dist');
  const dataDir = mkdtempSync(path.join(tmpdir(), 'pecunia-e2e-'));
  const port = await freePort();
  const base = `http://127.0.0.1:${port}`;
  const log = openSync(path.join(dataDir, 'server.log'), 'a');
  const env = {
    ...process.env,
    PECUNIA_OPERATOR_KEY: KEYS.operator,
    PECUNIA_VOICE_KEY: KEYS.voice,
    PECUNIA_TOKEN_SECRET: 'e2e-secret',
    PECUNIA_EVIDENCE_KEY: randomBytes(32).toString('hex'),
    PECUNIA_DATA_DIR: path.join(dataDir, 'data'),
    PECUNIA_BIND: `127.0.0.1:${port}`,
    PECUNIA_ORIGIN: base,
    PECUNIA_FRONTEND_DIST: dist,
    PECUNIA_CAPTURE_MODE: 'simulated',
  };
  const child = spawn(bin, [], { env, stdio: ['ignore', log, log] });
  const pid = child.pid!;
  const state: RunState = { base, dataDir, pids: [pid] };
  // Record the pid immediately so teardown can stop it even if startup fails.
  writeFileSync(STATE_FILE, JSON.stringify(state));
  let exited = false;
  child.once('exit', () => { exited = true; });
  const deadline = Date.now() + 90_000;
  for (;;) {
    if (exited) throw new Error(`pecunia exited early; see ${dataDir}/server.log`);
    if (Date.now() > deadline) throw new Error(`pecunia not ready; see ${dataDir}/server.log`);
    try {
      const r = await fetch(`${base}/health`);
      if (r.ok) break;
    } catch { /* not up yet */ }
    await sleep(250);
    // keep recording children as they appear
    state.pids = [pid, ...descendants(pid)];
    writeFileSync(STATE_FILE, JSON.stringify(state));
  }
  state.pids = [pid, ...descendants(pid)];
  writeFileSync(STATE_FILE, JSON.stringify(state));
  return { state, child };
}

export function readState(): RunState | null {
  try { return JSON.parse(readFileSync(STATE_FILE, 'utf8')) as RunState; } catch { return null; }
}

export async function teardown(): Promise<void> {
  const s = readState();
  if (!s) return;
  // Refresh the list (children may have been spawned late) without dropping recorded ones.
  const extra = alive(s.pids[0]) ? descendants(s.pids[0]) : [];
  const all = [...new Set([...s.pids, ...extra])];
  await stopRecorded(all);
  rmSync(STATE_FILE, { force: true });
  if (process.env.E2E_KEEP_DATA !== '1') rmSync(s.dataDir, { recursive: true, force: true });
}
