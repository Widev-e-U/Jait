# Checking speaker renewal

The speaker bridge renewed a valid login through the Rust gateway and
reconnected after an approved replacement without restarting. The combined
test used a disposable account and a simulated Realtime provider. It checked
the returned audio byte for byte. It did not contact a production provider or
play audio on a physical speaker.

## Behavior verified

- A temporary refusal kept the usable login. The retry succeeded and two
  simultaneous callers shared the replacement.
- An expired login failed account lookup, renewal and voice admission.
  No request reached the simulated provider until a new login was approved.
- An account owner could decline the request or approve it once. Archiving
  the chat, swapping the private directory or replacing the reviewed file
  invalidated the pending request. Neither the prompt nor the result exposed
  the login.
- The settings tool required a personal chat. A different user, invalid
  signatures, current logins, symlinks, extra hard links and unsafe permissions
  were refused.
- The Python suite passed all 176 tests. Eight focused Rust cases passed in
  separate offline containers. An earlier run directly on Linux stopped at
  the managed server lock before the tests reached their assertions.

## Running the focused checks

On a host with a running Linux gateway, use the repository's offline matrix
runner. Each case gets private state and a separate network namespace. The
runner builds the two suites in one batch.

```bash
bun run test:gateway:matrix --workers 2 \
  --case binary_thread_routes chat_actions::account_settings::speaker_session::approved_owner_recovers_speaker_without_reviving_old_bearer \
  --case binary_thread_routes chat_actions::account_settings::speaker_session::refuses_unsafe_files_foreign_bindings_and_invalid_signatures \
  --case binary_thread_routes chat_actions::account_settings::speaker_session::another_signed_in_user_cannot_renew_even_a_matching_speaker_file \
  --case binary_thread_routes chat_actions::account_settings::account_settings_bind_approval_to_saved_fields_and_validate_closed_schema \
  --case binary_thread_routes chat_actions::account_settings::account_settings_private_credentials_never_follow_a_changed_destination \
  --case binary_thread_routes chat_actions::account_settings::account_settings_use_owned_email_channel_and_meeting_services \
  --case binary_auth binary_authentication_and_invitation_enforce_ownership \
  --case binary_auth configured_https_sign_in_origin_secures_all_session_cookies
```

The Python checks live in the Home Assistant bridge repository. Run
`.venv/bin/python -m pytest` there with its test dependencies installed.
In this checkout the local test details are in
`.jait/artifacts/thirdreality-20261229-voice/renewal/README.md`.
