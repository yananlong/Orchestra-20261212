import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import type {
  Candidate, Claim, Classification, ClassificationItem, DecisionBody, DecisionRecord, Draft, Evidence, GroupedBill, ReviewCaseSummary, TourConfirmation,
} from '../api/types';
import {
  ROW_CHOICES, UNIT_OPTIONS, UNIT_QUESTION, allocationStatus, candidateOrder, choiceOfClass, classesFromChoices, classifyEffect, clockTime, costLine,
  decisionSummary, effectLine, otherOpenCases, remainingText, rowHint, rowTitle, sourceName, unitRationale, zoneOptions, type RowChoice, type UnitMeaning,
} from '../lib/decisions';
import { claimWhen, formatMoney, friendlyTime, humanize, parseEuroToCents } from '../lib/format';
import { useAction, type ActionState } from '../lib/hooks';
import { fieldTitle } from '../lib/provenance';
import { ErrorNote, EvidenceChecks, Field, StatusPill } from './ui';

/**
 * Second step of every committing decision: a plain-language restatement of what is about to be
 * recorded. It sits inside the form, so the confirm button is the submit button. Focus moves to the
 * panel so keyboard and screen-reader users land on the question.
 */
export function ConfirmStep({
  label, title, children, confirmLabel, busyLabel, busy, onBack, replaces,
}: {
  label: string; title: string; children: ReactNode; confirmLabel: string; busyLabel: string; busy: boolean; onBack: () => void;
  /** Set when this decision changes one already recorded, so the reader is told what happens to the earlier one. */
  replaces?: { version: number } | null;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { ref.current?.focus(); }, []);
  return (
    <div className="confirm" role="group" aria-label={label} tabIndex={-1} ref={ref}>
      <p><strong>{title}</strong></p>
      {children}
      {replaces ? (
        <p>This replaces the earlier decision. It is saved as a new version (version {replaces.version + 1}); the earlier decision stays on record.</p>
      ) : null}
      <div className="actions">
        <button type="submit" className="primary" disabled={busy}>{busy ? busyLabel : confirmLabel}</button>
        <button type="button" onClick={onBack} disabled={busy}>Go back</button>
      </div>
    </div>
  );
}

/**
 * "Go back" unmounts the focused button, so focus would fall to the page. This returns a ref for the
 * review button and a go-back handler that puts focus back on it once it is on screen again.
 */
function useBackToReview(toFirstStep: () => void) {
  const ref = useRef<HTMLButtonElement>(null);
  const [n, setN] = useState(0);
  useEffect(() => { if (n) ref.current?.focus(); }, [n]);
  return { reviewRef: ref, goBack: () => { toFirstStep(); setN((x) => x + 1); } };
}

/** Recovery from a stale-evidence conflict: clear the error, return to the first step, say when. */
function useReopen(act: ActionState, toFirstStep: () => void, onReload?: () => void) {
  const [at, setAt] = useState<string | null>(null);
  return {
    reopen: () => { act.clear(); toFirstStep(); setAt(clockTime(new Date())); onReload?.(); },
    updatedText: at ? `Evidence updated at ${at}.` : '',
  };
}

/** A polite live region that is on the page before it has anything to say, so the text is announced. */
function LiveNote({ text, className = 'muted' }: { text: string; className?: string }) {
  return <p aria-live="polite" className={`live-note ${className}`}>{text}</p>;
}

// ---------------------------------------------------------------- draft
export function DraftEditor({
  caseId, draft: initial, readOnly, dependencyRevision, onReload,
}: { caseId: string; draft: Draft; readOnly: boolean; dependencyRevision: string; onReload?: () => void }) {
  const [draft, setDraft] = useState<Draft>(initial);
  const [text, setText] = useState(initial.text);
  const [approving, setApproving] = useState(false);
  const [message, setMessage] = useState('');
  const [focusTick, setFocusTick] = useState(0);
  const messageRef = useRef<HTMLParagraphElement>(null);
  const areaRef = useRef<HTMLTextAreaElement>(null);
  const save = useAction();
  const approve = useAction();
  const dirty = text !== draft.text;
  const status = draft.status;
  // After a save or an approval the button that was focused is disabled or gone, so focus moves to the message.
  useEffect(() => { if (focusTick) messageRef.current?.focus(); }, [focusTick]);
  const reopen = useReopen(approve, () => setApproving(false), onReload);
  const back = useBackToReview(() => setApproving(false));

  async function onSave() {
    const d = await save.run(() => api.saveDraft(caseId, { text, evidence_ids: draft.evidence_ids }));
    if (d) {
      setDraft(d);
      setMessage(`Draft saved as version ${d.version}. It is not approved yet.`);
      setFocusTick((n) => n + 1);
    }
  }
  async function onApprove() {
    const d = await approve.run(() => api.approveDraft(caseId, { draft_version: draft.version, dependency_revision: dependencyRevision }));
    if (d) {
      setDraft(d);
      setApproving(false);
      setMessage('Approved. The message is ready for you to send yourself.');
      setFocusTick((n) => n + 1);
    }
  }
  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (approving) void onApprove(); else void onSave();
  }
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setMessage('Message copied. Paste it into your own email or chat to send it.');
    } catch {
      areaRef.current?.select();
      setMessage('Copying did not work here. The text is selected: press Ctrl+C (Command+C on a Mac).');
    }
  }
  return (
    <form onSubmit={onSubmit} aria-labelledby="draft-h">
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
        {(id) => <textarea id={id} ref={areaRef} rows={6} value={text} readOnly={readOnly || approving} onChange={(e) => setText(e.target.value)} />}
      </Field>
      <p className="muted">
        {draft.evidence_ids.length
          ? `Based on ${draft.evidence_ids.length} piece${draft.evidence_ids.length === 1 ? '' : 's'} of evidence from the invoice and purchase order.`
          : 'Not based on any recorded evidence.'}
      </p>
      {draft.evidence_ids.length ? (
        <details className="tech">
          <summary>Technical references</summary>
          <p className="small">Cited evidence: {draft.evidence_ids.join(', ')}</p>
        </details>
      ) : null}
      {status === 'ready_for_manual_sending' && !readOnly ? (
        <p className="note note-pending">If you change the text of an approved message and save it, the approval is cancelled. You would need to approve it again.</p>
      ) : null}
      {readOnly ? null : approving ? (
        <ConfirmStep
          label="Confirm approval" title="Approve this message for manual sending?" confirmLabel="Confirm approval" busyLabel="Approving…"
          busy={approve.busy} onBack={back.goBack}
        >
          <blockquote className="draft-preview">{text}</blockquote>
          <p>Pecunia does not send it. You send it yourself. Approving does not settle the invoice difference and does not release the commission hold.</p>
        </ConfirmStep>
      ) : (
        <div className="actions">
          <button type="submit" disabled={!dirty || save.busy}>{save.busy ? 'Saving…' : 'Save draft'}</button>
          <button type="button" className="primary" ref={back.reviewRef} disabled={dirty || approve.busy || status === 'ready_for_manual_sending' || !text.trim()} onClick={() => setApproving(true)}>
            Approve draft
          </button>
          <button type="button" disabled={!text.trim()} onClick={copy}>Copy message</button>
        </div>
      )}
      <p ref={messageRef} tabIndex={-1} aria-live="polite" className="live-note">{message}</p>
      {dirty && !readOnly ? <p className="muted">Save your edits before approving.</p> : null}
      {status === 'ready_for_manual_sending' ? (
        <p className="note note-ok">
          Approved text recorded{draft.approved_by ? ` by ${draft.approved_by}` : ''}. Pecunia does not send it. The mismatch stays open and the commission stays held.
        </p>
      ) : (
        <p className="muted">Approval prepares the text for manual sending.</p>
      )}
      <LiveNote text={reopen.updatedText} />
      <ErrorNote error={save.error} onRetry={onReload} />
      <ErrorNote error={approve.error} onRetry={reopen.reopen} />
    </form>
  );
}

// ---------------------------------------------------------------- decision result
/**
 * After saving: a plain confirmation, what the decision did, what is left to do, and the technical record
 * behind a disclosure. Focus moves here (the focused button is gone) and the message is filled in after
 * the live region exists, so it is announced.
 */
export function DecisionResult({ d, caseId, lines }: { d: DecisionRecord; caseId?: string; lines?: string[] }) {
  const [cases, setCases] = useState<ReviewCaseSummary[] | null>(null);
  const [shown, setShown] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const current = caseId ?? d.case_id;
  useEffect(() => { setShown(true); ref.current?.focus(); }, []);
  useEffect(() => {
    let live = true;
    // Best effort: the confirmation stands on its own if the queue cannot be read.
    api.reviews().then((r) => { if (live) setCases(r.cases); }, () => {});
    return () => { live = false; };
  }, [d.decision_id]);
  const rest = cases ? otherOpenCases(cases, current) : null;
  const what = lines ?? (d.kind === 'pickup_resolution' ? [] : [decisionSummary(d)]);
  return (
    <div className="note note-ok result" tabIndex={-1} ref={ref}>
      <div role="status" aria-live="polite">
        {shown ? (
          <>
            <p><strong>Saved.</strong>{rest ? ` ${remainingText(rest.count)}` : ''}</p>
            {what.length ? <ul className="result-lines">{what.map((l) => <li key={l}>{l}</li>)}</ul> : null}
          </>
        ) : null}
      </div>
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
  caseId, claims, dependencyRevision, readOnly, onDone, onReload, replaces,
}: {
  caseId: string; claims: Claim[]; dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void;
  replaces?: DecisionRecord | null;
}) {
  const first = claims[0];
  // The reader picks one of the claims already on screen (or enters another time).
  const [choice, setChoice] = useState<string>('');
  const [date, setDate] = useState(first?.date ?? '');
  const [time, setTime] = useState('');
  const [tz, setTz] = useState(first?.timezone ?? 'Europe/Paris');
  const [note, setNote] = useState('');
  const [step, setStep] = useState<'choose' | 'confirm'>('choose');
  const [lost, setLost] = useState(false);
  const act = useAction();
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const back = useBackToReview(() => setStep('choose'));
  const { reopen, updatedText } = useReopen(act, () => setStep('choose'), onReload);
  // If the evidence is re-read and the claim the reader chose is gone, say so and start the choice again.
  useEffect(() => {
    if (choice && choice !== 'other' && !claims.some((c) => c.claim_id === choice)) {
      setChoice('');
      setStep('choose');
      setLost(true);
    }
  }, [claims, choice]);
  const chosen = claims.find((c) => c.claim_id === choice);
  const value = choice === 'other'
    ? { date, time, timezone: tz }
    : chosen ? { date: chosen.date ?? '', time: chosen.time ?? '', timezone: chosen.timezone ?? tz } : null;
  const valid = !!value && !!value.date && !!value.time && !!value.timezone;
  // Both claims are always cited: the decision is made with both in view.
  const cited = claims.flatMap((c) => c.evidence_ids);
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!valid || !value || step !== 'confirm') return;
    const rationale = note.trim() || (chosen ? `Chose the ${chosen.source_label} time after reviewing both claims.` : 'Entered a different time after reviewing both claims.');
    const body: DecisionBody = { kind: 'pickup_resolution', approved_value: value, evidence_ids: cited, rationale, dependency_revision: dependencyRevision };
    const r = await act.run(() => api.decide(caseId, body));
    if (r) { setDone(r); onDone(); }
  }
  if (readOnly) return null; // the page's context bar already says this view is read-only
  const when = value ? claimWhen(value) : '';
  if (done) {
    return (
      <div aria-labelledby="pickup-h">
        <h3 id="pickup-h">Pickup confirmed</h3>
        <p className="note note-ok"><strong>Pickup is confirmed as {when}.</strong> The other claim stays on record.</p>
        <DecisionResult key={done.decision_id} d={done} caseId={caseId} />
      </div>
    );
  }
  const statusText = [updatedText, lost ? 'The pickup time you chose is no longer one of the claims on record, so nothing is chosen now. Please choose again.' : ''].filter(Boolean).join(' ');
  return (
    <form onSubmit={submit} aria-labelledby="pickup-h">
      <h3 id="pickup-h">Which pickup time is right?</h3>
      <p className="muted">Until you decide, the pickup stays unconfirmed. This only confirms the pickup time. It does not approve the supplier invoice or release the commission hold.</p>
      <LiveNote text={statusText} />
      {step === 'choose' || !valid ? (
        <>
          <fieldset className="choices">
            <legend>Choose one</legend>
            {claims.map((c) => (
              <label key={c.claim_id} className="choice">
                <input type="radio" name="pickup-choice" value={c.claim_id} checked={choice === c.claim_id} onChange={() => { setChoice(c.claim_id); setLost(false); }} />
                <span><strong>{claimWhen(c)}</strong><span className="muted"> · {c.source_label}</span></span>
              </label>
            ))}
            <label className="choice">
              <input type="radio" name="pickup-choice" value="other" checked={choice === 'other'} onChange={() => { setChoice('other'); setLost(false); }} />
              <span><strong>A different time</strong></span>
            </label>
          </fieldset>
          {choice === 'other' ? (
            <div className="form-row">
              <Field label="Date">{(id) => <input id={id} type="date" value={date} onChange={(e) => setDate(e.target.value)} required />}</Field>
              <Field label="Time">{(id) => <input id={id} type="time" value={time} onChange={(e) => setTime(e.target.value)} required />}</Field>
              <Field label="Timezone" hint="The place where the pickup happens. Paris time is Europe/Paris.">
                {(id) => (
                  <select id={id} value={tz} onChange={(e) => setTz(e.target.value)} required>
                    {zoneOptions(tz).map((z) => <option key={z.value} value={z.value}>{z.label}</option>)}
                  </select>
                )}
              </Field>
            </div>
          ) : null}
          <Field label="Note (optional)">{(id) => <textarea id={id} rows={2} value={note} onChange={(e) => setNote(e.target.value)} />}</Field>
          {!valid ? <p className="muted">Choose a time to continue.</p> : null}
          <button type="button" className="primary" ref={back.reviewRef} disabled={!valid} onClick={() => setStep('confirm')}>Review your choice</button>
        </>
      ) : (
        <ConfirmStep label="Confirm pickup time" title={`Confirm the pickup as ${when}?`} confirmLabel="Confirm pickup time" busyLabel="Saving…" busy={act.busy} onBack={back.goBack} replaces={replaces}>
          <p>{chosen ? `This follows the ${chosen.source_label}.` : 'This is a time you entered yourself.'} Both claims were reviewed, and both stay on record.</p>
        </ConfirmStep>
      )}
      <ErrorNote error={act.error} onRetry={reopen} />
    </form>
  );
}

// ---------------------------------------------------------------- tour confirmation
const claimText = (c: Claim): string => (c.date || c.time ? claimWhen(c) : c.value ?? 'Unknown');

/**
 * Decision form for a tour booking whose client confirmation differs from the reseller's page. For
 * every conflicted detail the reader picks one of the claims on screen, or enters a pickup time.
 */
export function TourConfirmationForm({
  caseId, fields, claims, dependencyRevision, readOnly, onDone, onReload, replaces,
}: {
  caseId: string; fields: string[]; claims: Claim[]; dependencyRevision: string; readOnly: boolean; onDone: () => void;
  onReload?: () => void; replaces?: DecisionRecord | null;
}) {
  // Per field: the chosen claim's id, or "other" for a pickup time the reader enters.
  const [choices, setChoices] = useState<Record<string, string>>({});
  const [date, setDate] = useState('');
  const [time, setTime] = useState('');
  const [tz, setTz] = useState('Europe/London');
  const [note, setNote] = useState('');
  const [step, setStep] = useState<'choose' | 'confirm'>('choose');
  const [lost, setLost] = useState(false);
  const act = useAction();
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const back = useBackToReview(() => setStep('choose'));
  const { reopen, updatedText } = useReopen(act, () => setStep('choose'), onReload);
  const claimsOf = (f: string) => claims.filter((c) => c.field === f);
  // If the evidence is re-read and a chosen claim is gone, that choice starts again.
  useEffect(() => {
    const gone = Object.entries(choices).filter(([, id]) => id !== 'other' && !claims.some((c) => c.claim_id === id));
    if (!gone.length) return;
    const next = { ...choices };
    for (const [f] of gone) delete next[f];
    setChoices(next);
    setStep('choose');
    setLost(true);
  }, [claims, choices]);
  const chosenText = (f: string): string => {
    const pick = choices[f];
    if (pick === 'other') return claimWhen({ date, time, timezone: tz });
    const chosen = claims.find((c) => c.claim_id === pick);
    return chosen ? claimText(chosen) : 'Unknown';
  };
  const confirmations: TourConfirmation[] = fields.flatMap((f): TourConfirmation[] => {
    const pick = choices[f];
    if (!pick) return [];
    return pick === 'other' ? [{ choice: 'other_time', field: f, date, time, timezone: tz }] : [{ choice: 'claim', field: f, claim_id: pick }];
  });
  const otherTime = confirmations.some((c) => c.choice === 'other_time');
  const valid = fields.length > 0 && fields.every((f) => choices[f]) && (!otherTime || !!(date && time && tz));
  // Every claim on the conflicted details is cited: the decision is made with all sides in view.
  const cited = [...new Set(fields.flatMap((f) => claimsOf(f).flatMap((c) => c.evidence_ids)))];
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!valid || step !== 'confirm') return;
    const rationale = note.trim() || fields.map((f) => (choices[f] === 'other'
      ? `Entered the ${fieldTitle(f).toLowerCase()} after reviewing every claim.`
      : `Chose the ${claims.find((c) => c.claim_id === choices[f])?.source_label ?? 'chosen'} value for the ${fieldTitle(f).toLowerCase()} after reviewing every claim.`)).join(' ');
    const body: DecisionBody = { kind: 'tour_confirmation_resolution', confirmations, evidence_ids: cited, rationale, dependency_revision: dependencyRevision };
    const r = await act.run(() => api.decide(caseId, body));
    if (r) { setDone(r); onDone(); }
  }
  if (readOnly) return null; // the page's context bar already says this view is read-only
  if (done) {
    return (
      <div aria-labelledby="tour-conf-h">
        <h3 id="tour-conf-h">Booking details confirmed</h3>
        <p className="note note-ok"><strong>Saved to the booking.</strong> {decisionSummary(done)}</p>
        <DecisionResult key={done.decision_id} d={done} caseId={caseId} />
      </div>
    );
  }
  const statusText = [updatedText, lost ? 'A value you chose is no longer one of the claims on record, so that choice starts again.' : ''].filter(Boolean).join(' ');
  return (
    <form onSubmit={submit} aria-labelledby="tour-conf-h">
      <h3 id="tour-conf-h">Which details are right for this booking?</h3>
      <p className="muted">Until you decide, these details stay unconfirmed on the booking. Confirm them with the client, then choose what the booking should say. Every claim stays on record.</p>
      <LiveNote text={statusText} />
      {step === 'choose' || !valid ? (
        <>
          {fields.map((f) => (
            <fieldset className="choices" key={f}>
              <legend>{fieldTitle(f)}</legend>
              {claimsOf(f).map((c) => (
                <label key={c.claim_id} className="choice">
                  <input type="radio" name={`tour-choice-${f}`} value={c.claim_id} checked={choices[f] === c.claim_id} onChange={() => { setChoices({ ...choices, [f]: c.claim_id }); setLost(false); }} />
                  <span><strong>{claimText(c)}</strong><span className="muted"> · {c.source_label}</span></span>
                </label>
              ))}
              {f === 'pickup' ? (
                <label className="choice">
                  <input type="radio" name={`tour-choice-${f}`} value="other" checked={choices[f] === 'other'} onChange={() => { setChoices({ ...choices, [f]: 'other' }); setLost(false); }} />
                  <span><strong>A different time</strong></span>
                </label>
              ) : null}
            </fieldset>
          ))}
          {otherTime ? (
            <div className="form-row">
              <Field label="Date">{(id) => <input id={id} type="date" value={date} onChange={(e) => setDate(e.target.value)} required />}</Field>
              <Field label="Time">{(id) => <input id={id} type="time" value={time} onChange={(e) => setTime(e.target.value)} required />}</Field>
              <Field label="Timezone" hint="The place where the pickup happens. London time is Europe/London.">
                {(id) => (
                  <select id={id} value={tz} onChange={(e) => setTz(e.target.value)} required>
                    {zoneOptions(tz).map((z) => <option key={z.value} value={z.value}>{z.label}</option>)}
                  </select>
                )}
              </Field>
            </div>
          ) : null}
          <Field label="Note (optional)">{(id) => <textarea id={id} rows={2} value={note} onChange={(e) => setNote(e.target.value)} />}</Field>
          {!valid ? <p className="muted">Choose a value for each detail to continue.</p> : null}
          <button type="button" className="primary" ref={back.reviewRef} disabled={!valid} onClick={() => setStep('confirm')}>Review your choice</button>
        </>
      ) : (
        <ConfirmStep label="Confirm booking details" title="Confirm these details on the booking?" confirmLabel="Confirm booking details" busyLabel="Saving…" busy={act.busy} onBack={back.goBack} replaces={replaces}>
          <ul>
            {fields.map((f) => <li key={f}><strong>{fieldTitle(f)}:</strong> {chosenText(f)}</li>)}
          </ul>
          <p>Every claim on these details was reviewed, and all of them stay on record.</p>
        </ConfirmStep>
      )}
      <ErrorNote error={act.error} onRetry={reopen} />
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
  caseId, kind, evidenceOptions, evidence, dependencyRevision, readOnly, onDone, onReload, lines, candidates, submitLabel, intro, replaces,
}: {
  /** The decision this one would replace, when the case is already decided. */
  replaces?: DecisionRecord | null;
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
  const [resultLines, setResultLines] = useState<string[] | undefined>(undefined);
  const act = useAction();
  const back = useBackToReview(() => setStep('edit'));
  const { reopen, updatedText } = useReopen(act, () => setStep('edit'), onReload);
  // Once a line has been decided it leaves the list; move the selection to one that is still open.
  const lineKey = (lines ?? []).map((l) => l.line_id).join('|');
  useEffect(() => {
    if (!isUnit && lines && !lines.some((l) => l.line_id === line)) setLine(lines[0]?.line_id ?? '');
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lineKey]);
  if (readOnly) return null; // the page's context bar already says this view is read-only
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
    if (r) {
      setDone(r); setStep('edit');
      if (!isUnit) {
        // Ready for the next ambiguous line without reloading the page.
        setResultLines([`Line ${line} now belongs to order ${candidateOrder(chosenCand, cand)}.`]);
        setWhy(''); setCited([]); setCand('');
      }
      onDone();
    }
  }
  const reviewButton = (
    <button type="button" className="primary" ref={back.reviewRef} disabled={!valid || act.busy || (isUnit && !!done)} onClick={() => setStep('confirm')}>Review your choice</button>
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
              <ConfirmStep label={`Confirm: ${submitLabel}`} title={`Record that ${meaning === 'vehicle' ? 'one unit is one vehicle' : 'one unit is one traveler'}?`} confirmLabel={submitLabel} busyLabel="Recording…" busy={act.busy} onBack={back.goBack} replaces={replaces}>
                <p>
                  You are about to resolve this case. This corrects this case only. It does not create a reusable rule
                  {meaning === 'vehicle' ? ', and you can propose one afterwards' : ''}.
                </p>
                <p>It will be recorded with the {allCited.length === 1 ? 'excerpt' : `${allCited.length} excerpts`} shown on this page.{why.trim() ? ` Your note: ${why.trim()}` : ''}</p>
              </ConfirmStep>
            ) : reviewButton}
          </>
        )}
        <LiveNote text={updatedText} />
        <ErrorNote error={act.error} onRetry={reopen} />
        {done ? (
          <>
            <DecisionResult key={done.decision_id} d={done} caseId={caseId} />
            {meaning === 'vehicle' ? <p><Link to={`/memory?decision=${encodeURIComponent(done.decision_id)}&evidence=${encodeURIComponent(done.evidence_ids.join(','))}`}>Propose a reusable rule from this decision</Link></p> : null}
          </>
        ) : null}
      </form>
    );
  }
  const noneLeft = !!lines && lines.length === 0;
  return (
    <form onSubmit={submit}>
      <h3>{submitLabel}</h3>
      {intro ? <p className="muted">{intro}</p> : null}
      {noneLeft ? <p className="muted">Every line on this invoice that could belong to more than one order now has a reviewed identity.</p> : (
        <>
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
          <Field label="Reason for this identity">{(id) => <textarea id={id} rows={3} value={why} onChange={(e) => setWhy(e.target.value)} required />}</Field>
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
            <ConfirmStep label={`Confirm: ${submitLabel}`} title={`${submitLabel}?`} confirmLabel={submitLabel} busyLabel="Recording…" busy={act.busy} onBack={back.goBack} replaces={replaces}>
              <p>You are about to record that line {line}{chosenLine ? ` (${chosenLine.label})` : ''} is {chosenCand?.label ?? cand}. No other line changes.</p>
              <p>It will be recorded with {cited.length} piece{cited.length === 1 ? '' : 's'} of evidence: {cited.join(', ')}. Your reason: {why.trim()}</p>
            </ConfirmStep>
          ) : reviewButton}
        </>
      )}
      <LiveNote text={updatedText} />
      <ErrorNote error={act.error} onRetry={reopen} />
      {done ? <DecisionResult key={done.decision_id} d={done} caseId={caseId} lines={resultLines} /> : null}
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
  caseId, bill, evidenceIds, dependencyRevision, readOnly, onDone, onReload, replaces,
}: {
  caseId: string; bill: GroupedBill; evidenceIds: string[]; dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void;
  replaces?: DecisionRecord | null;
}) {
  const [inputs, setInputs] = useState<Record<string, AllocationInput>>(() =>
    Object.fromEntries(bill.lines.map((l) => [l.line_id, { order: l.candidates.length === 1 ? l.candidates[0].id : '', amount: l.total_cents !== null ? (l.total_cents / 100).toFixed(2) : '' }])),
  );
  const [why, setWhy] = useState('');
  const [touched, setTouched] = useState(false);
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const [resultLines, setResultLines] = useState<string[]>([]);
  const [step, setStep] = useState<'edit' | 'confirm'>('edit');
  const act = useAction();
  const back = useBackToReview(() => setStep('edit'));
  const { reopen, updatedText } = useReopen(act, () => setStep('edit'), onReload);
  const check = checkAllocation(bill, inputs);
  if (readOnly) return null; // the page's context bar already says this view is read-only
  const confirming = step === 'confirm' && check.ok && !!why.trim();
  const status = allocationStatus(bill, inputs, check, parseEuroToCents);
  const change = (lineId: string, patch: Partial<AllocationInput>) => { setTouched(true); setInputs({ ...inputs, [lineId]: { ...inputs[lineId], ...patch } }); };
  const orderOf = (l: GroupedBill['lines'][number]) => candidateOrder(l.candidates.find((c) => c.id === inputs[l.line_id].order), inputs[l.line_id].order);
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!check.ok || !why.trim() || !confirming) return;
    const body: DecisionBody = {
      kind: 'grouped_bill_allocation',
      allocations: bill.lines.map((l) => ({ line_id: l.line_id, order_id: inputs[l.line_id].order, amount_cents: parseEuroToCents(inputs[l.line_id].amount) as number })),
      evidence_ids: evidenceIds, rationale: why.trim(), dependency_revision: dependencyRevision,
    };
    const lines = bill.lines.map((l) => costLine(parseEuroToCents(inputs[l.line_id].amount), orderOf(l)));
    const r = await act.run(() => api.decide(caseId, body));
    if (r) { setResultLines(lines); setDone(r); setStep('edit'); onDone(); }
  }
  return (
    <form onSubmit={submit} aria-labelledby="alloc-h">
      <h3 id="alloc-h">Allocation approval</h3>
      <p className="muted">Until the whole split is approved, none of {bill.invoice_id} counts as supplier cost on any order. Orders with only one possible match are filled in for you.</p>
      {bill.lines.map((l) => (
        <fieldset key={l.line_id} className="alloc-line">
          <legend>{l.line_id}: {l.label} (line total {formatMoney(l.total_cents)})</legend>
          <div className="form-row">
            <Field label={`${l.line_id} target order`}>
              {(id) => (
                <select id={id} value={inputs[l.line_id].order} onChange={(e) => change(l.line_id, { order: e.target.value })}>
                  <option value="">Choose</option>
                  {l.candidates.map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}
                </select>
              )}
            </Field>
            <Field label={`${l.line_id} amount (EUR)`}>
              {(id) => <input id={id} inputMode="decimal" value={inputs[l.line_id].amount} onChange={(e) => change(l.line_id, { amount: e.target.value })} />}
            </Field>
          </div>
        </fieldset>
      ))}
      <div className={`note ${touched || why.trim() ? (status.tone === 'ok' ? 'note-ok' : 'note-error') : 'note-pending'}`}>
        <p className="muted">Your split so far: {formatMoney(check.sumCents)}. Document total: {formatMoney(bill.document_total_cents)}.</p>
        <p role="status" aria-live="polite" className="alloc-status"><strong>{status.text}</strong></p>
        {!touched && !why.trim() ? <p className="muted">The amounts are filled in from the invoice. Check them before you approve.</p> : null}
      </div>
      <Field label="Reason for this split">{(id) => <textarea id={id} rows={2} value={why} onChange={(e) => setWhy(e.target.value)} />}</Field>
      {confirming ? (
        <ConfirmStep label="Confirm allocation" title={`Approve this split of ${bill.invoice_id}?`} confirmLabel="Approve allocation" busyLabel="Recording…" busy={act.busy} onBack={back.goBack} replaces={replaces}>
          <p>You are about to approve how the {formatMoney(bill.document_total_cents)} document total of {bill.invoice_id} is split across orders:</p>
          <ul>
            {bill.lines.map((l) => (
              <li key={l.line_id}>
                {l.line_id} {l.label}: {formatMoney(parseEuroToCents(inputs[l.line_id].amount))} to {l.candidates.find((c) => c.id === inputs[l.line_id].order)?.label ?? inputs[l.line_id].order}
              </li>
            ))}
          </ul>
          <p>Together that is {formatMoney(check.sumCents)}, the full document total. Once approved, this split is what counts as supplier cost on those orders. Your reason: {why.trim()}</p>
        </ConfirmStep>
      ) : (
        <button type="button" className="primary" ref={back.reviewRef} disabled={!check.ok || !why.trim() || act.busy || !!done} onClick={() => setStep('confirm')}>Review your choice</button>
      )}
      <LiveNote text={updatedText} />
      <ErrorNote error={act.error} onRetry={reopen} />
      {done ? <DecisionResult key={done.decision_id} d={done} caseId={caseId} lines={resultLines} /> : null}
    </form>
  );
}

// ---------------------------------------------------------------- duplicate / bundle
export function ClassifyForm({
  caseId, items, evidenceIds, dependencyRevision, readOnly, onDone, onReload, replaces,
}: {
  caseId: string; items: ClassificationItem[]; evidenceIds: string[]; dependencyRevision: string; readOnly: boolean; onDone: () => void; onReload?: () => void;
  replaces?: DecisionRecord | null;
}) {
  // The reader chooses in plain words; the API still receives the same four classes.
  const initial = useRef<Record<string, Classification | ''>>(Object.fromEntries(items.map((i) => [i.id, i.approved_class ?? i.suggested ?? ''])));
  const [choices, setChoices] = useState<Record<string, RowChoice | ''>>(() => Object.fromEntries(items.map((i) => [i.id, choiceOfClass(initial.current[i.id])])));
  const [why, setWhy] = useState('');
  const [done, setDone] = useState<DecisionRecord | null>(null);
  const [step, setStep] = useState<'edit' | 'confirm'>('edit');
  const act = useAction();
  const back = useBackToReview(() => setStep('edit'));
  const { reopen, updatedText } = useReopen(act, () => setStep('edit'), onReload);
  if (readOnly) return null; // the page's context bar already says this view is read-only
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
        <ConfirmStep label="Confirm classification" title="Approve this classification?" confirmLabel="Approve classification" busyLabel="Recording…" busy={act.busy} onBack={back.goBack} replaces={replaces}>
          <p>You are about to record how each row is treated:</p>
          <ul>{items.map((i) => <li key={i.id}>{rowTitle(items, i)}: {choiceLabel(choices[i.id])}</li>)}</ul>
          <p>{effectLine('Counted', effect.counted, effect.countedCents)} {effectLine('Not counted', effect.excluded, effect.excludedCents)} No row is deleted.{why.trim() ? ` Your note: ${why.trim()}` : ''}</p>
        </ConfirmStep>
      ) : (
        <button type="button" className="primary" ref={back.reviewRef} disabled={!complete || act.busy || !!done} onClick={() => setStep('confirm')}>Review your choice</button>
      )}
      <LiveNote text={updatedText} />
      <ErrorNote error={act.error} onRetry={reopen} />
      {done ? <DecisionResult key={done.decision_id} d={done} caseId={caseId} /> : null}
    </form>
  );
}
