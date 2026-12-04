use super::*;
use serde_json::json;

fn parse(value: serde_json::Value) -> Result<AgentConfig, String> {
    serde_json::from_value(value).map_err(|e| e.to_string())
}

fn valid() -> serde_json::Value {
    json!({
        "stun_servers": ["127.0.0.1:25530", "127.0.0.1:25531", "127.0.0.1:25532"],
        "backend": "in_memory",
        "server_certificate": "self_signed_accepted",
        "webrtc": "page_host",
        "direct_path": { "probe_interval_ms": 2000, "probe_timeout_ms": 10000, "ack_timeout_ms": 10000 },
    })
}

#[test]
fn a_complete_config_resolves() {
    let resolved = parse(valid()).unwrap().resolve().unwrap();
    assert_eq!(resolved.stun_servers.as_slice().len(), 3);
    assert_eq!(resolved.backend, BackendType::InMemory);
    assert!(!resolved.server_certificate.is_required());
}

#[test]
fn a_required_certificate_stays_required() {
    let mut value = valid();
    value["server_certificate"] = json!("required");
    let resolved = parse(value).unwrap().resolve().unwrap();
    assert!(resolved.server_certificate.is_required());
}

#[test]
fn every_field_is_required() {
    for field in [
        "stun_servers",
        "backend",
        "server_certificate",
        "webrtc",
        "direct_path",
    ] {
        let mut value = valid();
        value.as_object_mut().unwrap().remove(field);
        let err = parse(value).expect_err(field);
        assert!(err.contains(field), "{field}: {err}");
    }
}

#[test]
fn an_unknown_field_is_refused_not_ignored() {
    let mut value = valid();
    value["max_security_level"] = json!(10);
    assert!(parse(value).unwrap_err().contains("max_security_level"));
}

#[test]
fn a_backend_that_is_not_ported_is_refused() {
    let mut value = valid();
    value["backend"] = json!("filesystem");
    assert!(parse(value).is_err());
}

#[test]
fn stun_servers_are_held_to_the_installed_agents_rules() {
    let mut value = valid();
    value["stun_servers"] = json!(["127.0.0.1:25530", "127.0.0.1:25531"]);
    let err = parse(value).unwrap().resolve().unwrap_err();
    assert!(err.starts_with("invalid stun_servers"), "{err}");
}

#[test]
fn webrtc_is_the_page_host_or_none_and_nothing_else() {
    assert_eq!(parse(valid()).unwrap().webrtc, WebRtc::PageHost);
    let mut value = valid();
    value["webrtc"] = json!("none");
    assert_eq!(parse(value).unwrap().webrtc, WebRtc::None);
    let mut value = valid();
    value["webrtc"] = json!("worker");
    assert!(parse(value).is_err());
}

#[test]
fn the_direct_path_thresholds_are_all_required_and_checked() {
    let resolved = parse(valid()).unwrap().resolve().unwrap();
    assert_eq!(resolved.direct_path, DirectPathPolicy::CONSERVATIVE);
    for field in ["probe_interval_ms", "probe_timeout_ms", "ack_timeout_ms"] {
        let mut value = valid();
        value["direct_path"].as_object_mut().unwrap().remove(field);
        assert!(parse(value).unwrap_err().contains(field), "{field}");
    }
    let mut value = valid();
    value["direct_path"]["probe_interval_ms"] = json!(10000);
    let err = parse(value).unwrap().resolve().unwrap_err();
    assert!(err.starts_with("invalid direct_path"), "{err}");
}
