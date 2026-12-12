import type {
  BatchKind, DecisionBody, DraftApproveBody, DraftSaveBody, Draft, DecisionRecord,
  IngestResponse, MemoryApproval, MemoryApproveBody, MemoryProposal, MemoryProposalBody,
  OrderList, OrderRead, ReviewDetail, ReviewList, TestPayView,
} from './types';

export const MOCK: boolean = import.meta.env.VITE_MOCK === '1';

export class ApiError extends Error {
  status: number;
  code: string;
  constructor(status: number, code: string) {
    super(code);
    this.status = status;
    this.code = code;
  }
}

// ---- operator key: memory first, sessionStorage as backup (cleared on tab close) ----
const KEY_STORE = 'pecunia.operatorKey';
let memoryKey: string | null = null;
export function getOperatorKey(): string | null {
  if (memoryKey) return memoryKey;
  try {
    memoryKey = sessionStorage.getItem(KEY_STORE);
  } catch {
    /* storage unavailable */
  }
  return memoryKey;
}
// Local demo convenience: pre-fill the documented demo key when none is stored.
export const DEMO_OPERATOR_KEY = 'demo-operator';
export function setOperatorKey(k: string): void {
  memoryKey = k;
  try {
    sessionStorage.setItem(KEY_STORE, k);
  } catch {
    /* ignore */
  }
}
export function clearOperatorKey(): void {
  memoryKey = null;
  try {
    sessionStorage.removeItem(KEY_STORE);
  } catch {
    /* ignore */
  }
}

// ---- idempotency: one key per distinct action, reused on retry until it succeeds ----
const pendingKeys = new Map<string, string>();
export function idempotencyKeyFor(signature: string): string {
  let k = pendingKeys.get(signature);
  if (!k) {
    k = crypto.randomUUID();
    pendingKeys.set(signature, k);
  }
  return k;
}
export function releaseIdempotencyKey(signature: string): void {
  pendingKeys.delete(signature);
}

interface Opts {
  body?: unknown;
  idempotency?: string; // signature for the Idempotency-Key
  query?: Record<string, string | undefined | null>;
}

function withQuery(path: string, q?: Opts['query']): string {
  if (!q) return path;
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(q)) if (v) p.set(k, v);
  const s = p.toString();
  return s ? `${path}?${s}` : path;
}

async function request<T>(method: string, path: string, opts: Opts = {}): Promise<T> {
  const url = withQuery(path, opts.query);
  const sig = opts.idempotency ? `${method} ${url} ${JSON.stringify(opts.body ?? null)}` : null;
  if (MOCK) {
    const { mockHandle } = await import('./mock');
    const r = await mockHandle(method, path, opts.query ?? {}, opts.body);
    if (sig) releaseIdempotencyKey(sig);
    return r as T;
  }
  const headers: Record<string, string> = { Accept: 'application/json' };
  const key = getOperatorKey();
  if (key) headers['X-API-Key'] = key;
  if (opts.body !== undefined) headers['Content-Type'] = 'application/json';
  if (sig) headers['Idempotency-Key'] = idempotencyKeyFor(sig);
  let res: Response;
  try {
    res = await fetch(url, {
      method,
      headers,
      cache: 'no-store',
      credentials: 'same-origin',
      body: opts.body === undefined ? undefined : JSON.stringify(opts.body),
    });
  } catch {
    // Network failure: keep the idempotency key so a retry reuses it.
    throw new ApiError(0, 'network');
  }
  if (!res.ok) {
    let code = 'unavailable';
    try {
      const j = (await res.json()) as { error?: string };
      if (j.error) code = j.error;
    } catch {
      /* non-JSON body */
    }
    // A definitive answer ends the attempt; 5xx/timeouts keep the key for retry.
    if (sig && res.status < 500 && res.status !== 429) releaseIdempotencyKey(sig);
    throw new ApiError(res.status, code);
  }
  if (sig) releaseIdempotencyKey(sig);
  return (await res.json()) as T;
}

const read = <T,>(path: string, snapshot?: string | null) =>
  request<T>('GET', path, { query: { snapshot } });
const write = <T,>(method: string, path: string, body: unknown) =>
  request<T>(method, path, { body, idempotency: 'write' });

export const api = {
  orders: (snapshot?: string | null) => read<OrderList>('/api/orders', snapshot),
  order: (id: string, snapshot?: string | null) =>
    read<OrderRead>(`/api/orders/${encodeURIComponent(id)}`, snapshot),
  reviews: (snapshot?: string | null) => read<ReviewList>('/api/reviews', snapshot),
  review: (id: string, snapshot?: string | null) =>
    read<ReviewDetail>(`/api/reviews/${encodeURIComponent(id)}`, snapshot),
  saveDraft: (id: string, body: DraftSaveBody) =>
    write<Draft>('PUT', `/api/reviews/${encodeURIComponent(id)}/draft`, body),
  approveDraft: (id: string, body: DraftApproveBody) =>
    write<Draft>('POST', `/api/reviews/${encodeURIComponent(id)}/draft/approve`, body),
  decide: (id: string, body: DecisionBody) =>
    write<DecisionRecord>('POST', `/api/reviews/${encodeURIComponent(id)}/decision`, body),
  propose: (body: MemoryProposalBody) =>
    write<MemoryProposal>('POST', '/api/memory/proposals', body),
  approveProposal: (id: string, body: MemoryApproveBody) =>
    write<MemoryApproval>('POST', `/api/memory/proposals/${encodeURIComponent(id)}/approve`, body),
  ingest: (batch: BatchKind) => write<IngestResponse>('POST', '/api/admin/ingest', { batch }),
  testPay: (token: string) =>
    request<TestPayView>('GET', `/test-pay/${encodeURIComponent(token)}`),
};

/** Operator-facing text for a failed action. Never claims the action happened. */
export function describeError(e: unknown): string {
  if (!(e instanceof ApiError)) return 'Something went wrong. Nothing was changed.';
  if (e.status === 409 && (e.code === 'stale_dependency' || e.code === 'conflict')) {
    return 'The evidence changed or the request conflicts with current state. Reopen the current evidence and review it again. The action was not recorded.';
  }
  switch (e.status) {
    case 0: return 'We could not reach the server, so we cannot confirm the action. Trying again is safe: it will not be recorded twice.';
    case 400: return 'The details entered were not accepted. Check each field and try again. The action was not recorded.';
    case 401: case 403: return 'The operator key was not accepted. Sign in again.';
    case 404: return 'Not found. The selection was kept.';
    case 422:
      return e.code === 'invalid_allocation'
        ? 'The allocation was rejected. Amounts must conserve exactly. No invoice cost was recognised.'
        : 'The new information was rejected, so nothing changed. The previous version is still in place.';
    case 429: return 'Too many requests. Try again later.';
    case 502: case 503: return 'The source or service is unavailable. Try again later.';
    default: return 'The action was not recorded.';
  }
}
export const isStale = (e: unknown): boolean =>
  e instanceof ApiError && e.status === 409 && (e.code === 'stale_dependency' || e.code === 'conflict');
