---
"@listen-fire/whatsapp": patch
---

WhatsApp now sends a read again when it fails. Looking up a media item at Meta, and fetching a media link from Meta or Twilio, is tried up to four times after a 429, a 5xx other than 501 or a lost connection, waiting as long as `Retry-After` asks (at least 1 second, at most 120) and otherwise a short, growing wait. All the waiting on one request adds up to at most 20 seconds, and a `Retry-After` that does not fit in what is left fails the call at once. Before, a lookup that failed once failed the file. When the tries are spent, the error reads "whatsapp: Meta media 123 could not be described — HTTP 500 after 4 attempts (waited 3.2s)" where it used to read "… could not be described (status 500)."

A send is never sent again once Meta may have acted on it. A message, a reaction, a typing indicator or a media upload that gets a 5xx or a 408, or whose answer is lost, is sent once, and the error says "the write may have been applied, so it was not sent again". A send Meta answers with success but no message id is reported the same way. A send that Meta refuses with a 429, or that never reached Meta, is tried again. A send Meta refuses with another 4xx (outside the 24 hour window, say) says it was not applied, in the words it always used. Before, any failed send said only that WhatsApp did not accept it, whether or not it had been sent.

The module no longer uses a Node stream or `FormData` except to hand a download to the engine and to build a media upload, so it is ready to be built as a WebAssembly component once file bytes can move without Node. It stays a Node served module for now.
