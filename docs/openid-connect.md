# OpenID Connect single sign-on

A Jait gateway can use one OpenID Connect (OIDC) identity provider for browser sign-in. Account linking lets existing users keep their Jait accounts. With group-based account creation enabled, an approved user can sign in for the first time without a Jait password or invitation.

## Connect a provider

1. Register a confidential web application with your identity provider. Enable Authorization Code flow with S256 PKCE and register the exact redirect URI `https://jait.example.com/api/auth/oidc/callback`, replacing `https://jait.example.com` with your public Jait origin.
2. Add the following to the gateway environment and restart the gateway. Use the exact issuer advertised by the provider, including its tenant path or any trailing slash. Supply the client secret through your gateway's private environment configuration.

   ```dotenv
   JAIT_AUTH_ORIGIN=https://jait.example.com
   JAIT_OIDC_ISSUER=https://id.example.com/tenant
   JAIT_OIDC_CLIENT_ID=jait
   JAIT_OIDC_CLIENT_SECRET=<client-secret>
   JAIT_OIDC_LABEL=Work SSO
   ```

3. Preserve the public `Host` at your reverse proxy or set `CORS_ORIGIN` to the same origin. If discovery advertises endpoints on other hosts, add those specific hosts to `JAIT_OIDC_ENDPOINT_HOSTS` as a comma-separated list. Provider endpoints use HTTPS. The gateway supports `client_secret_post` and `client_secret_basic` advertised by provider discovery, and uses `client_secret_post` for providers that omit the list.
4. To keep an existing account, sign in with its password and link the provider in **Settings → General → Sign-in methods**. Use **Work SSO** (or your configured label) on the login screen for subsequent visits. If your browser already has a session at the provider, it can reuse that session.

## Allow first-time SSO for a group

Create the gateway owner account through local registration first. Configure your identity provider to include a `groups` array in its signed ID token for the Jait application. Use the exact group value the provider emits, which may be an ID. Add these settings to the gateway environment and restart it.

```dotenv
JAIT_OIDC_ALLOWED_GROUP=jait-members
JAIT_OIDC_AUTO_PROVISION=true
```

The group check applies to all OIDC sign-ins and account linking, including existing links. With account creation enabled, the first successful login for a new issuer and subject creates a regular Jait account. Jait adds a unique suffix to the provider username and uses the issuer and subject to find the account on subsequent sign-ins. To keep an existing account, link it before using the SSO button for the first time. Local password sign-in stays available for accounts that have passwords.

Group membership is checked on each OpenID Connect sign-in. Removing someone from the group prevents future OIDC sign-ins. Active Jait sessions use Jait's normal session lifetime and refresh rules. Signing out of Jait clears the local session while the provider session stays active. Jait currently supports sign-in initiated from the Jait login screen.
