# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0] - 2026-12-24

### Added
- Lifetime energy counters (`DB::ENERGY_COUNTERS`) published as `status_totals`
- MQTT over TLS: `mqtt.tls` and optional `mqtt.ca_file` (CA or self-signed broker
  certificate); the default port with TLS is 8883
- Values that cannot be real (NaN, infinite, negative counters) are never published: the
  affected snapshot is skipped with a warning, after `e3dc.max_invalid_polls` (default 5)
  consecutive invalid polls of one topic the bridge exits
- Configuration validation: intervals must be at least 1s

### Removed
- Daily statistics (`status_sums/*`). They were computed in UTC instead of local time
  (values lagged behind by the UTC offset and were reset at 01:00/02:00) and cannot be
  made reliable across DST changes. Derive daily values from the lifetime counters
  instead, e.g. with a Home Assistant utility meter. Retained `status_sums/*` topics of
  older versions remain on the broker until cleared.

### Fixed
- Graceful shutdown never ran: SIGTERM was not handled at all and SIGINT exited without
  running the Drop implementations. Both now disconnect E3DC and MQTT cleanly and publish
  the offline status before the MQTT DISCONNECT
- Panic (division by zero) with intervals below one second

### Changed
- **Breaking:** values are published as one JSON object per topic instead of one topic
  per value: `status`, `status_totals` and `battery/{index}` (including its DCBs, formerly
  `status/battery:{index}/dcb:{index}/*`). Each object is a consistent snapshot with a
  single timestamp. Retained single-value topics of older versions remain on the broker
  until cleared
- Values the E3DC delivers as integers are published as integers (`"solar_production": 761`
  instead of `761.0`): all powers and the SOC in `status`, cycle counts, codes, versions
  and serial numbers in `battery/{index}`. `status.autarky`, `status.self_consumption` and the
  counters in `status_totals` are rounded to integers, too
- Removed change detection: everything is published every cycle, so consumers can rely on
  fresh values (e.g. Home Assistant `expire_after`)
- The statistic cycle runs 3 minutes behind the interval grid, because the E3DC updates
  its energy counters about 2 minutes after every full quarter of an hour
- `rscp` dependency switched from a git branch to the crates.io release 0.2
- MQTT uses rustls instead of native-tls (no OpenSSL dependency)
- The binary uses the library crate instead of compiling all modules a second time

## [0.1.3] - 2025-11-09

### Added
- Graceful shutdown with SIGTERM/SIGINT signal handling
- Drop trait implementations for clean resource cleanup
- E3DC client disconnects gracefully on shutdown
- MQTT client publishes offline status before disconnecting

### Changed
- Added `ctrlc` dependency for cross-platform signal handling

## [0.1.2] - 2025-11-09

### Added
- Optional `client_id` configuration for MQTT connections
- Support for running multiple instances against the same E3DC system
- Documentation for running multiple instances with different configurations

### Fixed
- Fixed process not responding to SIGTERM/SIGINT (now terminates cleanly with `kill`)

### Changed
- Improved MQTT connection logging to include client ID

## [0.1.1] - 2025-11-08

### Fixed
- Removed Unix socket support (not supported by rumqttc MQTT client library)
- Removed unused `MqttError::ClientError` variant

### Changed
- Default MQTT port changed from 8883 to 1883 (non-TLS default)

## [0.1.0] - 2025-11-06

### Added
- Initial release of e3dc-mqtt-rs
- MQTT bridge for E3DC solar battery systems using RSCP protocol
- Real-time monitoring of system status, battery, grid, solar, and wallbox data
- TCP MQTT connection support (port 1883 or 8883 for TLS)
- Change detection to minimize MQTT traffic (only publish changed values)
- Configurable polling intervals for regular status and statistics data
- Comprehensive logging with configurable log levels
- MQTT Last Will and Testament for connection status monitoring
- Battery cell voltage and temperature monitoring
- Multiple wallbox support
- Daily statistics including:
  - Solar production
  - Grid consumption/feed-in
  - Battery charge/discharge
  - Wallbox consumption
  - Self-consumption and autarky rates
- Configuration via TOML file
- "Let it crash" error handling philosophy for reliability
- Comprehensive unit and integration test suite
- Support for custom MQTT topic prefix
- Credential redaction in debug output for security

### Security
- Passwords and encryption keys are redacted in all log output
- Custom Debug implementations for configuration structs

### Technical
- Type-safe error handling using `thiserror`
- All integer conversions use `try_into()` to prevent data corruption
- UTF-8 safe string operations
- Optimized RSCP library with read performance improvements
- Blocking I/O for simplicity and reliability
- Synchronous design with single background thread for MQTT event loop

[Unreleased]: https://github.com/isnogudus/e3dc-mqtt-rs/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/isnogudus/e3dc-mqtt-rs/compare/v0.1.3...v0.2.0
[0.1.3]: https://github.com/isnogudus/e3dc-mqtt-rs/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/isnogudus/e3dc-mqtt-rs/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/isnogudus/e3dc-mqtt-rs/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/isnogudus/e3dc-mqtt-rs/releases/tag/v0.1.0
