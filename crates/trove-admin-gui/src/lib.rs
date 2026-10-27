//! trove-admin-gui: a local web page for every admin method of troved, over troved's admin socket
//! (ours; docs/admin-gui.md).
//!
//! A small HTTP server ([`http`]) serves one page with its script and style, built into the
//! binary, and one API call, `POST /api/call`, which takes `{"method", "params", "confirmed"}`,
//! makes it into a [`trove_admin::Request`] with trove-admin's own decoding and checks
//! ([`api::build_request`]) and sends it on a connection of its own to the admin socket, as
//! trovectl does: troved audits it and decides by the GUI process's uid whether it may. The
//! answer is the call's JSON result, which shows a player's health only as a percentage, as
//! trovectl does. Nothing goes through the database or the game protocol.
//!
//! Every request needs the token printed at start ([`auth`]); the GUI listens on a loopback
//! address unless `--allow-remote` is given. It logs no request, parameter or result, so no chat
//! line a puppet is told to say.

#![warn(missing_docs)]

pub mod api;
pub mod auth;
pub mod http;

use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use trove_admin::{AdminClient, AdminError, ClientError};

use crate::auth::Token;
use crate::http::{Method, Response};

/// The page, its script and its style.
const INDEX_HTML: &str = include_str!("../assets/index.html");
const APP_JS: &str = include_str!("../assets/app.js");
const APP_CSS: &str = include_str!("../assets/app.css");

/// Where the page's token goes in [`INDEX_HTML`].
const TOKEN_SLOT: &str = "{{TOKEN}}";

/// The address the GUI listens on by default.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8790";

/// Connections served at once; more wait.
const MAX_CONNECTIONS: usize = 16;

/// How long one admin call may take (a world's regeneration takes seconds in a debug build).
pub const CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// How the GUI runs.
#[derive(Debug, Clone)]
pub struct Settings {
    /// troved's admin socket.
    pub socket: PathBuf,
    /// The address to listen on.
    pub listen: SocketAddr,
    /// Whether a non-loopback listen address is taken.
    pub allow_remote: bool,
}

/// Why the GUI did not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The listen address is not a loopback one and `--allow-remote` was not given.
    #[error(
        "{0} is not a loopback address; the GUI speaks plain HTTP, so it listens elsewhere only \
         with --allow-remote"
    )]
    NotLoopback(SocketAddr),
    /// The address could not be bound.
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        /// The address.
        addr: SocketAddr,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// No token could be made.
    #[error(transparent)]
    Random(#[from] auth::RandomError),
}

/// What every connection needs.
#[derive(Debug)]
struct State {
    socket: PathBuf,
    token: Token,
    local: SocketAddr,
    allow_remote: bool,
}

/// The GUI, bound and ready to serve.
#[derive(Debug)]
pub struct Gui {
    listener: TcpListener,
    state: Arc<State>,
}

impl Gui {
    /// Binds the listen address of `settings` and makes a fresh token.
    ///
    /// # Errors
    ///
    /// [`StartError`] for a non-loopback address without `allow_remote`, a bind that failed or no
    /// randomness.
    pub async fn bind(settings: Settings) -> Result<Self, StartError> {
        if !auth::listen_allowed(settings.listen, settings.allow_remote) {
            return Err(StartError::NotLoopback(settings.listen));
        }
        let token = Token::random()?;
        let listener =
            TcpListener::bind(settings.listen)
                .await
                .map_err(|source| StartError::Bind {
                    addr: settings.listen,
                    source,
                })?;
        let local = listener.local_addr().map_err(|source| StartError::Bind {
            addr: settings.listen,
            source,
        })?;
        Ok(Self {
            listener,
            state: Arc::new(State {
                socket: settings.socket,
                token,
                local,
                allow_remote: settings.allow_remote,
            }),
        })
    }

    /// The address it listens on.
    pub fn local_addr(&self) -> SocketAddr {
        self.state.local
    }

    /// The token every request needs.
    pub fn token(&self) -> &Token {
        &self.state.token
    }

    /// The link that opens the page and hands the browser the token.
    pub fn start_url(&self) -> String {
        format!(
            "http://{}/?token={}",
            self.state.local,
            self.state.token.as_str()
        )
    }

    /// Serves until `shutdown` completes; connections in flight are dropped then.
    pub async fn serve_until(self, shutdown: impl Future<Output = ()>) {
        let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        tokio::pin!(shutdown);
        loop {
            let permit = tokio::select! {
                () = &mut shutdown => return,
                permit = Arc::clone(&permits).acquire_owned() => match permit {
                    Ok(permit) => permit,
                    Err(_) => return,
                },
            };
            let accepted = tokio::select! {
                () = &mut shutdown => return,
                accepted = self.listener.accept() => accepted,
            };
            let Ok((stream, _)) = accepted else {
                // A failed accept (out of descriptors, an aborted connection): try again soon.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let state = Arc::clone(&self.state);
            tokio::spawn(async move {
                serve_connection(&state, stream).await;
                drop(permit);
            });
        }
    }
}

async fn serve_connection(state: &State, mut stream: TcpStream) {
    let response = match http::read_request(&mut stream).await {
        Ok(request) => route(state, &request).await,
        Err(http::ParseError::Closed) => return,
        Err(error) => Response::text(error.status(), error.to_string()),
    };
    let _ = stream.write_all(&response.to_bytes()).await;
    let _ = stream.shutdown().await;
}

/// The page shown to a browser without the token.
const NO_TOKEN: &str = "This page needs the link trove-admin-gui printed when it started \
     (http://.../?token=...). Open that link again.";

/// Answers one request (module docs, [`auth`]).
async fn route(state: &State, request: &http::Request) -> Response {
    let host = request.header("host");
    if !auth::host_allowed(host, state.local, state.allow_remote) {
        return Response::text(403, "unexpected Host header");
    }
    let header_ok = request
        .header(auth::TOKEN_HEADER)
        .is_some_and(|token| state.token.matches(token));
    let cookie_ok = request
        .header("cookie")
        .and_then(auth::cookie_token)
        .is_some_and(|token| state.token.matches(token));
    match (request.method, request.path.as_str()) {
        (Method::Get, "/") => {
            if let Some(token) = request.query.as_deref().and_then(auth::query_token) {
                if !state.token.matches(token) {
                    return Response::text(401, NO_TOKEN);
                }
                // The token leaves the address bar for the cookie.
                return Response::text(303, "")
                    .with_header("Location", "/")
                    .with_header("Set-Cookie", auth::set_cookie(&state.token));
            }
            if !cookie_ok {
                return Response::text(401, NO_TOKEN);
            }
            Response::new(
                200,
                "text/html; charset=utf-8",
                INDEX_HTML.replace(TOKEN_SLOT, state.token.as_str()),
            )
        }
        (Method::Get, "/app.js") if cookie_ok => {
            Response::new(200, "text/javascript; charset=utf-8", APP_JS)
        }
        (Method::Get, "/app.css") if cookie_ok => {
            Response::new(200, "text/css; charset=utf-8", APP_CSS)
        }
        (Method::Get, "/app.js" | "/app.css") => Response::text(401, NO_TOKEN),
        (Method::Get, "/api/meta") if header_ok => Response::json(200, &api::meta()),
        (Method::Post, "/api/call") if header_ok => call(state, request).await,
        (_, "/api/meta" | "/api/call") => Response::json(
            401,
            &api::error_json(&AdminError::forbidden(
                "the GUI's token is missing or wrong; open the link it printed again",
            )),
        ),
        _ => Response::text(404, "not found"),
    }
}

/// `POST /api/call`: one admin call on a connection of its own.
async fn call(state: &State, request: &http::Request) -> Response {
    if !auth::origin_allowed(request.header("origin"), request.header("host")) {
        return Response::text(403, "unexpected Origin header");
    }
    let json_body = request
        .header("content-type")
        .is_some_and(|kind| kind.split(';').next().map(str::trim) == Some("application/json"));
    if !json_body {
        return Response::text(415, "a call is application/json");
    }
    let admin_request = match api::build_request(&request.body) {
        Ok(admin_request) => admin_request,
        Err(error) => return Response::json(400, &api::error_json(&error)),
    };
    let method = admin_request.method();
    let outcome = tokio::time::timeout(CALL_TIMEOUT, async {
        let mut client = AdminClient::connect(&state.socket).await?;
        client.call(&admin_request).await
    })
    .await;
    match outcome {
        Ok(Ok(result)) => Response::json(200, &api::result_json(method, result)),
        Ok(Err(ClientError::Rpc(error))) => Response::json(200, &api::error_json(&error)),
        Ok(Err(error)) => Response::json(
            502,
            &json!({"ok": false, "error": {"code": AdminError::INTERNAL,
                    "category": "admin socket", "message": error.to_string()}}),
        ),
        Err(_) => Response::json(
            502,
            &json!({"ok": false, "error": {"code": AdminError::INTERNAL,
                    "category": "admin socket",
                    "message": format!("troved did not answer {method} within {} s",
                                       CALL_TIMEOUT.as_secs())}}),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_a_card_for_every_admin_method() {
        for method in trove_admin::METHODS {
            assert!(
                APP_JS.contains(&format!("method: '{method}'")),
                "no card for {method}"
            );
        }
    }

    #[test]
    fn the_page_fetches_nothing_from_elsewhere_and_takes_its_token_once() {
        assert_eq!(INDEX_HTML.matches(TOKEN_SLOT).count(), 1);
        assert!(INDEX_HTML.contains("src=\"/app.js\"") && INDEX_HTML.contains("href=\"/app.css\""));
        for (name, text) in [
            ("index.html", INDEX_HTML),
            ("app.js", APP_JS),
            ("app.css", APP_CSS),
        ] {
            for needle in ["http:", "https:", "//cdn", "@import", "url("] {
                assert!(!text.contains(needle), "{name} holds {needle}");
            }
        }
        // Results go into the page as text only.
        assert!(!APP_JS.contains("innerHTML") && !APP_JS.contains("outerHTML"));
        assert!(!APP_JS.contains("eval(") && !APP_JS.contains("document.write"));
    }
}
