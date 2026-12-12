import { Link } from 'react-router-dom';
import type { SourceHealth } from '../api/types';
import { FreshnessBadge } from './ui';
import { canRetryFromUpdatePage, formatTime, friendlyTime, humanize, plainSourceError, sourceImpact } from '../lib/format';

const unk = (v: unknown) => (v === null || v === undefined ? 'Unknown' : String(v));

/** Why a source is not fully up to date, in a sentence. Never invents a reason. */
function problemText(s: SourceHealth): string {
  const why = plainSourceError(s.error);
  const impact = sourceImpact(s.source_id, s.label);
  if (why) return `${why} ${impact}`;
  if (s.freshness === 'stale') return `Last successful update was ${friendlyTime(s.last_success_at)}. ${impact}`;
  if (s.freshness === 'failed') return `The last attempt to read this source did not work. ${impact}`;
  return 'Its state is not known yet.';
}

export function SourceHealthPanel({ sources }: { sources: SourceHealth[] }) {
  if (!sources.length) return <p className="muted">No source health recorded yet.</p>;
  const problems = sources.filter((s) => s.freshness !== 'fresh' || s.error);
  const ok = sources.length - problems.length;
  return (
    <>
      <p role="status">
        {problems.length === 0
          ? `All ${sources.length} sources are up to date.`
          : `${ok} of ${sources.length} sources are up to date. ${problems.length === 1 ? 'One needs attention:' : `${problems.length} need attention:`}`}
      </p>
      {problems.length ? (
        <ul className="plain source-problems">
          {problems.map((s) => (
            <li key={s.source_id}>
              <FreshnessBadge value={s.freshness} /> <strong>{s.label}</strong>. {problemText(s)}
              {canRetryFromUpdatePage(s.source_id, s.label) ? <> <Link to="/ingest">Try again on the Update data page</Link></> : null}
            </li>
          ))}
        </ul>
      ) : null}
      <details className="tech">
        <summary>Show details for every source</summary>
        <table className="stack">
          <caption className="visually-hidden">Per-source health</caption>
          <thead>
            <tr>
              <th scope="col">Source</th><th scope="col">State</th><th scope="col">Last attempt</th>
              <th scope="col">Last success</th><th scope="col">Source time</th><th scope="col">Access</th>
              <th scope="col" className="num">Backlog</th><th scope="col">Error</th>
            </tr>
          </thead>
          <tbody>
            {sources.map((s) => (
              <tr key={s.source_id}>
                <th scope="row" data-label="Source">{s.label}</th>
                <td data-label="State"><FreshnessBadge value={s.freshness} /></td>
                <td data-label="Last attempt">{formatTime(s.last_attempt_at)}</td>
                <td data-label="Last success">{formatTime(s.last_success_at)}</td>
                <td data-label="Source time">{formatTime(s.source_time, s.source_time_precision)}</td>
                <td data-label="Access">{s.access_state ? humanize(s.access_state) : 'Unknown'}</td>
                <td data-label="Backlog" className="num">{unk(s.backlog)}</td>
                <td data-label="Error">{s.error ?? 'None reported'}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </details>
    </>
  );
}
