import { useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import type { BatchKind, CaptureMode, IngestResponse } from '../api/types';
import { ErrorNote, Section } from '../components/ui';
import { useAction, useSnapshotParam } from '../lib/hooks';
import { friendlyTime } from '../lib/format';
import { batchLabel, importedText, knownVersions, newCasesText, rememberVersion } from '../lib/plain';

const BATCHES: { kind: BatchKind; label: string; help: string }[] = [
  { kind: 'baseline', label: 'Load the starting orders', help: 'Reads all five orders from the booking portal and brings in the saved chats, supplier orders and documents that go with them. Do this first.' },
  { kind: 'late_invoice', label: 'Add the late supplier invoice', help: 'Adds the supplier invoice that arrived late for booking 4471 and prepares a draft question to the supplier.' },
  { kind: 'grouped_invoice', label: 'Add the shared supplier invoice', help: 'Adds one supplier bill that covers several bookings. Use it after the reusable rule has been approved.' },
  { kind: 'supplier_clarification', label: 'Add the supplier’s reply', help: 'Adds the supplier’s answer about that shared bill as evidence for you to review.' },
  { kind: 'refresh', label: 'Re-read the booking portal', help: 'Reads every portal page again to pick up anything that changed.' },
];const COMPETITOR_MODES: { mode: CaptureMode; label: string; help: string }[] = [
  { mode: 'catalogue_listing', label: 'Read competitor prices (listing pages)', help: 'Reads the competitor catalogue\u2019s listing pages: every tour\u2019s price, operator, times and last-updated time. Use this for repeated reads.' },
  { mode: 'catalogue_full', label: 'Read the whole competitor catalogue', help: 'Reads every page of the competitor catalogue, including each tour\u2019s full terms. This reads about 219 pages.' },
];

export function IngestPage() {
  const { snapshot } = useSnapshotParam();
  const action = useAction();
  const [last, setLast] = useState<{ kind: BatchKind; res: IngestResponse; previous: string | null } | null>(null);
  const [asking, setAsking] = useState<BatchKind | null>(null);
  const [competitorMode, setCompetitorMode] = useState<CaptureMode | null>(null);
  const readOnly = !!snapshot;
  const chosen = BATCHES.find((b) => b.kind === asking) ?? null;

  async function go(kind: BatchKind) {
    setLast(null);
    setAsking(null);
    setCompetitorMode(null);
    const prev = knownVersions().at(-1)?.id ?? null;
    const res = await action.run(() => (kind === 'competitor_catalogue' && competitorMode ? api.ingest(kind, competitorMode) : api.ingest(kind)));
    if (res) {
      rememberVersion({ id: res.snapshot, label: batchLabel(kind), at: res.submitted_at });
      setLast({ kind, res, previous: prev && prev !== res.snapshot ? prev : null });
    }
  }
  return (
    <>
      <h1>Update data</h1>
      <p>Use this page to bring new information into Pecunia, such as portal orders and supplier invoices, so the review queue and every figure are up to date.</p>
      {readOnly ? (
        <p className="note note-pending" role="status">
          You are looking at an older saved version, so nothing can be updated here. To continue: open this page without a version selected.
        </p>
      ) : null}
      <Section title="Choose what to bring in">
        <ul className="plain batches">
          {BATCHES.map((b) => (
            <li key={b.kind}>
              <button type="button" disabled={readOnly || action.busy} onClick={() => setAsking(b.kind)}>{b.label}</button>
              <span className="muted"> {b.help}</span>
            </li>
          ))}
        </ul>
        <h2>Competitor catalogue</h2>
        <p className="muted">Reads public offer pages from other operators. It does not touch the booking portal or our prices.</p>
        <ul className="plain batches">
          {COMPETITOR_MODES.map((c) => (
            <li key={c.mode}>
              <button type="button" disabled={readOnly || action.busy} onClick={() => { setAsking('competitor_catalogue'); setCompetitorMode(c.mode); }}>{c.label}</button>
              <span className="muted"> {c.help}</span>
            </li>
          ))}
        </ul>
        {chosen && !readOnly ? (
          <div className="confirm" role="group" aria-label="Confirm the update">
            <p><strong>{chosen.label}?</strong> This adds a new saved version of the data and may add cases to the review queue. Earlier versions stay available for comparison.</p>
            <button type="button" className="primary" disabled={action.busy} onClick={() => go(chosen.kind)}>Yes, update the data</button>
            {' '}
            <button type="button" onClick={() => setAsking(null)}>Cancel</button>
          </div>
        ) : null}
        <div aria-live="polite">
          {action.busy ? <p>Updating the data… this can take a little while.</p> : null}
          <ErrorNote error={action.error} />
          {last ? (
            <div className="note note-ok">
              <p><strong>Update published:</strong> {batchLabel(last.kind)}.</p>
              <p>Brought in {importedText(last.res.imported)}. {newCasesText(last.res.new_review_cases)}</p>
              {last.res.sources?.some((s) => s.state === 'failed') ? (
                <p className="note note-pending">{last.res.sources.filter((s) => s.state === 'failed').map((s) => `${s.source_id}: ${s.error ?? 'could not be read'}`).join('. ')}.</p>
              ) : null}
              {last.kind === 'competitor_catalogue' ? <p><Link to="/competitors">Open competitor prices</Link></p> : null}
              <p>
                Saved {friendlyTime(last.res.submitted_at)}
                {last.res.captured_at ? `; portal read ${friendlyTime(last.res.captured_at)}` : '; the portal was not read in this update'}.
              </p>
              <p>
                <Link to="/">Open the review queue</Link>
                {last.previous ? <>{' · '}<Link to={`/compare?a=${encodeURIComponent(last.previous)}&b=${encodeURIComponent(last.res.snapshot)}&order=harbor-4471`}>See what changed since the previous update</Link></> : null}
              </p>
              <details className="tech">
                <summary>Technical details</summary>
                <div className="tech-body">
                  <span>Batch {last.res.batch_id} ({last.kind})</span>
                  <span>Snapshot {last.res.snapshot}</span>
                </div>
              </details>
            </div>
          ) : (
            !action.busy && !action.error ? <p className="muted">Nothing here yet — the result of your update will appear here.</p> : null
          )}
        </div>
      </Section>
    </>
  );
}
