//! `WebSocket` connections that pass exactly the checks an HTTP request passes.
//!
//! The upgrade request is sent by a guarded `reqwest` client, so the allowlist, the
//! connection-time DNS check, TLS, the proxy ban and the redirect ban are the same code
//! as for every other request. The `WebSocket` library only frames the resulting stream;
//! it never resolves a name or opens a connection.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use reqwest::{header, Response, StatusCode, Upgraded};
use tokio_tungstenite::{
    tungstenite::{
        handshake::{client::generate_key, derive_accept_key},
        protocol::{frame::coding::CloseCode, Role, WebSocketConfig},
        Error as WireError, Message,
    },
    WebSocketStream,
};

use crate::{client::sensitive_header_value, AllowedHost, NetClient};

const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// A socket failure. Never carries a URL, header, message or peer-supplied text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SocketError {
    /// The connection could not be made, or policy refused its destination.
    #[error("the socket could not connect")]
    Connect,
    /// The peer did not finish connecting in time.
    #[error("the socket timed out")]
    Timeout,
    /// The peer answered the upgrade with something that is not a valid acceptance.
    #[error("the socket handshake was invalid")]
    Handshake,
    /// An open connection failed or was closed abnormally.
    #[error("the socket connection was lost")]
    Lost,
}

/// The peer's answer to an upgrade request.
pub enum SocketReply {
    /// The connection is open; nothing has been sent on it.
    Open(NetSocket),
    /// The peer declined with an ordinary HTTP response.
    Refused(Response),
}

/// One open text `WebSocket`; dropping it closes the connection.
pub struct NetSocket {
    inner: WebSocketStream<Upgraded>,
}

impl NetClient {
    /// Opens a `WebSocket` to a policy-validated URL, written with its `https` scheme.
    ///
    /// # Errors
    /// Returns [`SocketError`] when the destination is refused or unreachable, or the
    /// handshake is invalid. An HTTP refusal is [`SocketReply::Refused`], not an error.
    ///
    /// # Examples
    /// ```no_run
    /// use hamnava_net::{AllowedHost, NetClient, NetPolicy, SocketReply};
    /// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
    /// let url = "https://api.elevenlabs.io/v1/text-to-speech/voice/stream-input";
    /// let host = AllowedHost::parse(url, &NetPolicy::elevenlabs())?;
    /// if let SocketReply::Open(mut socket) = NetClient::shared()?.open_socket(&host, &[]).await? {
    ///     socket.send_text("{}".into()).await?;
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn open_socket(
        &self,
        host: &AllowedHost,
        headers: &[(&str, &str)],
    ) -> Result<SocketReply, SocketError> {
        tokio::time::timeout(OPEN_TIMEOUT, self.upgrade(host, headers))
            .await
            .unwrap_or(Err(SocketError::Timeout))
    }

    async fn upgrade(
        &self,
        host: &AllowedHost,
        headers: &[(&str, &str)],
    ) -> Result<SocketReply, SocketError> {
        let key = generate_key();
        let mut request = self
            .upgradable
            .get(host.url().clone())
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_VERSION, "13")
            .header(header::SEC_WEBSOCKET_KEY, &key);
        for (name, value) in headers {
            let value = sensitive_header_value(value).map_err(|_| SocketError::Connect)?;
            request = request.header(*name, value);
        }
        let response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                SocketError::Timeout
            } else {
                SocketError::Connect
            }
        })?;
        if response.status() != StatusCode::SWITCHING_PROTOCOLS {
            return Ok(SocketReply::Refused(response));
        }
        let answered = |name| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
        };
        if !answered(header::UPGRADE).is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
            || answered(header::SEC_WEBSOCKET_ACCEPT) != Some(&derive_accept_key(key.as_bytes()))
        {
            return Err(SocketError::Handshake);
        }
        let stream = response
            .upgrade()
            .await
            .map_err(|_| SocketError::Handshake)?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        Ok(SocketReply::Open(NetSocket {
            inner: WebSocketStream::from_raw_socket(stream, Role::Client, Some(config)).await,
        }))
    }
}

impl NetSocket {
    /// Sends one text message and flushes it to the connection.
    ///
    /// # Errors
    /// Returns [`SocketError::Lost`] if the connection is no longer usable.
    ///
    /// # Examples
    /// ```
    /// # async fn example(mut socket: hamnava_net::NetSocket) -> Result<(), hamnava_net::SocketError> {
    /// socket.send_text("{}".into()).await?;
    /// # Ok(()) }
    /// ```
    pub async fn send_text(&mut self, text: String) -> Result<(), SocketError> {
        self.inner
            .send(Message::text(text))
            .await
            .map_err(|_| SocketError::Lost)
    }

    /// Waits for the next text message, answering pings; `None` after a normal close.
    ///
    /// Dropping the returned future loses no message.
    ///
    /// # Errors
    /// Returns [`SocketError::Lost`] on a transport failure or an abnormal close.
    ///
    /// # Examples
    /// ```
    /// # async fn example(mut socket: hamnava_net::NetSocket) -> Result<(), hamnava_net::SocketError> {
    /// while let Some(message) = socket.next_text().await? {
    ///     drop(message);
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn next_text(&mut self) -> Result<Option<String>, SocketError> {
        loop {
            match self.inner.next().await {
                Some(Ok(Message::Text(text))) => return Ok(Some(text.as_str().to_owned())),
                Some(Ok(Message::Close(frame))) => {
                    return match frame {
                        Some(frame) if frame.code != CloseCode::Normal => Err(SocketError::Lost),
                        _ => Ok(None),
                    }
                }
                Some(Ok(_)) => {}
                None | Some(Err(WireError::ConnectionClosed)) => return Ok(None),
                Some(Err(_)) => return Err(SocketError::Lost),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NetPolicy;
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::tungstenite::{
        handshake::server::{Request, Response as Accepted},
        protocol::CloseFrame,
    };

    async fn listen() -> (TcpListener, AllowedHost) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/speak", listener.local_addr().unwrap());
        let host = AllowedHost::parse(&url, &NetPolicy::custom_endpoint(&url).unwrap()).unwrap();
        (listener, host)
    }

    async fn raw_answer(listener: TcpListener, answer: &'static [u8]) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let (mut stream, _): (TcpStream, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 4096];
        let _ = stream.read(&mut request).await.unwrap();
        stream.write_all(answer).await.unwrap();
        let _ = stream.read(&mut request).await;
    }

    #[tokio::test]
    async fn opens_with_headers_then_exchanges_text_and_closes() {
        let (listener, host) = listen().await;
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut key = String::new();
            #[allow(clippy::result_large_err)] // The library's callback signature.
            let mut socket = tokio_tungstenite::accept_hdr_async(
                stream,
                |request: &Request, response: Accepted| {
                    key = request.headers()["xi-api-key"].to_str().unwrap().to_owned();
                    Ok(response)
                },
            )
            .await
            .unwrap();
            socket
                .send(Message::Ping("are you there".into()))
                .await
                .unwrap();
            let mut seen = Vec::new();
            while seen.len() < 2 {
                seen.push(socket.next().await.unwrap().unwrap());
            }
            socket.send(Message::text("reply")).await.unwrap();
            socket.close(None).await.unwrap();
            (key, seen)
        });
        let client = NetClient::new().unwrap();
        let SocketReply::Open(mut socket) = client
            .open_socket(&host, &[("xi-api-key", "TEST_ONLY")])
            .await
            .unwrap()
        else {
            panic!("the loopback server accepts");
        };
        socket.send_text("hello".into()).await.unwrap();
        assert_eq!(socket.next_text().await.unwrap().as_deref(), Some("reply"));
        assert_eq!(socket.next_text().await.unwrap(), None);
        let (key, seen) = server.await.unwrap();
        assert_eq!(key, "TEST_ONLY");
        assert!(seen.contains(&Message::text("hello")));
        assert!(seen.iter().any(Message::is_pong), "pings are answered");
    }

    #[tokio::test]
    async fn an_abnormal_close_and_a_dropped_connection_are_both_lost() {
        for polite in [true, false] {
            let (listener, host) = listen().await;
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                if polite {
                    let frame = CloseFrame {
                        code: CloseCode::Policy,
                        reason: "SECRET_REPLY".into(),
                    };
                    socket.close(Some(frame)).await.unwrap();
                }
            });
            let client = NetClient::new().unwrap();
            let SocketReply::Open(mut socket) = client.open_socket(&host, &[]).await.unwrap()
            else {
                panic!("the loopback server accepts");
            };
            let error = socket.next_text().await.unwrap_err();
            assert_eq!(error, SocketError::Lost);
            assert!(!format!("{error:?} {error}").contains("SECRET_REPLY"));
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn refusals_redirects_and_forged_acceptance_never_open() {
        for (answer, status) in [
            (
                &b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n"[..],
                401,
            ),
            (
                &b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n"[..],
                302,
            ),
        ] {
            let (listener, host) = listen().await;
            let server = tokio::spawn(raw_answer(listener, answer));
            let client = NetClient::new().unwrap();
            let SocketReply::Refused(response) = client.open_socket(&host, &[]).await.unwrap()
            else {
                panic!("not an acceptance");
            };
            assert_eq!(response.status().as_u16(), status);
            drop((response, client));
            server.await.unwrap();
        }
        let (listener, host) = listen().await;
        let server = tokio::spawn(raw_answer(
            listener,
            b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: forged\r\n\r\n",
        ));
        let client = NetClient::new().unwrap();
        assert_eq!(
            client.open_socket(&host, &[]).await.err(),
            Some(SocketError::Handshake)
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_name_that_resolves_to_a_private_address_is_never_contacted() {
        // `localhost.` is allowlisted here by name, but only the exact `localhost`
        // literal may resolve to loopback, so the resolver must refuse to connect.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("https://localhost.:{port}/speak");
        let host = AllowedHost::parse(&url, &NetPolicy::custom_endpoint(&url).unwrap()).unwrap();
        let client = NetClient::new().unwrap();
        assert_eq!(
            client.open_socket(&host, &[]).await.err(),
            Some(SocketError::Connect)
        );
        let contact = tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
        assert!(contact.is_err(), "no connection may reach the address");
    }
}
