# Quick Deployment Guide to Raspberry Pi

## Build Status
✅ Binary successfully built for ARM (Raspberry Pi v1)
- Size: 4.1 MB
- Architecture: 32-bit ARM EABI5
- **Statically linked** with musl (no GLIBC dependencies - works on old systems!)
- Compatible with old Raspbian (2019) and newer

## Deploy to Raspberry Pi

### 1. Prepare configuration
Make sure you have created `config.xml` from the example:
```bash
cp config.xml.example config.xml
nano config.xml  # Edit with your settings
```

### 2. Copy files to Raspberry Pi

**Option A: Use the deploy script (easiest)**
```bash
./deploy_to_rpi.sh
```

**Option B: Manual deployment**
```bash
# Create directory on RPi
ssh pi@raspberrypi "mkdir -p /home/pi/vtss_ha"

# Copy binary (using musl target)
scp target/arm-unknown-linux-musleabihf/release/vtss_ha pi@raspberrypi:/home/pi/vtss_ha/

# Copy configuration
scp config.xml pi@raspberrypi:/home/pi/vtss_ha/
```

### 3. Test on Raspberry Pi
```bash
# SSH to RPi
ssh pi@raspberrypi

# Navigate to app directory
cd /home/pi/vtss_ha

# Make executable (if needed)
chmod +x vtss_ha

# Test run
RUST_LOG=info ./vtss_ha
```

You should see output like:
```
[INFO] === Vitodens 222 HA MQTT Thermostat ===
[INFO] Configuration loaded successfully
[INFO] MQTT Broker: 192.168.1.100:1883
[INFO] Thermostat: Vitodens 222 Thermostat
[INFO] Connected to MQTT broker
[INFO] [+] Published MQTT Discovery to: homeassistant/climate/vitodens222_thermo_01/config
[INFO] [+] Set availability=online
[INFO] [+] Published mode: heat
[INFO] [+] Published current temperature: 22.5
[INFO] [+] Published target temperature: 21.0
[INFO] [+] Subscribed to: home/thermo1/set_temp
[INFO] [+] Subscribed to: home/thermo1/set_mode
[INFO] [+] Ready. Listening for commands from HA...
```

### 4. Set up as systemd service (recommended)

Create `/etc/systemd/system/vtss_ha.service` on the Raspberry Pi:
```bash
ssh pi@raspberrypi
sudo nano /etc/systemd/system/vtss_ha.service
```

Paste this content:
```ini
[Unit]
Description=Vitodens 222 HA MQTT Thermostat
After=network.target

[Service]
Type=simple
User=pi
WorkingDirectory=/home/pi/vtss_ha
Environment=RUST_LOG=info
ExecStart=/home/pi/vtss_ha/vtss_ha
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

Enable and start the service:
```bash
sudo systemctl daemon-reload
sudo systemctl enable vtss_ha
sudo systemctl start vtss_ha
sudo systemctl status vtss_ha
```

View logs:
```bash
sudo journalctl -u vtss_ha -f
```

## Troubleshooting

### Check MQTT broker connectivity
```bash
# From RPi, test MQTT connection
mosquitto_sub -h 192.168.1.100 -u MQTT -P your_password -v -t "home/thermo1/#"
```

### Verify Home Assistant sees the device
1. Go to Home Assistant: Settings > Devices & Services > MQTT
2. Look for "Vitodens 222 Thermostat" device
3. Check the Climate entity

### Common issues
- **Connection refused**: Check MQTT broker is running and accessible
- **Authentication failed**: Verify username/password in config.xml
- **Device not appearing in HA**: Check MQTT integration is set up in HA
- **Binary won't run**: Make sure it's executable (`chmod +x vtss_ha`)

## Next Steps

Once the basic integration is working:
1. Integrate with vcontrold daemon to read real temperatures
2. Add vclient command execution for setting temperatures
3. Support multiple heating circuits (M1, M2, etc.)
4. Add additional thermostat features (party mode, reduced mode, etc.)
