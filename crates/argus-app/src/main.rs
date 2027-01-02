//! Tauri v2 shell for the React desktop UI. Embeds the host in-process and exposes it
//! through three generic commands. Nothing here knows any op: adding an op to
//! `argus_api::ops` reaches the desktop without touching this file.
//!
//! The settings are the ones `argusd` reads (`argus_host::host_config`). Only one of the
//! two can hold the store: the second to start fails on its locks.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod json;

use std::process::ExitCode;

use argus_api::wire::Wire;
use argus_api::{ApiError, Caller};
use argus_host::{Host, SubscriptionId};
use json::{from_serde, to_serde};
use tauri::http::{Response, StatusCode, Uri};
use tauri::ipc::Channel;

fn error(e: &ApiError) -> serde_json::Value {
    to_serde(&e.to_json())
}

#[derive(Clone)]
struct Remote {
    url: String,
    token: String,
}

struct Desktop {
    host: Option<Host>,
    remote: Option<Remote>,
}

impl Desktop {
    fn host(&self) -> Result<&Host, serde_json::Value> {
        self.host.as_ref().ok_or_else(|| {
            error(&ApiError::Internal {
                what: "this window uses a remote host; local commands are unavailable".into(),
            })
        })
    }
}

/// One-shot op. `op` is any name in `OPS`; `input` is its input view model. `async`: an
/// op may run git, so it runs off the window's thread.
#[tauri::command(async)]
fn argus_call(
    desktop: tauri::State<'_, Desktop>,
    op: String,
    input: serde_json::Value,
) -> Result<serde_json::Value, serde_json::Value> {
    desktop
        .host()?
        .call(&Caller::Local, &op, &from_serde(&input))
        .map(|v| to_serde(&v))
        .map_err(|e| error(&e))
}

/// Subscription: values arrive on `on_value` (a Tauri v2 channel: ordered, no global
/// event names), first immediately, then on every change.
#[tauri::command(async)]
fn argus_subscribe(
    desktop: tauri::State<'_, Desktop>,
    op: String,
    input: serde_json::Value,
    on_value: Channel<serde_json::Value>,
) -> Result<u64, serde_json::Value> {
    let host = desktop.host()?;
    let sink = Box::new(move |v| {
        // A closed window no longer listens; its subscriptions end with the process.
        let _ = on_value.send(to_serde(&v));
    });
    host.subscribe(&Caller::Local, &op, from_serde(&input), sink)
        .map(|SubscriptionId(id)| id)
        .map_err(|e| error(&e))
}

#[tauri::command(async)]
fn argus_unsubscribe(desktop: tauri::State<'_, Desktop>, id: u64) {
    if let Some(host) = &desktop.host {
        host.unsubscribe(SubscriptionId(id));
    }
}

/// The WebSocket endpoint and pairing token when the window is a client of another
/// host (for example `argusd` inside WSL2). `None` means the embedded host.
#[tauri::command(async)]
fn argus_remote(desktop: tauri::State<'_, Desktop>) -> Option<(String, String)> {
    desktop
        .remote
        .as_ref()
        .map(|remote| (remote.url.clone(), remote.token.clone()))
}

/// The job and blob of `argus-blob://<job>/<blob>`, which some platforms' web views write
/// as `http://argus-blob.localhost/<job>/<blob>`.
fn blob_address(uri: &Uri) -> Option<(String, String)> {
    let path = uri.path().trim_start_matches('/');
    match uri.host()? {
        "argus-blob.localhost" | "localhost" => path
            .split_once('/')
            .map(|(job, blob)| (job.to_owned(), blob.to_owned())),
        job => Some((job.to_owned(), path.to_owned())),
    }
}

/// An evidence file (screenshot, recording). `blob_path` takes only ids, so no address
/// reaches any other file.
fn blob(host: &Host, uri: &Uri) -> Response<Vec<u8>> {
    let bytes = blob_address(uri)
        .and_then(|(job, blob)| host.blob_path(&job, &blob))
        .and_then(|path| std::fs::read(path).ok());
    let (status, body) = match bytes {
        Some(bytes) => (StatusCode::OK, bytes),
        None => (StatusCode::NOT_FOUND, Vec::new()),
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    response
}

fn run() -> Result<(), String> {
    let url = std::env::var("ARGUS_DESKTOP_URL").ok();
    let token = std::env::var("ARGUS_DESKTOP_TOKEN").ok();
    let remote = match (url, token) {
        (Some(url), Some(token)) if !url.is_empty() && !token.is_empty() => {
            Some(Remote { url, token })
        }
        (None, None) => None,
        _ => {
            return Err("set both ARGUS_DESKTOP_URL and ARGUS_DESKTOP_TOKEN, or neither".into());
        }
    };
    let (host, _socket, _phone) = if remote.is_some() {
        (None, None, None)
    } else {
        let defaults = argus_host::Defaults::from_env(|name| {
            std::env::var_os(name).and_then(|v| v.into_string().ok())
        })
        .ok_or("$HOME is not set to an absolute path")?;
        let config = argus_host::read_host_config(&defaults.config, &defaults)?;
        let (socket, phone) = (config.socket.clone(), config.phone.clone());
        let host = Host::start(config)
            .map_err(|e| format!("cannot start (is argusd or another argus running?): {e}"))?;
        let socket = argus_host::serve_socket(host.clone(), &socket)
            .map_err(|e| format!("{}: {e}", socket.display()))?;
        let phone = phone
            .as_ref()
            .map(|access| {
                argus_host::serve_websocket(host.clone(), access)
                    .map_err(|e| format!("{}: {e}", access.listen.addr()))
            })
            .transpose()?;
        (Some(host), Some(socket), phone)
    };
    let blobs = host.clone();
    let app = tauri::Builder::default()
        .manage(Desktop {
            host: host.clone(),
            remote,
        })
        .register_uri_scheme_protocol("argus-blob", move |_ctx, request| match &blobs {
            Some(host) => blob(host, request.uri()),
            None => {
                let mut response = Response::new(Vec::new());
                *response.status_mut() = StatusCode::NOT_FOUND;
                response
            }
        })
        .invoke_handler(tauri::generate_handler![
            argus_call,
            argus_subscribe,
            argus_unsubscribe,
            argus_remote
        ])
        .build(tauri::generate_context!())
        .map_err(|e| format!("cannot open the window: {e}"))?;
    // `run` ends the process itself, so the host stops on the way out: its runs end with
    // it, and the next start abandons or retries them.
    let mut running = host;
    app.run(move |_, event| {
        if let tauri::RunEvent::Exit = event
            && let Some(host) = running.take()
        {
            host.shutdown();
        }
    });
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("argus: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blob_address_is_read_in_both_forms() {
        let ids = Some(("j1".to_owned(), "b2".to_owned()));
        let parse = |s: &str| blob_address(&s.parse().unwrap());
        assert_eq!(parse("argus-blob://j1/b2"), ids);
        assert_eq!(parse("http://argus-blob.localhost/j1/b2"), ids);
        assert_eq!(parse("argus-blob://localhost/j1/b2"), ids);
        assert_eq!(parse("http://argus-blob.localhost/j1"), None);
    }
}
