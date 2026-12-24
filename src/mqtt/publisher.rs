use crate::config::Config;
use crate::errors::MqttError;
use crate::mqtt::{BatteryData, EnergyCounters, Status, SystemInfo};
use rumqttc::{Client, Event, MqttOptions, Outgoing, Packet, QoS, TlsConfiguration, Transport};
use serde::Serialize;
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub struct MqttPublisher {
    client: Client,
    root_topic: String,
    event_loop: Option<JoinHandle<()>>,
}

impl MqttPublisher {
    pub fn new(config: &Config, device_id: String) -> Result<Self, MqttError> {
        // Use custom client_id if provided, otherwise default to e3dc-mqtt-rs-{device_id}
        let client_id = config
            .mqtt
            .client_id
            .clone()
            .unwrap_or_else(|| format!("e3dc-mqtt-rs-{}", device_id));

        let host = &config.mqtt.host;
        let port = config.mqtt.port();
        tracing::info!(
            "Connecting to MQTT broker at {}:{} ({}) with client ID '{}'",
            host,
            port,
            if config.mqtt.tls { "TLS" } else { "plain" },
            client_id
        );
        let mut mqtt_options = MqttOptions::new(client_id, host, port);

        if config.mqtt.tls {
            let tls_config = match &config.mqtt.ca_file {
                Some(path) => TlsConfiguration::Simple {
                    ca: std::fs::read(path).map_err(|e| MqttError::CaFile {
                        path: path.display().to_string(),
                        reason: e.to_string(),
                    })?,
                    alpn: None,
                    client_auth: None,
                },
                // System trust store
                None => TlsConfiguration::default(),
            };
            mqtt_options.set_transport(Transport::tls_with_config(tls_config));
        }

        if !config.mqtt.username.is_empty() {
            mqtt_options.set_credentials(&config.mqtt.username, &config.mqtt.password);
        }

        mqtt_options.set_keep_alive(Duration::from_secs(60));

        // Set Last Will and Testament - publish "false" to online topic when connection is lost
        let online_topic = format!("{}/{}/online", config.mqtt.root, device_id);
        mqtt_options.set_last_will(rumqttc::LastWill {
            topic: online_topic.clone(),
            message: b"false".to_vec().into(),
            qos: QoS::AtLeastOnce,
            retain: true,
        });

        // Create blocking client (no async!)
        let (client, mut connection) = Client::new(mqtt_options, 10);

        // Spawn event loop in background thread (not tokio task!)
        // It ends after sending our DISCONNECT (see Drop), any connection error
        // crashes the process ("let it crash" philosophy).
        let event_loop = thread::Builder::new()
            .name("mqtt-event-loop".to_string())
            .spawn(move || {
                for notification in connection.iter() {
                    match notification {
                        Ok(Event::Incoming(Packet::ConnAck(_))) => {
                            tracing::info!("MQTT connected");
                        }
                        Ok(Event::Outgoing(Outgoing::Disconnect)) => break,
                        Ok(_) => {}
                        Err(e) => {
                            // On connection error, crash the process (let it crash philosophy)
                            tracing::error!("MQTT connection error: {:?}", e);
                            std::process::exit(1);
                        }
                    }
                }
            })
            .expect("Failed to spawn MQTT event loop thread");
        let root_topic = format!("{}/{}", config.mqtt.root, device_id);

        Ok(Self {
            client,
            root_topic,
            event_loop: Some(event_loop),
        })
    }

    fn publish(&self, topic: &str, payload: String) -> Result<(), MqttError> {
        let full_topic = format!("{}/{}", self.root_topic, topic);
        self.client
            .publish(&full_topic, QoS::AtLeastOnce, true, payload)
            .map_err(|e| MqttError::PublishFailed {
                topic: full_topic,
                reason: e.to_string(),
            })
    }

    /// Publish one JSON object: a consistent snapshot with a single timestamp
    fn publish_json<T: Serialize>(&self, topic: &str, data: &T) -> Result<(), MqttError> {
        let json =
            serde_json::to_string(data).map_err(|error| MqttError::SerializationError { error })?;
        self.publish(topic, json)
    }

    pub fn publish_online_status(&self, online: bool) -> Result<(), MqttError> {
        self.publish("online", online.to_string())
    }

    /// Publish system info
    pub fn publish_system_info(&self, info: &SystemInfo) -> Result<(), MqttError> {
        self.publish_json("info", info)
    }

    /// Publish real-time status data
    pub fn publish_status(&self, status: &Status) -> Result<(), MqttError> {
        self.publish_json("status", status)
    }

    /// Publish lifetime energy counters
    pub fn publish_energy_counters(&self, counters: &EnergyCounters) -> Result<(), MqttError> {
        self.publish_json("status_totals", counters)
    }

    /// Publish battery data, one topic per battery including its DCBs
    pub fn publish_battery_data(&self, batteries: &[BatteryData]) -> Result<(), MqttError> {
        for battery in batteries {
            self.publish_json(&format!("battery/{}", battery.index), battery)?;
        }
        Ok(())
    }
}

impl Drop for MqttPublisher {
    fn drop(&mut self) {
        tracing::info!("Disconnecting MQTT client...");
        // Publish offline status before disconnecting
        if let Err(e) = self.publish_online_status(false) {
            tracing::warn!("Failed to publish offline status during shutdown: {:?}", e);
        }
        // A clean DISCONNECT discards the last will, so the offline status above must
        // go out first: wait until the event loop has sent both.
        match self.client.disconnect() {
            Ok(()) => {
                if let Some(event_loop) = self.event_loop.take() {
                    let _ = event_loop.join();
                }
                tracing::info!("MQTT client disconnected");
            }
            Err(e) => tracing::warn!("Error disconnecting MQTT: {:?}", e),
        }
    }
}
