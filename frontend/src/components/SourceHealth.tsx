import type { SourceHealth } from '../api/types';
import { FreshnessBadge } from './ui';
import { formatTime, humanize } from '../lib/format';

const unk = (v: unknown) => (v === null || v === undefined ? 'Unknown' : String(v));

export function SourceHealthPanel({ sources }: { sources: SourceHealth[] }) {
  if (!sources.length) return <p className="muted">No source health recorded yet.</p>;
  return (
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
  );
}
