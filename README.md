# e3dc-mqtt-rs

A high-performance MQTT bridge for E3DC solar battery systems, written in Rust.

## Features

- **Real-time Monitoring**: Publishes solar production, battery status, grid consumption, and more to MQTT
- **JSON Snapshots**: One JSON object per topic and cycle - consistent values with a single timestamp, published every cycle
- **Detailed Battery Data**: Complete DCB (DC Battery Controller) information including individual cell voltages and temperatures
- **Lifetime Totals**: Energy counters since commissioning (production, consumption, grid, battery)
- **Non-blocking**: Synchronous architecture with precise timing - no async complexity
- **Let it Crash**: Follows Erlang philosophy - crashes on errors for systemd/Docker to restart
- **Production Ready**: Type-safe, well-tested, handles edge cases properly

## Requirements

- Rust 1.70+ (2021 edition)
- E3DC solar battery system with RSCP access enabled
- MQTT broker (Mosquitto, etc.)
- E3DC portal credentials and RSCP key

## Installation

### From Source

**Note:** This project is currently only available from source, as it depends on the optimized `rscp` library which is not yet published on crates.io.

```bash
git clone https://github.com/isnogudus/e3dc-mqtt-rs.git
cd e3dc-mqtt-rs
cargo build --release
```

The binary will be in `target/release/e3dc-mqtt-rs`

## Configuration

Create a `config.toml` file (see `config.toml.example`):

```toml
[default]
log_level = "info"  # debug, info, warn, error

[e3dc]
host = "192.168.1.100"           # E3DC IP address
username = "your@email.com"      # E3DC portal username
password = "your-password"        # E3DC portal password
key = "your-rscp-key"            # RSCP encryption key from E3DC settings
interval = "5s"                   # Status update interval
statistic_update_interval = "5m"  # Totals and battery update interval
# max_invalid_polls = 5          # Optional: give up after this many consecutive polls
                                  # of one topic with invalid values (default: 5)

[mqtt]
host = "mqtt.example.com"         # MQTT broker hostname
# port = 1883                     # MQTT broker port (default: 1883, with TLS 8883)
# tls = true                      # Optional: Connect via TLS
# ca_file = "/etc/ssl/mqtt-ca.crt" # Optional: PEM file with the CA or self-signed broker
                                  # certificate (absolute path, no "~").
                                  # Default: system trust store
root = "e3dc"                     # MQTT root topic
username = "mqtt-user"            # MQTT username
password = "mqtt-password"        # MQTT password
# client_id = "e3dc-instance-1"   # Optional: Custom MQTT client ID
                                  # Default: "e3dc-mqtt-rs-{device-id}"
                                  # Set different IDs to run multiple instances
```

## Usage

### Run Directly

```bash
./e3dc-mqtt-rs --config config.toml
```

### Systemd Service

Create `/etc/systemd/system/e3dc-mqtt.service`:

```ini
[Unit]
Description=E3DC MQTT Bridge
After=network.target mosquitto.service

[Service]
Type=simple
User=e3dc
ExecStart=/usr/local/bin/e3dc-mqtt-rs --config /etc/e3dc-mqtt/config.toml
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

Enable and start:

```bash
sudo systemctl daemon-reload
sudo systemctl enable e3dc-mqtt
sudo systemctl start e3dc-mqtt
```

### Docker

```dockerfile
FROM rust:1.70-slim as builder
WORKDIR /build
COPY . .
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /build/target/release/e3dc-mqtt-rs /usr/local/bin/
ENTRYPOINT ["/usr/local/bin/e3dc-mqtt-rs"]
```

```bash
docker build -t e3dc-mqtt-rs .
docker run -v $(pwd)/config.toml:/config.toml e3dc-mqtt-rs --config /config.toml
```

### Running Multiple Instances

To run multiple instances against the same E3DC system (e.g., with different polling intervals or MQTT topics), set unique MQTT client IDs in each config file:

**config1.toml:**
```toml
[mqtt]
client_id = "e3dc-instance-1"
root = "e3dc/fast"
# ... other settings ...

[e3dc]
interval = "5s"
```

**config2.toml:**
```toml
[mqtt]
client_id = "e3dc-instance-2"
root = "e3dc/slow"
# ... other settings ...

[e3dc]
interval = "60s"
```

Each instance will maintain its own independent MQTT connection to the broker.

## MQTT Topics

All topics are published under `{root}/{device-id}/` (e.g., `e3dc/S10E-12345678/`).
All messages are retained. Apart from `online`, every topic carries one JSON object: a
consistent snapshot of one poll with a single timestamp (`time`, RFC3339, UTC, whole seconds). Every
value is published every cycle, whether it changed or not.

| Topic | Published | Content |
|---|---|---|
| `online` | startup / shutdown / last will | `true` or `false` |
| `info` | once at startup | System information |
| `status` | every `interval` (default 5s) | Real-time power values |
| `status_totals` | every `statistic_update_interval` (default 5m) | Lifetime energy counters |
| `battery/{index}` | every `statistic_update_interval` | Battery details including all DCBs |

If the E3DC delivers a value that cannot be real (NaN, infinite, negative counter), the
whole snapshot is dropped: nothing is published for that poll, the last good retained
message stays on the broker (its `time` shows its age) and a warning is logged. After
`max_invalid_polls` consecutive invalid polls of one topic the bridge exits like on any
other E3DC error. A made-up `0` is never published - it would look like a measurement or,
for the totals, like a counter reset.

The statistic cycle runs 3 minutes behind the interval grid (e.g. 10:18:00 for `"15m"`),
because the E3DC updates its energy counters about 2 minutes after every full quarter of
an hour.

### `status`

```json
{
  "time": "2026-09-20T10:38:47Z",
  "solar_production": 788,
  "house_consumption": 729,
  "solar_production_excess": 59,
  "battery_charge": 66,
  "battery_discharge": 0,
  "battery_consumption": 66,
  "consumption_from_grid": 7,
  "export_to_grid": 0,
  "grid_production": 7,
  "wb_consumption": 0,
  "additional": 0,
  "state_of_charge": 2,
  "autarky": 99,
  "self_consumption": 100
}
```

Power values are whole W, `state_of_charge`, `autarky` and `self_consumption` whole %.
`battery_consumption` (positive = charging) and `grid_production` (positive = consumption
from grid) are the signed values, the `*_charge`/`*_discharge` and
`consumption_from_grid`/`export_to_grid` pairs are the same values split by direction.

### `status_totals`

Energy counters in whole Wh since commissioning, suitable for `total_increasing` sensors (e.g.
the Home Assistant energy dashboard). `time` is the last counter update on the E3DC,
which happens every 15 minutes.

```json
{
  "time": "2026-09-20T10:30:00Z",
  "solar_production_total": 41979280,
  "ac_production_total": 36974580,
  "house_consumption_total": 60424088,
  "battery_charge_total": 9908510,
  "battery_discharge_total": 9561104,
  "export_to_grid_total": 14403880,
  "consumption_from_grid_total": 37401008
}
```

### `battery/{index}`

One object per battery: state of charge (`rsoc`, `rsoc_real`, `asoc`), voltages, `current`,
capacities (`fcc`, `rc`, `design_capacity`, `usable_capacity`), limits, `charge_cycles`,
status and error codes. `dcbs` is an array with one object per DCB (DC Battery Controller)
module, including `soc`, `soh`, `cycle_count`, serial numbers, firmware versions and the
cell arrays `voltages` (V) and `temperatures` (°C).

### Home Assistant Example

```yaml
mqtt:
  sensor:
    - name: "E3DC Solar Production"
      state_topic: "e3dc/S10E-12345678/status"
      value_template: "{{ value_json.solar_production }}"
      unit_of_measurement: "W"
      device_class: power
      state_class: measurement
      availability_topic: "e3dc/S10E-12345678/online"
      payload_available: "true"
      payload_not_available: "false"
    - name: "E3DC Solar Production Total"
      state_topic: "e3dc/S10E-12345678/status_totals"
      value_template: "{{ value_json.solar_production_total }}"
      unit_of_measurement: "Wh"
      device_class: energy
      state_class: total_increasing
```

## Architecture

### Design Philosophy

This project follows the **"Let it crash"** philosophy:

- Errors cause the process to exit (panic or return error from main)
- No retry logic, no error recovery
- Relies on external supervisor (systemd, Docker) to restart
- Simple, predictable behavior
- Easier to debug than complex recovery logic

### Code Structure

```
src/
├── main.rs              # Main loop and orchestration
├── lib.rs               # Library exports
├── config.rs            # TOML configuration parsing
├── errors.rs            # Error types (E3dcError, MqttError, BridgeError)
├── e3dc/
│   ├── mod.rs          # E3DC module exports
│   ├── client.rs       # RSCP protocol client
│   └── types.rs        # E3DC data structures
└── mqtt/
    ├── mod.rs          # MQTT module exports
    ├── publisher.rs    # MQTT publishing logic
    └── types.rs        # MQTT data structures
```

### Key Technical Decisions

1. **Synchronous I/O**: No async/tokio - simpler code, easier debugging
2. **JSON Snapshots**: One object per topic, published every cycle - consistent and predictable for consumers
3. **Type Safety**: Strong typing throughout, no stringly-typed data
4. **Precise Timing**: Compensates for execution time to hit exact intervals
5. **Single Thread**: MQTT event loop runs in background thread, main loop is single-threaded

## Monitoring

### Check if Running

```bash
# Systemd
sudo systemctl status e3dc-mqtt

# Docker
docker ps | grep e3dc-mqtt
```

### View Logs

```bash
# Systemd
sudo journalctl -u e3dc-mqtt -f

# Docker
docker logs -f e3dc-mqtt-container
```

### Subscribe to MQTT Topics

```bash
# All topics
mosquitto_sub -h mqtt.example.com -u user -P pass -v -t "e3dc/#"

# Real-time status only
mosquitto_sub -h mqtt.example.com -u user -P pass -v -t "e3dc/+/status"

# Lifetime totals only
mosquitto_sub -h mqtt.example.com -u user -P pass -v -t "e3dc/+/status_totals"
```

## Troubleshooting

### Connection Issues

**Problem**: "Failed to connect to E3DC"

**Solutions**:
- Verify E3DC IP address is correct
- Check that RSCP is enabled in E3DC web interface
- Verify username/password/key are correct
- Check network connectivity: `ping <e3dc-ip>`

### MQTT Issues

**Problem**: "MQTT connection error"

**Solutions**:
- Verify MQTT broker is running: `systemctl status mosquitto`
- Check broker address and port
- Verify MQTT credentials
- Check broker logs: `journalctl -u mosquitto`

### High CPU Usage

The application should use minimal CPU (< 1%). High usage indicates a problem:

- Check interval settings - too frequent updates
- Check E3DC connectivity - retries may be happening
- View logs for error messages

### Missing Data

**Problem**: Some MQTT topics not published

**Solutions**:
- Check logs for errors during battery/DCB data retrieval
- Verify battery is connected and online in E3DC portal
- Some values may not be supported by your E3DC model

## Development

### Building

```bash
# Debug build
cargo build

# Release build (optimized)
cargo build --release

# Run tests
cargo test

# Check code
cargo check
cargo clippy
```

### Code Quality

```bash
# Format code
cargo fmt

# Lint
cargo clippy -- -D warnings

# Check dependencies
cargo tree
```

## Performance

- **CPU**: < 1% on modern hardware
- **Memory**: ~5-10 MB RSS
- **Network**: Minimal - one small message per status interval
- **Latency**: < 100ms from E3DC query to MQTT publish

## Security Considerations

- Store `config.toml` with restricted permissions (0600)
- Use TLS for the MQTT connection (`tls = true`)
- Credentials are never logged (redacted in debug output)
- No remote access - runs locally on your network

## License

MIT License - see [LICENSE](LICENSE) file for details.

## Related Projects

This project builds upon and was inspired by the excellent E3DC community:

- **[python-e3dc](https://github.com/fsantini/python-e3dc)** - Python library for E3DC systems, foundational work for E3DC RSCP protocol reverse engineering
- **[pye3dc](https://github.com/vchrisb/pye3dc)** - Enhanced Python library with additional features and improvements
- **[rscp](https://github.com/isnogudus/rscp)** - Rust RSCP protocol implementation used by this project

Special thanks to the E3DC reverse engineering community for documenting the RSCP protocol and making these projects possible.

## Credits

- Uses [rscp](https://github.com/isnogudus/rscp) for E3DC communication
- Built with Rust and the excellent crates ecosystem
- Protocol knowledge from python-e3dc and pye3dc communities

## Contributing

Contributions welcome! Please:

1. Fork the repository
2. Create a feature branch
3. Make your changes
4. Run tests and clippy
5. Submit a pull request

## Changelog

### v0.1.0 (Current)

- Initial release
- Real-time status monitoring
- Daily statistics
- Complete battery and DCB data
- Change detection for efficient MQTT traffic
- Production-ready error handling
