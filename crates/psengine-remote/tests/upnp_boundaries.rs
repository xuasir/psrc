mod upnp_support;
use app_core::CancellationToken;
use psengine_remote::{holepunch::PortMappingProvider, RemoteError};
use std::time::Duration;
use upnp_support::*;

#[tokio::test]
async fn soap_fields_are_scoped_to_the_current_action() {
    for xml in [
        format!("<s:Envelope xmlns:s=\"{SOAP}\"><s:Header><NewExternalIPAddress>203.0.113.99</NewExternalIPAddress></s:Header><s:Body><u:GetExternalIPAddressResponse xmlns:u=\"{SERVICE}\"><NewExternalIPAddress>203.0.113.8</NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>"),
        format!("<Envelope xmlns=\"{SOAP}\"><Body><GetExternalIPAddressResponse xmlns=\"{SERVICE}\"><NewExternalIPAddress>203.0.113.8</NewExternalIPAddress></GetExternalIPAddressResponse></Body></Envelope>"),
    ] {
        let server = Mock::new(move |action| (200, if action == "GetExternalIPAddress" { xml.clone() } else { envelope(action, "") })).await;
        let mapped = server.gateway.add("127.0.0.1:4000".parse().unwrap(), Duration::from_secs(120), deadline(), &CancellationToken::default()).await.unwrap();
        assert_eq!(mapped, "203.0.113.8:4000".parse().unwrap());
        server.stop().await;
    }
}

#[tokio::test]
async fn malformed_soap_structure_and_fields_stop_before_mapping_submission() {
    let response = "<NewExternalIPAddress>203.0.113.8</NewExternalIPAddress>";
    let action = envelope("GetExternalIPAddress", response);
    for xml in [
        action.replace(SOAP, "urn:foreign:soap"),
        action.replace(SERVICE, "urn:foreign:service"),
        action.replace("s:Body", "s:Header"),
        action.replace(response, &format!("<nested>{response}</nested>")),
        action.replace(response, &format!("{response}{response}")),
        action.replace("</s:Body>", &format!("<u:GetExternalIPAddressResponse xmlns:u=\"{SERVICE}\">{response}</u:GetExternalIPAddressResponse></s:Body>")),
        format!("junk{action}"),
        format!("{action}<![CDATA[junk]]>"),
    ] {
        let server = Mock::new(move |name| (200, if name == "GetExternalIPAddress" { xml.clone() } else { envelope(name, "") })).await;
        let result = server.gateway.add("127.0.0.1:4000".parse().unwrap(), Duration::from_secs(120), deadline(), &CancellationToken::default()).await;
        assert!(matches!(result, Err(RemoteError::Invalid(_))), "{result:?}");
        assert_eq!(*server.actions.lock().unwrap(), ["GetExternalIPAddress"]);
        server.stop().await;
    }
}

#[tokio::test]
async fn cleanup_ownership_uses_the_mapping_response_and_foreign_members_stay_owned() {
    for (client, expected) in [("127.0.0.1", true), ("192.168.1.2", false)] {
        let xml = format!("<s:Envelope xmlns:s=\"{SOAP}\"><s:Header><NewInternalClient>127.0.0.1</NewInternalClient><NewInternalPort>4000</NewInternalPort></s:Header><s:Body><u:GetSpecificPortMappingEntryResponse xmlns:u=\"{SERVICE}\"><NewInternalClient>{client}</NewInternalClient><NewInternalPort>4000</NewInternalPort></u:GetSpecificPortMappingEntryResponse></s:Body></s:Envelope>");
        let server = Mock::new(move |action| {
            (
                200,
                if action == "GetSpecificPortMappingEntry" {
                    xml.clone()
                } else {
                    envelope(action, "")
                },
            )
        })
        .await;
        let result = server
            .gateway
            .delete("127.0.0.1:4000".parse().unwrap(), deadline())
            .await;
        if expected {
            result.unwrap();
            assert_eq!(
                *server.actions.lock().unwrap(),
                ["GetSpecificPortMappingEntry", "DeletePortMapping"]
            );
        } else {
            assert!(matches!(result, Err(RemoteError::Identity)));
            assert_eq!(
                *server.actions.lock().unwrap(),
                ["GetSpecificPortMappingEntry"]
            );
        }
        server.stop().await;
    }
}

#[tokio::test]
async fn fault_code_is_scoped_and_missing_mapping_is_idempotently_released() {
    let fault = format!("<s:Envelope xmlns:s=\"{SOAP}\"><s:Header><errorCode>718</errorCode></s:Header><s:Body><s:Fault><faultcode>s:Client</faultcode><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>714</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>");
    let server = Mock::new(move |_| (500, fault.clone())).await;
    server
        .gateway
        .delete("127.0.0.1:4000".parse().unwrap(), deadline())
        .await
        .unwrap();
    assert_eq!(
        *server.actions.lock().unwrap(),
        ["GetSpecificPortMappingEntry"]
    );
    server.stop().await;
}

#[tokio::test]
async fn service_errors_and_delete_faults_preserve_their_protocol_meaning() {
    let server = Mock::new(|action| {
        (
            503,
            envelope(
                action,
                "<NewExternalIPAddress>203.0.113.8</NewExternalIPAddress>",
            ),
        )
    })
    .await;
    assert!(matches!(
        server
            .gateway
            .add(
                "127.0.0.1:4000".parse().unwrap(),
                Duration::from_secs(120),
                deadline(),
                &CancellationToken::default()
            )
            .await,
        Err(RemoteError::Service(503))
    ));
    assert_eq!(*server.actions.lock().unwrap(), ["GetExternalIPAddress"]);
    server.stop().await;
    for code in [714, 718] {
        let server = Mock::new(move |action| {
            if action == "GetSpecificPortMappingEntry" {
                (200, envelope(action, "<NewInternalClient>127.0.0.1</NewInternalClient><NewInternalPort>4000</NewInternalPort>"))
            } else {
                (500, format!("<s:Envelope xmlns:s=\"{SOAP}\"><s:Body><s:Fault><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>{code}</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"))
            }
        }).await;
        let result = server
            .gateway
            .delete("127.0.0.1:4000".parse().unwrap(), deadline())
            .await;
        if code == 714 {
            result.unwrap();
        } else {
            assert!(matches!(result, Err(RemoteError::Gateway(718))));
        }
        assert_eq!(
            *server.actions.lock().unwrap(),
            ["GetSpecificPortMappingEntry", "DeletePortMapping"]
        );
        server.stop().await;
    }
}
