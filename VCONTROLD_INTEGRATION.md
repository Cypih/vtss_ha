# Vcontrold Integration Guide

The application now integrates with vcontrold to actually control your Viessmann Vitodens 222 heating system!

## What's New

### Features
✅ **Real temperature polling** - Reads actual temperatures from your heater every 60 seconds
✅ **Temperature setting** - Sets target temperature via vcontrold (uses party mode or direct command)
✅ **Automatic MQTT updates** - Publishes real values to Home Assistant
✅ **Multiple circuit support** - Can control M1 or M2 heating circuits
✅ **Configurable polling** - Adjust how often temperatures are read

### New Modules
- **src/vcontrold.rs** - vcontrold client module with vclient command execution
- **VcontroldConfig** - Configuration struct for vcontrold settings

## Configuration

Edit your [config.xml](config.xml) to enable vcontrold integration:

```xml
<vcontrold>
    <enabled>true</enabled>
    <vclient_path>/home/pi/vcontrold/releases/vcontrold-0.98.11/build/vclient</vclient_path>
    <host>127.0.0.1</host>
    <port>3002</port>
    <circuit>M2</circuit>
    <poll_interval_secs>60</poll_interval_secs>
</vcontrold>
```

### Configuration Parameters

- **enabled**: Set to `true` to enable vcontrold integration
- **vclient_path**: Full path to vclient binary on your Raspberry Pi
- **host**: vcontrold daemon host (usually 127.0.0.1)
- **port**: vcontrold daemon port (usually 3002)
- **circuit**: Which heating circuit to control (M1 or M2)
- **poll_interval_secs**: How often to poll temperatures (in seconds, 60 recommended)

## How It Works

### Temperature Polling

Every `poll_interval_secs`, the app executes these vclient commands:

- `getTempRaumNorSollM2` - Get target room temperature setpoint
- `getTempVListM2` - Get current flow temperature
- `getTempA` - Get outside temperature
- `getBetriebArtM2` - Get operation mode

The temperatures are automatically published to MQTT and appear in Home Assistant.

### Setting Temperature

When you change temperature in Home Assistant:
1. HA sends MQTT command to `home/thermo1/set_temp`
2. App receives the command
3. App tries `setTempRaumNorSollM2 <temp>` first
4. If that fails, uses party mode: `setBetriebPartyM2 1` + `setTempPartyM2 <temp>`
5. Temperature is sent to vcontrold daemon
6. Heater adjusts target temperature

## Commands Used

### M2 Circuit Commands

**Reading temperatures:**
- `getTempRaumNorSollM2` - Normal room temperature setpoint (22.0°C in your case)
- `getTempRaumRedSollM2` - Reduced room temperature setpoint (19.0°C)
- `getTempVListM2` - Actual flow temperature (20.0°C)
- `getTempPartyM2` - Party mode temperature (30.0°C)
- `getTempA` - Outside temperature (varies)
- `getBetriebArtM2` - Operation mode (H+WW = Heating + Warm Water)

**Setting temperatures:**
- `setTempRaumNorSollM2 <temp>` - Set normal target (tried first)
- `setBetriebPartyM2 1` - Enable party mode
- `setTempPartyM2 <temp>` - Set party temperature (fallback)
- `setBetriebPartyM2 0` - Disable party mode

## Testing

### 1. Deploy to Raspberry Pi
```bash
./deploy_to_rpi.sh
```

### 2. Update config.xml on RPi
```bash
ssh pi@raspberrypi
cd /home/pi/vtss_ha
nano config.xml  # Enable vcontrold and set correct vclient path
```

### 3. Test vclient manually
```bash
# Test if vclient works
/home/pi/vcontrold/releases/vcontrold-0.98.11/build/vclient -h 127.0.0.1:3002 -c getTempRaumNorSollM2
```

### 4. Run the app
```bash
RUST_LOG=info ./vtss_ha
```

You should see:
```
[INFO] === Vitodens 222 HA MQTT Thermostat ===
[INFO] Configuration loaded successfully
[INFO] [VControl] Enabled - Circuit: M2, Poll interval: 60s
[INFO] Connected to MQTT broker
[INFO] [+] Published MQTT Discovery to: homeassistant/climate/vitodens222_thermo_01/config
[INFO] [VControl] Starting temperature polling task...
[INFO] [VControl] Current temp: 20.0°C
[INFO] [VControl] Target temp: 22.0°C
[INFO] [VControl] Outside temp: 1.1°C
[INFO] [VControl] Mode: H+WW
```

### 5. Test from Home Assistant
1. Open Home Assistant
2. Go to your thermostat device
3. Change the target temperature
4. Check the app logs - you should see:
   ```
   [INFO] [CMD] New target temperature requested: 23.5
   [INFO] [VControl] Temperature set to 23.5°C
   ```

## Troubleshooting

### vclient not found
**Error**: `Failed to execute vclient: No such file or directory`

**Solution**: Check the `vclient_path` in config.xml is correct:
```bash
ls -l /home/pi/vcontrold/releases/vcontrold-0.98.11/build/vclient
```

### Connection refused
**Error**: `vclient command failed: Connection refused`

**Solution**: Make sure vcontrold daemon is running:
```bash
ps aux | grep vcontrold
# Or restart it
sudo systemctl restart vcontrold
```

### Command unknown
**Error**: `SRV ERR: command unknown`

**Solution**: The command might not be available for your heater. Check available commands:
```bash
vclient -h 127.0.0.1:3002 -c getTempRaumNorSollM2
```

If it fails, the app will automatically try using party mode instead.

### No temperature updates
1. Check poll interval isn't too long
2. Check vclient commands work manually
3. Look for error messages in logs with `RUST_LOG=debug`

## Disabling Vcontrold Integration

To run without vcontrold (for testing MQTT only):

**Option 1**: Set `enabled` to `false` in config.xml:
```xml
<vcontrold>
    <enabled>false</enabled>
    ...
</vcontrold>
```

**Option 2**: Remove the entire `<vcontrold>` section from config.xml

The app will fall back to using static initial temperatures from the thermostat section.

## Next Steps

Future improvements could include:
- Support for `setTempRaumNorSollM2` direct command (if available)
- Mode switching (normal/reduced/party)
- Multiple circuit support (M1 and M2 simultaneously)
- Exposing outside temperature as a separate sensor in HA
- Warm water temperature control
- Heating schedule management

## Files Modified

- [config.xml.example](config.xml.example) - Added vcontrold section
- [src/vcontrold.rs](src/vcontrold.rs) - New module for vcontrold communication
- [src/main.rs](src/main.rs) - Integrated vcontrold client and polling task
