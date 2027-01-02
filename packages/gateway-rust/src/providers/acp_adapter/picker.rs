//! The picker may stop waiting before a cold status check finishes. Keep the
//! existing per-adapter cache locked by the check, never by its callers.
use super::{AUTH_STATUS_TTL_MS, AuthProbe, Duration, Instant, ProviderAuthStatus, ProviderFuture};

pub(super) type CachedStatus = Option<(ProviderAuthStatus, Instant)>;

impl AuthProbe {
    pub(super) fn picker_status<F>(
        &self,
        check: impl FnOnce() -> F,
    ) -> ProviderFuture<'_, ProviderAuthStatus>
    where
        F: Future<Output = ProviderAuthStatus> + Send + 'static,
    {
        if let Some(status) = self.vibe_status() {
            return Box::pin(async move { Ok(status) });
        }

        // Reserve the refresh before spawning, so overlapping readers (including
        // explicit status requests) all observe one owner for the cold lookup.
        if let Ok(mut cached) = self.cached.clone().try_lock_owned() {
            if let Some((status, expires_at)) = cached.as_ref()
                && *expires_at > Instant::now()
            {
                let status = status.clone();
                return Box::pin(async move { Ok(status) });
            }
            let check = check();
            tokio::spawn(async move {
                let status = check.await;
                *cached = Some((
                    status,
                    Instant::now() + Duration::from_millis(AUTH_STATUS_TTL_MS),
                ));
            });
        }

        Box::pin(async move {
            let cached = self.cached.lock().await;
            self.vibe_status()
                .or_else(|| {
                    cached
                        .as_ref()
                        .filter(|(_, expires_at)| *expires_at > Instant::now())
                        .map(|(status, _)| status.clone())
                })
                .ok_or_else(|| "No current sign-in status".to_owned())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{AuthCommandPool, LoginProcess, NO_PROVIDER_AUTH};
    use super::*;

    fn fixture() -> AuthProbe {
        AuthProbe::new(AuthCommandPool::new(
            1.try_into().unwrap(),
            vec![],
            std::env::temp_dir(),
        ))
    }

    fn result(authenticated: bool) -> ProviderAuthStatus {
        ProviderAuthStatus {
            capabilities: NO_PROVIDER_AUTH,
            authenticated: Some(authenticated),
            detail: None,
            username: None,
            login_error: None,
        }
    }

    fn unexpected() -> std::future::Ready<ProviderAuthStatus> {
        panic!("started another sign-in check")
    }

    #[tokio::test]
    async fn concurrent_and_cancelled_pickers_share_the_same_status_check() {
        let probe = fixture();
        let (release, held) = tokio::sync::oneshot::channel();
        let first = probe.picker_status(|| async move {
            held.await.unwrap();
            result(true)
        });
        let second = probe.picker_status(unexpected);
        drop(first);
        assert!(probe.cached.try_lock().is_err());
        release.send(()).unwrap();
        assert_eq!(second.await.unwrap().authenticated, Some(true));
        assert_eq!(
            probe.picker_status(unexpected).await.unwrap().authenticated,
            Some(true)
        );

        probe.invalidate().await;
        let signed_out = probe
            .picker_status(|| async { result(false) })
            .await
            .unwrap();
        assert_eq!(signed_out.authenticated, Some(false));
    }

    #[tokio::test]
    async fn expired_and_invalidated_entries_do_not_supply_a_sign_in_state() {
        let probe = fixture();
        *probe.cached.lock().await = Some((result(true), Instant::now()));
        let renewed = probe
            .picker_status(|| async { result(false) })
            .await
            .unwrap();
        assert_eq!(renewed.authenticated, Some(false));
        let mut locked = probe.cached.lock().await;
        let waiting = probe.picker_status(unexpected);
        *locked = None;
        drop(locked);
        assert!(waiting.await.is_err());
    }

    #[tokio::test]
    async fn active_login_overrides_a_result_received_in_the_background() {
        let probe = fixture();
        let check = probe.picker_status(|| async { result(true) });
        let (signal, _receiver) = tokio::sync::watch::channel(false);
        probe.set_login(LoginProcess::Vibe(signal));
        assert_eq!(check.await.unwrap().authenticated, None);
        assert_eq!(
            probe.picker_status(unexpected).await.unwrap().authenticated,
            None
        );
    }
}
