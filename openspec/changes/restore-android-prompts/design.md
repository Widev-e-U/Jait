# Design

Serialize prompt presentation and dismissal on the Android main thread. Use the existing card and approval endpoints. Dismissing an approval leaves the request pending. Keep the existing question fallback and notification-only behavior on locked screens.
