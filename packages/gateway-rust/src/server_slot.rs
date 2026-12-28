//! Linux server ownership is independent of the selected port and database.
use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};

const BUSY: &str =
    "A Rust gateway is already running for this user. Reuse it or stop it before starting another.";

fn reserve(name: &[u8]) -> io::Result<UnixDatagram> {
    let address = SocketAddr::from_abstract_name(name)?;
    UnixDatagram::bind_addr(&address).map_err(|error| {
        if error.kind() == io::ErrorKind::AddrInUse {
            io::Error::new(io::ErrorKind::AddrInUse, BUSY)
        } else {
            error
        }
    })
}

// Older releases did not reserve the socket. Match only listening servers,
// since workers and maintenance commands use the same executable.
fn legacy_server(uid: u32) -> io::Result<bool> {
    let mut listeners = HashSet::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(rows) = fs::read_to_string(table) else {
            continue;
        };
        for row in rows.lines().skip(1) {
            let fields: Vec<_> = row.split_whitespace().collect();
            if fields.len() >= 10 && fields[3] == "0A" && fields[7].parse() == Ok(uid) {
                listeners.insert(format!("socket:[{}]", fields[9]));
            }
        }
    }
    for entry in fs::read_dir("/proc")?.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == std::process::id() || !entry.metadata().is_ok_and(|m| m.uid() == uid) {
            continue;
        }
        let path = entry.path();
        if !fs::read_link(path.join("exe")).is_ok_and(|exe| exe.ends_with("jait-gateway")) {
            continue;
        }
        let Ok(fds) = fs::read_dir(path.join("fd")) else {
            continue;
        };
        if fds
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .any(|target| listeners.contains(target.to_string_lossy().as_ref()))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn acquire() -> io::Result<UnixDatagram> {
    let uid = fs::metadata("/proc/self")?.uid();
    // The contract harness compiles main.rs as a separate test executable.
    // Its ephemeral servers must coexist with the user's installed gateway.
    if env!("CARGO_PKG_NAME") == "jait-contract" {
        return reserve(format!("jait.contract.{uid}.{}", std::process::id()).as_bytes());
    }
    let slot = reserve(format!("jait.gateway.{uid}").as_bytes())?;
    if legacy_server(uid)? {
        return Err(io::Error::new(io::ErrorKind::AddrInUse, BUSY));
    }
    Ok(slot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_until_owner_exits() {
        let name = format!("jait.test.{}", std::process::id());
        let owner = reserve(name.as_bytes()).unwrap();
        assert_eq!(
            reserve(name.as_bytes()).unwrap_err().kind(),
            io::ErrorKind::AddrInUse
        );
        drop(owner);
        reserve(name.as_bytes()).unwrap();
    }
}
