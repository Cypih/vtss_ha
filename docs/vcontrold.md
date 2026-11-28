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

The hot water commands are used when the `<water_heater>` or `<fireplace>`
section is enabled, the party mode commands only with `<fireplace>`. A poll runs
the reads one at a time, and other work (commands from Home Assistant, the
fireplace loop) is handled between them.

Each call has a 15 s timeout. A failed read is logged and skipped; the previous
value stays in Home Assistant.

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

1. Back up `vito.xml` (in this setup it is in `~/vcontrold/releases/vcontrold-0.98.11/build/`).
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
