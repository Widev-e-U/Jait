These certificates are integration test fixtures. The CA is trusted only by the
isolated gateway child via `SSL_CERT_FILE`. The loopback proxy terminates the
`ollama.com` tunnel locally. The server private key is public test data and the
CA signing key was discarded. The certificates expire in 2050.
