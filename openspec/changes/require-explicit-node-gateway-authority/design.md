## Decision

After the existing raw URL checks, inspect the authority text before invoking the URL parser. For scheme-less input, inspect the same portion that becomes the authority after adding HTTPS. Limit the user-info check to the authority so paths can still contain an at sign. Use the existing fixed diagnostic.
