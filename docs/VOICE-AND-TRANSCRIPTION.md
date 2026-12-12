# Voice, Calls and Local Transcription

Notes on what we can legitimately access from WhatsApp, how to transcribe locally on a Mac and relay the result onward, and ideas for the PolyAI voice agent.

## 1. What works and what doesn't

**Works**
- **Chats:** WhatsApp "Export chat" gives a .txt file plus media. Modal parses it hourly (already in the plan).
- **Voice notes:** fal (or a local model, see section 2) transcribes the audio files.
- **Connecting to the graph:** transcripts go through Normalize, then Strip personal data, then TuringDB, as `Message` and `Attachment` nodes linked to the `Conversation` and `Order`. A supplier saying "€40 extra" in a voice note can feed the mismatch flag.

**Doesn't work as stated**
- **Live WhatsApp calls:** There is no official way to record or intercept them. They are end-to-end encrypted, and the Business Cloud API only supports calling in limited ways. Tools that scrape personal accounts or record calls break WhatsApp's terms and get numbers banned.
- **Live chat access on a personal account:** Same problem. Only the Business Cloud API is legitimate, and it needs a business number and setup time.

**Instead**
1. Ingest exported chats and voice-note files for the demo. Present live integration as "official API connectors".
2. Use PolyAI calls (a number we control) as the call source. Transcribe them and store them as `Conversation` nodes.
3. For supplier calls, ask the supplier to send a voice note or recording.

## 2. Local transcription on a Mac (Apple Silicon)

| Tool | Notes |
|---|---|
| **whisper.cpp** | Uses Metal. `brew install whisper-cpp`. Fast, simple CLI. |
| **mlx-whisper** | `pip install mlx-whisper`. Python-friendly and quick on M-series chips. |
| **MacWhisper** | GUI app. Drag a file in or watch a folder. Zero setup. |
| **faster-whisper** | CPU-only on Mac. Fallback only. |

Use a `small` or `medium` model for speed, `large-v3-turbo` for accuracy. WhatsApp .opus files need an `ffmpeg` conversion to wav first.

### Relay pipeline

```
Audio/export folder ─► whisper (local) ─► Presidio strip (local) ─► POST to Modal endpoint ─► TuringDB
         └─► raw audio + raw text stay on the Mac (encrypted folder)
```

A watcher script does this:
1. Watch `~/pecunia-inbox/` (`watchdog` or `fswatch`).
2. Run `ffmpeg`, then `mlx_whisper`, to get a transcript with timestamps.
3. Run Presidio locally, so only tokens such as `CUST_PHONE_8f2a` leave the machine.
4. `POST` the JSON to the Modal ingest endpoint with a bearer token.

If the receiver runs on the Mac, expose it with `cloudflared tunnel` or `ngrok`.

### Getting audio in

**Voice notes and chats (no restrictions)**
- WhatsApp "Export chat → Include media" gives the .txt and the .opus files.
- Or save voice notes from WhatsApp Desktop into the inbox folder.

**Calls (needs everyone's consent)**
- **WhatsApp Desktop on the Mac:** route system audio and mic through BlackHole or Loopback into an aggregate device, record with `ffmpeg` or QuickTime, then drop the file in the inbox.
- **Phone call on speaker:** put the Mac next to the phone and record with Voice Memos or `ffmpeg`. Lower quality, no setup.
- **Regular iPhone calls (iOS 18.1+):** built-in call recording announces itself to the other party. It does not work for WhatsApp calls.
- **Calls through our own number (PolyAI or Twilio):** clean recording and transcript, and the provider handles the "this call is recorded" notice. The most reliable route.

**Consent:** In many places everyone on the call must agree to a recording. Say so at the start of the call and keep that on the recording.

Transcripts contain names and phone numbers. Run them through the personal-data stripping step before they reach the graph, as INFRASTRUCTURE.md requires.

## 3. PolyAI ideas

### Core demo (build first)
1. **Order or booking status.** "I'm checking on booking 4471." PolyAI calls the Modal endpoint, which looks it up in TuringDB and reads back status and balance.
2. **Pay by link.** The agent texts a payment link for the balance. It never takes card details, which keeps us out of PCI scope.
3. **Booking changes.** The agent writes a pending update to the graph and confirms by text.

### Ideas that show off the ledger
4. **Calls become evidence.** Each call is a `Conversation` node (transcript stripped of personal data) linked to the `Order`. A payment confirmed on a call becomes evidence for commission attribution.
5. **Commission lookup for sales agents.** "What's my commission on order 4471, and why?" PolyAI reads out the split and cites the evidence messages.
6. **Mismatch alerts by phone.** Outbound call to the owner: "Supplier invoice 118 is €40 above the agreed price in chat. Want me to flag it?"
7. **Time-travel question.** "What did we know when this commission was paid?" PolyAI queries TuringDB at the commit from that date.

### Supplier side
8. **Supplier confirmation calls.** The agent confirms price or availability and writes the answer to a `PurchaseOrder` update.
9. **Chase overdue invoices.** The agent calls about unpaid `Invoice` nodes and records the promised date.

### Safety and polish
10. **Identity check without personal data.** Booking number plus a code texted to the number on file. The agent never reads out personal details.
11. **Handoff to a human.** For angry callers or unclear requests, transfer the call and send the human a summary from the graph.
12. **Recording notice.** Open with "This call is recorded to keep your booking accurate."

### Suggested demo
Do #1, #2 and #5 live: customer story, payment link and commission audit trail in one call. Keep #6 as a recorded backup clip.

## 4. Next steps

- Write the watcher script (transcribe, strip, POST).
- Sketch the Modal endpoint with routes for status, payment link and commission lookup, plus a call-transcript ingest route.
- Add the call/voice transcript ingest path to the architecture in INFRASTRUCTURE.md.
