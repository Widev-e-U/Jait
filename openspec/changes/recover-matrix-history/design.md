# Design

Use the existing session lock and crypto store. Check Matrix backup metadata with a bounded request, retry cached events and allow sync to fetch missing ciphertext again. Report counts only. Keep backup key entry in the private Messenger form.
