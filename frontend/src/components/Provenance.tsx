import { Link, useInRouterContext } from 'react-router-dom';
import { isUnavailable } from '../api/client';
import { KIND_MARK, fieldStateText, fieldStateTone, type TraceClaim, type TraceField } from '../lib/provenance';
import { ErrorNote, Section, StatusPill } from './ui';

function TraceRow({ c }: { c: TraceClaim }) {
  return (
    <li className="trace-row">
      <div className={`trace-source trace-${c.kind}`}>
        <span className="trace-mark" aria-hidden="true">{KIND_MARK[c.kind]}</span>
        <span>
          <strong>{c.sourceName}</strong>
          {c.where || c.who ? <span className="muted small"> · {[c.who ? `from ${c.who}` : null, c.where].filter(Boolean).join(' · ')}</span> : null}
        </span>
      </div>
      <span className="trace-arrow" aria-hidden="true">→</span>
      <span className="visually-hidden">said</span>
      <div className="trace-claim">{c.valueText}</div>
    </li>
  );
}

/** The claims behind one or more fields, drawn as source → what it said. No data, no panel. */
export function TraceList({ fields }: { fields: TraceField[] }) {
  return (
    <>
      {fields.map((f) => (
        <div key={f.field} className="trace-field">
          <h3>
            {f.title}{' '}
            {f.state ? <StatusPill text={fieldStateText(f.state)} tone={fieldStateTone(f.state)} /> : null}
          </h3>
          {f.claims.length === 0 ? (
            <p className="muted">Nothing has been captured for this yet.</p>
          ) : (
            <ul className="trace" aria-label={`Where the ${f.title.toLowerCase()} came from`}>
              {f.claims.map((c) => <TraceRow key={c.id} c={c} />)}
            </ul>
          )}
        </div>
      ))}
    </>
  );
}

/** A card titled "Where this came from". Renders nothing when there are no claims to trace. */
export function Provenance({ fields, intro }: { fields: TraceField[]; intro?: string }) {
  const shown = fields.filter((f) => f.claims.length > 0);
  if (shown.length === 0) return null;
  return (
    <Section title="Where this came from">
      <p className="muted">{intro ?? 'Each value below is a claim made by one source. Nothing is treated as fact until the sources agree or someone on your team decides.'}</p>
      <TraceList fields={shown} />
    </Section>
  );
}

/** Shown in place of a page whose server route does not exist yet, or after any other failure. */
export function NotAvailable({ error, what }: { error: unknown; what: string }) {
  const inRouter = useInRouterContext();
  if (!error || !isUnavailable(error)) return null;
  return (
    <div className="note note-pending" role="status">
      <p><strong>{what} is not available yet.</strong> The server you are connected to does not offer this view. It may still be updating.</p>
      {inRouter ? <p><Link to="/">Go back to the review queue</Link></p> : null}
    </div>
  );
}

/** A load failure: "not available yet" for a missing route, the usual plain error otherwise. */
export function LoadProblem({ error, onRetry, what }: { error: unknown; onRetry?: () => void; what: string }) {
  if (!error) return null;
  return isUnavailable(error) ? <NotAvailable error={error} what={what} /> : <ErrorNote error={error} onRetry={onRetry} />;
}
