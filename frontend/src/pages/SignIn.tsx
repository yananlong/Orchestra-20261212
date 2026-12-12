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
        ? 'That operator key was not accepted.'
        : 'The server could not be reached. Try again.');
    } finally {
      setBusy(false);
    }
  }
  return (
    <main className="shell signin" id="main">
      <h1>Pecunia operator sign-in</h1>
      <p className="muted">Synthetic data only. The key is kept for this browser tab and sent as X-API-Key.</p>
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
