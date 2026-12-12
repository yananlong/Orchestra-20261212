import type {
  BatchKind, DecisionBody, DraftApproveBody, DraftSaveBody, Draft, DecisionRecord,
  AgentList, AgentRunList, IngestResponse, MemoryApproval, MemoryApproveBody, MemoryProposal, MemoryProposalBody,
  OrderList, OrderRead, ReviewDetail, ReviewList, SourcesOverview, TestPayView, TourBookingList, CaptureMode, CompetitorList,
  ClientCallView,
} from './types';

export const MOCK: boolean = import.meta.env.VITE_MOCK === '1';

/** Whether the failed request was loading something (GET) or trying to record something. */
export type ErrorPhase = 'read' | 'write';

export class ApiError extends Error {
  status: number;
  code: string;
  /** Defaults to 'write' so wording never claims that nothing was attempted. request() sets 'read' for GETs. */
  phase: ErrorPhase;
  constructor(status: number, code: string, phase: ErrorPhase = 'write') {
    super(code);
    this.status = status;
    this.code = code;
    this.phase = phase;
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
    let r: unknown;
    try {
      r = await mockHandle(method, path, opts.query ?? {}, opts.body);
    } catch (e) {
      if (e instanceof ApiError && method === 'GET') e.phase = 'read';
      throw e;
    }
    if (sig) releaseIdempotencyKey(sig);
    return r as T;
  }
  const headers: Record<string, string> = { Accept: 'application/json' };
  const key = getOperatorKey();
  if (key) headers['X-API-Key'] = key;
  if (opts.body !== undefined) headers['Content-Type'] = 'application/json';
  if (sig) headers['Idempotency-Key'] = idempotencyKeyFor(sig);
  const phase: ErrorPhase = method === 'GET' ? 'read' : 'write';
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
    throw new ApiError(0, 'network', phase);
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
    throw new ApiError(res.status, code, phase);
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
  ingest: (batch: BatchKind, mode?: CaptureMode) => write<IngestResponse>('POST', '/api/admin/ingest', mode ? { batch, mode } : { batch }),
  sourcesOverview: () => read<SourcesOverview>('/api/sources/overview'),
  agents: () => read<AgentList>('/api/agents'),
  agentRuns: (limit = 50) => request<AgentRunList>('GET', '/api/agents/runs', { query: { limit: String(limit) } }),
  runAgent: (id: string) => write<unknown>('POST', `/api/agents/${encodeURIComponent(id)}/run`, {}),
  pauseAgent: (id: string, paused: boolean) =>
    write<unknown>('POST', `/api/agents/${encodeURIComponent(id)}/pause`, { paused }),
  tourBookings: (snapshot?: string | null) => read<TourBookingList>('/api/tourism/bookings', snapshot),
  competitors: (snapshot?: string | null) => read<CompetitorList>('/api/competitors', snapshot),
  testPay: (token: string) =>
    request<TestPayView>('GET', `/test-pay/${encodeURIComponent(token)}`),
  /** Starts one call to the client of a booking. Nothing about the call comes from the browser. */
  startCall: (bookingRef: string) =>
    write<ClientCallView>('POST', `/api/bookings/${encodeURIComponent(bookingRef)}/call`, {}),
  callState: (bookingRef: string) =>
    read<ClientCallView>(`/api/bookings/${encodeURIComponent(bookingRef)}/call`),
  /** Adds what the client said to the claims again, after a call whose import failed. Never calls. */
  retryCallImport: (bookingRef: string) =>
    write<ClientCallView>('POST', `/api/bookings/${encodeURIComponent(bookingRef)}/call/import`, {}),
};

export const NOT_FOUND_TEXT = 'We could not find that. It may have been removed, or the link may be wrong.';

/**
 * Operator-facing text for a failure. Loading failures say the page could not load; failures to
 * record something say it was not recorded. Neither claims more than we know.
 */
export function describeError(e: unknown): string {
  if (!(e instanceof ApiError)) return 'Something went wrong. Nothing was changed.';
  if (e.status === 409 && (e.code === 'stale_dependency' || e.code === 'conflict')) {
    return 'The evidence changed or the request conflicts with current state. Reopen the current evidence and review it again. The action was not recorded.';
  }
  if (e.status === 404) return `${NOT_FOUND_TEXT} Go back to the review queue.`;
  if (e.phase === 'read') {
    switch (e.status) {
      case 0: return 'We could not load this page because we could not reach the server. Check your connection, then try again.';
      case 401: case 403: return 'We could not load this page because the operator key was not accepted. Ask the person who gave you this link for a valid key.';
      case 429: return 'We could not load this page because there were too many requests just now. Wait a moment, then try again.';
      default: return 'We could not load this page. Nothing was changed. Try again in a moment.';
    }
  }
  switch (e.status) {
    case 0: return 'We could not reach the server, so we cannot confirm the action. Trying again is safe: it will not be recorded twice.';
    case 400: return 'The details entered were not accepted. Check each field and try again. The action was not recorded.';
    case 401: case 403: return 'The operator key was not accepted, so the action was not recorded. Ask the person who gave you this link for a valid key.';
    case 422:
      return e.code === 'invalid_allocation'
        ? 'The allocation was rejected. Amounts must conserve exactly. No invoice cost was recognised.'
        : 'The new information was rejected, so nothing changed. The previous version is still in place.';
    case 429: return 'There were too many requests just now, so the action was not recorded. Wait a moment, then try again.';
    case 502: case 503: return 'The source or service is unavailable, so the action was not recorded. Try again in a moment.';
    default: return 'The action was not recorded.';
  }
}
export const isNotFound = (e: unknown): boolean => e instanceof ApiError && e.status === 404;
export const isWriteFailure = (e: unknown): boolean => e instanceof ApiError && e.phase === 'write';
export const isStale = (e: unknown): boolean =>
  e instanceof ApiError && e.status === 409 && (e.code === 'stale_dependency' || e.code === 'conflict');

/**
 * True when the server we are talking to does not offer this view yet (older build): the route is
 * missing, or the answer was not JSON at all. Pages show a plain "not available yet" note instead
 * of a failure.
 */
export const isUnavailable = (e: unknown): boolean =>
  (e instanceof ApiError && (e.status === 404 || e.status === 405 || e.status === 501)) || e instanceof SyntaxError;
