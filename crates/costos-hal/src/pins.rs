//! The HAT's lines on the Raspberry Pi (onewire edition, `CoSTOS_HAT_RevB`).
//!
//! Taken from the board's netlist (J1, the 40-pin header), not from the
//! older plan in HAT-1wire.md, which had S1 on a MAX31865 over SPI. GPIO
//! numbers are BCM numbers; on every Pi model the kernel names these lines
//! `GPIOn`, which is how [`crate::linux`] finds them (on the Pi 5 they sit on
//! RP1's chip, not on `gpiochip0`).
//!
//! | GPIO | Pin | Net | Direction | Meaning |
//! |---|---|---|---|---|
//! | 4 | 7 | `1W_A_PI` | 1-Wire (kernel `w1-gpio`) | bus A: S2–S5, used by the control |
//! | 17 | 11 | `1W_B_PI` | 1-Wire (kernel `w1-gpio`) | bus B: S6–S10, measurement only |
//! | 18 | 12 | `PWM1` | hardware PWM | pump 1 signal (non-inverting chain, gated by the watchdog) |
//! | 22 | 15 | `DUTY_IN` | input, both edges | comparator output of the S1 front end (72 Hz pulses) |
//! | 27 | 13 | `PT_SEL` | output | Q1: the Pt1000 sensor into the divider |
//! | 12 | 32 | `REF_LO_SEL` | output | Q2: the 1.0 kΩ reference |
//! | 16 | 36 | `REF_MID_SEL` | output | Q24: the 1.5 kΩ reference |
//! | 13 | 33 | `REF_HI_SEL` | output | Q3: the 2.0 kΩ reference |
//! | 23 | 16 | `FB1` | input | pump 1 feedback (not used yet) |
//! | 24 | 18 | `WD_HB` | output | watchdog heartbeat (software toggle, never hardware PWM) |
//! | 20 | 38 | `WD_RB` | input | watchdog readback: **low = watchdog on** (outputs enabled) |
//! | 6 | 31 | `RB1` | input, both edges | readback of what leaves the PWM terminal: rev B's divider R31 10 kΩ / R32 10 kΩ with a clamp to 3.3 V (D33); the H3 design's transistor readback would be active low |
//! | 25 | 22 | `REL1` | output | relay 1 (switched 5 V, cut by the watchdog) |
//! | 5 | 29 | `REL2_SPARE` | output | relay 2, not fitted |
//!
//! The four select lines switch N-MOSFETs to AGND: high = that resistor
//! is in the divider. Exactly one may be on; none on leaves the divider
//! open (the comparator then stays high).

/// 1-Wire bus A (S2–S5).
pub const ONEWIRE_A: u32 = 4;
/// 1-Wire bus B (S6–S10).
pub const ONEWIRE_B: u32 = 17;
/// Pump 1 PWM.
pub const PWM1: u32 = 18;
/// S1 comparator output.
pub const DUTY_IN: u32 = 22;
/// Select: the Pt1000 sensor.
pub const PT_SEL: u32 = 27;
/// Select: 1.0 kΩ reference.
pub const REF_LO_SEL: u32 = 12;
/// Select: 1.5 kΩ reference.
pub const REF_MID_SEL: u32 = 16;
/// Select: 2.0 kΩ reference.
pub const REF_HI_SEL: u32 = 13;
/// Pump 1 feedback.
pub const FB1: u32 = 23;
/// Watchdog heartbeat.
pub const WD_HB: u32 = 24;
/// Watchdog readback (low = on).
pub const WD_RB: u32 = 20;
/// PWM terminal readback.
pub const RB1: u32 = 6;
/// Relay 1.
pub const REL1: u32 = 25;

/// The kernel's name of a GPIO line on the Raspberry Pi.
#[must_use]
pub fn line_name(gpio: u32) -> String {
    format!("GPIO{gpio}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No line is used twice (a copy-paste slip here would short two
    /// functions together).
    #[test]
    fn lines_are_distinct() {
        let mut all = vec![
            ONEWIRE_A,
            ONEWIRE_B,
            PWM1,
            DUTY_IN,
            PT_SEL,
            REF_LO_SEL,
            REF_MID_SEL,
            REF_HI_SEL,
            FB1,
            WD_HB,
            WD_RB,
            RB1,
            REL1,
        ];
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
        assert_eq!(line_name(22), "GPIO22");
    }
}
