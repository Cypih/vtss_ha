# Vitodens 222 Home Assistant MQTT Thermostat

A Rust application that integrates Viessmann Vitodens 222 heating systems with Home Assistant via MQTT discovery protocol.

## Architecture

```
Heater <-> Optolink Device <--USB-Serial--> RPi(v1) <--WiFi--> Home Assistant
                                             |
                                          vcontrold (daemon)
                                             |
                                          This App (Rust)
                                             |
                                          MQTT Broker
                                             |
                                       Home Assistant
```

## Features

- MQTT Discovery protocol for automatic Home Assistant integration
- XML-based configuration
- Asynchronous MQTT communication using Tokio
- Thermostat climate entity with:
  - Current temperature monitoring
  - Target temperature setting
  - Mode control (off, heat, cool)
  - Availability status
- Robust error handling and logging

## Prerequisites

- Rust toolchain (1.70+)
- MQTT broker (e.g., Mosquitto)
- Home Assistant instance
- vcontrold daemon running on RPi (for future integration)
- For cross-compilation: `gcc-arm-linux-gnueabihf` (see Building for Raspberry Pi section)

## Installation

1. Clone the repository:
```bash
cd /home/piotr/privat/rust/vtss_ha
```

2. Create your configuration file:
```bash
cp config.xml.example config.xml
```

3. Edit `config.xml` with your MQTT broker details and preferences:
```bash
nano config.xml
```

Update the following fields:
- MQTT host, port, username, password
- Thermostat name and unique ID
- Initial temperature values
- Device information

4. Build the application:

**For local development (x86_64):**
```bash
cargo build --release
```

**For Raspberry Pi v1 (ARMv6):**
See the "Building for Raspberry Pi" section below.

## Building for Raspberry Pi v1

The application needs to run on Raspberry Pi v1 (ARMv6). We build with **musl** for static linking, which creates a binary that works on any Linux system regardless of GLIBC version (important for old Raspbian).

### Quick Start with Build Script

The easiest way is to use the provided build script:
```bash
./build_for_rpi.sh
```

The script will automatically:
- Use the `arm-unknown-linux-musleabihf` target for static linking
- Detect and use the best available cross-compilation method
- Create a binary with no GLIBC dependencies

### One-time Setup

**Using `cross` tool (recommended):**

The `cross` tool simplifies cross-compilation by using Docker containers:

```bash
cargo install cross --git https://github.com/cross-rs/cross
```

### Building Manually

**With `cross` (recommended):**
```bash
cross build --release --target=arm-unknown-linux-musleabihf
```

The binary will be at: `target/arm-unknown-linux-musleabihf/release/vtss_ha`

**Why musl?** The musl target creates a statically-linked binary that doesn't depend on the system's GLIBC version. This is essential for old Raspberry Pi systems (2019 Raspbian with GLIBC 2.24) where newer binaries would fail with "GLIBC not found" errors.

### Deploying to Raspberry Pi

1. Copy the binary and config to your Raspberry Pi:
```bash
# Create directory on RPi
ssh pi@raspberrypi "mkdir -p /home/pi/vtss_ha"

# Copy binary (musl target)
scp target/arm-unknown-linux-musleabihf/release/vtss_ha pi@raspberrypi:/home/pi/vtss_ha/

# Copy config (make sure to create config.xml from config.xml.example first!)
scp config.xml pi@raspberrypi:/home/pi/vtss_ha/
```

2. On the Raspberry Pi, make the binary executable:
```bash
ssh pi@raspberrypi
chmod +x /home/pi/vtss_ha/vtss_ha
```

3. Test run:
```bash
cd /home/pi/vtss_ha
RUST_LOG=info ./vtss_ha
```

## Configuration

The application reads configuration from `config.xml`. Here's what each section means:

### MQTT Section
```xml
<mqtt>
    <host>192.168.1.100</host>          <!-- Your MQTT broker IP -->
    <port>1883</port>                    <!-- MQTT port (usually 1883) -->
    <username>MQTT</username>            <!-- MQTT username -->
    <password>your_password</password>   <!-- MQTT password -->
    <client_id>vtss_ha_thermostat</client_id>  <!-- Unique client ID -->
</mqtt>
```

### Thermostat Section
```xml
<thermostat>
    <name>Vitodens 222 Thermostat</name>
    <unique_id>vitodens222_thermo_01</unique_id>
    <topic_prefix>home/thermo1</topic_prefix>
    <min_temp>5.0</min_temp>
    <max_temp>35.0</max_temp>
    <temp_step>0.5</temp_step>
    <initial_current_temp>22.5</initial_current_temp>
    <initial_target_temp>21.0</initial_target_temp>
    <initial_mode>heat</initial_mode>
</thermostat>
```

### Device Section
```xml
<device>
    <manufacturer>Viessmann</manufacturer>
    <model>Vitodens 222</model>
    <sw_version>1.0</sw_version>
</device>
```

## Running

### Development Mode
```bash
RUST_LOG=info cargo run
```

### Production Mode
```bash
RUST_LOG=info ./target/release/vtss_ha
```

### As a systemd service (recommended for RPi)

Create `/etc/systemd/system/vtss_ha.service`:
```ini
[Unit]
Description=Vitodens 222 HA MQTT Thermostat
After=network.target mosquitto.service

[Service]
Type=simple
User=pi
WorkingDirectory=/home/pi/vtss_ha
Environment=RUST_LOG=info
ExecStart=/home/pi/vtss_ha/target/release/vtss_ha
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

Then enable and start:
```bash
sudo systemctl daemon-reload
sudo systemctl enable vtss_ha
sudo systemctl start vtss_ha
sudo systemctl status vtss_ha
```

## MQTT Topics

The application uses the following MQTT topics (with default prefix `home/thermo1`):

### Published by the app (state topics):
- `home/thermo1/status` - Availability (online/offline)
- `home/thermo1/mode` - Current mode (off/heat/cool)
- `home/thermo1/current_temp` - Current temperature
- `home/thermo1/target_temp` - Target temperature

### Subscribed by the app (command topics):
- `home/thermo1/set_mode` - Set thermostat mode
- `home/thermo1/set_temp` - Set target temperature

### Discovery topic:
- `homeassistant/climate/vitodens222_thermo_01/config` - HA discovery payload

## Testing

You can test the application using mosquitto_sub:

```bash
# Monitor all thermostat topics
mosquitto_sub -h 192.168.1.100 -u MQTT -P your_password -v -t "home/thermo1/#"

# Set temperature
mosquitto_pub -h 192.168.1.100 -u MQTT -P your_password -t "home/thermo1/set_temp" -m "23.5"

# Set mode
mosquitto_pub -h 192.168.1.100 -u MQTT -P your_password -t "home/thermo1/set_mode" -m "heat"
```

## Logs

Set the log level using the `RUST_LOG` environment variable:
- `RUST_LOG=error` - Only errors
- `RUST_LOG=warn` - Warnings and errors
- `RUST_LOG=info` - Informational messages (recommended)
- `RUST_LOG=debug` - Detailed debugging
- `RUST_LOG=trace` - Very verbose

## Next Steps

Future enhancements will include:
1. Integration with vcontrold daemon via socket connection
2. Periodic temperature polling from the heater
3. Support for multiple heating circuits (M1, M2, etc.)
4. Advanced features like party mode, reduced mode, etc.
5. Configuration for vclient command mapping

## Troubleshooting

### Connection Issues
- Verify MQTT broker is running: `systemctl status mosquitto`
- Check network connectivity to MQTT broker
- Verify credentials in config.xml

### Not appearing in Home Assistant
- Check Home Assistant MQTT integration is configured
- Verify the discovery topic prefix matches HA configuration
- Check HA logs: `Settings > System > Logs`

### Build Errors
- Update Rust: `rustup update`
- Clean and rebuild: `cargo clean && cargo build`

## License

This project is for personal use with Viessmann heating systems.

## Credits

Based on the vcontrold project: https://github.com/openv/vcontrold
