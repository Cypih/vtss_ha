# Fireplace interlock

Optional and site-specific. For a **water-jacketed fireplace** (a wood fireplace
whose water jacket feeds the same heating system as the boiler), wired to the
Raspberry Pi like this:

| Signal | Default GPIO | Meaning |
|---|---|---|
| `burning` input | 8, active low | the fireplace is burning |
| `overheat` input | 7, active low | the fireplace water is getting too hot |
| `burner_block` output | 17, active low | relay that blocks the boiler burner; undriven = not blocked |

It replaces a shell script (`checker.sh`) that did the same with fixed values and
no hysteresis.

## What it does

The inputs are read every second and accepted after 3 identical samples.

| State | When | Burner |
|---|---|---|
| `waiting` | inputs, hot water temperature or setpoint not known yet | allowed |
| `idle` | fireplace not burning | allowed |
| `blocked` | fireplace burning, hot water warm enough | **blocked** |
| `reheating` | fireplace burning, hot water fell below *setpoint − reheat offset* | allowed until hot water is back at *setpoint − 1 °C* |
| `blocking_off` | fireplace burning, blocking switched off in Home Assistant | allowed |
| `overheat` | overheat input active | **blocked**, party mode on |

- **Hysteresis from the hot water setpoint:** both points follow the current hot
  water setpoint (the *Hot Water* entity). Reheating starts once hot water is the
  *reheat offset* (default 10 °C) below the setpoint, and ends at setpoint − 1 °C.
  With a 45 °C setpoint: reheat below 35 °C, block again at 44 °C. While the
  burner is allowed, the boiler may also fire for space heating (the relay blocks
  the whole burner).
- **Overheat:** party mode is switched on with `party_temp` (default 30 °C) so the
  heating circuit draws heat away from the fireplace. When the overheat clears,
  party mode is switched off again, but only if the interlock switched it on.
  Party mode switched on by hand stays on.
- **Fail safe:** if the inputs cannot be read, the burner is allowed. On shutdown
  the burner is allowed. A failing party mode command is retried every 30 s.
- All logic runs locally on the Pi, so it keeps working without Wi-Fi, the MQTT
  broker or Home Assistant.

## Home Assistant entities

All under the same device as the thermostat:

| Entity | Type | Topic (`topic_prefix` = `home/fireplace1`) |
|---|---|---|
| Fireplace burning | binary_sensor | `home/fireplace1/burning` |
| Fireplace overheat | binary_sensor | `home/fireplace1/overheat` |
| Burner blocked | binary_sensor | `home/fireplace1/burner_blocked` (actual relay state) |
| Fireplace interlock | sensor (enum) | `home/fireplace1/state` |
| Party mode | switch | `home/fireplace1/party`, command `.../party/set` |
| Block burner while fireplace burns | switch | `home/fireplace1/blocking`, command `.../blocking/set` |
| Hot water reheat offset | number (3–30 °C) | `home/fireplace1/reheat_offset`, command `.../reheat_offset/set` |

Home Assistant publishes the blocking switch and the reheat offset as retained
messages, so the last values are restored when vtss_ha restarts. Until then the
config values apply (blocking on, `hot_water_reheat_offset`).

## Modes

- **`shadow`**: reads the inputs and the relay, and logs where its decisions
  differ from what is currently happening. It never writes a GPIO or sends a
  `set` command, so it can run next to the old script. The interlock entity is
  named *Fireplace interlock (shadow)*.
- **`active`**: drives the relay and party mode. Exports and configures the pins
  itself; the relay output starts unblocked.

GPIO access uses `/sys/class/gpio`, so the service user needs to be in the `gpio`
group (the `pi` user is by default).

## Switching from checker.sh

1. Enable the `<fireplace>` section with `<mode>shadow</mode>` and restart vtss_ha.
2. Watch `journalctl -u vtss_ha -f` for `Fireplace (shadow...)` lines over a few
   fire cycles. Short differences while the inputs settle are expected; lasting
   ones are not.
3. Stop the script and remove it from `/etc/rc.local`. Then check that the relay is
   not left blocking: `cat /sys/class/gpio/gpio17/value` should be `1` for an active-low relay.
4. Set `<mode>active</mode>`. Then add a crash fallback, so a killed process
   does not leave the burner blocked. Unexporting the pin leaves it undriven,
   which means "not blocked". As a drop-in,
   `/etc/systemd/system/vtss_ha.service.d/fireplace.conf` (`+` runs it as root):

   ```ini
   [Service]
   ExecStopPost=+/bin/sh -c 'echo 17 > /sys/class/gpio/unexport 2>/dev/null || true'
   ```

5. `sudo systemctl daemon-reload && sudo systemctl restart vtss_ha`. On start,
   vtss_ha exports and configures all three pins itself, so this also works
   after a reboot.
