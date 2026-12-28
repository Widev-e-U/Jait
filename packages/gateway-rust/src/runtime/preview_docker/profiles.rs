//! Private profile setup never joins the surface registry or exposes a debugger.
//! The HTTP owner keeps the lease through launch, cancellation and graceful stop.
use super::{
    BrowserImageAuthority, BrowserImageBuild, ContainerRuntime, HostError, LocalPreviewDockerHost,
    LocalPreviewImageBuilder, SandboxKind, is_full_container_id,
};
use crate::{
    routes::browser_profiles::{
        ProfileBrowserLauncher, StartProfileBrowserRequest, StartedProfileBrowser,
    },
    security::sandbox_manager::PreviewBrowserLauncher,
};
use futures_util::future::BoxFuture;
use std::{num::NonZeroU16, sync::Arc};
use tokio::sync::Mutex;

const STANDARD_IMAGE: &str = "jait/sandbox-browser:stagehand-v4";
const PREFIX: &str = "jait-browser-sb-";
const SETUP_SCRIPT: &str = include_str!("profile-browser.sh");

#[derive(Clone)]
pub(crate) struct DockerProfileLauncher {
    host: Arc<LocalPreviewDockerHost>,
    inspector: PreviewBrowserLauncher,
    // Serialize the count and start on this gateway. Docker also enforces a
    // stable, exclusive name across processes sharing the same profile.
    admission: Arc<Mutex<()>>,
    max_active: f64,
}

fn unavailable() -> String {
    "Private browser setup unavailable".into()
}

/// Count `docker ps --format {{.Names}}` lines carrying `prefix`, mirroring
/// TS `listBrowserSandboxContainers`: split lines, JS-trim each, prefix-match.
fn count_prefixed_names(output: &str, prefix: &str) -> usize {
    output
        .lines()
        .filter(|name| crate::text::js_trim(name).starts_with(prefix))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixed_name_count_uses_js_trim() {
        let output = "jait-browser-sb-a\n\u{feff}jait-browser-sb-b\u{feff}\n\u{85}jait-browser-sb-c\nother\n";
        // BOM trims (JS), NEL does not: the NEL-prefixed name is not counted.
        assert_eq!(count_prefixed_names(output, PREFIX), 2);
        assert_eq!(count_prefixed_names("", PREFIX), 0);
    }
}

impl DockerProfileLauncher {
    pub(crate) fn new(
        host: Arc<LocalPreviewDockerHost>,
        inspector: PreviewBrowserLauncher,
        max_active: Option<&str>,
    ) -> Self {
        Self {
            host,
            inspector,
            admission: Arc::new(Mutex::new(())),
            max_active: SandboxKind::Browser.max_active(max_active),
        }
    }

    async fn run(
        &self,
        args: &[&str],
        timeout_ms: u64,
        private: Option<(String, Option<String>)>,
    ) -> Result<String, HostError> {
        let mut argv = vec!["--host".into(), self.host.endpoint.clone()];
        argv.extend(args.iter().map(|arg| (*arg).to_owned()));
        self.host.run_local(argv, timeout_ms, private).await
    }

    async fn prepare(&self) -> Result<&'static str, String> {
        self.run(&["info", "--format", "{{.ServerVersion}}"], 3_000, None)
            .await
            .map_err(|_| unavailable())?;
        let active = self
            .run(
                &[
                    "ps",
                    "--filter",
                    "name=jait-browser-sb-",
                    "--format",
                    "{{.Names}}",
                ],
                3_000,
                None,
            )
            .await
            .map_err(|_| unavailable())?;
        if count_prefixed_names(&active, PREFIX) as f64 >= self.max_active {
            return Err("Browser sandbox limit reached".into());
        }

        // Reuse the standard image on installations migrating from TypeScript.
        // On a fresh host only build the embedded Rust image in an empty context.
        let build = BrowserImageBuild::new(ContainerRuntime::Docker, SandboxKind::Browser);
        let native_image = SandboxKind::Browser.image();
        for image in [STANDARD_IMAGE, native_image] {
            match self
                .run(
                    &["image", "inspect", "--format", "{{.Id}}", image],
                    15_000,
                    None,
                )
                .await
            {
                Ok(_) => return Ok(image),
                Err(HostError::Error(message))
                    if message.to_ascii_lowercase().contains("no such image") => {}
                Err(_) => return Err(unavailable()),
            }
        }
        let result = LocalPreviewImageBuilder::new(self.host.clone())
            .build(build)
            .await
            .map_err(|_| unavailable())?;
        if result.timed_out || result.exit_code != Some(0.0) {
            return Err(unavailable());
        }
        Ok(native_image)
    }

    async fn remove_failed_start(&self, id: &str) {
        // Only a full ID from this launch can reach cleanup, never a conflicting name.
        if self.run(&["rm", "-f", id], 15_000, None).await.is_err() {
            eprintln!("Private browser startup cleanup could not confirm removal");
        }
    }

    async fn launch(
        &self,
        req: StartProfileBrowserRequest,
    ) -> Result<StartedProfileBrowser, String> {
        if !is_full_container_id(&req.profile_key)
            || !is_full_container_id(&req.viewer_token)
            || match &req.sign_in {
                Some(page) => {
                    page.mode != req.setup || !matches!(req.setup, "teams" | "teams-calendar")
                }
                None => req.ephemeral || !matches!(req.setup, "settings" | "store"),
            }
        {
            return Err(unavailable());
        }
        let admission = self.admission.lock().await;
        let image = self.prepare().await?;
        let name = format!("{PREFIX}{}", req.profile_key);
        let attempt = uuid::Uuid::new_v4().simple().to_string();
        let created_at = chrono::Utc::now().timestamp_millis();
        let mount = if req.ephemeral {
            "type=tmpfs,target=/profile,tmpfs-size=536870912".to_owned()
        } else {
            format!(
                "type=volume,source=jait-browser-{},target=/profile",
                req.profile_key
            )
        };
        let create = self
            .run(
                &[
                    "create",
                    "--rm",
                    "--pull=never",
                    "--name",
                    &name,
                    "--label",
                    "jait.kind=browser-sandbox",
                    "--label",
                    &format!("jait.createdAt={created_at}"),
                    "--label",
                    &format!("dev.jait.preview-attempt={attempt}"),
                    "--mount",
                    &mount,
                    "--env",
                    &format!("JAIT_BROWSER_MODE={}", req.setup),
                    "--env",
                    "JAIT_VIEWER_TOKEN",
                    "--env",
                    "JAIT_SIGN_IN_URL",
                    "--publish",
                    "127.0.0.1::6080/tcp",
                    image,
                    "bash",
                    "-c",
                    SETUP_SCRIPT,
                ],
                30_000,
                Some((req.viewer_token, req.sign_in.map(|s| s.url))),
            )
            .await;
        // A lost response can leave a created container. Reconcile by attempt
        // before any action, even when create returned a plausible ID.
        let inspected = self
            .inspector
            .inspect_profile(&name, &attempt)
            .await
            .map_err(|_| unavailable())?;
        let Some((id, _)) = inspected else {
            return Err(unavailable());
        };
        if !create.is_ok_and(|reply| crate::text::js_trim(&reply) == id) {
            self.remove_failed_start(&id).await;
            return Err(unavailable());
        }
        let start = self.run(&["start", &id], 30_000, None).await;
        drop(admission);
        let ready = async {
            start.map_err(|_| unavailable())?;
            let port = self.viewer_port(&name, &attempt, &id).await?;
            PreviewBrowserLauncher::wait_for_profile(port)
                .await
                .map_err(|_| unavailable())?;
            if self.viewer_port(&name, &attempt, &id).await? != port {
                return Err(unavailable());
            }
            Ok(port)
        }
        .await;
        match ready {
            Ok(port) => Ok(StartedProfileBrowser {
                container_name: name,
                stop_id: id,
                novnc_port: port.get(),
            }),
            Err(error) => {
                self.remove_failed_start(&id).await;
                Err(error)
            }
        }
    }

    async fn viewer_port(&self, name: &str, attempt: &str, id: &str) -> Result<NonZeroU16, String> {
        self.inspector
            .inspect_profile(name, attempt)
            .await
            .map_err(|_| unavailable())?
            .filter(|(current, _)| current == id)
            .and_then(|(_, port)| port)
            .ok_or_else(unavailable)
    }
}

impl ProfileBrowserLauncher for DockerProfileLauncher {
    fn start(
        &self,
        req: StartProfileBrowserRequest,
    ) -> BoxFuture<'static, Result<StartedProfileBrowser, String>> {
        let launcher = self.clone();
        Box::pin(async move { launcher.launch(req).await })
    }

    fn stop(&self, id: String) -> BoxFuture<'static, Result<(), String>> {
        let launcher = self.clone();
        Box::pin(async move {
            if !is_full_container_id(&id) {
                return Err(unavailable());
            }
            match launcher
                .run(&["stop", "--time", "8", &id], 15_000, None)
                .await
            {
                Ok(_) => Ok(()),
                Err(_) => {
                    // A lost stop reply is recoverable once the daemon confirms the
                    // exact container is gone. Include stopped containers in the query.
                    let filter = format!("id={id}");
                    let listed = launcher
                        .run(
                            &["ps", "--all", "--no-trunc", "--quiet", "--filter", &filter],
                            15_000,
                            None,
                        )
                        .await
                        .map_err(|_| unavailable())?;
                    if listed.is_empty() {
                        Ok(())
                    } else {
                        Err(unavailable())
                    }
                }
            }
        })
    }
}
