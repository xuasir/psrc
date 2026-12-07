#![allow(dead_code)]
use app_core::CancellationToken;
use psengine_remote::holepunch::upnp::UpnpGateway;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

pub const SERVICE: &str = "urn:schemas-upnp-org:service:WANIPConnection:2";
pub const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
pub fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}
pub fn envelope(action: &str, fields: &str) -> String {
    format!("<s:Envelope xmlns:s=\"{SOAP}\"><s:Body><u:{action}Response xmlns:u=\"{SERVICE}\">{fields}</u:{action}Response></s:Body></s:Envelope>")
}
pub async fn request(stream: &mut TcpStream) -> (String, String) {
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    let end = loop {
        let size = stream.read(&mut chunk).await.unwrap();
        assert!(size > 0);
        bytes.extend_from_slice(&chunk[..size]);
        if let Some(i) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let header = String::from_utf8(bytes[..end].to_vec()).unwrap();
    let length = header
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map(|(_, v)| v.trim().parse::<usize>().unwrap())
        .unwrap_or(0);
    while bytes.len() < end + length {
        let size = stream.read(&mut chunk).await.unwrap();
        assert!(size > 0);
        bytes.extend_from_slice(&chunk[..size]);
    }
    (
        header,
        String::from_utf8(bytes[end..end + length].to_vec()).unwrap(),
    )
}
pub struct Mock {
    pub gateway: UpnpGateway,
    pub actions: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}
impl Mock {
    pub async fn new(respond: impl Fn(&str) -> (u16, String) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let actions = Arc::new(Mutex::new(Vec::new()));
        let captured = actions.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (header, _) = request(&mut stream).await;
                let (status, body) = if header.starts_with("GET ") {
                    (200, format!("<root><service><serviceType>{SERVICE}</serviceType><controlURL>/control</controlURL></service></root>"))
                } else {
                    let action = header
                        .lines()
                        .find(|line| line.to_ascii_lowercase().starts_with("soapaction:"))
                        .unwrap()
                        .split('#')
                        .nth(1)
                        .unwrap()
                        .trim_end_matches('"')
                        .to_owned();
                    captured.lock().unwrap().push(action.clone());
                    respond(&action)
                };
                let response = format!("HTTP/1.1 {status} Reply\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let gateway = UpnpGateway::from_location(
            "127.0.0.1".parse().unwrap(),
            url::Url::parse(&format!("http://{address}/root.xml")).unwrap(),
            "127.0.0.1".parse().unwrap(),
            deadline(),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
        Self {
            gateway,
            actions,
            task,
        }
    }
    pub async fn stop(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}
