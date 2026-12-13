//! The Jellyfin session controller for the account currently playing music.
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::{Method, StatusCode, Version, header};
use serde_json::{Value, json};
use tokio::time::{Instant, interval_at, sleep, timeout};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        handshake::{client::generate_key, derive_accept_key},
        protocol::{Role, WebSocketConfig},
    },
};

use super::{Client, Error, Token, with_json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    PlayPause,
    Pause,
    Unpause,
    Next,
    Previous,
}

fn command(message: &Value) -> Option<Command> {
    if !message["MessageType"]
        .as_str()?
        .eq_ignore_ascii_case("Playstate")
    {
        return None;
    }
    match message["Data"]["Command"].as_str()? {
        "PlayPause" => Some(Command::PlayPause),
        "Pause" => Some(Command::Pause),
        "Unpause" => Some(Command::Unpause),
        "NextTrack" => Some(Command::Next),
        "PreviousTrack" => Some(Command::Previous),
        _ => None,
    }
}

type Socket = WebSocketStream<reqwest::Upgraded>;

pub(crate) fn client(
    server: &str,
    device_id: &str,
    proxy: &crate::settings::ProxyConfig,
) -> Result<Client, Error> {
    Client::with_http(server, device_id, || {
        // The Upgrade handshake uses HTTP/1.1 even behind an HTTPS reverse proxy.
        crate::http::collection_client_builder(proxy)?
            .http1_only()
            .build()
            .map_err(|error| error.without_url().to_string())
    })
}

async fn connect(client: &Client, token: &Token) -> Result<Socket, Error> {
    // Use Jellyfin's existing HTTP client for TLS, proxies, the saved base path
    // and the authorization header. The access token stays out of the URL.
    let key = generate_key();
    let accept = derive_accept_key(key.as_bytes());
    let mut request = client.request(Method::GET, &["socket"], Some(token))?;
    *request.version_mut() = Version::HTTP_11;
    request.headers_mut().extend([
        (
            header::CONNECTION,
            header::HeaderValue::from_static("Upgrade"),
        ),
        (
            header::UPGRADE,
            header::HeaderValue::from_static("websocket"),
        ),
        (
            header::SEC_WEBSOCKET_VERSION,
            header::HeaderValue::from_static("13"),
        ),
        (
            header::SEC_WEBSOCKET_KEY,
            key.parse().map_err(|_| Error::InvalidValue)?,
        ),
    ]);
    let response = client
        .http
        .execute(request)
        .await
        .map_err(|_| Error::Network)?;
    if response.status() != StatusCode::SWITCHING_PROTOCOLS {
        return Err(Error::Http(response.status().as_u16()));
    }
    let headers = response.headers();
    let has_token = |name, token: &str| {
        headers
            .get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|value| {
                value
                    .split(',')
                    .any(|entry| entry.trim().eq_ignore_ascii_case(token))
            })
    };
    if !has_token(header::CONNECTION, "upgrade")
        || !has_token(header::UPGRADE, "websocket")
        || !headers
            .get(header::SEC_WEBSOCKET_ACCEPT)
            .is_some_and(|value| value == &accept)
        || headers.contains_key(header::SEC_WEBSOCKET_PROTOCOL)
        || headers.contains_key(header::SEC_WEBSOCKET_EXTENSIONS)
    {
        return Err(Error::InvalidResponse);
    }
    let upgraded = response.upgrade().await.map_err(|_| Error::Network)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(1024 * 1024))
        .max_frame_size(Some(1024 * 1024));
    Ok(WebSocketStream::from_raw_socket(upgraded, Role::Client, Some(config)).await)
}

async fn register(client: &Client, token: &Token) -> Result<(), Error> {
    let request = client.request(
        Method::POST,
        &["Sessions", "Capabilities", "Full"],
        Some(token),
    )?;
    let request = with_json(
        request,
        &json!({
            "PlayableMediaTypes": ["Audio"],
            "SupportedCommands": ["PlayState"],
            "SupportsMediaControl": true,
            "SupportsPersistentIdentifier": true
        }),
    )?;
    let response = client
        .http
        .execute(request)
        .await
        .map_err(|_| Error::Network)?;
    if !response.status().is_success() {
        return Err(Error::Http(response.status().as_u16()));
    }
    Ok(())
}

async fn keep_alive(socket: &mut Socket) -> Result<(), Error> {
    timeout(
        Duration::from_secs(5),
        socket.send(Message::Text(r#"{"MessageType":"KeepAlive"}"#.into())),
    )
    .await
    .map_err(|_| Error::Network)?
    .map_err(|_| Error::Network)
}

async fn listen(mut socket: Socket, emit: &impl Fn(Command)) -> Result<(), Error> {
    let mut period = Duration::from_secs(15);
    let mut heartbeat = interval_at(Instant::now() + period, period);
    let mut last_received = Instant::now();
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if last_received.elapsed() > period * 3 {
                    return Err(Error::Network);
                }
                keep_alive(&mut socket).await?;
            }
            received = socket.next() => {
                let message = received.ok_or(Error::Network)?.map_err(|_| Error::Network)?;
                last_received = Instant::now();
                match message {
                    Message::Text(text) => {
                        let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
                        if let Some(command) = command(&value) {
                            emit(command);
                        } else if value["MessageType"] == "ForceKeepAlive" {
                            if let Some(seconds) = value["Data"].as_u64() {
                                period = Duration::from_secs((seconds / 2).clamp(1, 15));
                            }
                            keep_alive(&mut socket).await?;
                            heartbeat = interval_at(Instant::now() + period, period);
                        }
                    }
                    Message::Ping(_) => socket.flush().await.map_err(|_| Error::Network)?,
                    Message::Close(_) => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}

pub(crate) async fn run(client: Client, token: Token, emit: impl Fn(Command)) {
    let mut delay = Duration::from_secs(2);
    loop {
        let started = Instant::now();
        let result = async {
            let socket = connect(&client, &token).await?;
            register(&client, &token).await?;
            listen(socket, &emit).await
        }
        .await;
        if matches!(result, Err(Error::Http(401 | 403))) {
            return;
        }
        if started.elapsed() >= Duration::from_secs(30) {
            delay = Duration::from_secs(2);
        }
        sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ProxyConfig;
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
        sync::mpsc,
    };
    use tokio_tungstenite::tungstenite::handshake::server::{
        Callback, ErrorResponse, Request, Response,
    };

    struct VerifyHandshake;

    impl Callback for VerifyHandshake {
        fn on_request(
            self,
            request: &Request,
            response: Response,
        ) -> Result<Response, ErrorResponse> {
            assert_eq!(request.uri().to_string(), "/jellyfin/socket");
            let auth = request.headers()[header::AUTHORIZATION].to_str().unwrap();
            assert!(auth.contains(r#"DeviceId="device""#));
            assert!(auth.contains(r#"Token="test-token""#));
            Ok(response)
        }
    }

    #[tokio::test]
    async fn registers_and_receives_jellyfin_playstate_commands() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_url = format!("http://{}/jellyfin/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_hdr_async(stream, VerifyHandshake)
                .await
                .unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let mut registration = BufReader::new(stream);
            let mut line = String::new();
            registration.read_line(&mut line).await.unwrap();
            assert_eq!(
                line,
                "POST /jellyfin/Sessions/Capabilities/Full HTTP/1.1\r\n"
            );
            let mut length = None;
            loop {
                line.clear();
                assert_ne!(registration.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((key, value)) = line.split_once(':')
                    && key.eq_ignore_ascii_case("Content-Length")
                {
                    length = Some(value.trim().parse().unwrap());
                }
            }
            let mut body = vec![0; length.unwrap()];
            registration.read_exact(&mut body).await.unwrap();
            let payload: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(payload["SupportsMediaControl"], true);
            assert_eq!(payload["SupportedCommands"], json!(["PlayState"]));
            registration
                .get_mut()
                .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
                .await
                .unwrap();

            socket
                .send(Message::text(
                    r#"{"MessageType":"ForceKeepAlive","Data":60}"#,
                ))
                .await
                .unwrap();
            let keepalive = socket.next().await.unwrap().unwrap().into_text().unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&keepalive).unwrap(),
                json!({"MessageType":"KeepAlive"})
            );
            for name in [
                "PlayPause",
                "Stop",
                "PreviousTrack",
                "NextTrack",
                "Pause",
                "Unpause",
            ] {
                let message = json!({"MessageType":"Playstate", "Data":{"Command":name}});
                socket
                    .send(Message::text(message.to_string()))
                    .await
                    .unwrap();
            }
            socket.close(None).await.unwrap();
        });
        let (tx, mut rx) = mpsc::unbounded_channel();
        let client = client(&server_url, "device", &ProxyConfig::Off).unwrap();
        let receiver = tokio::spawn(run(
            client,
            Token::new("test-token".into()).unwrap(),
            move |command| {
                let _ = tx.send(command);
            },
        ));
        timeout(Duration::from_secs(5), async {
            for command in [
                Command::PlayPause,
                Command::Previous,
                Command::Next,
                Command::Pause,
                Command::Unpause,
            ] {
                assert_eq!(rx.recv().await, Some(command));
            }
            server.await.unwrap();
            assert!(rx.try_recv().is_err());
        })
        .await
        .unwrap();
        receiver.abort();
    }
}
