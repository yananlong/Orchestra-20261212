import { useEffect } from 'react';
import { Link, useLocation } from 'react-router-dom';
import { api } from '../api/client';
import { VoiceEvents } from '../components/Events';
import { SourceHealthPanel } from '../components/SourceHealth';
import { ContextBar, ErrorNote, Loading, Money, Section, StatusPill, TermHelp } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { caseStateText, casePlain, detailHelp, humanize, sortByStake, tierHelp, tierText } from '../lib/format';

export function ReviewQueue() {
  const { snapshot, withSnapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.reviews(snapshot), [snapshot]);
  const { hash } = useLocation();
  useEffect(() => {
    if (data && hash) document.getElementById(hash.slice(1))?.scrollIntoView?.();
  }, [data, hash]);
  const anyAmount = !!data?.cases.some((c) => c.amount_cents !== undefined && c.amount_cents !== null);
  return (
    <>
      <h1>Review queue</h1>
      <ol className="howto" aria-label="How this works">
        <li>Open a case.</li>
        <li>Read what each source says.</li>
        <li>Choose what is right and confirm it.</li>
      </ol>
      <p className="intro">These are the cases where the sources disagree or something does not add up. Start at the top: cases that still need a decision come first.</p>
      <ContextBar env={data} sources={data?.sources} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="review queue" /> : null}
      {data ? (
        <>
          <Section title="Open cases">
            {data.cases.length === 0 ? (
              <p>Nothing needs a decision right now. This only covers what has been captured so far, so it does not prove nothing is wrong elsewhere.</p>
            ) : (
              <>
              {anyAmount ? (
                <p className="muted small">Sorted by the amount involved, largest first. Decided cases come last.</p>
              ) : null}
              <ul className="cases">
                {sortByStake(data.cases).map((c) => (
                  <li key={c.id}>
                    <div>
                      <strong>{c.title}</strong>
                      {c.amount_cents !== undefined && c.amount_cents !== null ? <> · Amount involved <Money cents={c.amount_cents} /></> : null}
                      {c.amount_cents === undefined || c.amount_cents === null ? (
                        <div className="muted small">{c.kind === 'pickup' ? 'No amount attached to this case' : 'Amount involved: not known yet'}</div>
                      ) : null}
                      {casePlain(c.kind) ? <div>{casePlain(c.kind)}</div> : null}
                      {c.detail ? <div className="muted">{c.detail}</div> : null}
                      {detailHelp(c.detail) ? <TermHelp term="What does this mean?" help={detailHelp(c.detail)} /> : null}
                      <div className="muted small">From {c.source ?? 'an unknown source'} · <TermHelp term={tierText(c.evidence_tier)} help={tierHelp(c.evidence_tier)} /></div>
                    </div>
                    <div>
                      <StatusPill text={caseStateText(c.state)} tone={c.state === 'resolved' ? 'ok' : 'pending'} />
                      {c.draft_status ? <> <StatusPill text={humanize(c.draft_status)} /></> : null}
                      <div>{c.state === 'resolved' ? 'Decided. Open it to review or change the decision.' : c.next_action}</div>
                    </div>
                    <Link to={withSnapshot(`/reviews/${c.id}`)} aria-label={`Review ${c.title}`}>Review →</Link>
                  </li>
                ))}
              </ul>
              </>
            )}
          </Section>
          <Section title="Source health" id="source-health">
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
