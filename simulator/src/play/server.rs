//! The web server of the page. It answers only to itself: a request must name this server in `Host`, and a
//! WebSocket must also come from its own page, so that another web site cannot drive the player.

use std::{
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use tungstenite::{
    WebSocket,
    handshake::derive_accept_key,
    protocol::{Role, WebSocketConfig},
};
use worldsim_urban_rules::{KINDS, STANCES};

/// The longest head of a request that is read.
const MAX_HEAD: usize = 8 * 1024;
/// A browser that neither sends its request nor takes the answer for this long is dropped.
const PATIENCE: Duration = Duration::from_secs(10);

const PAGE: &str = include_str!("page/index.html");
const STYLE: &str = include_str!("page/style.css");
const SCRIPT: &str = include_str!("page/app.js");

/// The head of a request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Head<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub host: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub websocket_key: Option<&'a str>,
}

impl<'a> Head<'a> {
    pub fn parse(text: &'a str) -> Option<Self> {
        let mut lines = text.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let mut head = Self {
            method: first.next()?,
            path: first.next()?,
            ..Self::default()
        };
        for line in lines.take_while(|line| !line.is_empty()) {
            let (name, value) = line.split_once(':')?;
            let field = match name.to_ascii_lowercase().as_str() {
                "host" => &mut head.host,
                "origin" => &mut head.origin,
                "sec-websocket-key" => &mut head.websocket_key,
                _ => continue,
            };
            // Said twice, it is not clear which one counts.
            if field.replace(value.trim()).is_some() {
                return None;
            }
        }
        Some(head)
    }

    /// Whether the request is for this server, reached at `reached`.
    ///
    /// `Host` must be this machine: a name of another site that points here does not count. Off the loopback, the
    /// address that the request reached counts too. A WebSocket needs the `Origin` of the page itself.
    pub fn is_ours(&self, reached: SocketAddr) -> bool {
        let Some(host) = self.host else {
            return false;
        };
        let port = reached.port();
        let mut names = vec![
            format!("localhost:{port}"),
            format!("127.0.0.1:{port}"),
            format!("[::1]:{port}"),
        ];
        let ip: IpAddr = reached.ip().to_canonical();
        if !ip.is_loopback() {
            names.push(SocketAddr::new(ip, port).to_string());
        }
        if !names.iter().any(|name| name.eq_ignore_ascii_case(host)) {
            return false;
        }
        match self.origin {
            Some(origin) => origin
                .strip_prefix("http://")
                .is_some_and(|origin| origin.eq_ignore_ascii_case(host)),
            // A browser says where a WebSocket comes from. It does not for a page that the player opens.
            None => self.websocket_key.is_none(),
        }
    }
}

/// Serves the page and the map on threads of their own, and hands over each WebSocket, ready to use without
/// waiting.
pub fn serve(listener: TcpListener, map: Vec<u8>) -> mpsc::Receiver<WebSocket<TcpStream>> {
    let (hand_over, sockets) = mpsc::channel();
    let map = Arc::new(map);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                continue;
            };
            let (map, hand_over) = (Arc::clone(&map), hand_over.clone());
            thread::spawn(move || {
                // A browser that went away is no one to tell.
                if let Ok(Some(socket)) = answer(stream, &map) {
                    hand_over.send(socket).ok();
                }
            });
        }
    });
    sockets
}

fn answer(mut stream: TcpStream, map: &[u8]) -> io::Result<Option<WebSocket<TcpStream>>> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let mut head = Vec::new();
    let mut chunk = [0; 1024];
    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = stream.read(&mut chunk)?;
        if read == 0 || head.len() + read > MAX_HEAD {
            return Ok(None);
        }
        head.extend_from_slice(&chunk[..read]);
    }
    let Some(head) = std::str::from_utf8(&head).ok().and_then(Head::parse) else {
        return respond(&mut stream, "400 Bad Request", "text/plain", b"");
    };
    if !head.is_ours(stream.local_addr()?) {
        return respond(&mut stream, "403 Forbidden", "text/plain", b"");
    }
    if head.method != "GET" {
        return respond(&mut stream, "405 Method Not Allowed", "text/plain", b"");
    }
    match (head.path, head.websocket_key) {
        ("/ws", Some(key)) => {
            write!(
                stream,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {}\r\n\r\n",
                derive_accept_key(key.as_bytes())
            )?;
            stream.set_nonblocking(true)?;
            stream.set_nodelay(true)?;
            let config = WebSocketConfig::default()
                .max_message_size(Some(1024))
                .max_frame_size(Some(1024))
                // A page that stops reading is dropped rather than kept waiting for.
                .max_write_buffer_size(1 << 20);
            Ok(Some(WebSocket::from_raw_socket(
                stream,
                Role::Server,
                Some(config),
            )))
        }
        ("/", _) => respond(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            PAGE.as_bytes(),
        ),
        ("/style.css", _) => respond(
            &mut stream,
            "200 OK",
            "text/css; charset=utf-8",
            STYLE.as_bytes(),
        ),
        ("/app.js", _) => respond(
            &mut stream,
            "200 OK",
            "text/javascript; charset=utf-8",
            SCRIPT.as_bytes(),
        ),
        ("/favicon.ico", _) => respond(&mut stream, "204 No Content", "image/x-icon", b""),
        // What each number of a kind or a stance means, so that the page never knows them by heart.
        ("/names", _) => respond(
            &mut stream,
            "200 OK",
            "application/json",
            serde_json::json!({ "kinds": KINDS, "stances": STANCES })
                .to_string()
                .as_bytes(),
        ),
        ("/map", _) => respond(&mut stream, "200 OK", "application/octet-stream", map),
        _ => respond(&mut stream, "404 Not Found", "text/plain", b""),
    }
}

fn respond(
    stream: &mut TcpStream,
    status: &str,
    kind: &str,
    body: &[u8],
) -> io::Result<Option<WebSocket<TcpStream>>> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'self'\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    Ok(None)
}
