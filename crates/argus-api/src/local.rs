//! The local control channel between the host and local clients (`argus` CLI, agents).
//!
//! Unix uses a socket path. Windows has no Unix sockets in std, so the host binds a
//! loopback TCP listener on an ephemeral port and writes the port and a per-start token
//! to the configured path. The token is required for local `Hello` on Windows; on Unix
//! the socket's file mode is the access control.

use std::io;
use std::path::Path;

#[cfg(unix)]
pub type LocalStream = std::os::unix::net::UnixStream;

#[cfg(windows)]
pub type LocalStream = std::net::TcpStream;

/// Connects to the host listening at `path`. Returns the stream and, on Windows, the
/// local token to send in `Hello`.
pub fn connect(path: &Path) -> io::Result<(LocalStream, Option<String>)> {
    #[cfg(unix)]
    {
        let _ = path;
        std::os::unix::net::UnixStream::connect(path).map(|s| (s, None))
    }
    #[cfg(windows)]
    {
        let endpoint = Endpoint::read(path)?;
        let addr = (std::net::Ipv4Addr::LOCALHOST, endpoint.port);
        let stream = std::net::TcpStream::connect(addr)?;
        Ok((stream, Some(endpoint.token)))
    }
}

#[cfg(windows)]
const ENDPOINT_VERSION: &str = "argus-local-v1";

/// What a Windows local endpoint file holds. The token is 64 lowercase hex digits.
#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
}

#[cfg(windows)]
impl Endpoint {
    pub fn new(port: u16, token: String) -> Self {
        Endpoint { port, token }
    }

    pub fn encode(&self) -> String {
        format!("{ENDPOINT_VERSION}\n{}\n{}\n", self.port, self.token)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != ENDPOINT_VERSION {
            return None;
        }
        let port = lines.next()?.parse().ok()?;
        let token = lines.next()?;
        if lines.next().is_some() || !is_token(token) {
            return None;
        }
        Some(Endpoint {
            port,
            token: token.to_owned(),
        })
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Self::parse(&text).ok_or_else(|| io::Error::other("not an argus local endpoint"))
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&temp, self.encode())?;
        if let Err(e) = std::fs::rename(&temp, path) {
            let _ = std::fs::remove_file(&temp);
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(windows)]
fn is_token(token: &str) -> bool {
    token.len() == 64
        && token
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// A fresh 256-bit local token. `RandomState` is seeded by the OS; each independent
/// state contributes 64 bits, and the counter keeps the inputs distinct.
#[cfg(windows)]
pub fn new_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut token = String::with_capacity(64);
    for round in 0u64..4 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(round);
        token.push_str(&format!("{:016x}", hasher.finish()));
    }
    token
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn an_endpoint_round_trips_and_rejects_damage() {
        let endpoint = Endpoint::new(4123, new_token());
        assert_eq!(Endpoint::parse(&endpoint.encode()), Some(endpoint.clone()));
        assert_eq!(endpoint.token.len(), 64);
        assert!(Endpoint::parse("argus-local-v1\n4123\nshort\n").is_none());
        assert!(Endpoint::parse("argus-local-v1\n70000\n").is_none());
        assert_ne!(new_token(), new_token());
    }
}
