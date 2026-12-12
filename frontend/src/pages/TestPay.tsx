import { useParams } from 'react-router-dom';
import { api } from '../api/client';
import { useLoad } from '../lib/hooks';
import { formatMoney } from '../lib/format';

/** The customer-facing landing: exactly three pieces of content (title, labelled amount, no-money line), no controls, no tracking. */
export function TestPayPage() {
  const { token = '' } = useParams();
  const { data, error, loading } = useLoad(() => api.testPay(token), [token]);
  if (loading) return <main className="testpay" aria-busy="true" />;
  if (error || !data) {
    return (
      <main className="testpay">
        <h1>This test link is unavailable</h1>
      </main>
    );
  }
  return (
    <main className="testpay">
      <h1>Test payment</h1>
      <p className="testpay-amount">
        <span className="testpay-label">Amount: </span>{formatMoney(data.amount_cents)}
      </p>
      <p>No money will move.</p>
    </main>
  );
}
