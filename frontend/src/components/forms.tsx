import { useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import type {
  Candidate, Claim, Classification, ClassificationItem, DecisionBody, DecisionRecord, Draft, GroupedBill,
} from '../api/types';
import { claimWhen, formatMoney, humanize, parseEuroToCents } from '../lib/format';
import { useAction } from '../lib/hooks';
import { ErrorNote, EvidenceChecks, Field, StatusPill } from './ui';

export function ReadOnlyNote() {
  return <p className="note note-pending" role="status">Read-only: this is a historical view, so actions are disabled.</p>;
}

// ---------------------------------------------------------------- draft
export function DraftEditor({
  caseId, draft: initial, readOnly, dependencyRevision, onReload,
}: { caseId: string; draft: Draft; readOnly: boolean; dependencyRevision: string; onReload?: () => void }) {
  const [draft, setDraft] = useState<Draft>(initial);
  const [text, setText] = useState(initial.text);
  const save = useAction();
  const approve = useAction();
  const dirty = text !== draft.text;
  const status = draft.status;

  async function onSave(e: FormEvent) {
    e.preventDefault();
    const d = await save.run(() => api.saveDraft(caseId, { text, evidence_ids: draft.evidence_ids }));
    if (d) setDraft(d);
  }
  async function onApprove() {
    const d = await approve.run(() => api.approveDraft(caseId, { draft_version: draft.version, dependency_revision: dependencyRevision }));
    if (d) setDraft(d);
  }
  return (
    <form onSubmit={onSave} aria-labelledby="draft-h">
      <h3 id="draft-h">Supplier query</h3>
      <p aria-live="polite">
        <StatusPill
          text={status === 'ready_for_manual_sending' ? 'Ready for manual sending' : status === 'stale' ? 'Stale: evidence changed' : 'Pending review'}
          tone={status === 'ready_for_manual_sending' ? 'ok' : 'pending'}
        />{' '}
        <span className="muted">Version {draft.version}</span>
      </p>
      {status === 'stale' ? <p className="note note-error">Relevant evidence changed after this draft was prepared. Review the new evidence and approve again.</p> : null}
      <Field label="Draft text">
        {(id) => <textarea id={id} rows={6} value={text} readOnly={readOnly} onChange={(e) => setText(e.target.value)} />}
      </Field>
      <p className="muted">Cited evidence: {draft.evidence_ids.join(', ') || 'none'}</p>
      {readOnly ? <ReadOnlyNote /> : (
        <div className="actions">
          <button type="submit" disabled={!dirty || save.busy}>{save.busy ? 'Saving…' : 'Save draft'}</button>
          <button type="button" className="primary" disabled={dirty || approve.busy || status === 'ready_for_manual_sending' || !text.trim()} onClick={onApprove}>
            {approve.busy ? 'Approving…' : 'Approve draft'}
          </button>
        </div>
      )}
      {dirty && !readOnly ? <p className="muted">Save your edits before approving.</p> : null}
      {status === 'ready_for_manual_sending' ? (
        <p className="note note-ok" role="status">
          Approved text recorded{draft.approved_by ? ` by ${draft.approved_by}` : ''}. Pecunia does not send it. The mismatch stays open and the commission stays held.
        </p>
      ) : (
        <p className="muted">Approval prepares the text for manual sending.</p>
      )}
      <ErrorNote error={save.error} onRetry={onReload} />
      <ErrorNote error={approve.error} onRetry={onReload} />
    </form>
  );
}

// ---------------------------------------------------------------- decision result
export function DecisionResult({ d }: { d: DecisionRecord }) {
  return (
    <div className="note note-ok" role="status">
      <p><strong>Saved.</strong> Your decision has been recorded. <Link to="/">Back to the review queue</Link></p>
      <p className="small">
        Decision recorded: {humanize(d.kind)} · version {d.version} · reviewer {d.reviewer}. ID {d.decision_id}.
        {d.approved_value ? ` Value ${d.approved_value.date ?? ''} ${d.approved_value.time ?? ''} ${d.approved_value.timezone ?? ''}.` : ''}
      </p>
    </div>
  );
}

// ---------------------------------------------------------------- pickup
export function PickupForm({
  caseId, claims, dependencyRevision, readOnly, onDone, onReload,
}: { caseId: string; claims: Claim[]; dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void }) {
  const first = claims[0];
  // The reader picks one of the claims already on screen (or enters another time).
  const [choice, setChoice] = useState<string>('');
  const [date, setDate] = useState(first?.date ?? '');
  const [time, setTime] = useState('');
  const [tz, setTz] = useState(first?.timezone ?? 'Europe/Paris');
  const [note, setNote] = useState('');
  const [step, setStep] = useState<'choose' | 'confirm'>('choose');
  const act = useAction();
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const chosen = claims.find((c) => c.claim_id === choice);
  const value = choice === 'other'
    ? { date, time, timezone: tz }
    : chosen ? { date: chosen.date ?? '', time: chosen.time ?? '', timezone: chosen.timezone ?? tz } : null;
  const valid = !!value && !!value.date && !!value.time && !!value.timezone;
  // Both claims are always cited: the decision is made with both in view.
  const cited = claims.flatMap((c) => c.evidence_ids);
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!valid || !value) return;
    const rationale = note.trim() || (chosen ? `Chose the ${chosen.source_label} time after reviewing both claims.` : 'Entered a different time after reviewing both claims.');
    const body: DecisionBody = { kind: 'pickup_resolution', approved_value: value, evidence_ids: cited, rationale, dependency_revision: dependencyRevision };
    const r = await act.run(() => api.decide(caseId, body));
    if (r) { setDone(r); onDone(); }
  }
  if (readOnly) return <ReadOnlyNote />;
  const when = value ? claimWhen(value) : '';
  if (done) {
    return (
      <div aria-labelledby="pickup-h">
        <h3 id="pickup-h">Pickup confirmed</h3>
        <p className="note note-ok" role="status"><strong>Pickup is confirmed as {when}.</strong> The other claim stays on record.</p>
        <DecisionResult d={done} />
      </div>
    );
  }
  return (
    <form onSubmit={submit} aria-labelledby="pickup-h">
      <h3 id="pickup-h">Which pickup time is right?</h3>
      <p className="muted">Until you decide, the pickup stays unconfirmed. This only confirms the pickup time. It does not approve the supplier invoice or release the commission hold.</p>
      {step === 'choose' ? (
        <>
          <fieldset className="choices">
            <legend>Choose one</legend>
            {claims.map((c) => (
              <label key={c.claim_id} className="choice">
                <input type="radio" name="pickup-choice" value={c.claim_id} checked={choice === c.claim_id} onChange={() => setChoice(c.claim_id)} />
                <span><strong>{claimWhen(c)}</strong><span className="muted"> · {c.source_label}</span></span>
              </label>
            ))}
            <label className="choice">
              <input type="radio" name="pickup-choice" value="other" checked={choice === 'other'} onChange={() => setChoice('other')} />
              <span><strong>A different time</strong></span>
            </label>
          </fieldset>
          {choice === 'other' ? (
            <div className="form-row">
              <Field label="Date">{(id) => <input id={id} type="date" value={date} onChange={(e) => setDate(e.target.value)} required />}</Field>
              <Field label="Time">{(id) => <input id={id} type="time" value={time} onChange={(e) => setTime(e.target.value)} required />}</Field>
              <Field label="Timezone" hint="For example Europe/Paris">{(id) => <input id={id} value={tz} onChange={(e) => setTz(e.target.value)} required />}</Field>
            </div>
          ) : null}
          <Field label="Note (optional)">{(id) => <textarea id={id} rows={2} value={note} onChange={(e) => setNote(e.target.value)} />}</Field>
          {!valid ? <p className="muted">Choose a time to continue.</p> : null}
          <button type="button" className="primary" disabled={!valid} onClick={() => setStep('confirm')}>Review your choice</button>
        </>
      ) : (
        <div className="confirm" role="group" aria-label="Confirm pickup time">
          <p><strong>Confirm the pickup as {when}?</strong></p>
          <p>{chosen ? `This follows the ${chosen.source_label}.` : 'This is a time you entered yourself.'} Both claims were reviewed, and both stay on record.</p>
          <div className="actions">
            <button type="submit" className="primary" disabled={act.busy}>{act.busy ? 'Saving…' : 'Confirm pickup time'}</button>
            <button type="button" onClick={() => setStep('choose')} disabled={act.busy}>Go back</button>
          </div>
        </div>
      )}
      <ErrorNote error={act.error} onRetry={onReload} />
    </form>
  );
}

// ---------------------------------------------------------------- cited decisions (unit meaning, identity)
export function CitedDecision({
  caseId, kind, evidenceOptions, dependencyRevision, readOnly, onDone, onReload, lines, candidates, submitLabel, intro,
}: {
  caseId: string; kind: 'unit_meaning_case' | 'identity_mapping'; evidenceOptions: { id: string; label: string }[];
  dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void;
  lines?: { line_id: string; label: string; candidates?: Candidate[] }[]; candidates?: Candidate[]; submitLabel: string; intro?: string;
}) {
  const [cited, setCited] = useState<string[]>([]);
  const [why, setWhy] = useState('');
  const [line, setLine] = useState(lines?.[0]?.line_id ?? '');
  const [cand, setCand] = useState('');
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const act = useAction();
  if (readOnly) return <ReadOnlyNote />;
  const lineCands = lines?.find((l) => l.line_id === line)?.candidates ?? candidates ?? [];
  const valid = cited.length > 0 && why.trim() && (kind === 'unit_meaning_case' || (line && cand));
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!valid) return;
    const body: DecisionBody = kind === 'unit_meaning_case'
      ? { kind, evidence_ids: cited, rationale: why.trim(), dependency_revision: dependencyRevision }
      : { kind, line_id: line, candidate_id: cand, evidence_ids: cited, rationale: why.trim(), dependency_revision: dependencyRevision };
    const r = await act.run(() => api.decide(caseId, body));
    if (r) { setDone(r); onDone(); }
  }
  return (
    <form onSubmit={submit}>
      <h3>{submitLabel}</h3>
      {intro ? <p className="muted">{intro}</p> : null}
      {kind === 'identity_mapping' ? (
        <div className="form-row">
          <Field label="Line">{(id) => <select id={id} value={line} onChange={(e) => { setLine(e.target.value); setCand(''); }}>{lines?.map((l) => <option key={l.line_id} value={l.line_id}>{l.label}</option>)}</select>}</Field>
          <Field label="Reviewed identity">{(id) => (
            <select id={id} value={cand} onChange={(e) => setCand(e.target.value)} required>
              <option value="">Choose a candidate</option>
              {lineCands.map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}
            </select>
          )}</Field>
        </div>
      ) : null}
      <EvidenceChecks legend="Evidence citations" options={evidenceOptions} selected={cited} onChange={setCited} />
      <Field label="Rationale">{(id) => <textarea id={id} rows={3} value={why} onChange={(e) => setWhy(e.target.value)} required />}</Field>
      {!valid ? (
        <p className="muted">
          To continue: {[
            !cited.length && 'tick the evidence you relied on',
            kind === 'identity_mapping' && !cand && 'choose the identity',
            !why.trim() && 'write a short reason',
          ].filter(Boolean).join(', ')}.
        </p>
      ) : null}
      <button type="submit" className="primary" disabled={!valid || act.busy}>{act.busy ? 'Recording…' : submitLabel}</button>
      <ErrorNote error={act.error} onRetry={onReload} />
      {done ? (
        <>
          <DecisionResult d={done} />
          {kind === 'unit_meaning_case' ? <p><Link to={`/memory?decision=${encodeURIComponent(done.decision_id)}&evidence=${encodeURIComponent(done.evidence_ids.join(','))}`}>Propose a reusable rule from this decision</Link></p> : null}
        </>
      ) : null}
    </form>
  );
}

// ---------------------------------------------------------------- allocation (G1)
export interface AllocationInput { order: string; amount: string }
export interface AllocationCheck {
  sumCents: number;
  remainingCents: number;
  errors: string[];
  ok: boolean;
}
/** Pure conservation check: each line must equal its total and the sum must equal the document total. */
export function checkAllocation(bill: GroupedBill, inputs: Record<string, AllocationInput>): AllocationCheck {
  const errors: string[] = [];
  let sum = 0;
  for (const l of bill.lines) {
    const i = inputs[l.line_id];
    const cents = i ? parseEuroToCents(i.amount) : null;
    if (!i?.order) errors.push(`${l.line_id}: choose the reviewed target order.`);
    if (cents === null) { errors.push(`${l.line_id}: enter a valid amount.`); continue; }
    sum += cents;
    if (l.total_cents !== null && cents !== l.total_cents) {
      errors.push(`${l.line_id}: allocated ${formatMoney(cents)} but the line total is ${formatMoney(l.total_cents)}.`);
    }
  }
  if (sum !== bill.document_total_cents) {
    errors.push(`Allocations sum to ${formatMoney(sum)} but the document total is ${formatMoney(bill.document_total_cents)}.`);
  }
  return { sumCents: sum, remainingCents: bill.document_total_cents - sum, errors, ok: errors.length === 0 };
}

export function AllocationForm({
  caseId, bill, evidenceIds, dependencyRevision, readOnly, onDone, onReload,
}: { caseId: string; bill: GroupedBill; evidenceIds: string[]; dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void }) {
  const [inputs, setInputs] = useState<Record<string, AllocationInput>>(() =>
    Object.fromEntries(bill.lines.map((l) => [l.line_id, { order: l.candidates.length === 1 ? l.candidates[0].id : '', amount: l.total_cents !== null ? (l.total_cents / 100).toFixed(2) : '' }])),
  );
  const [why, setWhy] = useState('');
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const act = useAction();
  const check = checkAllocation(bill, inputs);
  if (readOnly) return <ReadOnlyNote />;
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!check.ok || !why.trim()) return;
    const body: DecisionBody = {
      kind: 'grouped_bill_allocation',
      allocations: bill.lines.map((l) => ({ line_id: l.line_id, order_id: inputs[l.line_id].order, amount_cents: parseEuroToCents(inputs[l.line_id].amount) as number })),
      evidence_ids: evidenceIds, rationale: why.trim(), dependency_revision: dependencyRevision,
    };
    const r = await act.run(() => api.decide(caseId, body));
    if (r) { setDone(r); onDone(); }
  }
  return (
    <form onSubmit={submit} aria-labelledby="alloc-h">
      <h3 id="alloc-h">Allocation approval</h3>
      <p className="muted">Until the whole allocation is approved, no part of {bill.invoice_id} is recognised as invoice cost.</p>
      {bill.lines.map((l) => (
        <fieldset key={l.line_id}>
          <legend>{l.line_id}: {l.label} (line total {formatMoney(l.total_cents)})</legend>
          <div className="form-row">
            <Field label={`${l.line_id} target order`}>
              {(id) => (
                <select id={id} value={inputs[l.line_id].order} onChange={(e) => setInputs({ ...inputs, [l.line_id]: { ...inputs[l.line_id], order: e.target.value } })}>
                  <option value="">Choose</option>
                  {l.candidates.map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}
                </select>
              )}
            </Field>
            <Field label={`${l.line_id} amount (EUR)`}>
              {(id) => <input id={id} inputMode="decimal" value={inputs[l.line_id].amount} onChange={(e) => setInputs({ ...inputs, [l.line_id]: { ...inputs[l.line_id], amount: e.target.value } })} />}
            </Field>
          </div>
        </fieldset>
      ))}
      <div role="status" aria-live="polite" className={check.ok ? 'note note-ok' : 'note note-error'}>
        <p>
          Allocated {formatMoney(check.sumCents)} of {formatMoney(bill.document_total_cents)} · Remaining {formatMoney(check.remainingCents)} ·{' '}
          {check.ok ? 'Conserved' : 'Does not conserve'}
        </p>
        {check.ok ? null : <ul>{check.errors.map((m) => <li key={m}>{m}</li>)}</ul>}
      </div>
      <Field label="Rationale">{(id) => <textarea id={id} rows={2} value={why} onChange={(e) => setWhy(e.target.value)} />}</Field>
      <button type="submit" className="primary" disabled={!check.ok || !why.trim() || act.busy}>{act.busy ? 'Recording…' : 'Approve allocation'}</button>
      <ErrorNote error={act.error} onRetry={onReload} />
      {done ? <DecisionResult d={done} /> : null}
    </form>
  );
}

// ---------------------------------------------------------------- duplicate / bundle
const COUNTED: Classification[] = ['bundle_core', 'bundle_addon', 'single'];
export function ClassifyForm({
  caseId, items, evidenceIds, dependencyRevision, readOnly, onDone, onReload,
}: { caseId: string; items: ClassificationItem[]; evidenceIds: string[]; dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void }) {
  const [sel, setSel] = useState<Record<string, Classification | ''>>(() => Object.fromEntries(items.map((i) => [i.id, i.approved_class ?? i.suggested ?? ''])));
  const [why, setWhy] = useState('');
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const act = useAction();
  if (readOnly) return <ReadOnlyNote />;
  const complete = items.every((i) => sel[i.id]);
  const counted = items.filter((i) => sel[i.id] && COUNTED.includes(sel[i.id] as Classification)).map((i) => i.id);
  const excluded = items.filter((i) => sel[i.id] === 'double_entry').map((i) => i.id);
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!complete || !why.trim()) return;
    const r = await act.run(() => api.decide(caseId, {
      kind: 'duplicate_bundle_classification', classifications: sel as Record<string, Classification>,
      evidence_ids: evidenceIds, rationale: why.trim(), dependency_revision: dependencyRevision,
    }));
    if (r) { setDone(r); onDone(); }
  }
  return (
    <form onSubmit={submit}>
      <h3>Classify rows</h3>
      {items.map((i) => (
        <Field key={i.id} label={`${i.id} (${i.service_label}, order ${i.order_ref ?? 'unknown'})`}>
          {(id) => (
            <select id={id} value={sel[i.id]} onChange={(e) => setSel({ ...sel, [i.id]: e.target.value as Classification })}>
              <option value="">Choose</option>
              <option value="bundle_core">Bundle core</option>
              <option value="bundle_addon">Bundle add-on</option>
              <option value="double_entry">Double entry</option>
              <option value="single">Single</option>
            </select>
          )}
        </Field>
      ))}
      <p role="status">Counted: {counted.join(', ') || 'none yet'}. Excluded: {excluded.join(', ') || 'none'}. No row is deleted.</p>
      <Field label="Rationale">{(id) => <textarea id={id} rows={2} value={why} onChange={(e) => setWhy(e.target.value)} />}</Field>
      {!complete || !why.trim() ? (
        <p className="muted">
          To continue: {[!complete && 'choose an option for every row', !why.trim() && 'write a short reason'].filter(Boolean).join(', ')}.
        </p>
      ) : null}
      <button type="submit" className="primary" disabled={!complete || !why.trim() || act.busy}>Approve classification</button>
      <ErrorNote error={act.error} onRetry={onReload} />
      {done ? <DecisionResult d={done} /> : null}
    </form>
  );
}
