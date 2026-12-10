//! The narrow interface to the HAT's lines.
//!
//! Everything else in this crate talks to the hardware only through these
//! traits, so the same logic runs on the real HAT ([`crate::linux`]) and on
//! the simulated one ([`crate::sim`]). Each handle owns its lines: the S1
//! thread owns the select lines and the comparator input, the heartbeat
//! thread owns the heartbeat line, and so on. No lock is shared between
//! them, so a slow 1-Wire bus can never delay the heartbeat.

use std::io;
use std::time::Duration;

use costos_core::Duty;
use costos_pt1000::edges::Edge;

/// An output line.
pub trait Output: Send {
    /// Drives the line high (`true`) or low.
    fn set(&mut self, high: bool) -> io::Result<()>;
}

/// An input line.
pub trait Input: Send {
    /// The line's level now.
    fn get(&mut self) -> io::Result<bool>;
}

/// What an edge input saw during one window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capture {
    /// Edges in time order, kernel timestamps (monotonic ns).
    pub edges: Vec<Edge>,
    /// The level at the end of the window: tells "stuck high" from "stuck
    /// low" when there were no edges.
    pub level_high: bool,
}

/// An input with edge timestamps.
pub trait EdgeInput: Send {
    /// Drops edges queued before the call, then collects every edge for
    /// `window`. Blocks for the window (the simulation may return at once).
    fn capture(&mut self, window: Duration) -> io::Result<Capture>;
}

/// A PWM output.
pub trait PwmOut: Send {
    /// Sets frequency and duty (0 % = constantly low, 100 % = constantly
    /// high) and enables the output.
    fn set(&mut self, freq_hz: u32, duty: Duty) -> io::Result<()>;
}

/// Why a 1-Wire sensor gave no value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OneWireError {
    /// Not on any bus (unplugged, wrong ROM ID, a bus down).
    Missing,
    /// The kernel reported an I/O error: a CRC error after its retries,
    /// or no answer.
    Io(String),
}

/// The 1-Wire buses, as the kernel's `w1` driver presents them.
pub trait OneWire: Send {
    /// ROM IDs of the temperature sensors found on all buses
    /// (`28-0123456789ab`).
    fn devices(&mut self) -> io::Result<Vec<String>>;
    /// Starts one conversion on every bus at once ("bulk read"). Returns
    /// `false` if the kernel can't (then every read converts by itself,
    /// 750 ms per sensor).
    fn start_conversion(&mut self) -> io::Result<bool>;
    /// The temperature of one sensor, in m°C, as the kernel reports it.
    fn read_millicelsius(&mut self, rom: &str) -> Result<i32, OneWireError>;
    /// The sensor's 9-byte scratchpad (CRC checked), for the clone check
    /// (`crate::ds18b20`). On Linux it comes from the kernel's `w1_slave`
    /// file, which starts a conversion of its own: about 750 ms per
    /// sensor, so for bring-up and occasional checks, never inside the
    /// control second. Not every implementation has it.
    fn scratchpad(&mut self, rom: &str) -> Result<[u8; 9], OneWireError> {
        let _ = rom;
        Err(OneWireError::Io("scratchpad not available here".into()))
    }
}

/// All of the HAT's lines, each owned by the part of the software that
/// drives it.
pub struct HatLines {
    /// The S1 front end.
    pub s1: S1Lines,
    /// Watchdog heartbeat (GPIO 24).
    pub heartbeat: Box<dyn Output>,
    /// Watchdog readback (GPIO 20, low = on).
    pub wd_readback: Box<dyn Input>,
    /// Pump 1 PWM (GPIO 18).
    pub pwm: Box<dyn PwmOut>,
    /// What leaves the PWM terminal (GPIO 6).
    pub pwm_readback: Box<dyn EdgeInput>,
    /// Relay 1 (GPIO 25).
    pub relay: Box<dyn Output>,
    /// The two 1-Wire buses.
    pub onewire: Box<dyn OneWire>,
}

/// The S1 front end: four select lines and the comparator output.
pub struct S1Lines {
    /// Sensor, 1.0 kΩ, 1.5 kΩ, 2.0 kΩ (GPIO 27, 12, 16, 13).
    pub select: [Box<dyn Output>; 4],
    /// Comparator output (GPIO 22).
    pub duty: Box<dyn EdgeInput>,
}
