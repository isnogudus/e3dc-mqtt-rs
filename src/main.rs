use std::cmp::{max, min};
use std::sync::mpsc::{self, RecvTimeoutError};

use chrono::{DateTime, Duration, Utc};
use clap::Parser;
use e3dc_mqtt_rs::errors::E3dcError;
use e3dc_mqtt_rs::mqtt::{self, EnergyCounters};
use e3dc_mqtt_rs::{Config, E3dcClient, MqttPublisher};
use tracing::{debug, error, info, warn};

/// E3DC MQTT Bridge - Publishes E3DC solar system data to MQTT
#[derive(Parser)]
#[command(name = "e3dc-mqtt-rs")]
#[command(version)]
#[command(about = "E3DC MQTT Bridge - Publishes E3DC solar system data to MQTT", long_about = None)]
struct Cli {
    /// Path to configuration file
    #[arg(short, long, default_value = "config.toml")]
    config: String,
}

/// The E3DC updates its energy counters for every full quarter of an hour, measured about
/// two minutes after it (e.g. 11:02:01 for 11:00). The statistic cycle runs this many
/// seconds behind the interval grid, so that a cycle falling on a quarter hour reads the
/// new counters instead of the ones from 15 minutes ago.
const STATISTIC_OFFSET_SECONDS: i64 = 180;

/// Round timestamp to next modulo seconds (Python-style precise timing)
/// Example: round_to_next_modulo_seconds(12.3, 5.0) -> 15.0
fn next_interval(time: DateTime<Utc>, interval: Duration) -> DateTime<Utc> {
    let duration_since_last_interval = Duration::seconds(time.timestamp() % interval.num_seconds());
    time - duration_since_last_interval + interval
}

/// Next statistic cycle: the interval grid shifted by `STATISTIC_OFFSET_SECONDS`
fn next_statistic_interval(time: DateTime<Utc>, interval: Duration) -> DateTime<Utc> {
    let offset = Duration::seconds(STATISTIC_OFFSET_SECONDS);
    next_interval(time - offset, interval) + offset
}

/// Tolerates polls with invalid values (`E3dcError::InvalidValue`): such a poll is skipped,
/// so nothing is published and the last good retained message stays on the broker. After
/// `max` consecutive invalid polls the error is passed on and ends the process like any
/// other E3DC error.
struct InvalidPolls {
    topic: &'static str,
    count: u32,
    max: u32,
}

impl InvalidPolls {
    fn new(topic: &'static str, max: u32) -> Self {
        Self {
            topic,
            count: 0,
            max,
        }
    }

    /// `Ok(Some(data))`: publish, `Ok(None)`: skip this poll
    fn check<T>(&mut self, result: Result<T, E3dcError>) -> Result<Option<T>, E3dcError> {
        match result {
            Ok(data) => {
                self.count = 0;
                Ok(Some(data))
            }
            Err(e @ E3dcError::InvalidValue { .. }) => {
                self.count += 1;
                if self.count >= self.max {
                    error!(
                        "{}: {} ({} consecutive invalid polls, giving up)",
                        self.topic, e, self.count
                    );
                    return Err(e);
                }
                warn!(
                    "{}: {} - not published ({}/{} consecutive invalid polls)",
                    self.topic, e, self.count, self.max
                );
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

fn main() -> anyhow::Result<()> {
    // Parse CLI arguments
    let cli = Cli::parse();

    // Load configuration first (to get log level)
    let config_path = cli.config;
    let config = Config::from_file(&config_path)?;

    // Initialize tracing with log level from config
    let app_log_level = config.default.log_level.as_str();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(format!("e3dc_mqtt_rs={}", app_log_level).parse()?)
                .add_directive("rscp=warn".parse()?), // Only show warnings/errors from rscp
        )
        .init();

    let interval = Duration::from_std(config.e3dc.interval)?;
    let statistic_interval = Duration::from_std(config.e3dc.statistic_update_interval)?;

    info!("Configuration loaded from: {}", config_path);
    info!("Log level: {}", config.default.log_level);
    debug!("Debug logging is enabled");

    info!("Configuration loaded successfully!");
    info!("  E3DC Host: {}", config.e3dc.host);
    info!("  MQTT Root: {}", config.mqtt.root);
    info!("  Interval: {:?}", interval);
    info!("  Statistics Interval: {:?}", statistic_interval);

    // Create E3DC client
    info!("Creating E3DC client...");
    let mut e3dc_client = E3dcClient::new(
        config.e3dc.host.clone(),
        config.e3dc.key.clone(),
        config.e3dc.username.clone(),
        config.e3dc.password.clone(),
    )?;

    let batteries = e3dc_client.batteries().clone();

    let system_info = e3dc_client.get_system_info()?;
    let device_id = format!("{}-{}", system_info.model, system_info.serial_number);
    info!("Device ID: {}", device_id);

    // Query batteries at startup to know how many we have and their DCB counts
    info!("Querying batteries...");
    info!("Found {} battery/batteries", batteries.len());
    for battery in batteries.iter() {
        info!(
            "  Battery {}: {} DCB modules",
            battery.index, battery.dcb_count
        );
    }

    // Create MQTT publisher (blocking)
    info!("Creating MQTT publisher...");
    let mqtt_publisher = MqttPublisher::new(&config, device_id.clone())?;
    info!("✓ MQTT publisher created successfully!");

    // Give MQTT a moment to connect
    std::thread::sleep(Duration::milliseconds(500).to_std()?);

    // Publish online status
    mqtt_publisher.publish_online_status(true)?;
    info!("✓ Published online status");

    // Setup signal handler for graceful shutdown: wakes the main loop, which
    // returns from main so that the Drop impls disconnect E3DC and MQTT cleanly
    let (shutdown_tx, shutdown_rx) = mpsc::channel();
    ctrlc::set_handler(move || {
        info!("Received shutdown signal (SIGTERM/SIGINT), exiting...");
        let _ = shutdown_tx.send(());
    })
    .expect("Error setting signal handler");

    // Publish initial system info
    mqtt_publisher.publish_system_info(&mqtt::SystemInfo::from_e3dc(&system_info))?;
    info!("✓ Published system info");

    // Python-style timing: track next loop times
    let mut next_loop = Utc::now();
    let mut next_statistic_loop = Utc::now();

    let mut invalid_status = InvalidPolls::new("status", config.e3dc.max_invalid_polls);
    let mut invalid_totals = InvalidPolls::new("status_totals", config.e3dc.max_invalid_polls);
    info!("Starting main loop...");

    loop {
        let now = Utc::now();
        if now >= next_loop {
            next_loop = next_interval(now, interval);

            // Get and publish current status (always)
            if let Some(status) = invalid_status.check(e3dc_client.get_status())? {
                let mqtt_status = mqtt::Status::from_e3dc(&status);
                if let Err(e) = mqtt_publisher.publish_status(&mqtt_status) {
                    error!("Failed to publish status: {:?}", e);
                    // Let it crash on MQTT errors
                    return Err(e.into());
                }

                debug!(
                    "Status: Solar={}W Battery={}W Grid={}W Home={}W SOC={}%",
                    status.power_pv,
                    status.power_battery,
                    status.power_grid,
                    status.power_home,
                    status.battery_soc
                );
            }
        }

        // Get and publish statistics (only when interval has elapsed)
        if now >= next_statistic_loop {
            next_statistic_loop = next_statistic_interval(now, statistic_interval);

            // Publish lifetime energy counters (the E3DC updates them every 15 minutes)
            if let Some(e3dc_counters) = invalid_totals.check(e3dc_client.get_energy_counters())? {
                let counters = EnergyCounters::from_e3dc(&e3dc_counters);
                if let Err(e) = mqtt_publisher.publish_energy_counters(&counters) {
                    error!("Failed to publish energy counters: {:?}", e);
                    return Err(e.into());
                }
                info!(
                    "Totals: Solar={}Wh Consumption={}Wh FromGrid={}Wh ToGrid={}Wh",
                    e3dc_counters.solar_production,
                    e3dc_counters.consumption,
                    e3dc_counters.grid_power_out,
                    e3dc_counters.grid_power_in
                );
            }

            // Publish battery data for all known batteries (includes DCBs)
            let battery_data = e3dc_client.get_battery_data()?;
            let bat_data: Vec<mqtt::BatteryData> = battery_data
                .iter()
                .map(mqtt::BatteryData::from_e3dc)
                .collect();
            mqtt_publisher.publish_battery_data(&bat_data)?;

            for battery in &bat_data {
                debug!(
                    "Battery {}: SOC={:.1}%, {} DCBs with {} cells each",
                    battery.index,
                    battery.rsoc_real,
                    battery.dcb_count,
                    battery.dcbs.first().map(|d| d.voltages.len()).unwrap_or(0)
                );
            }

        }

        // Python-style sleep: compensate for execution time
        let sleep_duration = max(
            min(next_loop, next_statistic_loop) - Utc::now(),
            Duration::milliseconds(100),
        );

        match shutdown_rx.recv_timeout(
            sleep_duration
                .to_std()
                .expect("Sleep duration invalid - this is a bug in timing calculation"),
        ) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 1, h, m, s).unwrap()
    }

    fn invalid() -> Result<u32, E3dcError> {
        Err(E3dcError::InvalidValue {
            field: "autarky",
            value: f64::NAN,
        })
    }

    #[test]
    fn invalid_polls_are_skipped_until_the_limit() {
        let mut polls = InvalidPolls::new("status", 3);
        assert!(matches!(polls.check(invalid()), Ok(None)));
        assert!(matches!(polls.check(invalid()), Ok(None)));
        // Third consecutive invalid poll: give up
        assert!(matches!(
            polls.check(invalid()),
            Err(E3dcError::InvalidValue { .. })
        ));
    }

    #[test]
    fn a_valid_poll_resets_the_invalid_count() {
        let mut polls = InvalidPolls::new("status", 2);
        assert!(matches!(polls.check(invalid()), Ok(None)));
        assert!(matches!(polls.check(Ok(7)), Ok(Some(7))));
        assert!(matches!(polls.check(invalid()), Ok(None)));
    }

    #[test]
    fn other_errors_are_not_tolerated() {
        let mut polls = InvalidPolls::new("status", 5);
        let result: Result<u32, _> = Err(E3dcError::QueryFailed("timeout".to_string()));
        assert!(matches!(polls.check(result), Err(E3dcError::QueryFailed(_))));
    }

    #[test]
    fn statistic_cycle_runs_behind_the_quarter_hour() {
        let quarter = Duration::minutes(15);
        let offset = Duration::seconds(STATISTIC_OFFSET_SECONDS);
        let slot = at(10, 45, 0) + offset;
        assert_eq!(next_statistic_interval(at(10, 40, 0), quarter), slot);
        // Just before the shifted slot: still this slot, right at it: the next one
        assert_eq!(next_statistic_interval(slot - Duration::seconds(1), quarter), slot);
        assert_eq!(next_statistic_interval(slot, quarter), slot + quarter);
    }

    #[test]
    fn statistic_cycle_works_with_intervals_shorter_than_the_offset() {
        let interval = Duration::seconds(15);
        let mut time = at(10, 0, 0);
        for _ in 0..10 {
            let next = next_statistic_interval(time, interval);
            assert!(next > time && next <= time + interval);
            time = next;
        }
    }
}
