# Adding setTempRaumNorSollM2 Command to vito.xml

## Problem
Your vcontrold configuration has `setTempRaumNorSollM1` but is missing `setTempRaumNorSollM2`.

## Solution
Add the M2 command to your vito.xml file on the Raspberry Pi.

## Instructions

### 1. Backup current vito.xml
```bash
ssh pi@raspberrypi
cd ~/vcontrold/releases/vcontrold-0.98.11/build/
cp vito.xml vito.xml.backup
```

### 2. Find where to add the M2 command
```bash
grep -n "setTempRaumNorSollM1" vito.xml
```

This should show something like line 137-150. The M2 command should be added right after the M1 command closes.

### 3. Add the M2 command

Edit the vito.xml file:
```bash
nano vito.xml
```

Find the `setTempRaumNorSollM1` command block. It looks like:
```xml
        <command name='setTempRaumNorSollM1' protocmd='setaddr'>
             <addr>2306</addr>
             <len>1</len>
             <unit>ST</unit>
             <description>Setze die Raumsolltemperatur normal M1 in Grad C</description>
             <device ID="2053">
                 <addr>53</addr>
                 <len>1</len>
                 <unit>UTI</unit>
             </device>
        </command>
```

**Right after this closing `</command>` tag**, add the M2 command:

```xml
        <command name='setTempRaumNorSollM2' protocmd='setaddr'>
             <addr>3306</addr>
             <len>1</len>
             <unit>ST</unit>
             <description>Setze die Raumsolltemperatur normal M2 in Grad C</description>
             <device ID="2053">
                 <addr>3305</addr>
                 <len>1</len>
                 <unit>UTI</unit>
             </device>
        </command>
```

**Important differences from M1:**
- Command name: `setTempRaumNorSollM2` (instead of M1)
- Main addr: `3306` (instead of 2306)
- Device addr: `3305` (instead of 53)

### 4. Restart vcontrold daemon
```bash
sudo systemctl restart vcontrold
# or if running manually
sudo killall vcontrold
sudo /path/to/vcontrold -x /path/to/vito.xml
```

### 5. Test the new command
```bash
# Test reading M2 temperature (should still work)
./vclient -h 127.0.0.1:3002 -c getTempRaumNorSollM2

# Test setting M2 temperature (should now work!)
./vclient -h 127.0.0.1:3002 -c "setTempRaumNorSollM2 21"
```

Expected output:
```
setTempRaumNorSollM2 21:
OK
```

### 6. Verify the change took effect
```bash
# Read it back
./vclient -h 127.0.0.1:3002 -c getTempRaumNorSollM2
```

Should show:
```
getTempRaumNorSollM2:
21.000000
```

### 7. Restart the vtss_ha app
```bash
cd ~/vtss_ha
RUST_LOG=info ./vtss_ha
```

Now when you change temperature in Home Assistant, it should actually set it on the heater!

## Alternative: Quick Patch Script

If you want to automate this, create this script on the RPi:

```bash
#!/bin/bash
# add_m2_command.sh

VITO_XML="$HOME/vcontrold/releases/vcontrold-0.98.11/build/vito.xml"
BACKUP="${VITO_XML}.backup.$(date +%Y%m%d_%H%M%S)"

# Backup
cp "$VITO_XML" "$BACKUP"
echo "Backed up to: $BACKUP"

# Find the line number where setTempRaumNorSollM1 command ends
LINE=$(grep -n "</command>" "$VITO_XML" | grep -A1 -B10 "setTempRaumNorSollM1" | grep "</command>" | head -1 | cut -d: -f1)

if [ -z "$LINE" ]; then
    echo "ERROR: Could not find setTempRaumNorSollM1 command"
    exit 1
fi

echo "Inserting M2 command after line $LINE"

# Create the M2 command block
M2_COMMAND='        <command name='"'"'setTempRaumNorSollM2'"'"' protocmd='"'"'setaddr'"'"'>
             <addr>3306</addr>
             <len>1</len>
             <unit>ST</unit>
             <description>Setze die Raumsolltemperatur normal M2 in Grad C</description>
             <device ID="2053">
                 <addr>3305</addr>
                 <len>1</len>
                 <unit>UTI</unit>
             </device>
        </command>'

# Insert after the M1 command
sed -i "${LINE}a\\
$M2_COMMAND" "$VITO_XML"

echo "Done! M2 command added to vito.xml"
echo "Now restart vcontrold:"
echo "  sudo systemctl restart vcontrold"
```

## Troubleshooting

### vcontrold won't start after edit
- Check XML syntax errors
- Restore from backup: `cp vito.xml.backup vito.xml`
- Look at vcontrold logs: `journalctl -u vcontrold -f`

### Command still returns "unknown"
- Make sure vcontrold is restarted
- Check that vcontrold is actually loading your edited vito.xml
- Verify the file has correct indentation (tabs or spaces matching the rest)

### Address 3305 vs 3306
The addresses come from Viessmann protocol documentation. M2 circuit uses different addresses than M1:
- M1 normal temp: read=2306, write device addr=53
- M2 normal temp: read=3306, write device addr=3305
