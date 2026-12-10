//! `costos-hal`: the hardware layer for the CoSTOS HAT (ARCHITECTURE 10.2,
//! M4).
//!
//! The control crates (`costos-core`, `costos-safety`, `costos-cycle`) know
//! nothing about pins, buses or Linux. This crate turns the HAT into what
//! they need: readings with their faults, a duty written to the pump, and
//! a heartbeat that keeps the hardware watchdog satisfied only while the
//! control loop is healthy.
//!
//! ```text
//!                    ┌──────────────────── costos-hal ────────────────────┐
//!  GPIO 22 edges ──► │ s1::S1        sensor/reference windows → °C (S1)   │
//!  GPIO 27,12,16,13 ◄│               select lines, break before make      │
//!  1-Wire A/B ─────► │ onewire::OneWireReader  S2–S10 by ROM ID, faults   │
//!  GPIO 24 ◄──────── │ watchdog::Heartbeat   20 Hz, only while cycles OK  │
//!  GPIO 20 ────────► │ watchdog::self_test   measures the real timeout    │
//!  GPIO 18 (PWM) ◄── │ pump::Pump            duty → PWM, readback check   │
//!  GPIO 6 ─────────► │                       (what really leaves the HAT) │
//!                    └────────────────────────────────────────────────────┘
//!         lines come from  linux::open (real HAT)  or  sim::SimHat (tests,
//!                          `costos-bringup --sim`, development without one)
//! ```
//!
//! **Two layers.** [`io`] is the narrow interface to the lines themselves
//! (set an output, read an input, capture edges with kernel timestamps,
//! set a PWM, talk to the 1-Wire buses). Everything above it ([`s1`],
//! [`onewire`], [`watchdog`], [`pump`]) is written against that interface
//! only, so it runs unchanged on the real HAT ([`linux`]) and on the
//! simulated one ([`sim`]), and the tests exercise exactly the code that
//! later runs on the Pi.
//!
//! **Which board.** The onewire edition as ordered (HAT-development D31,
//! files `CoSTOS_HAT_RevB`): S1 is a Pt1000 measured by the discrete ramp
//! front end (`costos-pt1000`), S2–S10 are DS18B20 on two 1-Wire buses.
//! The pin map is in [`pins`].

pub mod ds18b20;
pub mod io;
pub mod linux;
pub mod onewire;
pub mod pins;
pub mod pump;
pub mod s1;
pub mod sim;
pub mod watchdog;
