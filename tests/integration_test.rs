//! Integration tests for e3dc-mqtt-rs
//!
//! These tests verify the core functionality without requiring actual E3DC hardware.

use e3dc_mqtt_rs::config::{E3dcConfig, MqttConfig};
use e3dc_mqtt_rs::{e3dc, mqtt};
use e3dc_mqtt_rs::errors::{E3dcError, MqttError};
use std::time::Duration;
use chrono::{Utc, TimeZone};

#[test]
fn test_mqtt_config_debug_redacts_password() {
    let config = MqttConfig {
        root: "e3dc".to_string(),
        host: "mqtt.example.com".to_string(),
        port: Some(1883),
        tls: false,
        ca_file: None,
        client_id: None,
        username: "test-user".to_string(),
        password: "secret-password".to_string(),
    };

    let debug_output = format!("{:?}", config);

    // Password should be redacted
    assert!(!debug_output.contains("secret-password"));
    assert!(debug_output.contains("***REDACTED***"));

    // Username should still be visible
    assert!(debug_output.contains("test-user"));
}

#[test]
fn test_e3dc_config_debug_redacts_credentials() {
    let config = E3dcConfig {
        host: "192.168.1.100".to_string(),
        username: "user@example.com".to_string(),
        password: "secret-password".to_string(),
        key: "secret-key".to_string(),
        interval: Duration::from_secs(5),
        statistic_update_interval: Duration::from_secs(60),
        max_invalid_polls: 5,
    };

    let debug_output = format!("{:?}", config);

    // Sensitive fields should be redacted
    assert!(!debug_output.contains("secret-password"));
    assert!(!debug_output.contains("secret-key"));
    assert!(debug_output.contains("***REDACTED***"));

    // Host and username should still be visible
    assert!(debug_output.contains("192.168.1.100"));
    assert!(debug_output.contains("user@example.com"));
}

// ============================================================================
// MQTT JSON Payload Tests
// ============================================================================

fn e3dc_status() -> e3dc::Status {
    e3dc::Status {
        time_stamp: Utc.with_ymd_and_hms(2026, 9, 20, 10, 0, 5).unwrap()
            + Duration::from_micros(566897),
        power_add: 0,
        power_pv: 1500,
        power_battery: -300,
        power_grid: -200,
        power_home: 1000,
        power_wb: 0,
        battery_soc: 55,
        autarky: 100,
        self_consumption: 80,
    }
}

#[test]
fn test_status_json() {
    let json = serde_json::to_value(mqtt::Status::from_e3dc(&e3dc_status())).unwrap();

    // One snapshot with a single timestamp, truncated to whole seconds
    assert_eq!(json["time"], "2026-09-20T10:00:05Z");
    // Whole watts and percent stay integers, no "1500.0"
    assert_eq!(json["solar_production"].to_string(), "1500");
    assert_eq!(json["house_consumption"].to_string(), "1000");
    assert_eq!(json["state_of_charge"].to_string(), "55");
    // Signed values are split into their directions
    assert_eq!(json["battery_charge"], 0);
    assert_eq!(json["battery_discharge"], 300);
    assert_eq!(json["consumption_from_grid"], 0);
    assert_eq!(json["export_to_grid"], 200);
    assert_eq!(json["autarky"].to_string(), "100");
    assert_eq!(json["self_consumption"].to_string(), "80");
}

fn e3dc_counters() -> e3dc::EnergyCounters {
    e3dc::EnergyCounters {
        time_stamp: Utc.with_ymd_and_hms(2026, 9, 20, 9, 45, 0).unwrap(),
        solar_production: 41978868,
        ac_production: 36974248,
        consumption: 60423708,
        bat_power_in: 9908474,
        bat_power_out: 9561104,
        grid_power_in: 14403879,
        grid_power_out: 37400956,
    }
}

#[test]
fn test_energy_counters_json() {
    let json = serde_json::to_value(mqtt::EnergyCounters::from_e3dc(&e3dc_counters())).unwrap();
    assert_eq!(json["time"], "2026-09-20T09:45:00Z");
    // Whole Wh, no "41978868.0"
    assert_eq!(json["solar_production_total"].to_string(), "41978868");
    assert_eq!(json["house_consumption_total"], 60423708_u64);
    // E3DC "grid in" is feed-in, "grid out" is consumption from grid
    assert_eq!(json["export_to_grid_total"], 14403879_u64);
    assert_eq!(json["consumption_from_grid_total"], 37400956_u64);
}

// ============================================================================
// Error Type Tests
// ============================================================================

#[test]
fn test_e3dc_error_display() {
    let error = E3dcError::MissingTag(0x12345678);
    let error_string = format!("{}", error);
    assert!(error_string.contains("Missing tag"));
    assert!(error_string.contains("305419896") || error_string.contains("0x12345678"));
}

#[test]
fn test_e3dc_error_missing_data() {
    let error = E3dcError::MissingData(42);
    let error_string = format!("{}", error);
    assert!(error_string.contains("Missing data"));
    assert!(error_string.contains("42"));
}

#[test]
fn test_e3dc_error_type_conversion() {
    let error = E3dcError::Type("Invalid type".to_string());
    let error_string = format!("{}", error);
    assert!(error_string.contains("Invalid"));
    assert!(error_string.contains("type"));
}

#[test]
fn test_mqtt_error_publish_failed() {
    let error = MqttError::PublishFailed {
        topic: "test/topic".to_string(),
        reason: "Connection lost".to_string(),
    };
    let error_string = format!("{}", error);
    assert!(error_string.contains("test/topic"));
    assert!(error_string.contains("Connection lost"));
}


// ============================================================================
// Config Tests
// ============================================================================

#[test]
fn test_duration_formats() {
    // Test that our config uses std::time::Duration which works with serde
    let duration = Duration::from_secs(60);
    assert_eq!(duration.as_secs(), 60);

    let duration = Duration::from_millis(5000);
    assert_eq!(duration.as_secs(), 5);
}

// ============================================================================
// Edge Case Tests
// ============================================================================

#[test]
fn test_error_type_implements_std_error() {
    // Verify that our error types implement std::error::Error
    let e3dc_err = E3dcError::MissingTag(1);
    let _: &dyn std::error::Error = &e3dc_err;

    let mqtt_err = MqttError::PublishFailed {
        topic: "test/topic".to_string(),
        reason: "test error".to_string(),
    };
    let _: &dyn std::error::Error = &mqtt_err;
}

#[test]
fn test_config_empty_strings() {
    // Test that empty username/password are handled
    let config = MqttConfig {
        root: "".to_string(),  // Empty root should be allowed
        host: "mqtt.example.com".to_string(),
        port: Some(1883),
        tls: false,
        ca_file: None,
        client_id: None,
        username: "".to_string(),
        password: "".to_string(),
    };

    // Empty strings are valid (though not useful)
    assert_eq!(config.username, "");
    assert_eq!(config.password, "");
}

#[test]
fn test_config_port_ranges() {
    // Test various port numbers
    let config = MqttConfig {
        root: "e3dc".to_string(),
        host: "mqtt.example.com".to_string(),
        port: Some(1), // Minimum valid port
        tls: false,
        ca_file: None,
        client_id: None,
        username: "test".to_string(),
        password: "test".to_string(),
    };
    assert_eq!(config.port(), 1);

    let config = MqttConfig {
        root: "e3dc".to_string(),
        host: "mqtt.example.com".to_string(),
        port: Some(65535), // Maximum valid port
        tls: false,
        ca_file: None,
        client_id: None,
        username: "test".to_string(),
        password: "test".to_string(),
    };
    assert_eq!(config.port(), 65535);

    let config = MqttConfig {
        root: "e3dc".to_string(),
        host: "mqtt.example.com".to_string(),
        port: Some(8883), // Common TLS port
        tls: false,
        ca_file: None,
        client_id: Some("custom-id".to_string()),
        username: "test".to_string(),
        password: "test".to_string(),
    };
    assert_eq!(config.port(), 8883);
    assert_eq!(config.client_id, Some("custom-id".to_string()));
}
