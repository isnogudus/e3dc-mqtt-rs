//! Configuration module for E3DC-MQTT bridge
//!
//! Loads configuration from TOML file with structure matching the Python version:
//! - [default] - General settings (log_level)
//! - [e3dc] - E3DC connection settings
//! - [mqtt] - MQTT broker settings

use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Log level for the application
#[derive(Debug, Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum LogLevel {
    Trace,
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

impl LogLevel {
    /// Convert to tracing LevelFilter string
    pub fn as_str(&self) -> &'static str {
        match self {
            LogLevel::Trace => "trace",
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
        }
    }
}

impl std::fmt::Display for LogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                LogLevel::Trace => "TRACE",
                LogLevel::Debug => "DEBUG",
                LogLevel::Info => "INFO",
                LogLevel::Warn => "WARN",
                LogLevel::Error => "ERROR",
            }
        )
    }
}

/// Main configuration structure
#[derive(Debug, Deserialize, Clone)]
pub struct Config {
    #[serde(default)]
    pub default: DefaultConfig,
    pub e3dc: E3dcConfig,
    pub mqtt: MqttConfig,
}

/// General application settings
#[derive(Debug, Deserialize, Clone, Default)]
pub struct DefaultConfig {
    /// Log level: TRACE, DEBUG, INFO, WARN, ERROR
    #[serde(default)]
    pub log_level: LogLevel,
}

/// E3DC connection configuration
#[derive(Deserialize, Clone)]
pub struct E3dcConfig {
    /// E3DC hostname or IP address (required)
    pub host: String,

    /// E3DC portal username (required, usually email)
    pub username: String,

    /// E3DC portal password (required)
    pub password: String,

    /// RSCP key from E3DC settings (required)
    pub key: String,

    /// Status update interval (e.g., "5s", "10s")
    #[serde(default = "default_interval", with = "humantime_serde")]
    pub interval: Duration,

    /// Statistics update interval (e.g., "5m", "300s")
    #[serde(default = "default_statistic_interval", with = "humantime_serde")]
    pub statistic_update_interval: Duration,

    /// Give up after this many consecutive polls of one topic with invalid values
    /// (e.g. NaN). Until then such a poll is skipped and nothing is published for it.
    #[serde(default = "default_max_invalid_polls")]
    pub max_invalid_polls: u32,
}

fn default_max_invalid_polls() -> u32 {
    5
}

fn default_interval() -> Duration {
    Duration::from_secs(5)
}

fn default_statistic_interval() -> Duration {
    Duration::from_secs(300)
}

impl std::fmt::Debug for E3dcConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("E3dcConfig")
            .field("host", &self.host)
            .field("username", &self.username)
            .field("password", &"***REDACTED***")
            .field("key", &"***REDACTED***")
            .field("interval", &self.interval)
            .field("statistic_update_interval", &self.statistic_update_interval)
            .field("max_invalid_polls", &self.max_invalid_polls)
            .finish()
    }
}

/// MQTT broker configuration
#[derive(Deserialize, Clone)]
pub struct MqttConfig {
    /// MQTT root topic (e.g., "e3dc")
    #[serde(default = "default_mqtt_root")]
    pub root: String,

    /// MQTT broker hostname
    pub host: String,

    /// MQTT broker port (default 1883, with TLS 8883)
    pub port: Option<u16>,

    /// Connect via TLS (default false)
    #[serde(default)]
    pub tls: bool,

    /// PEM file with the CA or self-signed broker certificate to trust.
    /// If not set, the system trust store is used. Requires `tls = true`.
    pub ca_file: Option<PathBuf>,

    /// MQTT client ID (optional, defaults to "e3dc-mqtt-rs-{device-id}")
    /// Set different IDs to run multiple instances against the same E3DC
    pub client_id: Option<String>,

    /// MQTT username (required)
    pub username: String,

    /// MQTT password (required)
    pub password: String,
}

fn default_mqtt_root() -> String {
    "e3dc".to_string()
}

impl MqttConfig {
    /// Configured port or the default for the chosen transport
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(if self.tls { 8883 } else { 1883 })
    }
}

impl std::fmt::Debug for MqttConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("MqttConfig")
            .field("host", &self.host)
            .field("port", &self.port())
            .field("tls", &self.tls)
            .field("ca_file", &self.ca_file)
            .field("client_id", &self.client_id)
            .field("username", &self.username)
            .field("password", &"***REDACTED***")
            .field("root", &self.root)
            .finish()
    }
}

impl Config {
    /// Load configuration from TOML file
    ///
    /// # Arguments
    /// * `path` - Path to the config.toml file
    ///
    /// # Errors
    /// Returns error if file cannot be read or parsed
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self, ConfigError> {
        let path = path.as_ref();

        if !path.exists() {
            return Err(ConfigError::FileNotFound(
                path.to_string_lossy().to_string(),
            ));
        }

        let contents =
            fs::read_to_string(path).map_err(|e| ConfigError::ReadError(e.to_string()))?;

        let config: Config =
            toml::from_str(&contents).map_err(|e| ConfigError::ParseError(e.to_string()))?;

        config.validate()?;

        Ok(config)
    }

    /// Validate configuration logic (semantic validation beyond type checks)
    fn validate(&self) -> Result<(), ConfigError> {
        // Scheduling works on whole seconds, shorter intervals would divide by zero
        for (name, interval) in [
            ("e3dc.interval", self.e3dc.interval),
            (
                "e3dc.statistic_update_interval",
                self.e3dc.statistic_update_interval,
            ),
        ] {
            if interval < Duration::from_secs(1) {
                return Err(ConfigError::ValidationError(format!(
                    "{} must be at least 1s",
                    name
                )));
            }
        }

        // Validate MQTT host is not empty
        if self.mqtt.host.is_empty() {
            return Err(ConfigError::ValidationError(
                "mqtt.host must not be empty".to_string(),
            ));
        }

        if self.e3dc.max_invalid_polls == 0 {
            return Err(ConfigError::ValidationError(
                "e3dc.max_invalid_polls must be at least 1".to_string(),
            ));
        }

        if self.mqtt.ca_file.is_some() && !self.mqtt.tls {
            return Err(ConfigError::ValidationError(
                "mqtt.ca_file requires mqtt.tls = true".to_string(),
            ));
        }

        Ok(())
    }
}

/// Configuration loading errors
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("Configuration file not found: {0}")]
    FileNotFound(String),

    #[error("Failed to read configuration file: {0}")]
    ReadError(String),

    #[error("Failed to parse configuration: {0}")]
    ParseError(String),

    #[error("Configuration validation failed: {0}")]
    ValidationError(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_values() {
        let default = DefaultConfig::default();
        assert_eq!(default.log_level, LogLevel::Info);
    }

    #[test]
    fn test_log_level_parsing() {
        // Test that log levels are parsed correctly from TOML
        let toml_str = r#"
            [default]
            log_level = "DEBUG"

            [e3dc]
            host = "test"
            username = "test"
            password = "test"
            key = "test"

            [mqtt]
            host = "test"
            username = "test"
            password = "test"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.default.log_level, LogLevel::Debug);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_mqtt_tls_settings() {
        let toml_str = r#"
            [e3dc]
            host = "test"
            username = "test"
            password = "test"
            key = "test"

            [mqtt]
            host = "test"
            username = "test"
            password = "test"
        "#;

        let mut config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.mqtt.port(), 1883);

        // ca_file without tls is a configuration error
        config.mqtt.ca_file = Some("/etc/ssl/mqtt.crt".into());
        assert!(config.validate().is_err());

        config.mqtt.tls = true;
        assert!(config.validate().is_ok());
        assert_eq!(config.mqtt.port(), 8883);

        config.mqtt.port = Some(8884);
        assert_eq!(config.mqtt.port(), 8884);
    }

    #[test]
    fn test_sub_second_interval_is_rejected() {
        let toml_str = r#"
            [e3dc]
            host = "test"
            username = "test"
            password = "test"
            key = "test"
            interval = "500ms"

            [mqtt]
            host = "test"
            username = "test"
            password = "test"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(matches!(
            config.validate(),
            Err(ConfigError::ValidationError(_))
        ));
    }
}
