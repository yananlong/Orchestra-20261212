import { Link } from 'react-router-dom';
import { api } from '../api/client';
import { LoadProblem } from '../components/Provenance';
import { FreshnessBadge, Loading, Section, StatusPill } from '../components/ui';
import { friendlyTime, humanize, shortHash } from '../lib/format';
import { useLoad } from '../lib/hooks';
import type { SourceCard } from '../api/types';

const KNOWN_FRESHNESS = ['fresh', 'stale', 'historical', 'empty', 'failed', 'unknown'] as const;
type Fresh = (typeof KNOWN_FRESHNESS)[number];
const asFresh = (f: string | null | undefined): Fresh => (KNOWN_FRESHNESS as readonly string[]).includes(f ?? '') ? (f as Fresh) : 'unknown';

const LABELS: Record<string, string> = {
  Order: 'Orders', Booking: 'Bookings', Customer: 'Customers', Payment: 'Payments', Invoice: 'Invoices',
  PurchaseOrder: 'Purchase orders', Message: 'Messages', Claim: 'Claims', Evidence: 'Evidence items',
  ReviewCase: 'Review cases', Platform: 'Platforms', TourProduct: 'Tour products', Supplier: 'Suppliers', Agent: 'Agents',
};
export function labelText(label: string): string {
  return LABELS[label] ?? `${humanize(label.replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase())}s`;
}

function SourceItem({ s }: { s: SourceCard }) {
  const record = s.role === 'record';
  return (
    <li className={`source-card${record ? ' source-record' : ''}`}>
      <h3>{s.name}</h3>
      <p>
        <StatusPill text={record ? 'Main record' : 'Supporting evidence'} tone={record ? 'ok' : 'neutral'} />{' '}
        <FreshnessBadge value={asFresh(s.freshness)} />
      </p>
      <p className="muted">
        {s.rows === null || s.rows === undefined ? 'Row count not reported' : `${s.rows} ${s.rows === 1 ? 'row' : 'rows'}`} · last read {friendlyTime(s.last_captured_at)}
      </p>
      <details className="tech tech-quiet">
        <summary>Technical details</summary>
        <div className="tech-body small">
          <span>Channel {humanize(s.channel)}</span>
          <span>Source <code>{s.id}</code></span>
          <span>Position <code>{s.cursor ?? 'none'}</code></span>
        </div>
      </details>
    </li>
  );
}

export function SourcesPage() {
  const { data, error, loading, reload } = useLoad(() => api.sourcesOverview(), []);
  const sources = [...(data?.sources ?? [])].sort((a, b) => Number(b.role === 'record') - Number(a.role === 'record'));
  const labels = Object.entries(data?.graph.nodes_by_label ?? {}).sort((a, b) => b[1] - a[1]);
  const total = labels.reduce((n, [, v]) => n + v, 0);
  return (
    <>
      <h1>How the data came together</h1>
      <p className="intro">
        Pecunia reads several sources on a schedule and reconciles them into one saved version of the facts, a graph. Where the sources
        disagree, it does not guess: it opens a case for a person to decide.{' '}
        <Link to="/agents">See the pull agents that do the reading</Link>.
      </p>
      <LoadProblem error={error} onRetry={reload} what="The sources overview" />
      {loading && !data ? <Loading what="sources" /> : null}
      {data ? (
        <div className="flow">
          <Section title="1. Sources">
            <p className="muted">The platform feed is the main record. The rest is supporting evidence that is checked against it.</p>
            {sources.length === 0 ? <p>No sources have been read yet.</p> : (
              <ul className="source-cards" aria-label="Sources">
                {sources.map((s) => <SourceItem key={s.id} s={s} />)}
              </ul>
            )}
          </Section>
          <span className="flow-arrow" aria-hidden="true">→</span>
          <Section title="2. Into the graph">
            <p>
              Saved version <code title={data.snapshot ?? undefined}>{shortHash(data.snapshot)}</code>
              {data.captured_at ? <>, read {friendlyTime(data.captured_at)}</> : null}.
            </p>
            {labels.length === 0 ? <p>The graph is empty so far.</p> : (
              <div className="scroll" role="region" aria-label="Graph contents" tabIndex={0}>
                <table>
                  <caption className="visually-hidden">Records in the graph by type</caption>
                  <thead><tr><th scope="col">Type</th><th scope="col" className="num">Records</th></tr></thead>
                  <tbody>
                    {labels.map(([k, v]) => <tr key={k}><th scope="row">{labelText(k)}</th><td className="num">{v}</td></tr>)}
                  </tbody>
                  <tfoot>
                    <tr><th scope="row">Connections between records</th><td className="num">{data.graph.edges}</td></tr>
                  </tfoot>
                </table>
              </div>
            )}
            <p className="muted small">{total} records in all. Every update creates a new saved version; earlier ones stay available under <Link to="/compare">Compare versions</Link>.</p>
          </Section>
          <span className="flow-arrow" aria-hidden="true">→</span>
          <Section title="3. Out to people">
            <dl className="amounts">
              <dt>Review cases</dt><dd>{data.outputs.review_cases}</dd>
              <dt>Fields the sources disagree on</dt><dd>{data.outputs.conflicted_fields}</dd>
            </dl>
            <p>
              {data.outputs.review_cases === 0 ? 'Nothing needs a decision right now.' : <>Cases are where a person decides what is right. <Link to="/">Open the review queue</Link>.</>}
            </p>
            <p>
              {data.outputs.conflicted_fields === 0 ? 'No tour booking fields are in conflict.' : <>Conflicts show up per field on the <Link to="/tours">tour bookings</Link>, such as a pickup time.</>}
            </p>
          </Section>
        </div>
      ) : null}
    </>
  );
}
