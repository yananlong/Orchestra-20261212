import { useEffect, useRef, useState } from 'react';
import { ApiError, api, describeError, isUnavailable } from '../api/client';
import type { ClientCall } from '../api/types';
import { londonTime } from '../lib/format';

/** How often the page asks the server about a call that is still running. */
export const CALL_POLL_MS = 2_000;

/** Text for a call that could not be started. The reasons are the server's own words for them. */
export function callStartErrorText(e: unknown): string {
  if (e instanceof ApiError) {
    switch (e.code) {
      case 'call_in_progress': return 'Another call is already running. Wait for it to finish.';
      case 'client_phone_missing': return 'There is no phone number on file for this client.';
      case 'calling_not_configured': return 'Calling is not set up on this server.';
      case 'call_bridge_failed_to_start': return 'The call could not be started.';
      default: break;
    }
  }
  return describeError(e);
}

export function callImportErrorText(e: unknown): string {
  if (e instanceof ApiError && e.code === 'import_not_retryable') {
    return 'This call cannot be added again. Reload the page to see its current state.';
  }
  return describeError(e);
}

/** What the operator is told about a call, in one short line. */
export function callStatusText(call: ClientCall | null): string | null {
  switch (call?.state) {
    case null: case undefined: return null;
    case 'calling': return 'Calling the client now. This page updates when the call ends.';
    case 'importing': return 'The call has ended. Adding what the client said to the claims.';
    case 'done': return `Call finished at ${londonTime(call.finished_at)}. What the client said is now in the claims.`;
    case 'import_failed':
      return call.error === 'transcript_missing'
        ? 'The call ended, but no recording of it was found, so nothing was added.'
        : 'The call ended, but what the client said could not be added.';
    case 'failed': return 'The call did not finish, so nothing was added.';
    case 'stopped': return 'The call was ended because the server was stopped. Nothing was added.';
    default: return 'The call ended. Nothing was added.';
  }
}

/** Whether a call still holds the line: the server is on the call or is adding its transcript. */
export function callInProgress(call: ClientCall | null): boolean {
  return call?.state === 'calling' || call?.state === 'importing';
}

/**
 * The "call the client" part of a pickup conflict. One button starts one call; while it runs the
 * page follows the server's state. If what the client said could not be added, the only action is
 * to try adding it again: a second call is never placed from here without the operator choosing it.
 */
export function ClientCallPanel({ bookingRef, onImported }: { bookingRef: string; onImported: () => void }) {
  const [call, setCall] = useState<ClientCall | null | undefined>(undefined);
  const [available, setAvailable] = useState(true);
  const [starting, setStarting] = useState(false);
  const [retrying, setRetrying] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [pollError, setPollError] = useState<string | null>(null);
  const statusRef = useRef<HTMLParagraphElement>(null);
  const reported = useRef<string | null>(null);

  useEffect(() => {
    let live = true;
    api.callState(bookingRef).then(
      (v) => { if (live) setCall(v.call); },
      (e) => { if (live && isUnavailable(e)) setAvailable(false); },
    );
    return () => { live = false; };
  }, [bookingRef]);

  // Follow a running call until the server says it has finished.
  useEffect(() => {
    if (!callInProgress(call ?? null)) return;
    let live = true;
    const t = setTimeout(() => {
      api.callState(bookingRef).then(
        (v) => { if (live) { setCall(v.call); setPollError(null); } },
        (e) => { if (live) setPollError(describeError(e)); },
      );
    }, CALL_POLL_MS);
    return () => { live = false; clearTimeout(t); };
  }, [bookingRef, call]);

  // A finished call that added what the client said changes the claims on this page.
  useEffect(() => {
    if (call?.state === 'done' && reported.current !== call.id) {
      reported.current = call.id;
      onImported();
    }
  }, [call, onImported]);

  const inProgress = callInProgress(call ?? null);
  const busy = starting || retrying;

  const start = async () => {
    setStarting(true);
    setProblem(null);
    try {
      const v = await api.startCall(bookingRef);
      setCall(v.call);
      statusRef.current?.focus();
    } catch (e) {
      setProblem(callStartErrorText(e));
    } finally {
      setStarting(false);
    }
  };

  const retry = async () => {
    setRetrying(true);
    setProblem(null);
    try {
      const v = await api.retryCallImport(bookingRef);
      setCall(v.call);
      statusRef.current?.focus();
    } catch (e) {
      setProblem(callImportErrorText(e));
    } finally {
      setRetrying(false);
    }
  };

  if (!available) return null;

  const status = callStatusText(call ?? null);
  const ok = call?.state === 'done';
  return (
    <div className="client-call">
      <p className="small">Not sure which pickup time is right? Call the client and ask. What they say is added to the claims.</p>
      {call?.state !== 'import_failed' ? (
        <button type="button" className="primary" onClick={start} disabled={busy || inProgress}>
          {inProgress ? 'Calling the client…' : starting ? 'Starting the call…' : 'Call the client to confirm'}
        </button>
      ) : null}
      {call?.state === 'import_failed' ? (
        <button type="button" className="primary" onClick={retry} disabled={busy}>
          {retrying ? 'Adding what the client said…' : 'Try adding what the client said again'}
        </button>
      ) : null}
      <p
        ref={statusRef}
        role="status"
        aria-live="polite"
        tabIndex={-1}
        className={`live-note small${ok ? ' note-ok' : call?.state === 'import_failed' || call?.state === 'failed' || call?.state === 'stopped' ? ' note-error' : ''}`}
      >
        {pollError ?? problem ?? status}
      </p>
    </div>
  );
}
