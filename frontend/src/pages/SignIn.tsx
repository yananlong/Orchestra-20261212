import { useState, type FormEvent } from 'react';
import { api, ApiError, clearOperatorKey, setOperatorKey } from '../api/client';
import { Field } from '../components/ui';

export function SignIn({ onDone }: { onDone: () => void }) {
  const [key, setKey] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  async function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    setOperatorKey(key.trim());
    try {
      await api.orders();
      onDone();
    } catch (err) {
      clearOperatorKey();
      setError(err instanceof ApiError && (err.status === 401 || err.status === 403)
        ? 'That operator key was not accepted. Check it and try again.'
        : 'We could not reach the server, so your key could not be checked. Try again in a moment.');
    } finally {
      setBusy(false);
    }
  }
  return (
    <main className="shell signin" id="main">
      <img className="signin-logo" src="/pecunia-logo.svg" alt="Pecunia" width="180" height="161" />
      <h1>Pecunia operator sign-in</h1>
      <p className="intro">Pecunia checks the money on each booking against the evidence behind it. Enter your operator key to see today's cases.</p>
      <p className="muted">This demo uses made-up data only. Your key stays in this browser tab and is forgotten when you close it. If you do not have a key, ask the person who gave you this link.</p>
      <form onSubmit={submit} className="card">
        <Field label="Operator key">
          {(id) => <input id={id} type="password" autoComplete="off" required value={key} onChange={(e) => setKey(e.target.value)} />}
        </Field>
        {error ? <p role="alert" className="note note-error">{error}</p> : null}
        <button type="submit" className="primary" disabled={busy || !key.trim()}>{busy ? 'Checking…' : 'Sign in'}</button>
      </form>
    </main>
  );
}
