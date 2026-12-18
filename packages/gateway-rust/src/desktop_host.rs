//! Desktop sidecar entrypoint (Unix and Windows). The shell owns the parent pipe and process tree.
use super::{
    Application, ApplicationConfig, ApplicationError, GatewayConfig, mount_gateway_services,
};
use jait_gateway::{
    execution::{
        DesktopHostConfig, DesktopHostSession, DesktopNetwork, DesktopParentPipe, STOP_BACKSTOP,
        database_path,
    },
    update::compile_cache::CompileCacheExport,
};
use std::{
    ffi::OsString,
    future::Future,
    io::{self, Write},
    path::PathBuf,
};
use tokio::sync::oneshot;

#[cfg(unix)]
fn parent_stdin() -> io::Result<tokio::net::unix::pipe::Receiver> {
    use std::os::fd::AsFd;
    tokio::net::unix::pipe::Receiver::from_owned_fd(io::stdin().as_fd().try_clone_to_owned()?)
}

#[cfg(windows)]
fn parent_stdin() -> io::Result<tokio::io::Stdin> {
    Ok(tokio::io::stdin())
}

pub(super) async fn run(
    args: impl Iterator<Item = OsString>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ApplicationError> {
    const INVALID: &str = "Invalid desktop gateway launch configuration";
    let args: Vec<_> = args
        .map(|arg| arg.into_string().map_err(|_| INVALID))
        .collect::<Result<_, _>>()?;
    let [state, port, network, web] = args.as_slice() else {
        return Err(INVALID.into());
    };
    let host = DesktopHostConfig::parse(state, port, network)?;
    let web = PathBuf::from(web);
    if !web.is_absolute() || !web.join("index.html").is_file() {
        return Err("The desktop gateway needs an absolute directory of built web assets".into());
    }
    let stdin = parent_stdin()?;
    let compile_cache = CompileCacheExport::resolve(None, Some(state), &host.state_dir);
    let session =
        DesktopHostSession::acquire(&host, &compile_cache, std::process::id(), pid_alive)?;
    std::env::set_current_dir(&host.state_dir)?;
    let listener = GatewayConfig {
        address: (host.bind_host().parse::<std::net::IpAddr>()?, host.port).into(),
        allow_non_loopback: host.network == DesktopNetwork::Network,
    };
    let config = ApplicationConfig {
        database_path: database_path(&host),
        project_root: host.state_dir.clone(),
        jwt_secret: session.secrets().jwt().to_owned(),
        cors_origin: "tauri://localhost".into(),
        auth_origin: None,
        auth_oidc: None,
        web_root: Some(web),
        health: None,
    };
    let state = state.to_owned();
    let hook_secret = session.secrets().hook().to_owned();
    let (ready, started) = oneshot::channel();
    let mut pipe = DesktopParentPipe::new(
        stdin,
        host.port,
        move |_| async move {
            // Completion reports a startup error itself. Closing before startup
            // also drops the sender and must not emit a readiness line.
            let _ = started.await;
            Ok(())
        },
        move |mut stopping| async move {
            if *stopping.borrow_and_update() {
                return Ok(());
            }
            let mut application =
                Application::bind_desktop_host(listener, config, host.state_dir, hook_secret)
                    .await
                    .map_err(io::Error::other)?;
            mount_gateway_services(&mut application, Some(&state)).map_err(io::Error::other)?;
            let _ = ready.send(());
            application
                .serve(async move {
                    tokio::select! {
                        _ = shutdown => {},
                        _ = stopping.wait_for(|requested| *requested) => {},
                    }
                })
                .await
                .map_err(io::Error::other)
        },
        |marker| {
            let mut output = io::stdout().lock();
            output.write_all(marker.as_bytes())?;
            output.flush()
        },
        STOP_BACKSTOP,
    );
    let result = pipe.run().await;
    if let Err(error) = &result
        && error.kind() == io::ErrorKind::TimedOut
    {
        // The parent may have crashed. End the process even if a blocking
        // shutdown task would keep the Tokio runtime alive indefinitely.
        eprintln!("Desktop gateway failed: {error}");
        std::process::exit(1);
    }
    Ok(result?)
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: the desktop PID-file parser supplies a positive PID. Signal zero
    // checks liveness and does not send an actual signal.
    let status = unsafe { libc::kill(pid, 0) };
    status == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
        Storage::FileSystem::SYNCHRONIZE,
        System::Threading::{OpenProcess, WaitForSingleObject},
    };
    if pid == 0 {
        return false;
    }
    // SAFETY: opens only a waitable handle and does not signal the process.
    let process = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        return io::Error::last_os_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32);
    }
    // SAFETY: OpenProcess returned a live handle owned by this process.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    // SAFETY: zero timeout checks exit without blocking.
    unsafe { WaitForSingleObject(process.as_raw_handle(), 0) != WAIT_OBJECT_0 }
}
