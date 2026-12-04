//! Minimal local HTTP server for provider behavior tests.
//!
//! Serves canned responses over loopback so tests exercise real HTTP
//! wire behavior (headers, JSON bodies, status codes, timeouts) without
//! ever touching a real model endpoint. Binds an ephemeral port; the
//! accept loop dies with the test runtime, so no explicit shutdown is
//! needed.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// One recorded inbound request.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    /// Case-insensitive header lookup.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Parsed JSON body (panics in tests when the body is not JSON).
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("request body is JSON")
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

type Responder = Arc<dyn Fn(&Request) -> Reply + Send + Sync>;

/// A running mock server.
pub struct MockServer {
    pub base_url: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl MockServer {
    /// Start a server answering every request with `responder`.
    pub fn start(responder: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static) -> Self {
        Self::start_boxed(Arc::new(move |request| {
            let (status, body) = responder(request);
            Reply {
                status,
                headers: Vec::new(),
                body,
            }
        }))
    }

    /// Start a server that redirects every request to `location`.
    #[allow(dead_code)]
    pub fn start_redirect(location: impl Into<String>) -> Self {
        let location = location.into();
        Self::start_boxed(Arc::new(move |_| Reply {
            status: 302,
            headers: vec![("Location".to_string(), location.clone())],
            body: String::new(),
        }))
    }

    /// Stall mode: accepts connections, reads the request, then never
    /// responds. Used to drive client-side timeout paths.
    pub fn start_stalling() -> Self {
        Self::spawn_listener(Arc::new(Mutex::new(Vec::new())), None)
    }

    fn start_boxed(responder: Responder) -> Self {
        Self::spawn_listener(Arc::new(Mutex::new(Vec::new())), Some(responder))
    }

    fn spawn_listener(requests: Arc<Mutex<Vec<Request>>>, responder: Option<Responder>) -> Self {
        // Bind synchronously so construction cannot fail inside the spawned
        // task, then hand the socket to the async runtime.
        let std_listener =
            std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let addr = std_listener.local_addr().expect("local addr");
        std_listener.set_nonblocking(true).expect("nonblocking");
        let listener = TcpListener::from_std(std_listener).expect("listener into runtime");
        let task_requests = Arc::clone(&requests);

        tokio::spawn(async move {
            loop {
                let (stream, _) = match listener.accept().await {
                    Ok(accepted) => accepted,
                    Err(_) => return,
                };
                match &responder {
                    Some(responder) => {
                        let requests = Arc::clone(&task_requests);
                        let responder = Arc::clone(responder);
                        tokio::spawn(async move {
                            let _ = serve(stream, &requests, responder).await;
                        });
                    }
                    None => {
                        tokio::spawn(async move {
                            let _ = stall(stream).await;
                        });
                    }
                }
            }
        });

        MockServer {
            base_url: format!("http://{addr}/v1"),
            requests,
        }
    }

    /// Snapshot of all requests received so far.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("request lock").clone()
    }
}

async fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    // Read until the blank line that terminates the header block.
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line).await {
            Ok(0) | Err(_) => return None,
            Ok(_) => {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                headers.push_str(&line);
            }
        }
    }

    let mut lines = headers.lines();
    let request_line = lines.next()?.to_string();
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut parsed_headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            parsed_headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }

    let content_length = parsed_headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).await.ok()?;
    }

    Some(Request {
        method,
        path,
        headers: parsed_headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

async fn serve(
    mut stream: TcpStream,
    requests: &Arc<Mutex<Vec<Request>>>,
    responder: Responder,
) -> std::io::Result<()> {
    let Some(request) = read_request(&mut stream).await else {
        return Ok(());
    };
    requests.lock().expect("request lock").push(request.clone());

    let reply = responder(&request);
    let reason = match reply.status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        500 => "Internal Server Error",
        _ => "Error",
    };
    let mut response = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        reply.status,
        reply.body.len()
    );
    for (name, value) in &reply.headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    response.push_str(&reply.body);
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

async fn stall(mut stream: TcpStream) -> std::io::Result<()> {
    let _ = read_request(&mut stream).await;
    // Never answer; hold the connection so the client times out.
    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    Ok(())
}
