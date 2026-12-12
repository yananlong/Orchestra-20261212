import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import type {
  Candidate, Claim, Classification, ClassificationItem, DecisionBody, DecisionRecord, Draft, Evidence, GroupedBill, ReviewCaseSummary,
} from '../api/types';
import {
  ROW_CHOICES, UNIT_OPTIONS, UNIT_QUESTION, choiceOfClass, classesFromChoices, classifyEffect, effectLine, otherOpenCases, remainingText,
  rowHint, rowTitle, sourceName, unitRationale, type RowChoice, type UnitMeaning,
} from '../lib/decisions';
import { claimWhen, formatMoney, friendlyTime, humanize, parseEuroToCents } from '../lib/format';
import { useAction } from '../lib/hooks';
import { ErrorNote, EvidenceChecks, Field, StatusPill } from './ui';

export function ReadOnlyNote() {
  return <p className="note note-pending" role="status">Read-only: this is a historical view, so actions are disabled.</p>;
}

/**
 * Second step of every committing decision: a plain-language restatement of what is about to be
 * recorded. It sits inside the form, so the confirm button is the submit button. Focus moves to the
 * panel so keyboard and screen-reader users land on the question.
 */
export function ConfirmStep({
  label, title, children, confirmLabel, busyLabel, busy, onBack,
}: { label: string; title: string; children: ReactNode; confirmLabel: string; busyLabel: string; busy: boolean; onBack: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { ref.current?.focus(); }, []);
  return (
    <div className="confirm" role="group" aria-label={label} tabIndex={-1} ref={ref}>
      <p><strong>{title}</strong></p>
      {children}
      <div className="actions">
        <button type="submit" className="primary" disabled={busy}>{busy ? busyLabel : confirmLabel}</button>
        <button type="button" onClick={onBack} disabled={busy}>Go back</button>
      </div>
    </div>
  );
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
/** After saving: a plain confirmation, what is left to do, and the technical record behind a disclosure. */
export function DecisionResult({ d, caseId }: { d: DecisionRecord; caseId?: string }) {
  const [cases, setCases] = useState<ReviewCaseSummary[] | null>(null);
  const current = caseId ?? d.case_id;
  useEffect(() => {
    let live = true;
    // Best effort: the confirmation stands on its own if the queue cannot be read.
    api.reviews().then((r) => { if (live) setCases(r.cases); }, () => {});
    return () => { live = false; };
  }, [d.decision_id]);
  const rest = cases ? otherOpenCases(cases, current) : null;
  return (
    <div className="note note-ok" role="status">
      <p><strong>Saved.</strong>{rest ? ` ${remainingText(rest.count)}` : ''}</p>
      <p className="result-links">
        <Link to="/">Back to the review queue</Link>
        {rest?.next ? <Link to={`/reviews/${encodeURIComponent(rest.next.id)}`}>Next case: {rest.nextLabel} →</Link> : null}
      </p>
      <details className="tech">
        <summary>Technical record</summary>
        <p className="small">
          Decision recorded: {humanize(d.kind)} · version {d.version} · reviewer {d.reviewer}. ID {d.decision_id}.
          {d.approved_value ? ` Value ${d.approved_value.date ?? ''} ${d.approved_value.time ?? ''} ${d.approved_value.timezone ?? ''}.` : ''}
        </p>
      </details>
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
        <DecisionResult d={done} caseId={caseId} />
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
        <ConfirmStep label="Confirm pickup time" title={`Confirm the pickup as ${when}?`} confirmLabel="Confirm pickup time" busyLabel="Saving…" busy={act.busy} onBack={() => setStep('choose')}>
          <p>{chosen ? `This follows the ${chosen.source_label}.` : 'This is a time you entered yourself.'} Both claims were reviewed, and both stay on record.</p>
        </ConfirmStep>
      )}
      <ErrorNote error={act.error} onRetry={onReload} />
    </form>
  );
}

// ---------------------------------------------------------------- excerpts (unit meaning)
/** The supplier's own words, as plain quotes with their source. Technical references stay behind a disclosure. */
export function Excerpts({ items }: { items: Evidence[] }) {
  if (!items.length) return <p className="muted">No excerpts were captured for this case, so it cannot be decided yet.</p>;
  return (
    <>
      <ul className="excerpts">
        {items.map((e) => (
          <li key={e.evidence_id}>
            <figure className="excerpt">
              <blockquote>{e.extract ? `“${e.extract}”` : 'The excerpt text is not available.'}</blockquote>
              <figcaption className="muted">{sourceName(e.source_type)} · seen {friendlyTime(e.observed_at)}</figcaption>
            </figure>
          </li>
        ))}
      </ul>
      <details className="tech">
        <summary>Technical references</summary>
        <p className="small">Evidence references: {items.map((e) => e.evidence_id).join(', ')}</p>
      </details>
    </>
  );
}

// ---------------------------------------------------------------- cited decisions (unit meaning, identity)
export function CitedDecision({
  caseId, kind, evidenceOptions, evidence, dependencyRevision, readOnly, onDone, onReload, lines, candidates, submitLabel, intro,
}: {
  caseId: string; kind: 'unit_meaning_case' | 'identity_mapping'; evidenceOptions: { id: string; label: string }[];
  /** Unit meaning cites every excerpt shown, so the reader never ticks evidence references. */
  evidence?: Evidence[];
  dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void;
  lines?: { line_id: string; label: string; candidates?: Candidate[] }[]; candidates?: Candidate[]; submitLabel: string; intro?: string;
}) {
  const isUnit = kind === 'unit_meaning_case';
  const [cited, setCited] = useState<string[]>([]);
  const [why, setWhy] = useState('');
  const [meaning, setMeaning] = useState<UnitMeaning | ''>('');
  const [line, setLine] = useState(lines?.[0]?.line_id ?? '');
  const [cand, setCand] = useState('');
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const [step, setStep] = useState<'edit' | 'confirm'>('edit');
  const act = useAction();
  if (readOnly) return <ReadOnlyNote />;
  const lineCands = lines?.find((l) => l.line_id === line)?.candidates ?? candidates ?? [];
  const unitCited = (evidence ?? []).map((e) => e.evidence_id).concat(evidence ? [] : evidenceOptions.map((o) => o.id));
  const allCited = isUnit ? unitCited : cited;
  const decided = meaning === 'vehicle' || meaning === 'traveler';
  const valid = allCited.length > 0 && (isUnit ? decided : !!(why.trim() && line && cand));
  const confirming = step === 'confirm' && !!valid;
  const chosenLine = lines?.find((l) => l.line_id === line);
  const chosenCand = lineCands.find((c) => c.id === cand);
  const rationale = isUnit ? unitRationale(meaning === 'traveler' ? 'traveler' : 'vehicle', why) : why.trim();
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!valid || !confirming) return;
    const body: DecisionBody = isUnit
      ? { kind: 'unit_meaning_case', evidence_ids: allCited, rationale, dependency_revision: dependencyRevision }
      : { kind: 'identity_mapping', line_id: line, candidate_id: cand, evidence_ids: allCited, rationale, dependency_revision: dependencyRevision };
    const r = await act.run(() => api.decide(caseId, body));
    if (r) { setDone(r); setStep('edit'); onDone(); }
  }
  const reviewButton = (
    <button type="button" className="primary" disabled={!valid || act.busy || !!done} onClick={() => setStep('confirm')}>Review your choice</button>
  );
  if (isUnit) {
    return (
      <form onSubmit={submit}>
        {intro ? <p className="muted">{intro}</p> : null}
        <p className="muted">Your decision will cite {allCited.length === 1 ? 'the excerpt' : `all ${allCited.length} excerpts`} shown on this page.</p>
        <fieldset className="choices" disabled={!!done}>
          <legend>{UNIT_QUESTION}</legend>
          {UNIT_OPTIONS.map((o) => (
            <label key={o.value} className="choice">
              <input type="radio" name="unit-meaning" value={o.value} checked={meaning === o.value} onChange={() => { setMeaning(o.value); setStep('edit'); }} />
              <span><strong>{o.label}</strong></span>
            </label>
          ))}
        </fieldset>
        {meaning === 'unsure' ? (
          <p className="note note-pending" role="status">
            Nothing will be saved and this case stays open. Come back when you know what one unit means.{' '}
            <Link to="/">Back to the review queue</Link>
          </p>
        ) : (
          <>
            <Field label="Note (optional)">{(id) => <textarea id={id} rows={2} value={why} onChange={(e) => setWhy(e.target.value)} />}</Field>
            {!valid ? (
              <p className="muted">{allCited.length === 0 ? 'There is no excerpt to base a decision on yet.' : 'Choose what one unit means to continue.'}</p>
            ) : null}
            {confirming ? (
              <ConfirmStep label={`Confirm: ${submitLabel}`} title={`Record that ${meaning === 'vehicle' ? 'one unit is one vehicle' : 'one unit is one traveler'}?`} confirmLabel={submitLabel} busyLabel="Recording…" busy={act.busy} onBack={() => setStep('edit')}>
                <p>
                  You are about to resolve this case. This corrects this case only. It does not create a reusable rule
                  {meaning === 'vehicle' ? ', and you can propose one afterwards' : ''}.
                </p>
                <p>It will be recorded with the {allCited.length === 1 ? 'excerpt' : `${allCited.length} excerpts`} shown on this page.{why.trim() ? ` Your note: ${why.trim()}` : ''}</p>
              </ConfirmStep>
            ) : reviewButton}
          </>
        )}
        <ErrorNote error={act.error} onRetry={onReload} />
        {done ? (
          <>
            <DecisionResult d={done} caseId={caseId} />
            {meaning === 'vehicle' ? <p><Link to={`/memory?decision=${encodeURIComponent(done.decision_id)}&evidence=${encodeURIComponent(done.evidence_ids.join(','))}`}>Propose a reusable rule from this decision</Link></p> : null}
          </>
        ) : null}
      </form>
    );
  }
  return (
    <form onSubmit={submit}>
      <h3>{submitLabel}</h3>
      {intro ? <p className="muted">{intro}</p> : null}
      <div className="form-row">
        <Field label="Line">{(id) => <select id={id} value={line} onChange={(e) => { setLine(e.target.value); setCand(''); }}>{lines?.map((l) => <option key={l.line_id} value={l.line_id}>{l.label}</option>)}</select>}</Field>
        <Field label="Reviewed identity">{(id) => (
          <select id={id} value={cand} onChange={(e) => setCand(e.target.value)} required>
            <option value="">Choose a candidate</option>
            {lineCands.map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}
          </select>
        )}</Field>
      </div>
      <EvidenceChecks legend="Evidence citations" options={evidenceOptions} selected={cited} onChange={setCited} />
      <Field label="Rationale">{(id) => <textarea id={id} rows={3} value={why} onChange={(e) => setWhy(e.target.value)} required />}</Field>
      {!valid ? (
        <p className="muted">
          To continue: {[
            !cited.length && 'tick the evidence you relied on',
            !cand && 'choose the identity',
            !why.trim() && 'write a short reason',
          ].filter(Boolean).join(', ')}.
        </p>
      ) : null}
      {confirming ? (
        <ConfirmStep label={`Confirm: ${submitLabel}`} title={`${submitLabel}?`} confirmLabel={submitLabel} busyLabel="Recording…" busy={act.busy} onBack={() => setStep('edit')}>
          <p>You are about to record that line {line}{chosenLine ? ` (${chosenLine.label})` : ''} is {chosenCand?.label ?? cand}. No other line changes.</p>
          <p>It will be recorded with {cited.length} piece{cited.length === 1 ? '' : 's'} of evidence: {cited.join(', ')}. Your reason: {why.trim()}</p>
        </ConfirmStep>
      ) : reviewButton}
      <ErrorNote error={act.error} onRetry={onReload} />
      {done ? <DecisionResult d={done} caseId={caseId} /> : null}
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
  const [step, setStep] = useState<'edit' | 'confirm'>('edit');
  const act = useAction();
  const check = checkAllocation(bill, inputs);
  if (readOnly) return <ReadOnlyNote />;
  const confirming = step === 'confirm' && check.ok && !!why.trim();
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!check.ok || !why.trim() || !confirming) return;
    const body: DecisionBody = {
      kind: 'grouped_bill_allocation',
      allocations: bill.lines.map((l) => ({ line_id: l.line_id, order_id: inputs[l.line_id].order, amount_cents: parseEuroToCents(inputs[l.line_id].amount) as number })),
      evidence_ids: evidenceIds, rationale: why.trim(), dependency_revision: dependencyRevision,
    };
    const r = await act.run(() => api.decide(caseId, body));
    if (r) { setDone(r); setStep('edit'); onDone(); }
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
      {confirming ? (
        <ConfirmStep label="Confirm allocation" title={`Approve this split of ${bill.invoice_id}?`} confirmLabel="Approve allocation" busyLabel="Recording…" busy={act.busy} onBack={() => setStep('edit')}>
          <p>You are about to approve how the {formatMoney(bill.document_total_cents)} document total of {bill.invoice_id} is split across orders:</p>
          <ul>
            {bill.lines.map((l) => (
              <li key={l.line_id}>
                {l.line_id} {l.label}: {formatMoney(parseEuroToCents(inputs[l.line_id].amount))} to {l.candidates.find((c) => c.id === inputs[l.line_id].order)?.label ?? inputs[l.line_id].order}
              </li>
            ))}
          </ul>
          <p>Together that is {formatMoney(check.sumCents)}, the full document total. Once approved, this split is what counts as invoice cost on those orders. Your reason: {why.trim()}</p>
        </ConfirmStep>
      ) : (
        <button type="button" className="primary" disabled={!check.ok || !why.trim() || act.busy || !!done} onClick={() => setStep('confirm')}>Review your choice</button>
      )}
      <ErrorNote error={act.error} onRetry={onReload} />
      {done ? <DecisionResult d={done} caseId={caseId} /> : null}
    </form>
  );
}

// ---------------------------------------------------------------- duplicate / bundle
export function ClassifyForm({
  caseId, items, evidenceIds, dependencyRevision, readOnly, onDone, onReload,
}: { caseId: string; items: ClassificationItem[]; evidenceIds: string[]; dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void }) {
  // The reader chooses in plain words; the API still receives the same four classes.
  const initial = useRef<Record<string, Classification | ''>>(Object.fromEntries(items.map((i) => [i.id, i.approved_class ?? i.suggested ?? ''])));
  const [choices, setChoices] = useState<Record<string, RowChoice | ''>>(() => Object.fromEntries(items.map((i) => [i.id, choiceOfClass(initial.current[i.id])])));
  const [why, setWhy] = useState('');
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const [step, setStep] = useState<'edit' | 'confirm'>('edit');
  const act = useAction();
  if (readOnly) return <ReadOnlyNote />;
  const complete = items.every((i) => choices[i.id]);
  const classes = classesFromChoices(items, choices, initial.current);
  const effect = classifyEffect(items, classes);
  const confirming = step === 'confirm' && complete;
  const rationale = why.trim() || `Reviewed every row: ${effect.counted.length} counted, ${effect.excluded.length} not counted because ${effect.excluded.length === 1 ? 'it repeats' : 'they repeat'} another row.`;
  const choiceLabel = (c: RowChoice | '') => ROW_CHOICES.find((o) => o.value === c)?.label ?? '';
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!complete || !confirming) return;
    const r = await act.run(() => api.decide(caseId, {
      kind: 'duplicate_bundle_classification', classifications: classes,
      evidence_ids: evidenceIds, rationale, dependency_revision: dependencyRevision,
    }));
    if (r) { setDone(r); setStep('edit'); onDone(); }
  }
  return (
    <form onSubmit={submit}>
      <h3>Which of these rows should count?</h3>
      <p className="muted">The supplier's data may list the same service more than once. Choose what to do with each row. No row is deleted.</p>
      {items.map((i) => {
        const hint = rowHint(items, i);
        const addonAlone = choices[i.id] === 'addon' && !items.some((o) => o.id !== i.id && o.order_ref != null && o.order_ref === i.order_ref && choices[o.id] === 'count');
        return (
          <fieldset key={i.id} className="choices classify-row" disabled={!!done}>
            <legend>{rowTitle(items, i)}</legend>
            {hint ? <p className="muted">{hint}</p> : null}
            {ROW_CHOICES.map((o) => (
              <label key={o.value} className="choice">
                <input type="radio" name={`row-${i.id}`} value={o.value} checked={choices[i.id] === o.value} onChange={() => { setChoices({ ...choices, [i.id]: o.value }); setStep('edit'); }} />
                <span>{o.label}</span>
              </label>
            ))}
            {addonAlone ? <p className="muted">No other counted row on this booking yet. An add-on needs one to belong with.</p> : null}
          </fieldset>
        );
      })}
      <div className="effect" role="status" aria-live="polite">
        <p>{effectLine('Counted', effect.counted, effect.countedCents)}</p>
        <p>{effectLine('Not counted', effect.excluded, effect.excludedCents)}</p>
        {complete ? null : <p className="muted">Rows you have not chosen for yet are in neither group.</p>}
      </div>
      <Field label="Note (optional)">{(id) => <textarea id={id} rows={2} value={why} onChange={(e) => setWhy(e.target.value)} />}</Field>
      {!complete ? <p className="muted">To continue: choose an option for every row.</p> : null}
      {confirming ? (
        <ConfirmStep label="Confirm classification" title="Approve this classification?" confirmLabel="Approve classification" busyLabel="Recording…" busy={act.busy} onBack={() => setStep('edit')}>
          <p>You are about to record how each row is treated:</p>
          <ul>{items.map((i) => <li key={i.id}>{rowTitle(items, i)}: {choiceLabel(choices[i.id])}</li>)}</ul>
          <p>{effectLine('Counted', effect.counted, effect.countedCents)} {effectLine('Not counted', effect.excluded, effect.excludedCents)} No row is deleted.{why.trim() ? ` Your note: ${why.trim()}` : ''}</p>
        </ConfirmStep>
      ) : (
        <button type="button" className="primary" disabled={!complete || act.busy || !!done} onClick={() => setStep('confirm')}>Review your choice</button>
      )}
      <ErrorNote error={act.error} onRetry={onReload} />
      {done ? <DecisionResult d={done} caseId={caseId} /> : null}
    </form>
  );
}
