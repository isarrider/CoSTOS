# CoSTOS in Home Assistant

CoSTOS publishes its values over MQTT with Home Assistant's discovery
(ARCHITECTURE 6.8): switched on, a device **CoSTOS** appears in Home
Assistant with every temperature, the pump, the energy counters and the
alarms, no YAML needed. This page has what comes after that: a dashboard
card and automations for the alarms.

Everything here was **checked in a real Home Assistant** (2026.2.3, from
PyPI) with Mosquitto 2.0.18 and `costosd` in the simulator, 21 Dec 2026:
the entity ids below are the ones discovery created, the automations
passed `check_config`, and each automation was triggered and fired (see
the end).

## 1. Switch it on

| Step | Where | What |
|---|---|---|
| 1 | Home Assistant | The **Mosquitto broker** app (add-on) and the **MQTT** integration, discovery on (its default) |
| 2 | Mosquitto app → Configuration → Logins | A user for CoSTOS, e.g. `costos` with its own password |
| 3 | CoSTOS → Settings → MQTT & Home Assistant | Tick **Publish to MQTT**, broker host (the Home Assistant machine) and port 1883 (a broker elsewhere: TLS and usually 8883, ARCHITECTURE 6.8), the user; *Save as draft and review*, then apply |
| 4 | Same page, Password | The user's password (kept in its own file, never shown) |
| 5 | Same page, **Test the connection** | "accepted": host, port, user and password are right |
| 6 | Home Assistant → Settings → Devices | **CoSTOS** with its entities, within seconds |

Nothing goes out before step 3, and CoSTOS takes no commands over MQTT:
Home Assistant can watch, not switch.

## 2. The entities

| Entity | What | Unit | Notes |
|---|---|---|---|
| `sensor.costos_s1` … `sensor.costos_s5` | S1 collector, S2 store bottom, S3 store top, S4 flow, S5 return | °C | S1 with its offset (Settings → Sensors) |
| `sensor.costos_s6` … `sensor.costos_s10` | S6 to store, S7 to house, S8 house return, S9 cold water, S10 hot water | °C | only the configured ones; an unconfigured sensor is removed |
| `sensor.costos_pump_percent` | Pump speed | % | |
| `sensor.costos_delta_t` | ΔT collector − store | K | |
| `sensor.costos_heat_w` | Heat output into the store | W | 0 while the pump is off; negative when the loop takes heat out |
| `sensor.costos_store_kwh` | Store content | kWh | above 20 °C, from S2, S3 and the store's shape |
| `sensor.costos_heat_kwh` | Heat into the store, total | kWh | `total_increasing`: works in statistics graphs |
| `sensor.costos_pump_kwh` | Pump electricity, total | kWh | `total_increasing`: for the energy dashboard |
| `sensor.costos_pump_hours`, `sensor.costos_pump_starts` | Pump running time, starts | h, — | diagnostic |
| `sensor.costos_alarms` | The active alarms as text | — | diagnostic; empty when none |
| `binary_sensor.costos_pump_on` | Pump running | — | device class running |
| `binary_sensor.costos_alarm` | Any alarm | — | device class problem; **not** the store-maximum notice |
| `binary_sensor.costos_store_max` | Store maximum reached | — | device class heat: the store is full, loading stops until it cools |
| `binary_sensor.costos_inhibit` | Pump inhibited | — | held off until acknowledged on Settings → Alarms |
| `binary_sensor.costos_intervention` | Safety intervention | — | includes the minimum off time, so it flickers on cloudy days; not worth a push |
| `binary_sensor.costos_manual` | Manual mode | — | someone runs or holds the pump by hand |

All of them become **unavailable** when CoSTOS stops or vanishes: the
broker then publishes CoSTOS's last will (`costos/status` → `offline`).

## 3. A dashboard card

Dashboard → Edit → Add card → Manual, and paste:

```yaml
type: vertical-stack
cards:
  - type: conditional
    conditions:
      - condition: state
        entity: binary_sensor.costos_alarm
        state: "on"
    card:
      type: markdown
      content: >-
        ## ⚠️ CoSTOS alarm

        {{ states('sensor.costos_alarms') }}
  - type: entities
    title: Solar
    entities:
      - entity: sensor.costos_s1
        name: Collector
      - entity: sensor.costos_s3
        name: Store top
      - entity: sensor.costos_s2
        name: Store bottom
      - entity: sensor.costos_pump_percent
        name: Pump
      - entity: sensor.costos_heat_w
        name: Heat output
      - entity: sensor.costos_store_kwh
        name: Store content
      - entity: binary_sensor.costos_store_max
        name: Store maximum
      - entity: binary_sensor.costos_manual
        name: Manual mode
  - type: history-graph
    title: Today
    hours_to_show: 24
    entities:
      - entity: sensor.costos_s1
        name: Collector
      - entity: sensor.costos_s3
        name: Store top
      - entity: sensor.costos_s2
        name: Store bottom
  - type: statistics-graph
    title: Heat into the store per day
    chart_type: bar
    period: day
    days_to_show: 14
    stat_types:
      - change
    entities:
      - entity: sensor.costos_heat_kwh
        name: Heat
```

![The card in Home Assistant 2026.2 with the simulator; the alarm banner from an injected test message](img/ha-card.png)

*Store maximum* reads *Normal* or *Hot* (Home Assistant's words for the
`heat` device class). The statistics graph stays empty ("No statistics
found") until Home Assistant has compiled its first hourly statistics,
so up to an hour after the entities first appear.

**Energy dashboard**: `sensor.costos_pump_kwh` can go under *Individual
devices* (the pump's electricity). The heat into the store has no place
there (Home Assistant's solar is electricity); the statistics graph above
shows it per day.

## 4. Automations

Settings → Automations → Create → ⋮ → Edit in YAML, one at a time (or
all in `automations.yaml`). Replace `notify.mobile_app_your_phone` with
your phone's (Developer tools → Actions, search "mobile_app").

```yaml
# Any alarm (sensor fault, no circulation, ΔT too high, circulation at
# night, flow/return swapped), with the text. Not the store-maximum
# notice: a full store is normal on a sunny afternoon.
- id: costos_alarm
  alias: "CoSTOS: alarm"
  triggers:
    - trigger: state
      entity_id: binary_sensor.costos_alarm
      from: "off"
      to: "on"
  actions:
    - action: notify.mobile_app_your_phone
      data:
        title: CoSTOS alarm
        message: "{{ states('sensor.costos_alarms') }}"

# The pump is held off until someone acknowledges (repeated "no
# circulation", for example): the solar loop does nothing until then.
- id: costos_inhibit
  alias: "CoSTOS: pump inhibited"
  triggers:
    - trigger: state
      entity_id: binary_sensor.costos_inhibit
      from: "off"
      to: "on"
  actions:
    - action: notify.mobile_app_your_phone
      data:
        title: CoSTOS pump inhibited
        message: >-
          The pump stays off until the alarm is acknowledged on
          Settings → Alarms ({{ states('sensor.costos_alarms') }}).

# CoSTOS gone for 10 minutes: stopped, crashed, the Pi off or the network
# down. The hardware watchdog has stopped the pump within seconds; this is
# so someone looks.
- id: costos_offline
  alias: "CoSTOS: offline"
  triggers:
    - trigger: state
      entity_id: binary_sensor.costos_pump_on
      to: unavailable
      for: "00:10:00"
  actions:
    - action: notify.mobile_app_your_phone
      data:
        title: CoSTOS offline
        message: CoSTOS hasn't been reachable over MQTT for 10 minutes.

# Manual mode ends by itself (at most 12 h), but a reminder after 2 h
# catches a forgotten test.
- id: costos_manual_reminder
  alias: "CoSTOS: manual mode still on"
  triggers:
    - trigger: state
      entity_id: binary_sensor.costos_manual
      to: "on"
      for: "02:00:00"
  actions:
    - action: notify.mobile_app_your_phone
      data:
        title: CoSTOS manual mode
        message: >-
          The pump has been in manual mode for 2 hours
          ({{ states('sensor.costos_pump_percent') }} % now).
```

`from: "off"` keeps the first two from firing when CoSTOS comes back
from unavailable with an alarm already known.

## 5. How this page was checked

| Check | Result | Rating |
|---|---|---|
| Discovery | One device "CoSTOS" (model "Solar thermal controller", software version), the entity ids in section 2, units and device classes as listed; S6–S10 removed in the simulator, where they aren't configured | 🟢 |
| Values | `sensor.costos_s1` and the rest follow the simulator at the set interval (`every_s`, 5 s in the test) | 🟢 |
| `check_config` with the automations of section 4, unchanged | no error (it reports errors as log lines, so a broken trigger was checked to show up: it did) | 🟢 |
| Each automation triggered (the notify action replaced by a log line; the `for` times shortened to seconds) | alarm and inhibit (an injected state message), manual-mode reminder (real manual mode at 40 %), offline after a clean stop of CoSTOS (`offline` published): each fired once, with its text filled in | 🟢 |
| `from: "off"` | CoSTOS back from unavailable with an alarm already on: the alarm automation did not fire again | 🟢 |
| Found on the way | `alarm` included the store-maximum notice, so an alarm automation would have pushed every sunny afternoon: fixed in CoSTOS (the notice is now `store_max`, its own binary sensor) | 🟢 fixed |
| The card | Saved as a dashboard and opened in Home Assistant's frontend (the screenshot above): banner, values, history graph as intended; the statistics graph empty until the first hourly statistics | 🟢 |
