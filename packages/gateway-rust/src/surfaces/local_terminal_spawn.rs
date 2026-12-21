//! Start the shell without copying the gateway's address space before exec.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::io::{self, ErrorKind};
use std::mem::MaybeUninit;
use std::os::fd::RawFd;
use std::os::unix::{ffi::OsStrExt, process::ExitStatusExt};
use std::process::{Command, ExitStatus};
use std::sync::OnceLock;

pub(super) struct SpawnedShell {
    pid: libc::pid_t,
    status: Option<ExitStatus>,
}

impl SpawnedShell {
    pub(super) fn id(&self) -> u32 {
        self.pid as u32
    }

    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.wait(libc::WNOHANG)
    }

    pub(super) fn kill_and_wait(&mut self) {
        // An unreaped child owns its pid. Never signal that number after wait.
        if matches!(self.try_wait(), Ok(None)) {
            unsafe { libc::kill(self.pid, libc::SIGKILL) };
            let _ = self.wait(0);
        }
    }

    fn wait(&mut self, options: libc::c_int) -> io::Result<Option<ExitStatus>> {
        if self.status.is_some() {
            return Ok(self.status);
        }
        loop {
            let mut status = 0;
            match unsafe { libc::waitpid(self.pid, &mut status, options) } {
                0 => return Ok(None),
                -1 => {
                    let error = io::Error::last_os_error();
                    if error.kind() != ErrorKind::Interrupted {
                        return Err(error);
                    }
                }
                _ => {
                    self.status = Some(ExitStatus::from_raw(status));
                    return Ok(self.status);
                }
            }
        }
    }
}

struct FileActions(libc::posix_spawn_file_actions_t);

impl Drop for FileActions {
    fn drop(&mut self) {
        unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
    }
}

struct Attributes(libc::posix_spawnattr_t);

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
    }
}

fn check(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(result))
    }
}

// glibc added this file action after posix_spawn. Resolve it at runtime so
// the existing spawn path remains available on older systems.
type AddChdir =
    unsafe extern "C" fn(*mut libc::posix_spawn_file_actions_t, *const libc::c_char) -> libc::c_int;

fn add_chdir() -> Option<AddChdir> {
    static FUNCTION: OnceLock<Option<AddChdir>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let symbol = unsafe {
            libc::dlsym(
                libc::RTLD_DEFAULT,
                c"posix_spawn_file_actions_addchdir_np".as_ptr(),
            )
        };
        if symbol.is_null() {
            None
        } else {
            // SAFETY: the named libc symbol has the AddChdir signature.
            Some(unsafe { std::mem::transmute::<*mut libc::c_void, AddChdir>(symbol) })
        }
    })
}

pub(super) fn spawn(
    command: &Command,
    slave: RawFd,
    bash_rc: Option<RawFd>,
) -> io::Result<Option<SpawnedShell>> {
    let Some(add_chdir) = add_chdir() else {
        return Ok(None);
    };
    let slave_path = format!("/proc/self/fd/{slave}");
    if slave <= 2 || !std::path::Path::new(&slave_path).exists() {
        return Ok(None);
    }
    let slave_path = CString::new(slave_path)?;
    let program = CString::new(command.get_program().as_bytes())?;
    let current_dir = command
        .get_current_dir()
        .expect("terminal working directory");
    let current_dir = CString::new(current_dir.as_os_str().as_bytes())?;
    let args = std::iter::once(Ok(program.clone()))
        .chain(command.get_args().map(|arg| CString::new(arg.as_bytes())))
        .collect::<Result<Vec<_>, _>>()?;
    let mut env: BTreeMap<_, _> = std::env::vars_os().collect();
    for (name, value) in command.get_envs() {
        if let Some(value) = value {
            env.insert(name.to_owned(), value.to_owned());
        } else {
            env.remove(name);
        }
    }
    let env = env
        .into_iter()
        .map(|(mut name, value)| {
            name.push("=");
            name.push(value);
            CString::new(name.into_encoded_bytes())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let pointers = |items: &[CString]| {
        items
            .iter()
            .map(|item| item.as_ptr().cast_mut())
            .chain(std::iter::once(std::ptr::null_mut()))
            .collect::<Vec<_>>()
    };
    let argv = pointers(&args);
    let envp = pointers(&env);
    let mut attrs = MaybeUninit::uninit();
    check(unsafe { libc::posix_spawnattr_init(attrs.as_mut_ptr()) })?;
    let mut attrs = Attributes(unsafe { attrs.assume_init() });
    let mut files = MaybeUninit::uninit();
    check(unsafe { libc::posix_spawn_file_actions_init(files.as_mut_ptr()) })?;
    let mut files = FileActions(unsafe { files.assume_init() });
    let mut pid = 0;
    // SAFETY: each C string and descriptor stays alive until posix_spawn
    // returns. File actions run after setsid, so opening the same PTY slave
    // without O_NOCTTY makes it the child's controlling terminal.
    unsafe {
        // Match std::process::Command's default SIGPIPE behavior for the child.
        let mut defaults = MaybeUninit::<libc::sigset_t>::uninit();
        if libc::sigemptyset(defaults.as_mut_ptr()) != 0
            || libc::sigaddset(defaults.as_mut_ptr(), libc::SIGPIPE) != 0
        {
            return Err(io::Error::last_os_error());
        }
        check(libc::posix_spawnattr_setsigdefault(
            &mut attrs.0,
            defaults.as_ptr(),
        ))?;
        check(libc::posix_spawnattr_setflags(
            &mut attrs.0,
            libc::POSIX_SPAWN_SETSID | libc::POSIX_SPAWN_SETSIGDEF as libc::c_short,
        ))?;
        check(add_chdir(&mut files.0, current_dir.as_ptr()))?;
        check(libc::posix_spawn_file_actions_addopen(
            &mut files.0,
            0,
            slave_path.as_ptr(),
            libc::O_RDWR,
            0,
        ))?;
        check(libc::posix_spawn_file_actions_adddup2(&mut files.0, 0, 1))?;
        check(libc::posix_spawn_file_actions_adddup2(&mut files.0, 0, 2))?;
        if let Some(fd) = bash_rc {
            // A dup2 file action to the same descriptor clears CLOEXEC.
            check(libc::posix_spawn_file_actions_adddup2(&mut files.0, fd, fd))?;
        }
        check(libc::posix_spawn(
            &mut pid,
            program.as_ptr(),
            &files.0,
            &attrs.0,
            argv.as_ptr(),
            envp.as_ptr(),
        ))?;
    }
    Ok(Some(SpawnedShell { pid, status: None }))
}
