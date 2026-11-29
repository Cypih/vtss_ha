# vcontrold notes

vtss_ha does not talk to the boiler itself. It runs the `vclient` binary
against a running [vcontrold](https://github.com/Cypih/vcontrold) daemon
(fork of [openv/vcontrold](https://github.com/openv/vcontrold); tested with 0.98.11).

## Commands used

`<C>` is the configured `circuit` (e.g. `M2`).

| Purpose | Command |
|---|---|
| Current temperature (flow temperature) | `getTempVList<C>` |
| Target temperature (normal room setpoint) | `getTempRaumNorSoll<C>` |
| Outside temperature (logged only) | `getTempA` |
| Operating mode (logged only), e.g. `H+WW` | `getBetriebArt<C>` |
| Set target temperature | `setTempRaumNorSoll<C> <temp>` (expects `OK`) |
| Hot water temperature | `getTempWWist` |
| Hot water setpoint | `getTempWWsoll` |
| Set hot water setpoint (whole degrees) | `setTempWWsoll <temp>` (expects `OK`) |
| Party mode state (fireplace interlock) | `getBetriebParty<C>` |
| Party mode on/off, party temperature | `setBetriebParty<C> 0/1`, `setTempParty<C> <temp>` |
| Burner on/off (`boiler_status`) | `getBrennerStatus` (`0` / `1`) |
| 3-way valve position (`boiler_status`) | `getUmschaltventil` (`1` heating, `3` hot water) |

The hot water commands are used when the `<water_heater>` or `<fireplace>`
section is enabled, the party mode commands only with `<fireplace>`, the burner
and valve commands only with `<boiler_status>true</boiler_status>`. A poll runs
the reads one at a time, and other work (commands from Home Assistant, the
fireplace loop) is handled between them.

Each call has a 15 s timeout. A failed read is logged and skipped; the previous
value stays in Home Assistant.

When the Optolink link is out of sync, vcontrold can return the protocol's sync
byte (`05`) as data, so a 1-byte setpoint reads as 5 °C and a 2-byte temperature
as 128.5 °C, or with one bad byte as a plausible but wrong value. vtss_ha
therefore reads a value again when it changed (setpoints, flags, mode, valve) or
jumped by more than 2 °C (measured temperatures), and uses it only if both reads
agree. Otherwise it logs `Ignoring ...: two reads disagree` and keeps the
previous value.

Check by hand on the Pi before starting vtss_ha:

```bash
vclient -h 127.0.0.1:3002 -c getTempRaumNorSollM2
vclient -h 127.0.0.1:3002 -c "setTempRaumNorSollM2 21"   # should print OK
```

[vclient-dump-vitodens222.txt](vclient-dump-vitodens222.txt) contains the output
of every `get*` command on a Vitodens 222 with vcontrold 0.98.11, which shows
what this boiler supports.

## Adding `setTempRaumNorSollM2` to vito.xml

The stock `vito.xml` used here only had `setTempRaumNorSollM1`, so setting the
M2 setpoint failed with `SRV ERR: command unknown`. Add the M2 variant:

1. Back up `vito.xml`. vcontrold reads the one next to its `vcontrold.xml`,
   by default in `/etc/vcontrold/` (`ls -l /etc/vcontrold` shows where the files
   really are).
2. Find the M1 block:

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

3. Add this block right after its closing `</command>`:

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

4. Restart vcontrold (`sudo systemctl restart vcontrold`) and test with
   `vclient -h 127.0.0.1:3002 -c "setTempRaumNorSollM2 21"`, then read it back
   with `getTempRaumNorSollM2`.

If vcontrold fails to start afterwards, check the XML syntax or restore the
backup, and look at `journalctl -u vcontrold`.

## Burner and 3-way valve (`boiler_status`)

The stock `vito.xml` has no working command for either on a Vitodens 222 that
reports device ID `2098` (V200KW2): `getBrennerStatus` reads address `551E`,
which this controller does not use (it returns `FF`, printed as `NOT OK`), and
the valve command `getVentilStatus` exists only for GWG controllers.

On this boiler, reading the raw addresses during a hot water charge and after it
showed:

| Address | Meaning | Idle | Heating hot water |
|---|---|---|---|
| `0842` | burner | `00` | `01` |
| `0A10` | 3-way valve: `0` undefined, `1` heating, `2` middle, `3` hot water | `01` | `03` |

To use them:

1. Back up `vito.xml` (see above).
2. In the `getBrennerStatus` command, add this right before its `</command>`:

   ```xml
   <device ID="2098">
       <addr>0842</addr>
       <len>1</len>
       <unit>RT</unit>
   </device>
   ```

3. Add a new command after it:

   ```xml
   <command name='getUmschaltventil' protocmd='getaddr'>
        <addr>0A10</addr>
        <len>1</len>
        <unit>ST</unit>
        <description>Ermittle die Stellung des Umschaltventils (0 undefiniert, 1 Heizen, 2 Mittelstellung, 3 Warmwasser)</description>
   </command>
   ```

4. Reload the XML without restarting vcontrold, then test:

   ```bash
   printf 'reload\nquit\n' | nc 127.0.0.1 3002
   vclient -h 127.0.0.1:3002 -c getBrennerStatus,getUmschaltventil
   ```

   An idle boiler prints `0` and `1.000000`; while it heats hot water, `1` and
   `3.000000`.

5. Set `<boiler_status>true</boiler_status>` in the `<vcontrold>` section of
   `config.xml` and restart vtss_ha.

Other controllers may use other addresses. vcontrold's raw mode reads any
address, for example 1 byte at `0A10` over KW2:

```bash
printf 'raw\nWAIT 05\nSEND 01 F7 0A 10 01\nRECV 1\nEND\nquit\n' | timeout 10 nc -q 5 127.0.0.1 3002
```

Compare the values while the boiler is idle and while it heats hot water. Keep
the `timeout`: a read of an address the controller does not answer can hang the
connection.
