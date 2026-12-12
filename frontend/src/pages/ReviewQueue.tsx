import { Link } from 'react-router-dom';
import { api } from '../api/client';
import { VoiceEvents } from '../components/Events';
import { SourceHealthPanel } from '../components/SourceHealth';
import { ContextBar, ErrorNote, Loading, Money, Section, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { humanize } from '../lib/format';

export function ReviewQueue() {
  const { snapshot, withSnapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.reviews(snapshot), [snapshot]);
  return (
    <>
      <h1>Review queue</h1>
      <ContextBar env={data} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="review queue" /> : null}
      {data ? (
        <>
          <Section title="Open cases">
            {data.cases.length === 0 ? (
              <p>No discrepancies in captured evidence. This does not claim complete upstream knowledge.</p>
            ) : (
              <ul className="cases">
                {data.cases.map((c) => (
                  <li key={c.id}>
                    <div>
                      <strong>{c.title}</strong>
                      {c.amount_cents !== undefined && c.amount_cents !== null ? <> · <Money cents={c.amount_cents} label="Amount" /></> : null}
                      {c.detail ? <> · {c.detail}</> : null}
                      <div className="muted">{humanize(c.kind)} · {c.source ?? 'source unknown'} · evidence tier {c.evidence_tier ?? 'unknown'}</div>
                    </div>
                    <div>
                      <StatusPill text={humanize(c.state)} tone={c.state === 'resolved' ? 'ok' : 'pending'} />
                      {c.draft_status ? <> <StatusPill text={humanize(c.draft_status)} /></> : null}
                      <div>{c.next_action}</div>
                    </div>
                    <Link to={withSnapshot(`/reviews/${c.id}`)} aria-label={`Review ${c.title}`}>Review →</Link>
                  </li>
                ))}
              </ul>
            )}
          </Section>
          <Section title="Source health">
            <SourceHealthPanel sources={data.sources} />
          </Section>
          <Section title="Latest voice activity">
            <VoiceEvents events={data.voice_events} />
          </Section>
        </>
      ) : null}
    </>
  );
}
