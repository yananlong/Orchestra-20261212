import { useState } from 'react';
import { api } from '../api/client';
import type { BatchKind, IngestResponse } from '../api/types';
import { ErrorNote, Section } from '../components/ui';
import { useAction, useSnapshotParam } from '../lib/hooks';
import { formatTime } from '../lib/format';

const BATCHES: { kind: BatchKind; label: string; help: string }[] = [
  { kind: 'baseline', label: 'Baseline', help: 'Capture all portal pages and import bundled chats, POs and evidence.' },
  { kind: 'late_invoice', label: 'Late invoice', help: 'Add I1 to the 4471 PO and prepare its draft.' },
  { kind: 'grouped_invoice', label: 'Grouped invoice', help: 'Import G1 after rule approval.' },
  { kind: 'supplier_clarification', label: 'Supplier clarification', help: 'Import the staged G1 response as evidence for review.' },
  { kind: 'refresh', label: 'Refresh portal', help: 'Recapture all portal pages.' },
];

export function IngestPage() {
  const { snapshot } = useSnapshotParam();
  const action = useAction();
  const [last, setLast] = useState<{ kind: BatchKind; res: IngestResponse } | null>(null);
  const readOnly = !!snapshot;
  async function go(kind: BatchKind) {
    setLast(null);
    const res = await action.run(() => api.ingest(kind));
    if (res) setLast({ kind, res });
  }
  return (
    <>
      <h1>Ingest controls</h1>
      {readOnly ? <p className="note note-pending" role="status">Historical view: ingestion is read-only.</p> : null}
      <Section title="Import a batch">
        <ul className="plain batches">
          {BATCHES.map((b) => (
            <li key={b.kind}>
              <button type="button" disabled={readOnly || action.busy} onClick={() => go(b.kind)}>{b.label}</button>
              <span className="muted"> {b.help}</span>
            </li>
          ))}
        </ul>
        <div aria-live="polite">
          {action.busy ? <p>Publishing batch…</p> : null}
          <ErrorNote error={action.error} />
          {last ? (
            <div className="note note-ok">
              <p>Batch {last.res.batch_id} published ({last.kind}).</p>
              <p>Snapshot {last.res.snapshot} · submitted {formatTime(last.res.submitted_at)} · captured {formatTime(last.res.captured_at)}</p>
              <p>New review cases: {last.res.new_review_cases}. Imported: {Object.entries(last.res.imported).map(([k, v]) => `${k} ${v}`).join(', ')}.</p>
            </div>
          ) : null}
        </div>
      </Section>
    </>
  );
}
