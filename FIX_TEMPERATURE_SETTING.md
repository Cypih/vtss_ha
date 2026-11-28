# Fix: Temperature Setting Not Working

## Problem Found ✓
The `setTempRaumNorSollM2` command is missing from your vito.xml configuration file.

- ✅ `setTempRaumNorSollM1` exists and works (returns "OK")
- ❌ `setTempRaumNorSollM2` missing (returns "SRV ERR: command unknown")

## Quick Fix (2 Steps)

### Step 1: Add M2 Command to vito.xml on Raspberry Pi

```bash
ssh pi@raspberrypi
cd ~/vcontrold/releases/vcontrold-0.98.11/build/

# Backup first
cp vito.xml vito.xml.backup

# Edit the file
nano vito.xml
```

Find this section (around line 137-150):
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

**Add these lines RIGHT AFTER the `</command>` closing tag above:**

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

Save (Ctrl+O, Enter) and exit (Ctrl+X).

**Restart vcontrold:**
```bash
sudo systemctl restart vcontrold
# Wait a few seconds
sleep 3
```

**Test it:**
```bash
./vclient -h 127.0.0.1:3002 -c "setTempRaumNorSollM2 21"
```

Should now show:
```
setTempRaumNorSollM2 21:
OK
```

### Step 2: Deploy Updated Rust App

On your development machine:

```bash
cd /home/piotr/privat/rust/vtss_ha

# The binary is already built with better logging
./deploy_to_rpi.sh
```

On Raspberry Pi:
```bash
cd ~/vtss_ha
RUST_LOG=debug ./vtss_ha
```

## What You'll See Now

With `RUST_LOG=debug`, when you change temperature in Home Assistant, you'll see:

**If the command works:**
```
[DEBUG] Trying command: setTempRaumNorSollM2 21
[DEBUG] vclient output: OK
[DEBUG] Set target temperature directly to 21°C - SUCCESS
[INFO] [VControl] Temperature set to 21°C
```

**If the command is still missing (before the fix):**
```
[DEBUG] Trying command: setTempRaumNorSollM2 21
[DEBUG] vclient output: SRV ERR: command unknown
[WARN] Direct temperature set not available (command unknown or error)
[WARN] Output was: SRV ERR: command unknown
[WARN] Falling back to party mode
[DEBUG] Set party mode temperature to 21°C
```

## Verify It's Working

1. Change temperature in Home Assistant to 22°C
2. Check the app logs - should see "SUCCESS"
3. On the heater display, check M2 normal room temperature - should show 22°C
4. Wait for next poll (60 seconds) - HA should update with the actual value from heater

## Addresses Explanation

The addresses for M2 circuit are different from M1:

| Command | Circuit | Read Addr | Write Addr (device) |
|---------|---------|-----------|---------------------|
| getTempRaumNorSollM1 | M1 | 2306 | - |
| **setTempRaumNorSollM1** | M1 | - | 53 |
| getTempRaumNorSollM2 | M2 | 3306 | - |
| **setTempRaumNorSollM2** | M2 | - | 3305 |

These come from the Viessmann GWG protocol specification for Vitodens 222.

## Need More Help?

See [ADD_M2_COMMAND.md](ADD_M2_COMMAND.md) for:
- Detailed step-by-step instructions
- Automated patch script
- Troubleshooting guide
- Alternative addresses if 3305 doesn't work

## After the Fix

Once working, you can switch back to `RUST_LOG=info` for cleaner logs:
```bash
RUST_LOG=info ./vtss_ha
```
