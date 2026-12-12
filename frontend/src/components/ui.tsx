import { useId, useState, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { MOCK, describeError, isStale } from '../api/client';
import type { Envelope, Evidence, Freshness } from '../api/types';
import { formatMoney, formatTime, humanize, shortHash } from '../lib/format';

export function Money({ cents, label }: { cents: number | null | undefined; label?: string }) {
  const unknown = cents === null || cents === undefined;
  return (
    <span className={unknown ? 'amount unknown' : 'amount'}>
      {label ? <span className="visually-hidden">{label} </span> : null}
      {formatMoney(cents)}
    </span>
  );
}

const FRESH_TEXT: Record<string, string> = {
  fresh: 'Fresh',
  stale: 'Stale',
  historical: 'Historical',
  empty: 'Empty',
  failed: 'Failed',
  unknown: 'Unknown',
};
const FRESH_MARK: Record<string, string> = { fresh: '●', stale: '▲', historical: '◷', empty: '○', failed: '✕', unknown: '?' };

/** Freshness is always written out; colour is secondary. */
export function FreshnessBadge({ value }: { value: Freshness | 'failed' | 'unknown' | null | undefined }) {
  const v = value ?? 'unknown';
  return (
    <span className={`badge badge-${v}`}>
      <span aria-hidden="true">{FRESH_MARK[v] ?? '?'}</span> {FRESH_TEXT[v] ?? humanize(v)}
    </span>
  );
}

export function StatusPill({ text, tone = 'neutral' }: { text: string; tone?: 'neutral' | 'ok' | 'pending' | 'error' }) {
  return <span className={`pill pill-${tone}`}>{text}</span>;
}

export function ErrorNote({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  if (!error) return null;
  return (
    <div className="note note-error" role="alert">
      <p>{describeError(error)}</p>
      {onRetry && isStale(error) ? <button type="button" onClick={onRetry}>Reopen current evidence</button> : null}
    </div>
  );
}

export function MockBadge() {
  return MOCK ? <span className="pill pill-pending" title="No backend is connected">Mock data</span> : null;
}

export function ContextBar({ env }: { env: Envelope | null }) {
  if (!env) return null;
  const historical = env.freshness === 'historical';
  return (
    <div className="context" aria-label="Selected snapshot">
      <span>{historical ? 'Historical' : 'Latest'} · <code title={env.snapshot ?? undefined}>{shortHash(env.snapshot)}</code></span>
      <span>Submitted {formatTime(env.submitted_at)}</span>
      <span>Portal captured {formatTime(env.captured_at)}</span>
      <FreshnessBadge value={env.freshness} />
      {historical ? (
        <p className="note note-pending" role="status">
          Historical view of {env.snapshot}. Read-only: write actions are hidden or disabled.{' '}
          <Link to="?">Return to latest</Link>
        </p>
      ) : null}
    </div>
  );
}

export function Section({ title, children, id }: { title: string; children: ReactNode; id?: string }) {
  const hid = useId();
  return (
    <section aria-labelledby={id ?? hid} className="card">
      <h2 id={id ?? hid}>{title}</h2>
      {children}
    </section>
  );
}

/** Evidence with a locator, time and precision. The extract is a disclosure. */
export function EvidenceList({ items }: { items: Evidence[] }) {
  if (!items.length) return <p className="muted">No evidence cited.</p>;
  return (
    <ul className="evidence">
      {items.map((e) => <EvidenceItem key={e.evidence_id} e={e} />)}
    </ul>
  );
}
function EvidenceItem({ e }: { e: Evidence }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  return (
    <li>
      <div className="evidence-head">
        <strong>{e.evidence_id}</strong> <span className="muted">{humanize(e.source_type)} · {e.locator}</span>
      </div>
      <div className="muted">
        Source time {formatTime(e.source_time, e.precision)} · observed {formatTime(e.observed_at)}
        {e.tier ? ` · tier ${e.tier}` : ''}
      </div>
      <button type="button" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)} className="link-button">
        {open ? 'Hide extract' : 'Show extract'}
      </button>
      {open ? <blockquote id={id}>{e.extract ?? 'Extract unknown'}</blockquote> : null}
    </li>
  );
}

export function Field({ label, children, hint }: { label: string; children: (id: string) => ReactNode; hint?: string }) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      {children(id)}
      {hint ? <small className="muted">{hint}</small> : null}
    </div>
  );
}

export function Loading({ what }: { what: string }) {
  return <p role="status" aria-live="polite" className="muted">Loading {what}…</p>;
}

export function EvidenceChecks({
  options, selected, onChange, disabled, legend,
}: { options: { id: string; label: string }[]; selected: string[]; onChange: (ids: string[]) => void; disabled?: boolean; legend: string }) {
  return (
    <fieldset disabled={disabled}>
      <legend>{legend}</legend>
      {options.map((o) => (
        <label key={o.id} className="check">
          <input
            type="checkbox"
            checked={selected.includes(o.id)}
            onChange={(e) => onChange(e.target.checked ? [...selected, o.id] : selected.filter((x) => x !== o.id))}
          />
          {o.label}
        </label>
      ))}
    </fieldset>
  );
}
