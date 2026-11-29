# vtss_ha — Vitodens 222 thermostat for Home Assistant

A small Rust daemon that exposes a Viessmann Vitodens 222 heating circuit as a
Home Assistant **climate** entity, and optionally its domestic hot water as a
**water_heater** entity, over MQTT. It talks to the boiler through
[vcontrold](https://github.com/Cypih/vcontrold) and announces itself with MQTT
discovery, so no Home Assistant YAML is needed.

```
Boiler ── Optolink ── USB serial ── Raspberry Pi ── vcontrold
                                          │
                                       vtss_ha ── MQTT broker ── Home Assistant
```

## What it does

- Publishes a climate entity via MQTT discovery (modes `heat` / `off`), or one per
  heating circuit with several `<thermostat>` sections (e.g. A1 and M2), all under
  one Home Assistant device.
- Polls vcontrold every `poll_interval_secs`:
  - **current temperature** = flow temperature of the circuit (`getTempVList<circuit>`),
    or with `<current_temp_source>room</current_temp_source>` the room temperature
    measured by the circuit's Vitotrol remote control (`getTempRaumIst<circuit>`)
  - **target temperature** = normal room setpoint (`getTempRaumNorSoll<circuit>`)
  - **outside temperature** (`getTempA`) as an *Outside temperature* sensor
  - the operating mode of each circuit is logged
- Setting the temperature in Home Assistant runs `setTempRaumNorSoll<circuit> <temp>`.
  Values outside `min_temp`..`max_temp` are rejected; if the heater refuses the
  command, the previous setpoint is re-published so the UI reverts.
- The mode is only mirrored back to Home Assistant; it is **not** sent to the boiler.
- Availability: `online` on connect, `offline` on shutdown, and an MQTT last will
  so Home Assistant notices a crash or network loss.
- Reconnects automatically and re-announces discovery, state and subscriptions
  after every reconnect (e.g. broker restart).

### Hot water (optional)

With a `<water_heater>` section, a second entity appears under the same device:

- **current temperature** = actual hot water temperature (`getTempWWist`)
- **target temperature** = hot water setpoint (`getTempWWsoll`), set with
  `setTempWWsoll <temp>`. The boiler stores whole degrees, so values are rounded
  and the entity uses a precision of 1 °C.
- Same range check and revert-on-failure as the heating setpoint.
- The mode is fixed (`gas`, or `heat` as a climate entity); hot water cannot be
  switched off from Home Assistant.
- Shares the thermostat's `status` topic for availability.
- `entity_type` chooses the Home Assistant entity type. On the thermostat card a
  `water_heater` (default) shows "Target" and "Currently"; a `climate` entity looks
  like the other thermostats, with the current temperature and, with
  `boiler_status`, **Heating** / **Idle**. Switching the type changes the entity id
  (`water_heater.…` to `climate.…`); vtss_ha removes the entity of the other type.

### Burner and hot water heating (optional)

With `<boiler_status>true</boiler_status>` in `<vcontrold>`, each poll also
reads the burner (`getBrennerStatus`) and the 3-way valve that sends the heat to
the heating circuit or the hot water tank (`getUmschaltventil`):

- **Burner** binary sensor: the burner is firing.
- **Hot water heating** binary sensor: the burner is on and the valve is in the
  hot water position.
- The thermostat's **action** (shown on its card): `heating` while the burner
  heats the heating circuit, otherwise `idle`.

Both commands need additions to `vito.xml`, see
[docs/vcontrold.md](docs/vcontrold.md#burner-and-3-way-valve-boiler_status).

### Fireplace interlock (optional, site-specific)

For a water-jacketed fireplace on the same heating system: blocks the burner
through a GPIO relay while the fireplace burns, lets it reheat hot water when it
drops a set offset below the hot water setpoint, and switches party mode on when the
fireplace overheats. It runs locally on the Pi and reports to Home Assistant.
Start it in `shadow` mode, which only observes. See [docs/fireplace.md](docs/fireplace.md).

Without vcontrold (`<enabled>false</enabled>` or no `<vcontrold>` section) the
entities just reflect the initial values and whatever Home Assistant sends.

## Configuration

```bash
cp config.xml.example config.xml
$EDITOR config.xml
```

`config.xml` is git-ignored because it holds your MQTT password.

| Section | Field | Meaning |
|---|---|---|
| `mqtt` | `host`, `port`, `username`, `password`, `client_id` | Broker connection |
| `thermostat` | `name`, `unique_id` | Entity name and HA unique id |
| | `topic_prefix` | Base for state/command topics, e.g. `home/thermo1` |
| | `min_temp`, `max_temp`, `temp_step` | Setpoint range shown in HA |
| | `initial_current_temp`, `initial_target_temp`, `initial_mode` | Values until the first poll (`initial_mode`: `heat` or `off`) |
| | `current_temp_source` (optional, default `flow`) | Current temperature: `flow` or `room` (Vitotrol room sensor, needs `vito.xml` additions) |
| | `circuit` (optional) | Heating circuit `M1`, `M2` or `M3`; default is the `vcontrold` `circuit` |
| more `thermostat` sections (optional) | same fields | One climate entity per circuit. Put the sections right after each other; each needs its own `unique_id`, `topic_prefix` and `circuit`. The first one's `topic_prefix` holds the shared `status` topic. |
| `water_heater` (optional) | `enabled` | Turn the hot water entity on/off |
| | `name`, `unique_id` | Entity name and HA unique id (must differ from the thermostat's) |
| | `topic_prefix` | Base for hot water topics, e.g. `home/dhw1` |
| | `min_temp`, `max_temp` | Setpoint range shown in HA (0..95 °C) |
| | `entity_type` (optional, default `water_heater`) | `water_heater` or `climate` |
| `fireplace` (optional) | `enabled`, `mode` | Interlock on/off; `shadow` (observe only) or `active` |
| | `unique_id`, `topic_prefix` | Base for the interlock entities and topics |
| | `burning_gpio`, `overheat_gpio`, `burner_block_gpio` and their `*_active_low` | Wiring (BCM numbers) |
| | `hot_water_reheat_offset`, `party_temp` | Degrees below the hot water setpoint at which the burner may reheat (initial value); party mode temperature on overheat |
| `device` | `manufacturer`, `model`, `sw_version` | Device info in HA |
| `vcontrold` (optional) | `enabled` | Turn the heater integration on/off |
| | `vclient_path` | Path to the `vclient` binary |
| | `host`, `port` | vcontrold daemon, usually `127.0.0.1:3002` |
| | `circuit` | Heating circuit suffix, e.g. `M1` or `M2`: default for the thermostats, and used for party mode by the fireplace interlock |
| | `poll_interval_secs` | How often to read the heater |
| | `boiler_status` (optional, default `false`) | Also read the burner and 3-way valve; needs additions to `vito.xml` |

See [docs/vcontrold.md](docs/vcontrold.md) for vcontrold setup, including adding
a missing `setTempRaumNorSollM2` command and the burner and valve commands to
`vito.xml`.

## Building

Local build and tests:

```bash
cargo build --release
cargo test
```

Raspberry Pi v1 (ARMv6). The binary is statically linked with musl, so it runs
on old Raspbian regardless of glibc version. Only `rustup` is needed; linking
uses Rust's bundled `rust-lld` (see `.cargo/config.toml`):

```bash
./build_for_rpi.sh
# -> target/arm-unknown-linux-musleabihf/release/vtss_ha
```

## Running

```bash
./vtss_ha                 # reads ./config.xml
./vtss_ha /etc/vtss_ha.xml
RUST_LOG=debug ./vtss_ha  # default level is info
```

### Deploy to the Pi

```bash
RPI_HOST=pi@raspberrypi ./deploy_to_rpi.sh
```

This copies the ARM binary and `config.xml` to `/home/pi/vtss_ha` (override with `RPI_DIR`).

### systemd service

`/etc/systemd/system/vtss_ha.service`:

```ini
[Unit]
Description=Vitodens 222 HA MQTT Thermostat
After=network-online.target vcontrold.service
Wants=network-online.target

[Service]
User=pi
WorkingDirectory=/home/pi/vtss_ha
ExecStart=/home/pi/vtss_ha/vtss_ha
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now vtss_ha
journalctl -u vtss_ha -f
```

## MQTT topics

With `topic_prefix` = `home/thermo1` and `unique_id` = `vitodens222_thermo_01`:

| Topic | Direction | Payload |
|---|---|---|
| `homeassistant/climate/vitodens222_thermo_01/config` | published, retained | discovery JSON |
| `home/thermo1/status` | published, retained | `online` / `offline` |
| `home/thermo1/mode` | published, retained | `heat` / `off` |
| `home/thermo1/current_temp` | published, retained | °C |
| `home/thermo1/target_temp` | published, retained | °C |
| `home/thermo1/set_mode` | subscribed | `heat` / `off` |
| `home/thermo1/set_temp` | subscribed | °C |
| `homeassistant/sensor/vitodens222_thermo_01_outside_temp/config` | published, retained | discovery JSON (with vcontrold) |
| `home/thermo1/outside_temp` | published, retained | °C |

With `boiler_status`:

| Topic | Direction | Payload |
|---|---|---|
| `homeassistant/binary_sensor/vitodens222_thermo_01_burner/config` | published, retained | discovery JSON |
| `homeassistant/binary_sensor/vitodens222_thermo_01_hot_water_heating/config` | published, retained | discovery JSON |
| `home/thermo1/action` | published, retained | `heating` / `idle` |
| `home/thermo1/burner` | published, retained | `ON` / `OFF` |
| `home/thermo1/hot_water_heating` | published, retained | `ON` / `OFF` |

A second thermostat (e.g. `topic_prefix` = `home/thermo2`) has the same topics
under its own prefix, except `status`, `burner` and `hot_water_heating`, which
exist only once under the first thermostat's prefix.

Hot water, with `topic_prefix` = `home/dhw1` and `unique_id` = `vitodens222_dhw_01`:

| Topic | Direction | Payload |
|---|---|---|
| `homeassistant/water_heater/vitodens222_dhw_01/config` | published, retained | discovery JSON (`homeassistant/climate/...` as a climate entity; the other one is cleared) |
| `home/dhw1/mode` | published, retained | `gas` (`heat` as a climate entity) |
| `home/dhw1/current_temp` | published, retained | °C |
| `home/dhw1/target_temp` | published, retained | °C (whole degrees) |
| `home/dhw1/set_temp` | subscribed | °C |
| `home/dhw1/action` | published, retained | `heating` / `idle` (climate entity with `boiler_status`) |

Manual testing:

```bash
mosquitto_sub -h <broker> -u <user> -P <password> -v -t 'home/thermo1/#'
mosquitto_pub -h <broker> -u <user> -P <password> -t home/thermo1/set_temp -m 21.5
```

`scripts/mock_thermostat.sh` is a shell-only fake thermostat for testing the
Home Assistant side without a boiler.

## Troubleshooting

- **Entity missing in HA:** check the MQTT integration is set up and discovery uses the `homeassistant` prefix.
- **Authentication errors:** check `username`/`password` in `config.xml`.
- **`Failed to execute .../vclient`:** wrong `vclient_path`.
- **`SRV ERR: command unknown`:** the command is missing from your `vito.xml`, see [docs/vcontrold.md](docs/vcontrold.md).

## License

MIT, see [LICENSE](LICENSE). Uses [vcontrold](https://github.com/Cypih/vcontrold) (fork of [openv/vcontrold](https://github.com/openv/vcontrold)) for heater access.
