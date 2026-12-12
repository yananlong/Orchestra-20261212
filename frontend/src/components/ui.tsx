import { useId, useState, type ReactNode } from 'react';
import { Link, useInRouterContext, useLocation } from 'react-router-dom';
import { MOCK, NOT_FOUND_TEXT, describeError, isNotFound, isStale, isWriteFailure } from '../api/client';
import type { Envelope, Evidence, Freshness, SourceHealth } from '../api/types';
import { formatMoney, formatTime, isReadOnly, friendlyTime, friendlyTimeAt, humanize, shortHash, tierHelp, tierText } from '../lib/format';
import { KIND_LABEL, shortWhere, sourceKind } from '../lib/provenance';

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

/**
 * A failure in words, with a way forward. A retry button appears for any failure when `onRetry` is
 * passed, except "not found" (retrying cannot help, so it offers the way back instead). Loading
 * failures offer "Try again". Failed writes never claim to re-send: the button reloads the page,
 * so it is named for that.
 */
export function ErrorNote({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  const inRouter = useInRouterContext();
  if (!error) return null;
  const missing = isNotFound(error);
  const label = isStale(error) ? 'Reopen current evidence' : isWriteFailure(error) ? 'Reload this page' : 'Try again';
  return (
    <div className="note note-error" role="alert">
      {missing && inRouter ? (
        <>
          <p>{NOT_FOUND_TEXT}</p>
          <p><Link to="/">Go back to the review queue</Link></p>
        </>
      ) : <p>{describeError(error)}</p>}
      {onRetry && !missing ? <button type="button" onClick={onRetry}>{label}</button> : null}
    </div>
  );
}

export function MockBadge() {
  return MOCK ? <span className="pill pill-pending" title="No backend is connected">Mock data</span> : null;
}

export function ContextBar({ env, sources }: { env: Envelope | null; sources?: SourceHealth[] }) {
  const loc = useLocation();
  if (!env) return null;
  const historical = env.freshness === 'historical';
  const readOnly = isReadOnly(env.freshness);
  const askedForSaved = new URLSearchParams(loc.search).has('snapshot');
  const stamp = env.captured_at ?? env.submitted_at;
  const updated = friendlyTime(stamp);
  const onQueue = loc.pathname === '/';
  const affected = (sources ?? []).filter((s) => s.freshness !== 'fresh' || s.error).map((s) => s.label);
  return (
    <div className="context" aria-label="Selected snapshot">
      {env.freshness === 'stale' ? (
        <p className="note note-pending" role="status">
          <strong>Some of this information may be out of date.</strong> Last update: {updated}.{' '}
          {onQueue ? (
            affected.length ? <>Affected: {affected.join('; ')}.</> : null
          ) : (
            <Link to={{ pathname: '/', search: loc.search, hash: 'source-health' }}>See which source</Link>
          )}
        </p>
      ) : null}
      {env.freshness === 'fresh' ? (
        <p className="status-line">
          Showing the latest information. Updated {updated}.
          {askedForSaved && !readOnly ? ' The saved version you opened is the latest one, so changes are allowed.' : ''}
        </p>
      ) : null}
      {env.freshness === 'empty' ? <p className="status-line">Nothing has been captured yet, so changes are turned off for now.</p> : null}
      {historical ? (
        <p className="note note-pending" role="status">
          You are viewing a saved version{stamp ? ` from ${updated}` : ''}, not the latest. Read-only: changes are turned off here.{' '}
          <Link to="?">Return to latest</Link>
        </p>
      ) : null}
      <details className="tech tech-quiet">
        <summary>Technical details</summary>
        <div className="tech-body">
          <span>{historical ? 'Historical' : 'Latest'} · <code title={env.snapshot ?? undefined}>{shortHash(env.snapshot)}</code></span>
          <span>Submitted {formatTime(env.submitted_at)}</span>
          <span>Portal captured {formatTime(env.captured_at)}</span>
          <FreshnessBadge value={env.freshness} />
        </div>
      </details>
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

/** A term the reader may not know, with one plain line behind a disclosure. */
export function TermHelp({ term, help }: { term: string; help: string | null }) {
  if (!help) return <>{term}</>;
  return (
    <details className="term-help">
      <summary>{term}</summary>
      <p>{help}</p>
    </details>
  );
}

const EVIDENCE_SHOWN = 3;

/** Evidence with a locator, time and precision. The extract is a disclosure. Long lists fold after three. */
export function EvidenceList({ items }: { items: Evidence[] }) {
  const [all, setAll] = useState(false);
  const listId = useId();
  if (!items.length) return <p className="muted">No evidence cited.</p>;
  const fold = items.length > 4 && !all;
  const shown = fold ? items.slice(0, EVIDENCE_SHOWN) : items;
  return (
    <>
      <ul className="evidence" id={listId}>
        {shown.map((e) => <EvidenceItem key={e.evidence_id} e={e} />)}
      </ul>
      {items.length > 4 ? (
        <button type="button" className="link-button" aria-expanded={all} aria-controls={listId} onClick={() => setAll(!all)}>
          {all ? 'Show fewer sources' : `Show ${items.length - EVIDENCE_SHOWN} more sources`}
        </button>
      ) : null}
    </>
  );
}
function EvidenceItem({ e }: { e: Evidence }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const kind = sourceKind({ source_type: e.source_type, locator: e.locator });
  return (
    <li>
      <div className="evidence-head">
        {/* A call transcript is stored as a message source; name it for what it is and keep its internal reference out of the heading. */}
        {kind === 'call' ? (
          <><strong>{KIND_LABEL.call}</strong> <span className="muted">· {shortWhere(e.locator) ?? 'transcript'}</span></>
        ) : (
          <><strong>{humanize(e.source_type).replace(/^Whatsapp/, 'WhatsApp')}</strong> <span className="muted">· {e.locator}</span></>
        )}
      </div>
      <div className="muted">
        Seen {friendlyTime(e.observed_at)}
        {e.source_time ? ` · dated ${friendlyTimeAt(e.source_time, e.precision)}` : ''}
        {e.tier ? <> · <TermHelp term={tierText(e.tier)} help={tierHelp(e.tier)} /></> : null}
      </div>
      <details className="tech tech-quiet">
        <summary>Reference details</summary>
        <div className="tech-body small">
          <span>Reference <code>{e.evidence_id}</code></span>
          <span>Source time {formatTime(e.source_time, e.precision)}</span>
          <span>Seen {formatTime(e.observed_at)}</span>
        </div>
      </details>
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
