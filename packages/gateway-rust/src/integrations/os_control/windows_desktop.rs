//! Async adapter for the Windows desktop OS-control driver.
//!
//! The native [`crate::os_control::windows_driver::WindowsOsControlDriver`]
//! mirrors `packages/gateway/src/os-control/windows-driver.ts` and is
//! synchronous so it stays object-safe around the PTY/SSH seams. The gateway
//! integration boundary expects the async [`OsControlDriver`] contract, so this
//! adapter runs each synchronous operation on Tokio's blocking pool and maps
//! the native option/result types to the shared contracts.
use super::contracts::{
    MouseButton, OsClickOptions, OsControlDriver, OsDriverType, OsExecOptions, OsKeyOptions,
    OsScreenshot, OsScrollOptions, OsTypeOptions, PngBuffer, SandboxRunResult, ScrollDirection,
};
use super::resolver::{OsDriverFactory, OsSandboxSource, ResolverError};
use crate::os_control::windows_driver::{
    OsClickButton, OsClickOptions as WindowsClickOptions, OsControlDriver as _,
    OsExecOptions as WindowsExecOptions, OsKeyOptions as WindowsKeyOptions, OsScrollDirection,
    OsScrollOptions as WindowsScrollOptions, OsTypeOptions as WindowsTypeOptions,
    WindowsDriverError, WindowsOsControlDriver,
};
use futures_util::future::BoxFuture;
use std::sync::{Arc, Mutex};

/// Shared handle to the synchronous Windows driver.
#[derive(Clone)]
pub struct WindowsOsControlAdapter {
    inner: Arc<Mutex<WindowsOsControlDriver>>,
    container_name: String,
}

impl std::fmt::Debug for WindowsOsControlAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsOsControlAdapter")
            .field("container_name", &self.container_name)
            .finish_non_exhaustive()
    }
}

fn button(button: Option<MouseButton>) -> OsClickButton {
    match button.unwrap_or(MouseButton::Left) {
        MouseButton::Left => OsClickButton::Left,
        MouseButton::Right => OsClickButton::Right,
        MouseButton::Middle => OsClickButton::Middle,
    }
}

fn direction(direction: ScrollDirection) -> OsScrollDirection {
    match direction {
        ScrollDirection::Up => OsScrollDirection::Up,
        ScrollDirection::Down => OsScrollDirection::Down,
        ScrollDirection::Left => OsScrollDirection::Left,
        ScrollDirection::Right => OsScrollDirection::Right,
    }
}

fn milliseconds(value: Option<f64>) -> Option<u64> {
    value
        .filter(|v| v.is_finite())
        .map(|v| v.max(0.0).round() as u64)
}

fn click_options(options: Option<OsClickOptions>) -> WindowsClickOptions {
    let options = options.unwrap_or_default();
    let clicks = options.clicks.unwrap_or(1.0);
    let clicks = if clicks.is_finite() {
        clicks.max(1.0).round() as u32
    } else {
        1
    };
    let mut mapped = WindowsClickOptions::default();
    mapped.button = button(options.button);
    mapped.clicks = clicks;
    mapped
}

fn type_options(options: Option<OsTypeOptions>) -> WindowsTypeOptions {
    let options = options.unwrap_or_default();
    let mut mapped = WindowsTypeOptions::default();
    mapped.delay_ms = milliseconds(options.delay_ms);
    mapped
}

fn key_options(options: Option<OsKeyOptions>) -> WindowsKeyOptions {
    let options = options.unwrap_or_default();
    let mut mapped = WindowsKeyOptions::default();
    mapped.hold_ms = milliseconds(options.hold_ms);
    mapped
}

fn scroll_options(options: Option<OsScrollOptions>) -> WindowsScrollOptions {
    let options = options.unwrap_or_default();
    let mut mapped = WindowsScrollOptions::default();
    mapped.x = options.x;
    mapped.y = options.y;
    mapped.direction = options.direction.map(direction).unwrap_or_default();
    mapped.amount = options.amount;
    mapped
}

fn exec_options(options: Option<OsExecOptions>) -> WindowsExecOptions {
    let options = options.unwrap_or_default();
    let mut mapped = WindowsExecOptions::default();
    mapped.cwd = options.cwd;
    mapped.env = options.env.unwrap_or_default().into_iter().collect();
    mapped.timeout_ms = milliseconds(options.timeout_ms);
    mapped
}

impl WindowsOsControlAdapter {
    pub fn new(container_name: impl Into<String>) -> Self {
        let container_name = container_name.into();
        Self {
            inner: Arc::new(Mutex::new(WindowsOsControlDriver::new(
                container_name.clone(),
            ))),
            container_name,
        }
    }

    pub fn with_credentials(
        container_name: impl Into<String>,
        username: impl Into<String>,
        password: Option<String>,
    ) -> Self {
        let container_name = container_name.into();
        Self {
            inner: Arc::new(Mutex::new(WindowsOsControlDriver::with_credentials(
                container_name.clone(),
                username,
                password,
            ))),
            container_name,
        }
    }

    async fn blocking<T, F>(&self, operation: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&mut WindowsOsControlDriver) -> Result<T, WindowsDriverError> + Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let mut driver = inner
                .lock()
                .map_err(|_| "Windows OS control driver lock poisoned".to_string())?;
            operation(&mut driver).map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| format!("Windows OS control task failed: {error}"))?
    }
}

impl OsControlDriver for WindowsOsControlAdapter {
    type Error = String;

    fn os_type(&self) -> OsDriverType {
        OsDriverType::Windows
    }

    fn screenshot(&self) -> BoxFuture<'_, Result<OsScreenshot, Self::Error>> {
        Box::pin(async move {
            let shot = self.blocking(|driver| driver.screenshot()).await?;
            Ok(OsScreenshot {
                png: PngBuffer(shot.png),
                width: f64::from(shot.width),
                height: f64::from(shot.height),
            })
        })
    }

    fn click<'a>(
        &'a self,
        x: f64,
        y: f64,
        options: Option<OsClickOptions>,
    ) -> BoxFuture<'a, Result<(), Self::Error>> {
        Box::pin(async move {
            let options = click_options(options);
            self.blocking(move |driver| driver.click(x, y, &options))
                .await
        })
    }

    fn mouse_move<'a>(&'a self, x: f64, y: f64) -> BoxFuture<'a, Result<(), Self::Error>> {
        Box::pin(async move { self.blocking(move |driver| driver.mouse_move(x, y)).await })
    }

    fn r#type<'a>(
        &'a self,
        text: &'a str,
        options: Option<OsTypeOptions>,
    ) -> BoxFuture<'a, Result<(), Self::Error>> {
        Box::pin(async move {
            let options = type_options(options);
            let text = text.to_string();
            self.blocking(move |driver| driver.type_text(&text, &options))
                .await
        })
    }

    fn key<'a>(
        &'a self,
        combo: &'a str,
        options: Option<OsKeyOptions>,
    ) -> BoxFuture<'a, Result<(), Self::Error>> {
        Box::pin(async move {
            let options = key_options(options);
            let combo = combo.to_string();
            self.blocking(move |driver| driver.key(&combo, &options))
                .await
        })
    }

    fn scroll<'a>(
        &'a self,
        options: Option<OsScrollOptions>,
    ) -> BoxFuture<'a, Result<(), Self::Error>> {
        Box::pin(async move {
            let options = scroll_options(options);
            self.blocking(move |driver| driver.scroll(&options)).await
        })
    }

    fn exec<'a>(
        &'a self,
        command: &'a str,
        options: Option<OsExecOptions>,
    ) -> BoxFuture<'a, Result<SandboxRunResult, Self::Error>> {
        Box::pin(async move {
            let options = exec_options(options);
            let command = command.to_string();
            let result = self
                .blocking(move |driver| driver.exec(&command, &options))
                .await?;
            Ok(SandboxRunResult {
                ok: result.ok,
                output: result.output,
                exit_code: result.exit_code.map(f64::from),
                timed_out: result.timed_out,
                container_name: self.container_name.clone(),
            })
        })
    }
}

/// Resolver factory for the Windows OS-control integration.
///
/// Mirrors the Windows branch of `packages/gateway/src/os-control/resolver.ts`.
/// The Linux desktop driver has its own shell-backed adapter and is not
/// constructed by this Windows-only factory.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsDriverFactory;

impl OsDriverFactory<WindowsOsControlAdapter> for WindowsDriverFactory {
    fn linux_desktop(
        &self,
        _manager: Arc<dyn OsSandboxSource>,
        _container_name: &str,
    ) -> Result<WindowsOsControlAdapter, ResolverError> {
        Err(ResolverError::Message(
            "Linux desktop OS control is not provided by the Windows driver factory.".to_string(),
        ))
    }

    fn windows(
        &self,
        container_name: &str,
        username: &str,
        password: Option<&str>,
    ) -> Result<WindowsOsControlAdapter, ResolverError> {
        Ok(WindowsOsControlAdapter::with_credentials(
            container_name,
            username,
            password.map(str::to_string),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_click_options_with_js_rounding_and_minimum_one_click() {
        let mapped = click_options(Some(OsClickOptions {
            button: Some(MouseButton::Right),
            clicks: Some(2.6),
        }));
        assert_eq!(mapped.button, OsClickButton::Right);
        assert_eq!(mapped.clicks, 3);

        let defaulted = click_options(Some(OsClickOptions {
            button: None,
            clicks: Some(0.0),
        }));
        assert_eq!(defaulted.button, OsClickButton::Left);
        assert_eq!(defaulted.clicks, 1);
    }

    #[test]
    fn maps_input_options_and_ignores_non_finite_timings() {
        let typed = type_options(Some(OsTypeOptions {
            delay_ms: Some(15.4),
        }));
        assert_eq!(typed.delay_ms, Some(15));
        assert_eq!(
            type_options(Some(OsTypeOptions {
                delay_ms: Some(f64::NAN)
            }))
            .delay_ms,
            None
        );

        let key = key_options(Some(OsKeyOptions {
            hold_ms: Some(40.0),
        }));
        assert_eq!(key.hold_ms, Some(40));

        let scroll = scroll_options(Some(OsScrollOptions {
            x: Some(12.0),
            y: Some(34.0),
            direction: Some(ScrollDirection::Left),
            amount: Some(3.0),
        }));
        assert_eq!(scroll.x, Some(12.0));
        assert_eq!(scroll.y, Some(34.0));
        assert_eq!(scroll.direction, OsScrollDirection::Left);
        assert_eq!(scroll.amount, Some(3.0));
        assert_eq!(scroll_options(None).direction, OsScrollDirection::Down);
    }

    #[test]
    fn maps_exec_options_including_env() {
        let mapped = exec_options(Some(OsExecOptions {
            cwd: Some("C:\\Users\\docker".to_string()),
            env: Some(
                [("NAME".to_string(), "value".to_string())]
                    .into_iter()
                    .collect(),
            ),
            timeout_ms: Some(2500.0),
        }));
        assert_eq!(mapped.cwd.as_deref(), Some("C:\\Users\\docker"));
        assert_eq!(mapped.env, vec![("NAME".to_string(), "value".to_string())]);
        assert_eq!(mapped.timeout_ms, Some(2500));
    }

    #[test]
    fn factory_constructs_windows_driver_and_rejects_linux() {
        struct NoSandboxes;
        impl OsSandboxSource for NoSandboxes {
            fn list_running_os_sandboxes(
                &self,
            ) -> BoxFuture<
                '_,
                Result<
                    Vec<super::super::resolver::OsSandboxInfo>,
                    super::super::resolver::ResolverError,
                >,
            > {
                Box::pin(async { Ok(Vec::new()) })
            }
        }
        let factory = WindowsDriverFactory;
        assert!(
            factory
                .linux_desktop(Arc::new(NoSandboxes), "container")
                .is_err()
        );
        let driver = factory
            .windows("windows-vm", "docker", Some("secret"))
            .expect("windows factory");
        assert_eq!(driver.os_type(), OsDriverType::Windows);
    }
}
