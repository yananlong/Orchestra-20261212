# Voice and transcription notes

These are exploratory notes, not an implemented integration. The [architecture](architecture.md), [API contract](api-contract.md) and [demo plan](demo-and-delivery.md) govern the baseline. Customer, chat, invoice and booking facts in the demo are synthetic. A browser call can still transmit a real speaker's voice to the voice provider; synthetic business facts are not synthetic audio.

## Customer browser call

The intended live voice integration is a PolyAI browser call, with no phone number or SMS required. The agent collects booking `4471` and a synthetic verification code as strings, then calls the [restricted booking endpoint](api-contract.md#booking-verification). Only after successful verification and a fresh portal capture may it say that the booking is confirmed and the balance is €300.00. Pickup is independently unconfirmed while the 09:00 and 09:30 claims conflict; the agent must not read either claim as a confirmed time.

If the caller asks for the no-money test link, the agent calls the [test-link endpoint](api-contract.md#test-payment-link) and says the link is available on the operator dashboard. The link has no payment form and cannot move money. Only the authenticated operator sees its URL; the voice API returns link status without the URL. The flow does not text or otherwise deliver it. A failed verification or stale portal withholds the affected facts and link.

The customer voice API does not expose operator data, staff or commission queries, supplier information, transcripts, settlement or margins. Booking writes, SMS, outbound messaging and supplier calls are outside the baseline and are not authorized by this design. Draft approval means ready for manual sending, not sent or resolved. A separate supplier browser role-play remains undecided and cannot imply outbound call authority.

## Exploratory transcription

Local transcription tools such as whisper.cpp or mlx-whisper may later process appropriately authorized voice-note files before optional de-identification. These tools, watchers, ingest endpoints and production data handling are **proposals**, not existing setup or demo requirements. A cloud transcription provider receives audio before any subsequent transcript redaction. Local processing can reduce exposure, but neither it nor automated redaction guarantees that sensitive content stays local or that all personal data is found. [Presidio's FAQ](https://presidio.dataprivacystack.org/faq/) explicitly notes false negatives; evaluate recognizers and use additional controls before handling real data. The demo uses synthetic inputs and does not rely on a privacy guarantee.

Recording, consent, retention and any provider notice must be verified for the actual provider configuration and applicable context before real calls are recorded. Do not assume a provider supplies a notice or that a proposed notice establishes consent. Recording is not needed for the baseline browser demonstration.

A hosted payment service can reduce direct exposure to card data but does not itself remove a merchant's PCI responsibilities; see [PCI SSC FAQ 1092](https://www.pcisecuritystandards.org/faqs/1092/). The demo has no real payment processing, card collection or payout.
