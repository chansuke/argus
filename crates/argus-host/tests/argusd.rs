//! The `argusd` binary: it reads its settings, serves the socket, and refuses bad settings.
#![expect(
    clippy::disallowed_methods,
    reason = "an end-to-end test starts the argusd binary and bounds its wait for the socket"
)]

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

fn scratch() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "argusd-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `argusd` with nothing from this environment but a home directory.
fn argusd(home: &std::path::Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_argusd"));
    c.args(args)
        .env_clear()
        .env("HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    for name in ["PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(name) {
            c.env(name, value);
        }
    }
    c
}

#[test]
fn argusd_serves_the_api_on_the_socket_its_settings_name() {
    let dir = scratch();
    let socket = dir.join("s.sock");
    let config = dir.join("config.json");
    let json_path = |path: &std::path::Path| path.display().to_string().replace('\\', "\\\\");
    let settings = format!(
        r#"{{"data_root": "{}", "socket": "{}", "skill_dirs": []}}"#,
        json_path(&dir.join("data")),
        json_path(&socket)
    );
    std::fs::write(&config, settings).unwrap();
    let mut child = argusd(&dir, &["--config", config.to_str().unwrap()])
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(20);
    let (stream, local_token) = loop {
        if let Ok(connected) = argus_api::local::connect(&socket) {
            break connected;
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!("argusd exited: {status}");
        }
        assert!(Instant::now() < deadline, "argusd never served");
        std::thread::sleep(Duration::from_millis(50));
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut w = &stream;
    let hello = match local_token {
        Some(token) => format!(r#"{{"kind":"Hello","token":"{token}","run":null}}"#),
        None => r#"{"kind":"Hello","token":null,"run":null}"#.to_owned(),
    };
    w.write_all(format!("{hello}\n").as_bytes()).unwrap();
    w.write_all(b"{\"kind\":\"Call\",\"id\":1,\"op\":\"presets\",\"input\":{}}\n")
        .unwrap();
    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply).unwrap();
    // Only `argusd` itself is stopped: one pid, never a group.
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(reply.contains(r#""kind":"Reply""#), "{reply}");
    // The default preset, as no preset was set.
    assert!(reply.contains("opus"), "{reply}");
    assert!(dir.join("data").is_dir());
}

#[test]
fn argusd_refuses_bad_settings_and_says_which() {
    let dir = scratch();
    let config = dir.join("config.json");
    std::fs::write(&config, r#"{"phone": {"listen": "0.0.0.0:7420"}}"#).unwrap();
    let out = argusd(&dir, &["--config", config.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("phone.listen"), "{err}");

    let out = argusd(&dir, &["--verbose"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage"));
}
