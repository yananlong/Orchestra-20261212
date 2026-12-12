import { api } from '../api/client';
import { VoiceEvents } from '../components/Events';
import { ContextBar, ErrorNote, Loading } from '../components/ui';
import { useLoad } from '../lib/hooks';

export function EventsPage() {
  const { data, error, loading, reload } = useLoad(() => api.orders(), []);
  return (
    <>
      <h1>Test links and caller activity</h1>
      <p className="intro">When a caller asks about a booking by phone, it shows up here. A test link is only a preview of a payment page: nobody is charged and nothing is sent to the customer.</p>
      <ContextBar env={data} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="caller activity" /> : null}
      {data ? <VoiceEvents events={data.voice_events} /> : null}
    </>
  );
}
