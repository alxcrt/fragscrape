use http::HeaderValue;
use serde_json::Value;

use super::*;

fn setting(trust: &Value) -> TrustProxy {
    match trust {
        Value::Bool(false) => TrustProxy::None,
        Value::Bool(true) => TrustProxy::All,
        Value::Number(hops) => TrustProxy::Hops(u32::try_from(hops.as_u64().unwrap()).unwrap()),
        Value::String(list) => TrustProxy::List(list.clone()),
        other => panic!("no such setting: {other}"),
    }
}

#[test]
fn the_client_is_who_express_says_it_is_for_every_setting() {
    let golden: Vec<Value> = serde_json::from_str(include_str!("../../tests/golden/http/client_ip.json")).unwrap();
    assert!(golden.len() >= 1000);
    for case in &golden {
        let (sent, expected) = (&case["input"], &case["output"]);
        let trust = Trust::new(&setting(&sent["trust"])).unwrap();
        let socket = sent["socket"].as_str().unwrap();
        let peer = canonical(socket.parse().unwrap());
        let mut headers = HeaderMap::new();
        if let Some(forwarded) = sent["forwarded"].as_str() {
            headers.insert(&X_FORWARDED_FOR, HeaderValue::from_str(forwarded).unwrap());
        }
        if let Some(proto) = sent["proto"].as_str() {
            headers.insert(&X_FORWARDED_PROTO, HeaderValue::from_str(proto).unwrap());
        }
        // The connection's own address is written the one way here ("::ffff:10.0.0.1" is 10.0.0.1)
        let ip = expected["ip"].as_str().unwrap();
        let ip = if ip == socket { peer.to_string() } else { ip.to_owned() };
        assert_eq!(trust.client(peer, &headers).to_string(), ip, "{sent}");
        assert_eq!(trust.protocol(peer, &headers), expected["protocol"].as_str().unwrap(), "{sent}");
    }
}

#[test]
fn several_forwarded_headers_are_one_list() {
    let trust = Trust::new(&TrustProxy::List("loopback, 10.0.0.0/8".into())).unwrap();
    let mut headers = HeaderMap::new();
    headers.append(&X_FORWARDED_FOR, HeaderValue::from_static("198.51.100.7, 203.0.113.9"));
    headers.append(&X_FORWARDED_FOR, HeaderValue::from_static("10.0.0.2"));
    let client = trust.client("127.0.0.1".parse().unwrap(), &headers);
    assert_eq!(client, ClientAddr::Named("203.0.113.9"));
    assert_eq!(client.addr(), Some("203.0.113.9".parse().unwrap()));
    assert_eq!(ClientAddr::Named("unknown").addr(), None);
    assert_eq!(ClientAddr::Named("::ffff:10.0.0.2").addr(), Some("10.0.0.2".parse().unwrap()));
}

#[test]
fn a_setting_that_names_no_network_is_refused_as_express_refuses_it() {
    let refused = |list: &str| Trust::new(&TrustProxy::List(list.into())).unwrap_err();
    assert_eq!(refused("loopback, nonsense"), "invalid IP address: nonsense");
    assert_eq!(refused("10.0.0.0/33"), "invalid range on address: 10.0.0.0/33");
    assert_eq!(refused("10.0.0.0/0"), "invalid range on address: 10.0.0.0/0");
    assert_eq!(refused("10.0.0.0/255.0.255.0"), "invalid range on address: 10.0.0.0/255.0.255.0");
    assert_eq!(refused("::1/129"), "invalid range on address: ::1/129");
    assert_eq!(refused("::1/ffff::"), "invalid range on address: ::1/ffff::");
    assert_eq!(refused("loopback,"), "invalid IP address: ");
    assert!(Trust::new(&TrustProxy::List("loopback, linklocal, uniquelocal, 2001:db8::/32, 192.168.0.0/255.255.0.0".into())).is_ok());
}
