mod upnp_support;
use app_core::CancellationToken;
use psengine_remote::{
    holepunch::{upnp::UpnpGateway, *},
    RemoteError,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, net::TcpListener};
use upnp_support::request;
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}
#[tokio::test]
async fn igd_soap_lease_cleanup_and_same_origin_validation() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let requests = captured.clone();
    let task = tokio::spawn(async move {
        for _ in 0..5 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (header, body) = request(&mut stream).await;
            requests
                .lock()
                .unwrap()
                .push((header.clone(), body.clone()));
            let response = if header.starts_with("GET ") {
                "<root><device><serviceList><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:2</serviceType><controlURL>/control</controlURL></service></serviceList></device></root>".into()
            } else {
                let action = header
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("soapaction:"))
                    .unwrap()
                    .split('#')
                    .nth(1)
                    .unwrap()
                    .trim_end_matches('"');
                let fields = match action {
                    "GetExternalIPAddress" => {
                        "<NewExternalIPAddress>203.0.113.8</NewExternalIPAddress>".into()
                    }
                    "GetSpecificPortMappingEntry" => {
                        let port = body
                            .split("<NewExternalPort>")
                            .nth(1)
                            .unwrap()
                            .split('<')
                            .next()
                            .unwrap();
                        format!("<NewInternalClient>127.0.0.1</NewInternalClient><NewInternalPort>{port}</NewInternalPort>")
                    }
                    "AddPortMapping" | "DeletePortMapping" => String::new(),
                    _ => panic!("unexpected SOAP"),
                };
                format!("<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:{action}Response xmlns:u=\"urn:schemas-upnp-org:service:WANIPConnection:2\">{fields}</u:{action}Response></s:Body></s:Envelope>")
            };
            let wire = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            );
            stream.write_all(wire.as_bytes()).await.unwrap();
        }
    });
    let token = CancellationToken::default();
    let location = url::Url::parse(&format!("http://{address}/root.xml")).unwrap();
    let gateway = UpnpGateway::from_location(
        "127.0.0.1".parse().unwrap(),
        location.clone(),
        "127.0.0.1".parse().unwrap(),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    let config = HolePunchConfig {
        stun: stun::StunConfig {
            discovery_url: None,
            servers: vec![],
            ..Default::default()
        },
        ..Default::default()
    };
    let prepared = PreparedCandidates::prepare(
        ProbeIdentity::random().unwrap(),
        vec!["127.0.0.1".parse().unwrap()],
        &config,
        Some(Arc::new(gateway)),
        deadline(),
        &token,
    )
    .await
    .unwrap();
    assert!(prepared
        .description()
        .candidates
        .iter()
        .any(|c| c.kind == psengine_remote::signaling::CandidateKind::Static));
    prepared.close().await.unwrap();
    task.await.unwrap();
    let captured = captured.lock().unwrap();
    assert_eq!(captured.len(), 5);
    assert!(captured[2]
        .1
        .contains("<NewLeaseDuration>120</NewLeaseDuration>"));
    assert!(captured[3].0.contains("GetSpecificPortMappingEntry"));
    assert!(captured[4].0.contains("DeletePortMapping"));
    drop(captured);
    assert!(matches!(
        UpnpGateway::from_location(
            "127.0.0.1".parse().unwrap(),
            location,
            "192.168.1.1".parse().unwrap(),
            deadline(),
            &token
        )
        .await,
        Err(RemoteError::Invalid(_))
    ));
}
#[tokio::test]
async fn foreign_control_url_and_xml_entities_are_rejected() {
    for body in ["<root><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>http://192.168.2.1/control</controlURL></service></root>","<!DOCTYPE root [<!ENTITY x SYSTEM 'file:///etc/passwd'>]><root>&x;</root>"]{
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();let body=body.to_string();let task=tokio::spawn(async move{let(mut stream,_)=listener.accept().await.unwrap();request(&mut stream).await;let wire=format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());stream.write_all(wire.as_bytes()).await.unwrap();});
        assert!(matches!(UpnpGateway::from_location("127.0.0.1".parse().unwrap(),url::Url::parse(&format!("http://{address}/root.xml")).unwrap(),"127.0.0.1".parse().unwrap(),deadline(),&CancellationToken::default()).await,Err(RemoteError::Invalid(_))));task.await.unwrap();
    }
}
