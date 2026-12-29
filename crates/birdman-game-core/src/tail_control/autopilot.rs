//! Analyzer elevator-autopilot template: a cascade law whose outer
//! speed/flare loop produces a low-passed pitch command and whose inner
//! attitude/rate loop, trim feedforward and alpha-guard floor produce the
//! elevator incidence demand. The law moves only the tail surfaces; it
//! never demands a pilot (centre-of-gravity) position. The trim
//! feedforward observes the current pilot position, so a pilot who moves
//! is compensated by the elevator instead of being assumed fixed.
//!
//! The observation feeding this template is the true simulated state
//! (see `TrueStateTailObservation`); no sensor noise, bias, delay or
//! estimator is modelled here. The protection package (alpha guard,
//! speed floor, elevator-reversal FDI) is JSON-selectable through
//! `AnalyzerAutopilotProtection`: the default is the legacy
//! true-state behaviour (guard and floor on, FDI off, because a
//! reversal fault and sensor error do not exist in the bundled
//! path), while a sensor-observation document can enable the FDI
//! gate with the analyzer evidence-floor/window/phase parameters.
//! The law moves only the tail surfaces in either configuration;
//! the pilot position (centre of gravity) is always pilot-operated.

use super::TailControlError;

/// Commanded-speed schedule parameters of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotSchedule {
    /// Target (best-glide reference) airspeed in m/s.
    pub target_speed_mps: f64,
    /// Cruise commanded-speed offset above the target speed in m/s.
    pub cruise_offset_mps: f64,
    /// Cruise commanded-speed increase per m/s of headwind.
    pub headwind_gain: f64,
    /// Upper bound of the headwind-corrected cruise commanded speed in m/s.
    pub cruise_speed_cap_mps: f64,
    /// Commanded-speed low-pass time constant above the flare band in seconds.
    pub commanded_speed_tau_seconds: f64,
    /// Commanded-speed low-pass time constant inside the flare band in seconds.
    pub flare_commanded_speed_tau_seconds: f64,
}

/// Outer speed/flare loop parameters producing the pitch command.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotOuterLoop {
    /// Pitch-command change per m/s of commanded-minus-observed speed error.
    pub speed_pitch_gain_rad_per_mps: f64,
    /// Pitch-command change per m/s of sink excess over the flare sink command.
    pub sink_pitch_gain_rad_per_mps: f64,
    /// Pitch-command low-pass time constant in seconds.
    pub pitch_command_tau_seconds: f64,
    /// Inclusive pitch-command interval in radians.
    pub pitch_command_bounds_rad: [f64; 2],
    /// Cruise-band airspeed floor in m/s for stall protection.
    pub speed_floor_mps: f64,
    /// Pitch-command reduction per m/s below the speed floor.
    pub speed_floor_gain_rad_per_mps: f64,
    /// Pitch-command change per m/s^2 of filtered airspeed rate
    /// (analyzer `ap-kdv`); zero disables the term.
    pub speed_derivative_pitch_gain_rad_per_mps2: f64,
    /// Airspeed-rate filter time constant in seconds.
    pub speed_derivative_tau_seconds: f64,
    /// Pitch-command change per m/s of energy-height-rate error
    /// (analyzer `ap-energy-k`); zero disables the term.
    pub energy_rate_gain_rad_per_mps: f64,
    /// Commanded energy-height decay rate in m/s, positive downward.
    pub energy_sink_command_mps: f64,
    /// Energy-height-rate filter time constant in seconds.
    pub energy_rate_tau_seconds: f64,
    /// MacCready speed-to-fly gain: cruise-speed increase per m/s of
    /// sustained excess energy decay (analyzer `ap-maccready-k`);
    /// zero disables the term.
    pub maccready_gain: f64,
    /// Excess-decay averaging time constant in seconds.
    pub maccready_tau_seconds: f64,
    /// Cruise-speed increase cap in m/s.
    pub maccready_cap_mps: f64,
    /// Altitude band in metres over which the MacCready term fades in
    /// above the flare neighbourhood.
    pub maccready_fade_m: f64,
}

/// Inner attitude/rate loop parameters producing elevator incidence.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotInnerLoop {
    /// Pitch-attitude gain, incidence radians per radian of pitch error.
    pub pitch_gain: f64,
    /// Pitch-rate damping, incidence radians per rad/s.
    pub pitch_rate_gain: f64,
    /// Exponential-decay reference rate in 1/s; zero selects the
    /// attitude/rate form `pitch_gain * (pitch - command) + pitch_rate_gain * q`.
    pub exp_decay_lambda_per_second: f64,
    /// Pitch-command rate feedforward weight in the exponential-decay form.
    pub exp_command_feedforward: f64,
    /// Pitch-command rate low-pass time constant in seconds.
    pub pitch_command_rate_tau_seconds: f64,
    /// Elevator command slew limit inside the controller in rad/s.
    pub command_slew_rad_per_second: f64,
    /// Elevator demand clamp magnitude in radians, inside the structural stop.
    pub elevator_limit_rad: f64,
    /// Slew ceiling in rad/s reached under a large pitch excursion
    /// (analyzer `ap-slew-relax-max`); zero keeps the fixed slew.
    pub slew_relax_max_rad_per_second: f64,
    /// Extra pitch-attitude gain under a nose-down attitude error
    /// (analyzer `ap-ktheta-nosedown`); zero disables the term.
    pub nosedown_pitch_gain_extra: f64,
    /// Restrict the nose-down extra gain to the launch window.
    pub nosedown_launch_only: bool,
    /// Launch-window fade duration in seconds.
    pub launch_fade_seconds: f64,
}

/// Trim feedforward and trim-integral parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotTrim {
    /// Elevator incidence per metre of trim-minus-current pilot position.
    pub feedforward_rad_per_m: f64,
    /// Trim-integral rate, incidence radians per (m/s) per second of speed error.
    pub integral_rad_per_mps_second: f64,
    /// Trim-integral clamp magnitude in incidence radians.
    pub integral_limit_rad: f64,
    /// Altitude margin above the flare start where trim integration is active.
    pub integral_altitude_margin_m: f64,
    /// Speed-error gate magnitude for trim integration in m/s.
    pub integral_speed_error_gate_mps: f64,
    /// Disturbance-observer clamp magnitude in incidence radians
    /// (analyzer `ap-dob-limit`); zero keeps the trim integral. When
    /// positive, the same state is the disturbance estimate with the
    /// wider clamp, faster rate and wider gates below, so a large
    /// unknown centre-of-gravity offset is absorbed instead of
    /// presenting as a permanent speed error.
    pub disturbance_limit_rad: f64,
    /// Disturbance-estimate rate per (m/s) per second of speed error.
    pub disturbance_rate_rad_per_mps_second: f64,
    /// Slew ceiling in rad/s reached as the disturbance estimate grows
    /// past the trim-integral clamp.
    pub disturbance_slew_max_rad_per_second: f64,
}

/// Flare schedule and flare phase-machine parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotFlare {
    /// Commanded airspeed at contact in m/s.
    pub speed_mps: f64,
    /// Exponential sink-command coefficient in 1/s toward the floor altitude.
    pub sink_rate_gain_per_second: f64,
    /// Flare floor altitude in metres.
    pub floor_altitude_m: f64,
    /// Altitude in metres where the flare schedule starts.
    pub start_altitude_m: f64,
    /// Contact altitude in metres, the lower end of the flare speed ramp.
    pub contact_altitude_m: f64,
    /// Entry lead-in band height above the flare start in metres.
    pub entry_band_m: f64,
    /// Hysteresis above the entry band before re-entry re-arms capture, in metres.
    pub reentry_hysteresis_m: f64,
    /// Representative cruise-sink averaging time constant in seconds.
    pub representative_sink_tau_seconds: f64,
    /// Sink-command ceiling in m/s.
    pub sink_command_max_mps: f64,
    /// Hold the minimum filtered altitude as the flare-schedule
    /// reference, so a balloon does not reopen the flare schedule
    /// (analyzer monotone flare reference).
    pub monotone_reference: bool,
    /// Monotone-reference altitude filter time constant in seconds.
    pub monotone_reference_tau_seconds: f64,
    /// Pitch-command filter time constant inside the flare band in
    /// seconds; zero keeps the outer-loop time constant throughout.
    pub pitch_command_tau_seconds: f64,
}

/// Alpha-guard floor parameters of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotAlphaGuard {
    /// Datum angle of attack threshold in radians.
    pub threshold_rad: f64,
    /// Elevator floor gain, incidence radians per radian beyond the threshold.
    pub floor_gain: f64,
    /// Guard-floor cap in incidence radians (analyzer
    /// `ap-guard-floor-cap`); zero keeps the elevator limit as the cap.
    pub floor_cap_rad: f64,
    /// Pitch floor in radians below which the guard fades out
    /// (analyzer `ap-guard-pitch-floor`); -1 disables the fade.
    pub pitch_floor_rad: f64,
    /// Launch-window pitch floor in radians, blended to
    /// `pitch_floor_rad` over the launch fade; -1 keeps one floor.
    pub pitch_floor_launch_rad: f64,
}

/// Elevator-reversal fault detection (FDI) gate parameters, mirroring
/// the analyzer detector gate vocabulary: evidence is only counted
/// after `evidence_floor_seconds`, only inside `window_seconds`,
/// `phase_mode` 2 additionally requires the pitch error and the
/// elevator demand to agree in sign (phase consistency), and
/// `hold_aware_jump` keeps accumulated evidence across demand holds
/// instead of decaying it. Detection latches and flips the inner-loop
/// demand sign around the trim feedforward. This is a template-level
/// gate with the analyzer parameters, not the analyzer correlation
/// detector itself; its in-game efficacy is unverified.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerReversalFdi {
    /// Whether reversal detection runs at all.
    pub enabled: bool,
    /// Seconds after flight start before evidence counts.
    pub evidence_floor_seconds: f64,
    /// Seconds after flight start after which no new detection latches.
    pub window_seconds: f64,
    /// 0 = sign evidence only, 2 = phase-consistent evidence.
    pub phase_mode: u8,
    /// Keep evidence across small-demand holds instead of decaying it.
    pub hold_aware_jump: bool,
    /// Minimum inner-demand variance (rad^2, exponentially weighted)
    /// required before evidence counts (analyzer var4 = 4e-4); zero
    /// disables the variance floor, the legacy behaviour. A nearly
    /// constant demand carries no reversal information, so the CG
    /// damper lineage prices this floor against false detection.
    pub min_demand_variance_rad2: f64,
}

impl AnalyzerReversalFdi {
    /// Legacy true-state configuration: detection off.
    pub const DISABLED: Self = Self {
        enabled: false,
        evidence_floor_seconds: 0.2,
        window_seconds: 2.7,
        phase_mode: 2,
        hold_aware_jump: true,
        min_demand_variance_rad2: 0.0,
    };
}

/// JSON-selectable protection package of the analyzer autopilot.
/// `LEGACY` is the established true-state behaviour and the document
/// default when the protection block is omitted, so every existing
/// controller document keeps its exact behaviour.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotProtection {
    /// Apply the alpha-guard elevator floor.
    pub alpha_guard_enabled: bool,
    /// Apply the cruise-band speed-floor pitch-command reduction.
    pub speed_floor_enabled: bool,
    /// Elevator-reversal fault detection gate.
    pub reversal_fdi: AnalyzerReversalFdi,
}

impl AnalyzerAutopilotProtection {
    /// Established behaviour: guard and floor on, FDI off.
    pub const LEGACY: Self = Self {
        alpha_guard_enabled: true,
        speed_floor_enabled: true,
        reversal_fdi: AnalyzerReversalFdi::DISABLED,
    };
}

impl Default for AnalyzerAutopilotProtection {
    fn default() -> Self {
        Self::LEGACY
    }
}

/// Complete analyzer-autopilot parameter set, resolved from the controller
/// document. Every value is document-owned; the aircraft-derived trim table
/// is resolved separately into the controller reference.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotParams {
    /// Commanded-speed schedule.
    pub schedule: AnalyzerAutopilotSchedule,
    /// Outer speed/flare loop.
    pub outer: AnalyzerAutopilotOuterLoop,
    /// Inner attitude/rate loop.
    pub inner: AnalyzerAutopilotInnerLoop,
    /// Trim feedforward and integral.
    pub trim: AnalyzerAutopilotTrim,
    /// Flare schedule and phase machine.
    pub flare: AnalyzerAutopilotFlare,
    /// Alpha-guard floor.
    pub alpha_guard: AnalyzerAutopilotAlphaGuard,
    /// Selectable protection package; legacy by default.
    pub protection: AnalyzerAutopilotProtection,
}

impl AnalyzerAutopilotParams {
    pub(super) fn validate(self) -> Result<(), TailControlError> {
        let values = [
            self.schedule.target_speed_mps,
            self.schedule.cruise_offset_mps,
            self.schedule.headwind_gain,
            self.schedule.cruise_speed_cap_mps,
            self.schedule.commanded_speed_tau_seconds,
            self.schedule.flare_commanded_speed_tau_seconds,
            self.outer.speed_pitch_gain_rad_per_mps,
            self.outer.sink_pitch_gain_rad_per_mps,
            self.outer.pitch_command_tau_seconds,
            self.outer.pitch_command_bounds_rad[0],
            self.outer.pitch_command_bounds_rad[1],
            self.outer.speed_floor_mps,
            self.outer.speed_floor_gain_rad_per_mps,
            self.inner.pitch_gain,
            self.inner.pitch_rate_gain,
            self.inner.exp_decay_lambda_per_second,
            self.inner.exp_command_feedforward,
            self.inner.pitch_command_rate_tau_seconds,
            self.inner.command_slew_rad_per_second,
            self.inner.elevator_limit_rad,
            self.trim.feedforward_rad_per_m,
            self.trim.integral_rad_per_mps_second,
            self.trim.integral_limit_rad,
            self.trim.integral_altitude_margin_m,
            self.trim.integral_speed_error_gate_mps,
            self.flare.speed_mps,
            self.flare.sink_rate_gain_per_second,
            self.flare.floor_altitude_m,
            self.flare.start_altitude_m,
            self.flare.contact_altitude_m,
            self.flare.entry_band_m,
            self.flare.reentry_hysteresis_m,
            self.flare.representative_sink_tau_seconds,
            self.flare.sink_command_max_mps,
            self.alpha_guard.threshold_rad,
            self.alpha_guard.floor_gain,
            self.outer.speed_derivative_pitch_gain_rad_per_mps2,
            self.outer.speed_derivative_tau_seconds,
            self.outer.energy_rate_gain_rad_per_mps,
            self.outer.energy_sink_command_mps,
            self.outer.energy_rate_tau_seconds,
            self.outer.maccready_gain,
            self.outer.maccready_tau_seconds,
            self.outer.maccready_cap_mps,
            self.outer.maccready_fade_m,
            self.inner.slew_relax_max_rad_per_second,
            self.inner.nosedown_pitch_gain_extra,
            self.inner.launch_fade_seconds,
            self.trim.disturbance_limit_rad,
            self.trim.disturbance_rate_rad_per_mps_second,
            self.trim.disturbance_slew_max_rad_per_second,
            self.flare.monotone_reference_tau_seconds,
            self.flare.pitch_command_tau_seconds,
            self.alpha_guard.floor_cap_rad,
            self.alpha_guard.pitch_floor_rad,
            self.alpha_guard.pitch_floor_launch_rad,
            self.protection.reversal_fdi.evidence_floor_seconds,
            self.protection.reversal_fdi.window_seconds,
            self.protection.reversal_fdi.min_demand_variance_rad2,
        ];
        if !values.into_iter().all(f64::is_finite) {
            return Err(TailControlError::NonFinite);
        }
        let nonnegative = [
            self.schedule.headwind_gain,
            self.outer.speed_pitch_gain_rad_per_mps,
            self.outer.sink_pitch_gain_rad_per_mps,
            self.outer.speed_floor_gain_rad_per_mps,
            self.inner.pitch_gain,
            self.inner.pitch_rate_gain,
            self.inner.exp_decay_lambda_per_second,
            self.trim.feedforward_rad_per_m,
            self.trim.integral_rad_per_mps_second,
            self.trim.integral_limit_rad,
            self.trim.integral_altitude_margin_m,
            self.trim.integral_speed_error_gate_mps,
            self.flare.sink_rate_gain_per_second,
            self.flare.floor_altitude_m,
            self.flare.reentry_hysteresis_m,
            self.alpha_guard.floor_gain,
            self.outer.energy_rate_gain_rad_per_mps,
            self.outer.energy_sink_command_mps,
            self.outer.maccready_gain,
            self.outer.maccready_cap_mps,
            self.inner.slew_relax_max_rad_per_second,
            self.inner.nosedown_pitch_gain_extra,
            self.trim.disturbance_limit_rad,
            self.trim.disturbance_rate_rad_per_mps_second,
            self.trim.disturbance_slew_max_rad_per_second,
            self.flare.pitch_command_tau_seconds,
            self.alpha_guard.floor_cap_rad,
        ];
        let positive = [
            self.schedule.target_speed_mps,
            self.schedule.cruise_speed_cap_mps,
            self.schedule.commanded_speed_tau_seconds,
            self.schedule.flare_commanded_speed_tau_seconds,
            self.outer.pitch_command_tau_seconds,
            self.outer.speed_floor_mps,
            self.inner.pitch_command_rate_tau_seconds,
            self.inner.command_slew_rad_per_second,
            self.inner.elevator_limit_rad,
            self.flare.speed_mps,
            self.flare.start_altitude_m,
            self.flare.entry_band_m,
            self.flare.representative_sink_tau_seconds,
            self.flare.sink_command_max_mps,
            self.outer.speed_derivative_tau_seconds,
            self.outer.energy_rate_tau_seconds,
            self.outer.maccready_tau_seconds,
            self.outer.maccready_fade_m,
            self.inner.launch_fade_seconds,
            self.flare.monotone_reference_tau_seconds,
        ];
        if nonnegative.into_iter().any(|value| value < 0.0)
            || positive.into_iter().any(|value| value <= 0.0)
            || self.schedule.target_speed_mps + self.schedule.cruise_offset_mps <= 0.0
            || self.outer.pitch_command_bounds_rad[0] >= self.outer.pitch_command_bounds_rad[1]
            || !(0.0..=2.0).contains(&self.inner.exp_command_feedforward)
            || self.inner.elevator_limit_rad > core::f64::consts::PI
            || self.flare.contact_altitude_m < 0.0
            || self.flare.contact_altitude_m >= self.flare.start_altitude_m
            || self.alpha_guard.floor_cap_rad > self.inner.elevator_limit_rad
            || self.trim.disturbance_limit_rad > self.inner.elevator_limit_rad
            || !(-1.0..=core::f64::consts::FRAC_PI_2).contains(&self.alpha_guard.pitch_floor_rad)
            || !(-1.0..=core::f64::consts::FRAC_PI_2)
                .contains(&self.alpha_guard.pitch_floor_launch_rad)
            || self.protection.reversal_fdi.evidence_floor_seconds < 0.0
            || self.protection.reversal_fdi.window_seconds <= 0.0
            || self.protection.reversal_fdi.evidence_floor_seconds
                >= self.protection.reversal_fdi.window_seconds
            || self.protection.reversal_fdi.phase_mode > 2
            || self.protection.reversal_fdi.min_demand_variance_rad2 < 0.0
        {
            return Err(TailControlError::InvalidController);
        }
        Ok(())
    }

    /// Headwind-corrected cruise commanded speed in m/s. The correction is
    /// one-sided: a tailwind does not slow the cruise command, and the
    /// corrected speed saturates at the schedule cap.
    pub fn cruise_commanded_speed_mps(self, headwind_mps: f64) -> f64 {
        let cruise = self.schedule.target_speed_mps + self.schedule.cruise_offset_mps;
        let correction = (self.schedule.headwind_gain * headwind_mps)
            .clamp(0.0, (self.schedule.cruise_speed_cap_mps - cruise).max(0.0));
        cruise + correction
    }

    fn commanded_speed_mps(self, altitude_m: f64, headwind_mps: f64) -> f64 {
        let cruise = self.cruise_commanded_speed_mps(headwind_mps);
        let start = self.flare.start_altitude_m;
        if altitude_m >= start {
            cruise
        } else {
            let fraction = ((altitude_m - self.flare.contact_altitude_m)
                / (start - self.flare.contact_altitude_m))
                .clamp(0.0, 1.0);
            let ease_out = fraction * (2.0 - fraction);
            self.flare.speed_mps + ease_out * (cruise - self.flare.speed_mps)
        }
    }
}

/// Rudder heading-hold parameters paired with the analyzer autopilot:
/// `rudder = clamp(-heading_gain * heading_error + yaw_rate_gain * r)`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerHeadingHoldParams {
    /// Rudder incidence per radian of target-minus-observed heading error.
    pub heading_gain: f64,
    /// Rudder incidence per rad/s of observed body yaw rate.
    pub yaw_rate_gain: f64,
    /// Rudder demand clamp magnitude in radians.
    pub rudder_limit_rad: f64,
    /// Rudder-demand low-pass time constant in seconds (analyzer
    /// `ap-rudder-tau`); zero passes the demand through.
    pub rudder_tau_seconds: f64,
}

impl AnalyzerHeadingHoldParams {
    pub(super) fn validate(self) -> Result<(), TailControlError> {
        if ![
            self.heading_gain,
            self.yaw_rate_gain,
            self.rudder_limit_rad,
            self.rudder_tau_seconds,
        ]
        .into_iter()
        .all(f64::is_finite)
        {
            return Err(TailControlError::NonFinite);
        }
        if self.heading_gain < 0.0
            || self.yaw_rate_gain < 0.0
            || self.rudder_tau_seconds < 0.0
            || self.rudder_limit_rad <= 0.0
            || self.rudder_limit_rad > core::f64::consts::PI
        {
            return Err(TailControlError::InvalidController);
        }
        Ok(())
    }
}

/// One aircraft-derived trim row: commanded speed, the pilot position that
/// trims the aircraft at that speed with neutral tail, and the trim pitch.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotTrimPoint {
    /// Commanded airspeed in m/s.
    pub speed_mps: f64,
    /// Trim pilot position relative to the datum in metres.
    pub pilot_position_m: f64,
    /// Trim pitch in radians, positive nose-up.
    pub pitch_rad: f64,
}

/// Fixed-size aircraft trim table resolved at preparation from the selected
/// aircraft; the controller document never carries aircraft trim values.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotTrimTable {
    points: [AnalyzerAutopilotTrimPoint; 8],
    len: usize,
}

impl AnalyzerAutopilotTrimTable {
    /// Validates two to eight finite rows with strictly increasing
    /// positive speeds. Speeds whose trim does not solve for the selected
    /// aircraft are omitted by the caller, as in the analyzer table.
    pub fn try_new(points: &[AnalyzerAutopilotTrimPoint]) -> Result<Self, TailControlError> {
        if !(2..=8).contains(&points.len()) {
            return Err(TailControlError::InvalidController);
        }
        for point in points.iter().copied() {
            if ![point.speed_mps, point.pilot_position_m, point.pitch_rad]
                .into_iter()
                .all(f64::is_finite)
            {
                return Err(TailControlError::NonFinite);
            }
            if point.speed_mps <= 0.0 || point.pitch_rad.abs() >= core::f64::consts::FRAC_PI_2 {
                return Err(TailControlError::InvalidController);
            }
        }
        if points
            .windows(2)
            .any(|pair| pair[0].speed_mps >= pair[1].speed_mps)
        {
            return Err(TailControlError::InvalidController);
        }
        let mut stored = [AnalyzerAutopilotTrimPoint {
            speed_mps: 0.0,
            pilot_position_m: 0.0,
            pitch_rad: 0.0,
        }; 8];
        stored[..points.len()].copy_from_slice(points);
        Ok(Self {
            points: stored,
            len: points.len(),
        })
    }

    /// Trim rows in increasing commanded-speed order.
    pub fn points(&self) -> &[AnalyzerAutopilotTrimPoint] {
        &self.points[..self.len]
    }

    /// Linearly interpolated trim pilot position and pitch at a commanded
    /// speed, clamped to the table ends outside the tabulated range.
    pub fn trim_at(self, speed_mps: f64) -> (f64, f64) {
        let points = self.points();
        if speed_mps <= points[0].speed_mps {
            return (points[0].pilot_position_m, points[0].pitch_rad);
        }
        for pair in points.windows(2) {
            let (lower, upper) = (pair[0], pair[1]);
            if speed_mps <= upper.speed_mps {
                let fraction = (speed_mps - lower.speed_mps) / (upper.speed_mps - lower.speed_mps);
                return (
                    lower.pilot_position_m
                        + fraction * (upper.pilot_position_m - lower.pilot_position_m),
                    lower.pitch_rad + fraction * (upper.pitch_rad - lower.pitch_rad),
                );
            }
        }
        let last = points[points.len() - 1];
        (last.pilot_position_m, last.pitch_rad)
    }
}

/// Headwind component in m/s opposing travel along a heading: the wind
/// velocity (ground velocity minus air velocity, NED) projected onto the
/// launch direction and negated. A wind blowing from ahead of the launch
/// heading is positive at every heading, including 315 degrees.
pub fn headwind_along_heading_mps(
    wind_north_mps: f64,
    wind_east_mps: f64,
    heading_rad: f64,
) -> f64 {
    -(wind_north_mps * libm::cos(heading_rad) + wind_east_mps * libm::sin(heading_rad))
}

/// Flare phase of one flight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
enum FlarePhase {
    /// Above the flare entry band; representative sink is being tracked.
    #[default]
    Cruise,
    /// Inside the entry lead-in band above the flare start.
    FlareEntry,
    /// Below the flare start altitude.
    Flare,
    /// At or below the contact altitude.
    Contact,
}

/// Accepted analyzer-autopilot memory carried with the physical flight state.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotMemory {
    pitch_command_rad: Option<f64>,
    ramped_commanded_speed_mps: Option<f64>,
    flare_phase: FlarePhase,
    representative_sink_mps: Option<f64>,
    entry_sink_cap_mps: Option<f64>,
    trim_integral_rad: f64,
    previous_elevator_rad: f64,
    elevator_saturated_high: bool,
    elevator_saturated_low: bool,
    previous_pitch_command_rad: Option<f64>,
    pitch_command_rate_rad_per_second: f64,
    elapsed_seconds: f64,
    filtered_altitude_m: Option<f64>,
    flare_reference_altitude_m: Option<f64>,
    previous_airspeed_mps: Option<f64>,
    airspeed_rate_mps2: f64,
    previous_energy_height_m: Option<f64>,
    energy_rate_mps: f64,
    maccready_excess_mps: f64,
    fdi_evidence_seconds: f64,
    fdi_detected: bool,
    fdi_previous_pitch_rate_rad_per_second: Option<f64>,
    fdi_filtered_pitch_accel_rad_per_second2: f64,
    fdi_demand_mean_rad: f64,
    fdi_demand_variance_rad2: f64,
    fdi_demand_initialized: bool,
}

impl Default for AnalyzerAutopilotMemory {
    fn default() -> Self {
        Self::INITIAL
    }
}

impl AnalyzerAutopilotMemory {
    pub(super) const INITIAL: Self = Self {
        pitch_command_rad: None,
        ramped_commanded_speed_mps: None,
        flare_phase: FlarePhase::Cruise,
        representative_sink_mps: None,
        entry_sink_cap_mps: None,
        trim_integral_rad: 0.0,
        previous_elevator_rad: 0.0,
        elevator_saturated_high: false,
        elevator_saturated_low: false,
        previous_pitch_command_rad: None,
        pitch_command_rate_rad_per_second: 0.0,
        elapsed_seconds: 0.0,
        filtered_altitude_m: None,
        flare_reference_altitude_m: None,
        previous_airspeed_mps: None,
        airspeed_rate_mps2: 0.0,
        previous_energy_height_m: None,
        energy_rate_mps: 0.0,
        maccready_excess_mps: 0.0,
        fdi_evidence_seconds: 0.0,
        fdi_detected: false,
        fdi_previous_pitch_rate_rad_per_second: None,
        fdi_filtered_pitch_accel_rad_per_second2: 0.0,
        fdi_demand_mean_rad: 0.0,
        fdi_demand_variance_rad2: 0.0,
        fdi_demand_initialized: false,
    };

    /// Previous elevator command held by the internal command slew limit.
    pub const fn previous_elevator_rad(self) -> f64 {
        self.previous_elevator_rad
    }

    /// Whether the reversal FDI has latched a detection.
    pub const fn reversal_detected(self) -> bool {
        self.fdi_detected
    }

    fn in_flare(self) -> bool {
        matches!(
            self.flare_phase,
            FlarePhase::FlareEntry | FlarePhase::Flare | FlarePhase::Contact
        )
    }

    fn update_flare(
        &mut self,
        params: AnalyzerAutopilotFlare,
        altitude_m: f64,
        sink_mps: f64,
        dt_seconds: f64,
    ) {
        if altitude_m <= params.contact_altitude_m {
            self.flare_phase = FlarePhase::Contact;
            return;
        }
        let entry_top_m = params.start_altitude_m + params.entry_band_m;
        match self.flare_phase {
            FlarePhase::Cruise => {
                let representative = self.representative_sink_mps.get_or_insert(sink_mps);
                let alpha = dt_seconds / (params.representative_sink_tau_seconds + dt_seconds);
                *representative += alpha * (sink_mps - *representative);
                if altitude_m < entry_top_m {
                    let representative = self.representative_sink_mps.unwrap_or(0.0);
                    self.entry_sink_cap_mps = Some(if representative > 0.05 {
                        representative.min(params.sink_command_max_mps)
                    } else {
                        params.sink_command_max_mps
                    });
                    self.flare_phase = if altitude_m < params.start_altitude_m {
                        FlarePhase::Flare
                    } else {
                        FlarePhase::FlareEntry
                    };
                }
            }
            FlarePhase::FlareEntry | FlarePhase::Flare => {
                if altitude_m > entry_top_m + params.reentry_hysteresis_m {
                    self.flare_phase = FlarePhase::Cruise;
                    self.entry_sink_cap_mps = None;
                    self.representative_sink_mps = Some(sink_mps);
                } else {
                    self.flare_phase = if altitude_m < params.start_altitude_m {
                        FlarePhase::Flare
                    } else {
                        FlarePhase::FlareEntry
                    };
                }
            }
            FlarePhase::Contact => {
                if altitude_m > params.contact_altitude_m + 0.10 {
                    self.flare_phase = if altitude_m < params.start_altitude_m {
                        FlarePhase::Flare
                    } else if altitude_m < entry_top_m {
                        FlarePhase::FlareEntry
                    } else {
                        FlarePhase::Cruise
                    };
                    if self.flare_phase == FlarePhase::Cruise {
                        self.entry_sink_cap_mps = None;
                        self.representative_sink_mps = Some(sink_mps);
                    }
                }
            }
        }
    }
}

/// True-state inputs of one analyzer-autopilot evaluation.
#[derive(Clone, Copy, Debug)]
pub(super) struct AnalyzerAutopilotInput {
    pub pitch_rad: f64,
    pub pitch_rate_rad_per_second: f64,
    pub airspeed_mps: f64,
    pub altitude_m: f64,
    pub sink_mps: f64,
    pub pilot_position_m: f64,
    pub headwind_mps: f64,
    pub alpha_rad: Option<f64>,
}

/// Evaluates one analyzer-autopilot step, returning the elevator incidence
/// demand and the candidate memory awaiting physical-interval admission.
pub(super) fn evaluate_analyzer_autopilot(
    params: AnalyzerAutopilotParams,
    trim_table: AnalyzerAutopilotTrimTable,
    memory: AnalyzerAutopilotMemory,
    input: AnalyzerAutopilotInput,
    dt_seconds: f64,
) -> (f64, AnalyzerAutopilotMemory) {
    let mut next = memory;
    // Monotone flare reference (optional): low-pass the altitude so a
    // spike does not latch the reference, then hold its minimum-so-far
    // inside the flare band as the schedule reference altitude.
    let filtered_altitude = next.filtered_altitude_m.get_or_insert(input.altitude_m);
    *filtered_altitude += dt_seconds / (params.flare.monotone_reference_tau_seconds + dt_seconds)
        * (input.altitude_m - *filtered_altitude);
    let filtered_altitude_m = *filtered_altitude;
    let schedule_altitude_m = if params.flare.monotone_reference
        && input.altitude_m < params.flare.start_altitude_m + params.flare.entry_band_m
    {
        let reference = next
            .flare_reference_altitude_m
            .get_or_insert(filtered_altitude_m);
        *reference = reference.min(filtered_altitude_m);
        *reference
    } else {
        input.altitude_m
    };
    let mut scheduled_speed = params.commanded_speed_mps(schedule_altitude_m, input.headwind_mps);
    // MacCready speed-to-fly: sustained excess energy decay (downdraft)
    // raises the cruise command, faded in above the flare
    // neighbourhood so speeding up low does not dive the remaining
    // height away. The flare schedule is untouched.
    if params.outer.maccready_gain > 0.0 && schedule_altitude_m >= params.flare.start_altitude_m {
        let weight = ((schedule_altitude_m - (params.flare.start_altitude_m + 2.0))
            / params.outer.maccready_fade_m)
            .clamp(0.0, 1.0);
        scheduled_speed += weight
            * (params.outer.maccready_gain * next.maccready_excess_mps.clamp(0.0, 2.0))
                .min(params.outer.maccready_cap_mps);
    }
    let tau_seconds = if input.altitude_m >= params.flare.start_altitude_m {
        params.schedule.commanded_speed_tau_seconds
    } else {
        params.schedule.flare_commanded_speed_tau_seconds
    };
    let ramped = next
        .ramped_commanded_speed_mps
        .get_or_insert(input.airspeed_mps);
    *ramped += dt_seconds / (tau_seconds + dt_seconds) * (scheduled_speed - *ramped);
    let commanded_speed = *ramped;
    let (trim_pilot_position_m, trim_pitch_rad) = trim_table.trim_at(commanded_speed);
    let speed_error = commanded_speed - input.airspeed_mps;
    // Filtered airspeed rate for derivative damping; the filter keeps
    // observation steps out of the pitch command.
    if let Some(previous) = next.previous_airspeed_mps {
        let raw_rate = (input.airspeed_mps - previous) / dt_seconds;
        next.airspeed_rate_mps2 += dt_seconds
            / (params.outer.speed_derivative_tau_seconds + dt_seconds)
            * (raw_rate - next.airspeed_rate_mps2);
    }
    next.previous_airspeed_mps = Some(input.airspeed_mps);
    // Energy-height rate, filtered, and its slow excess-decay estimate
    // for speed-to-fly. The excess estimate freezes outside the cruise
    // band so the flare's own energy decay does not feed it.
    let energy_height_m =
        input.altitude_m + input.airspeed_mps * input.airspeed_mps / (2.0 * 9.80665);
    if let Some(previous) = next.previous_energy_height_m {
        let raw_rate = (energy_height_m - previous) / dt_seconds;
        next.energy_rate_mps += dt_seconds / (params.outer.energy_rate_tau_seconds + dt_seconds)
            * (raw_rate - next.energy_rate_mps);
    } else {
        next.energy_rate_mps = -params.outer.energy_sink_command_mps;
    }
    next.previous_energy_height_m = Some(energy_height_m);
    if input.altitude_m > params.flare.start_altitude_m + 1.0 && next.elapsed_seconds > 2.0 {
        let excess = -next.energy_rate_mps - params.outer.energy_sink_command_mps;
        next.maccready_excess_mps += dt_seconds / (params.outer.maccready_tau_seconds + dt_seconds)
            * (excess - next.maccready_excess_mps);
    }

    next.update_flare(params.flare, input.altitude_m, input.sink_mps, dt_seconds);
    let in_flare = next.in_flare();

    let mut pitch_command_raw = trim_pitch_rad
        - params.outer.speed_pitch_gain_rad_per_mps * speed_error
        + params.outer.speed_derivative_pitch_gain_rad_per_mps2 * next.airspeed_rate_mps2
        - params.outer.energy_rate_gain_rad_per_mps
            * (next.energy_rate_mps + params.outer.energy_sink_command_mps);
    if in_flare {
        let mut sink_command_mps = (params.flare.sink_rate_gain_per_second
            * (input.altitude_m - params.flare.floor_altitude_m))
            .clamp(0.0, params.flare.sink_command_max_mps);
        if let Some(cap_mps) = next.entry_sink_cap_mps {
            sink_command_mps = sink_command_mps.min(cap_mps);
        }
        let entry = ((params.flare.start_altitude_m + params.flare.entry_band_m
            - input.altitude_m)
            / params.flare.entry_band_m)
            .clamp(0.0, 1.0);
        let entry_weight = entry * entry * (3.0 - 2.0 * entry);
        pitch_command_raw += entry_weight
            * params.outer.sink_pitch_gain_rad_per_mps
            * (input.sink_mps - sink_command_mps);
    }
    if params.protection.speed_floor_enabled
        && !in_flare
        && input.airspeed_mps < params.outer.speed_floor_mps
    {
        pitch_command_raw -= params.outer.speed_floor_gain_rad_per_mps
            * (params.outer.speed_floor_mps - input.airspeed_mps);
    }
    let pitch_command_raw = pitch_command_raw.clamp(
        params.outer.pitch_command_bounds_rad[0],
        params.outer.pitch_command_bounds_rad[1],
    );
    let pitch_command_tau_seconds = if params.flare.pitch_command_tau_seconds > 0.0 {
        let entry = ((params.flare.start_altitude_m + params.flare.entry_band_m
            - input.altitude_m)
            / params.flare.entry_band_m)
            .clamp(0.0, 1.0);
        let weight = entry * entry * (3.0 - 2.0 * entry);
        params.outer.pitch_command_tau_seconds
            + weight
                * (params.flare.pitch_command_tau_seconds - params.outer.pitch_command_tau_seconds)
    } else {
        params.outer.pitch_command_tau_seconds
    };
    let pitch_command = next.pitch_command_rad.get_or_insert(pitch_command_raw);
    *pitch_command += dt_seconds / (pitch_command_tau_seconds + dt_seconds)
        * (pitch_command_raw - *pitch_command);
    let pitch_command = *pitch_command;
    if let Some(previous) = next.previous_pitch_command_rad {
        let raw_rate = (pitch_command - previous) / dt_seconds;
        let alpha = dt_seconds / (params.inner.pitch_command_rate_tau_seconds + dt_seconds);
        next.pitch_command_rate_rad_per_second +=
            alpha * (raw_rate - next.pitch_command_rate_rad_per_second);
    }
    next.previous_pitch_command_rad = Some(pitch_command);

    // With the disturbance observer enabled the trim-integral state is
    // the disturbance estimate: wider clamp, faster rate, wider error
    // gate and integration down to the flare band edge, because a
    // large unknown centre-of-gravity offset presents as a large
    // speed error that the established gates would refuse to learn from.
    let disturbance = params.trim.disturbance_limit_rad > 0.0;
    let cruise_band = input.altitude_m
        > params.flare.start_altitude_m
            + if disturbance {
                0.0
            } else {
                params.trim.integral_altitude_margin_m
            };
    let error_gate_mps = if disturbance {
        3.0
    } else {
        params.trim.integral_speed_error_gate_mps
    };
    if cruise_band && speed_error.abs() < error_gate_mps {
        let rate = if disturbance {
            params.trim.disturbance_rate_rad_per_mps_second
        } else {
            params.trim.integral_rad_per_mps_second
        };
        let limit = if disturbance {
            params.trim.disturbance_limit_rad
        } else {
            params.trim.integral_limit_rad
        };
        let candidate = next.trim_integral_rad + rate * speed_error * dt_seconds;
        let clamped = candidate.clamp(-limit, limit);
        let output_saturated = (memory.elevator_saturated_high && speed_error > 0.0)
            || (memory.elevator_saturated_low && speed_error < 0.0);
        if !output_saturated
            && (clamped == candidate || (candidate - clamped).signum() != speed_error.signum())
        {
            next.trim_integral_rad = clamped;
        }
    }

    // Trim feedforward observes the current pilot position: moving the
    // pilot changes the elevator demand that holds the same trim, and the
    // law itself never demands a pilot position.
    let feedforward_rad =
        params.trim.feedforward_rad_per_m * (trim_pilot_position_m - input.pilot_position_m);
    let inner_rad = if params.inner.exp_decay_lambda_per_second > 0.0 {
        let error_rad = input.pitch_rad - pitch_command;
        let desired_rate = params.inner.exp_command_feedforward
            * next.pitch_command_rate_rad_per_second
            - params.inner.exp_decay_lambda_per_second * error_rad;
        params.inner.pitch_rate_gain * (input.pitch_rate_rad_per_second - desired_rate)
    } else {
        let error_rad = input.pitch_rad - pitch_command;
        let mut pitch_gain = params.inner.pitch_gain;
        if params.inner.nosedown_pitch_gain_extra > 0.0 && error_rad < -0.02 {
            let fraction = ((-error_rad - 0.02) / 0.06).clamp(0.0, 1.0);
            let gate = if params.inner.nosedown_launch_only {
                launch_weight(next.elapsed_seconds, params.inner.launch_fade_seconds)
            } else {
                1.0
            };
            pitch_gain += gate
                * fraction
                * fraction
                * (3.0 - 2.0 * fraction)
                * params.inner.nosedown_pitch_gain_extra;
        }
        pitch_gain * error_rad + params.inner.pitch_rate_gain * input.pitch_rate_rad_per_second
    };
    let mut elevator_rad = feedforward_rad + next.trim_integral_rad + inner_rad;

    // Reversal FDI (sensor configuration only; disabled in the legacy
    // true-state package). Positive elevator incidence is nose-down,
    // so a healthy plant answers a demand with pitch acceleration of
    // the opposite sign; sustained same-sign response inside the
    // evidence window latches a reversal and flips the inner demand
    // around the trim feedforward. Evidence decays on contrary
    // response, and across small-demand holds only when the
    // hold-aware jump allowance is off.
    let fdi = params.protection.reversal_fdi;
    if fdi.enabled && !next.fdi_detected {
        if let Some(previous_q) = next.fdi_previous_pitch_rate_rad_per_second {
            let raw_q_dot = (input.pitch_rate_rad_per_second - previous_q) / dt_seconds;
            next.fdi_filtered_pitch_accel_rad_per_second2 += dt_seconds / (0.1 + dt_seconds)
                * (raw_q_dot - next.fdi_filtered_pitch_accel_rad_per_second2);
        }
        let in_window = next.elapsed_seconds >= fdi.evidence_floor_seconds
            && next.elapsed_seconds <= fdi.window_seconds;
        let phase_consistent =
            fdi.phase_mode < 2 || (input.pitch_rad - pitch_command).signum() == inner_rad.signum();
        // Exponentially weighted demand variance (tau 0.5 s): the
        // var4 floor keeps a nearly constant damper demand from
        // accumulating reversal evidence it cannot support.
        if !next.fdi_demand_initialized {
            next.fdi_demand_mean_rad = inner_rad;
            next.fdi_demand_initialized = true;
        }
        let demand_weight = dt_seconds / (0.5 + dt_seconds);
        let demand_delta = inner_rad - next.fdi_demand_mean_rad;
        next.fdi_demand_mean_rad += demand_weight * demand_delta;
        next.fdi_demand_variance_rad2 += demand_weight
            * (demand_delta * (inner_rad - next.fdi_demand_mean_rad)
                - next.fdi_demand_variance_rad2);
        let reversed_response = inner_rad * next.fdi_filtered_pitch_accel_rad_per_second2 > 2.0e-4;
        let variance_ok = next.fdi_demand_variance_rad2 >= fdi.min_demand_variance_rad2;
        if in_window && phase_consistent && reversed_response && variance_ok {
            next.fdi_evidence_seconds += dt_seconds;
        } else if inner_rad.abs() > 0.01 || !fdi.hold_aware_jump {
            next.fdi_evidence_seconds = (next.fdi_evidence_seconds - dt_seconds).max(0.0);
        }
        if next.fdi_evidence_seconds >= 0.25 {
            next.fdi_detected = true;
        }
    }
    next.fdi_previous_pitch_rate_rad_per_second = Some(input.pitch_rate_rad_per_second);
    if next.fdi_detected {
        elevator_rad = feedforward_rad + next.trim_integral_rad - inner_rad;
    }
    let alpha_rad = input.alpha_rad.unwrap_or_else(|| {
        let horizontal = libm::sqrt(
            (input.airspeed_mps * input.airspeed_mps - input.sink_mps * input.sink_mps).max(0.0),
        );
        input.pitch_rad - libm::atan2(-input.sink_mps, horizontal.max(1.0))
    });
    let mut guard_floor_rad = if alpha_rad > params.alpha_guard.threshold_rad {
        (params.alpha_guard.floor_gain * (alpha_rad - params.alpha_guard.threshold_rad))
            .min(params.inner.elevator_limit_rad)
    } else {
        -params.inner.elevator_limit_rad
    };
    if params.alpha_guard.floor_cap_rad > 0.0 {
        guard_floor_rad = guard_floor_rad.min(params.alpha_guard.floor_cap_rad);
    }
    let pitch_floor_rad = if params.alpha_guard.pitch_floor_launch_rad > -0.99 {
        let weight = launch_weight(next.elapsed_seconds, params.inner.launch_fade_seconds);
        params.alpha_guard.pitch_floor_rad
            + weight
                * (params.alpha_guard.pitch_floor_launch_rad - params.alpha_guard.pitch_floor_rad)
    } else {
        params.alpha_guard.pitch_floor_rad
    };
    if pitch_floor_rad > -0.99 {
        // Fade the guard out as the nose drops through the pitch floor:
        // attitude already unloads the wing there, and the guard would
        // only steepen the dive that holds the alpha estimate high.
        let weight = ((input.pitch_rad - pitch_floor_rad) / 0.05).clamp(0.0, 1.0);
        let weight = weight * weight * (3.0 - 2.0 * weight);
        guard_floor_rad = -params.inner.elevator_limit_rad
            + weight * (guard_floor_rad + params.inner.elevator_limit_rad);
    }
    if params.protection.alpha_guard_enabled && !next.fdi_detected {
        elevator_rad = elevator_rad.max(guard_floor_rad);
    }
    next.elevator_saturated_high = elevator_rad >= params.inner.elevator_limit_rad;
    next.elevator_saturated_low = elevator_rad <= -params.inner.elevator_limit_rad;
    elevator_rad = elevator_rad.clamp(
        -params.inner.elevator_limit_rad,
        params.inner.elevator_limit_rad,
    );
    // Slew relaxation: a large disturbance estimate means the nominal
    // model is wrong and attitude authority comes before quietness; a
    // large pitch excursion likewise relaxes the slew toward its
    // ceiling. Both relaxations are smoothsteps of their measure.
    let mut slew_rad_per_second = if disturbance {
        let excess = ((next.trim_integral_rad.abs() - params.trim.integral_limit_rad) / 0.06)
            .clamp(0.0, 1.0);
        let weight = excess * excess * (3.0 - 2.0 * excess);
        params.inner.command_slew_rad_per_second
            + weight
                * (params.trim.disturbance_slew_max_rad_per_second
                    - params.inner.command_slew_rad_per_second)
                    .max(0.0)
    } else {
        params.inner.command_slew_rad_per_second
    };
    if params.inner.slew_relax_max_rad_per_second > slew_rad_per_second {
        let excursion = (input.pitch_rate_rad_per_second.abs() / 0.10)
            .max((input.pitch_rad - pitch_command).abs() / 0.08);
        let excess = (excursion - 1.0).clamp(0.0, 1.0);
        let weight = excess * excess * (3.0 - 2.0 * excess);
        slew_rad_per_second +=
            weight * (params.inner.slew_relax_max_rad_per_second - slew_rad_per_second);
    }
    let max_step = slew_rad_per_second * dt_seconds;
    elevator_rad = memory.previous_elevator_rad
        + (elevator_rad - memory.previous_elevator_rad).clamp(-max_step, max_step);
    next.previous_elevator_rad = elevator_rad;
    next.elapsed_seconds += dt_seconds;
    (elevator_rad, next)
}

/// Launch scheduling weight: 1 for the first 40% of the fade duration,
/// smoothstep to 0 at the end (analyzer launch window).
fn launch_weight(elapsed_seconds: f64, fade_seconds: f64) -> f64 {
    let fraction = ((elapsed_seconds - 0.4 * fade_seconds) / (0.6 * fade_seconds)).clamp(0.0, 1.0);
    1.0 - fraction * fraction * (3.0 - 2.0 * fraction)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slew010_params() -> AnalyzerAutopilotParams {
        AnalyzerAutopilotParams {
            schedule: AnalyzerAutopilotSchedule {
                target_speed_mps: 9.25,
                cruise_offset_mps: 0.10,
                headwind_gain: 0.45,
                cruise_speed_cap_mps: 10.7,
                commanded_speed_tau_seconds: 0.3,
                flare_commanded_speed_tau_seconds: 0.08,
            },
            outer: AnalyzerAutopilotOuterLoop {
                speed_pitch_gain_rad_per_mps: 0.025,
                sink_pitch_gain_rad_per_mps: 0.16,
                pitch_command_tau_seconds: 0.25,
                pitch_command_bounds_rad: [-0.12, 0.16],
                speed_floor_mps: 8.2,
                speed_floor_gain_rad_per_mps: 0.06,
                speed_derivative_pitch_gain_rad_per_mps2: 0.0,
                speed_derivative_tau_seconds: 0.3,
                energy_rate_gain_rad_per_mps: 0.0,
                energy_sink_command_mps: 0.25,
                energy_rate_tau_seconds: 0.5,
                maccready_gain: 0.0,
                maccready_tau_seconds: 2.5,
                maccready_cap_mps: 1.5,
                maccready_fade_m: 4.0,
            },
            inner: AnalyzerAutopilotInnerLoop {
                pitch_gain: 0.70,
                pitch_rate_gain: 0.75,
                exp_decay_lambda_per_second: 0.0,
                exp_command_feedforward: 0.0,
                pitch_command_rate_tau_seconds: 0.15,
                command_slew_rad_per_second: 0.10,
                elevator_limit_rad: 0.19,
                slew_relax_max_rad_per_second: 0.0,
                nosedown_pitch_gain_extra: 0.0,
                nosedown_launch_only: false,
                launch_fade_seconds: 8.0,
            },
            trim: AnalyzerAutopilotTrim {
                feedforward_rad_per_m: 0.55,
                integral_rad_per_mps_second: 0.008,
                integral_limit_rad: 0.04,
                integral_altitude_margin_m: 1.0,
                integral_speed_error_gate_mps: 1.5,
                disturbance_limit_rad: 0.0,
                disturbance_rate_rad_per_mps_second: 0.012,
                disturbance_slew_max_rad_per_second: 0.35,
            },
            flare: AnalyzerAutopilotFlare {
                speed_mps: 7.15,
                sink_rate_gain_per_second: 0.35,
                floor_altitude_m: 1.32,
                start_altitude_m: 3.0,
                contact_altitude_m: 1.32,
                entry_band_m: 0.5,
                reentry_hysteresis_m: 0.75,
                representative_sink_tau_seconds: 0.4,
                sink_command_max_mps: 0.35,
                monotone_reference: false,
                monotone_reference_tau_seconds: 0.3,
                pitch_command_tau_seconds: 0.0,
            },
            alpha_guard: AnalyzerAutopilotAlphaGuard {
                threshold_rad: 0.115,
                floor_gain: 6.0,
                floor_cap_rad: 0.0,
                pitch_floor_rad: -1.0,
                pitch_floor_launch_rad: -1.0,
            },
            protection: AnalyzerAutopilotProtection::LEGACY,
        }
    }

    fn trim_table() -> AnalyzerAutopilotTrimTable {
        let speeds = [7.2, 7.6, 8.0, 8.6, 9.25, 10.0, 10.6, 11.2];
        AnalyzerAutopilotTrimTable::try_new(&speeds.map(|speed_mps| AnalyzerAutopilotTrimPoint {
            speed_mps,
            pilot_position_m: 0.02 * (speed_mps - 9.25),
            pitch_rad: 0.10 - 0.01 * (speed_mps - 9.25),
        }))
        .unwrap()
    }

    fn cruise_input(pilot_position_m: f64) -> AnalyzerAutopilotInput {
        AnalyzerAutopilotInput {
            pitch_rad: 0.10,
            pitch_rate_rad_per_second: 0.0,
            airspeed_mps: 9.35,
            altitude_m: 8.0,
            sink_mps: 0.25,
            pilot_position_m,
            headwind_mps: 0.0,
            alpha_rad: Some(0.08),
        }
    }

    #[test]
    fn headwind_projection_at_315_degrees_has_correct_sign_and_saturation() {
        let heading = -core::f64::consts::FRAC_PI_4;
        let component = core::f64::consts::FRAC_1_SQRT_2;
        // Wind blowing from the northwest toward the southeast opposes a
        // 315-degree launch: full headwind, not a cancelled projection.
        let headwind = headwind_along_heading_mps(-3.0 * component, 3.0 * component, heading);
        assert!((headwind - 3.0).abs() < 1.0e-12, "{headwind}");
        // Wind blowing toward the northwest is a pure tailwind.
        let tailwind = headwind_along_heading_mps(3.0 * component, -3.0 * component, heading);
        assert!((tailwind + 3.0).abs() < 1.0e-12, "{tailwind}");
        // Crosswinds from the northeast and southwest project to zero.
        for (north, east) in [(-component, -component), (component, component)] {
            let cross = headwind_along_heading_mps(3.0 * north, 3.0 * east, heading);
            assert!(cross.abs() < 1.0e-12, "{cross}");
        }
        let params = slew010_params();
        assert!((params.cruise_commanded_speed_mps(0.0) - 9.35).abs() < 1.0e-12);
        assert!((params.cruise_commanded_speed_mps(2.0) - 10.25).abs() < 1.0e-12);
        // Strong headwind saturates at the cap; tailwind does not slow cruise.
        assert_eq!(params.cruise_commanded_speed_mps(30.0), 10.7);
        assert!((params.cruise_commanded_speed_mps(-30.0) - 9.35).abs() < 1.0e-12);
    }

    #[test]
    fn trim_feedforward_compensates_the_observed_pilot_position() {
        let mut params = slew010_params();
        params.inner.command_slew_rad_per_second = 100.0;
        let table = trim_table();
        let evaluate = |pilot_position_m| {
            evaluate_analyzer_autopilot(
                params,
                table,
                AnalyzerAutopilotMemory::INITIAL,
                cruise_input(pilot_position_m),
                0.01,
            )
            .0
        };
        // Moving the pilot 0.2 m aft of trim demands 0.55 * 0.2 rad more
        // nose-down elevator incidence than 0.2 m forward of trim: the
        // elevator compensates the movable centre of gravity.
        let forward = evaluate(-0.2);
        let aft = evaluate(0.2);
        assert!(
            (forward - aft - 0.55 * 0.4).abs() < 1.0e-12,
            "forward {forward}, aft {aft}"
        );
    }

    #[test]
    fn command_slew_limits_the_elevator_demand_rate() {
        let params = slew010_params();
        let mut input = cruise_input(0.0);
        input.pitch_rad = 0.5;
        let (elevator, memory) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        assert!((elevator - 0.001).abs() < 1.0e-12, "{elevator}");
        assert_eq!(memory.previous_elevator_rad(), elevator);
    }

    #[test]
    fn alpha_guard_floor_unloads_beyond_the_threshold() {
        let mut params = slew010_params();
        params.inner.command_slew_rad_per_second = 100.0;
        let mut input = cruise_input(0.0);
        input.alpha_rad = Some(0.115 + 0.02);
        let (elevator, _) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        assert!(elevator >= 6.0 * 0.02 - 1.0e-12, "{elevator}");
        input.alpha_rad = Some(0.30);
        let (elevator, _) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        assert_eq!(elevator, 0.19);
    }

    #[test]
    fn exp_decay_inner_loop_demands_the_decay_reference_rate() {
        let mut params = slew010_params();
        params.inner.command_slew_rad_per_second = 100.0;
        params.inner.exp_decay_lambda_per_second = 0.6;
        params.alpha_guard.threshold_rad = 0.110;
        let mut input = cruise_input(0.0);
        input.pitch_rad = 0.20;
        let (elevator, _) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        // Pitch command starts at the raw command; the inner loop is
        // 0.75 * (q + 0.6 * (pitch - pitch_command)) plus feedforward and
        // the first trim-integral step.
        let (trim_pilot, trim_pitch) = trim_table().trim_at(9.35);
        let pitch_command = trim_pitch;
        let expected = 0.55 * trim_pilot + 0.75 * (0.0 + 0.6 * (0.20 - pitch_command));
        assert!(
            (elevator - expected).abs() < 1.0e-9,
            "elevator {elevator}, expected {expected}"
        );
    }
    #[test]
    fn disturbance_observer_learns_beyond_the_trim_integral_clamp() {
        // Sustained speed error in the cruise band: the established
        // trim integral saturates at 0.04 rad, while the disturbance
        // estimate keeps learning toward its 0.14 rad clamp. This is
        // the absorption an unknown centre-of-gravity offset needs.
        let run = |disturbance_limit_rad: f64| {
            let mut params = slew010_params();
            params.trim.disturbance_limit_rad = disturbance_limit_rad;
            let mut memory = AnalyzerAutopilotMemory::INITIAL;
            let mut input = cruise_input(0.0);
            input.airspeed_mps = 8.2;
            for _ in 0..6000 {
                let (_, next) =
                    evaluate_analyzer_autopilot(params, trim_table(), memory, input, 0.01);
                memory = next;
            }
            memory.trim_integral_rad
        };
        assert!(run(0.0) > 0.039 && run(0.0) <= 0.04, "{}", run(0.0));
        assert!(run(0.14) > 0.10, "{}", run(0.14));
    }

    #[test]
    fn guard_floor_cap_and_pitch_floor_fade_bound_the_guard() {
        let mut params = slew010_params();
        params.inner.command_slew_rad_per_second = 100.0;
        params.alpha_guard.floor_cap_rad = 0.03;
        params.alpha_guard.pitch_floor_rad = -0.14;
        let mut input = cruise_input(0.0);
        input.alpha_rad = Some(0.30);
        // Nose level: the guard floor is capped at 0.03 rad instead of
        // demanding the full elevator limit.
        let (elevator, _) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        assert!(elevator < 0.10, "{elevator}");
        // Nose well below the pitch floor: the guard has faded out, so
        // the same alpha no longer raises the elevator demand.
        input.pitch_rad = -0.30;
        let (faded, _) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        assert!(faded < elevator, "faded {faded}, capped {elevator}");
    }

    #[test]
    fn excursion_relaxes_the_command_slew() {
        let mut params = slew010_params();
        params.inner.slew_relax_max_rad_per_second = 0.3;
        let mut input = cruise_input(0.0);
        input.pitch_rad = 0.5;
        input.pitch_rate_rad_per_second = 0.3;
        let (elevator, _) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        // Fixed slew would allow 0.001 rad in one tick; the excursion
        // relaxation allows up to the 0.3 rad/s ceiling.
        assert!(elevator > 0.0015, "{elevator}");
        assert!(elevator <= 0.003 + 1.0e-12, "{elevator}");
    }

    #[test]
    fn nosedown_extra_gain_stiffens_only_the_nose_down_error() {
        let mut params = slew010_params();
        params.inner.command_slew_rad_per_second = 100.0;
        params.inner.nosedown_pitch_gain_extra = 0.45;
        let evaluate = |pitch_rad: f64| {
            let mut input = cruise_input(0.0);
            input.pitch_rad = pitch_rad;
            evaluate_analyzer_autopilot(
                params,
                trim_table(),
                AnalyzerAutopilotMemory::INITIAL,
                input,
                0.01,
            )
            .0
        };
        let baseline = |pitch_rad: f64| {
            let mut plain = slew010_params();
            plain.inner.command_slew_rad_per_second = 100.0;
            let mut input = cruise_input(0.0);
            input.pitch_rad = pitch_rad;
            evaluate_analyzer_autopilot(
                plain,
                trim_table(),
                AnalyzerAutopilotMemory::INITIAL,
                input,
                0.01,
            )
            .0
        };
        // Pitch command starts near the trim pitch (about 0.10 rad).
        assert!(evaluate(-0.10) < baseline(-0.10) - 0.01);
        assert!((evaluate(0.30) - baseline(0.30)).abs() < 1.0e-9);
    }

    #[test]
    fn maccready_and_energy_terms_raise_the_cruise_command_in_sink() {
        // Sustained excess energy decay at cruise altitude raises the
        // commanded speed, visible as a larger speed error and hence a
        // lower pitch command than the plain law after settling.
        let run = |maccready_gain: f64, energy_rate_gain: f64| {
            let mut params = slew010_params();
            params.inner.command_slew_rad_per_second = 100.0;
            params.outer.maccready_gain = maccready_gain;
            params.outer.energy_rate_gain_rad_per_mps = energy_rate_gain;
            let mut memory = AnalyzerAutopilotMemory::INITIAL;
            let mut input = cruise_input(0.0);
            let mut elevator = 0.0;
            for step in 0..2000 {
                input.altitude_m = 10.0 - 0.005 * f64::from(step);
                input.sink_mps = 0.5;
                let (value, next) =
                    evaluate_analyzer_autopilot(params, trim_table(), memory, input, 0.01);
                elevator = value;
                memory = next;
            }
            (elevator, memory.maccready_excess_mps)
        };
        let (_, excess) = run(2.0, 0.0);
        assert!(excess > 0.05, "{excess}");
        let (plain, _) = run(0.0, 0.0);
        let (energy, _) = run(0.0, 0.04);
        assert!(energy != plain, "energy {energy}, plain {plain}");
    }

    #[test]
    fn monotone_flare_reference_holds_the_minimum_altitude() {
        let mut params = slew010_params();
        params.flare.monotone_reference = true;
        let mut memory = AnalyzerAutopilotMemory::INITIAL;
        for altitude_m in [3.4, 3.2, 3.0, 3.3, 3.6] {
            let mut input = cruise_input(0.0);
            input.altitude_m = altitude_m;
            for _ in 0..200 {
                let (_, next) =
                    evaluate_analyzer_autopilot(params, trim_table(), memory, input, 0.01);
                memory = next;
            }
        }
        let reference = memory.flare_reference_altitude_m.unwrap();
        assert!(reference < 3.1, "{reference}");
    }

    #[test]
    fn protection_switches_disable_guard_and_speed_floor() {
        // Alpha guard off: the floor no longer unloads beyond the
        // threshold. Speed floor off: a slow cruise input keeps the
        // pitch command the floor would have reduced. Legacy
        // protection is the default in slew010_params.
        let mut params = slew010_params();
        params.inner.command_slew_rad_per_second = 100.0;
        let mut input = cruise_input(0.0);
        input.alpha_rad = Some(0.30);
        let (guarded, _) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        params.protection.alpha_guard_enabled = false;
        let (unguarded, _) = evaluate_analyzer_autopilot(
            params,
            trim_table(),
            AnalyzerAutopilotMemory::INITIAL,
            input,
            0.01,
        );
        assert_eq!(guarded, 0.19);
        assert!(unguarded < guarded, "{unguarded} vs {guarded}");

        let mut slow = cruise_input(0.0);
        slow.airspeed_mps = 7.5;
        let run = |speed_floor_enabled: bool| {
            let mut params = slew010_params();
            params.inner.command_slew_rad_per_second = 100.0;
            params.protection.speed_floor_enabled = speed_floor_enabled;
            let mut memory = AnalyzerAutopilotMemory::INITIAL;
            let mut elevator = 0.0;
            for _ in 0..200 {
                let (value, next) =
                    evaluate_analyzer_autopilot(params, trim_table(), memory, slow, 0.01);
                elevator = value;
                memory = next;
            }
            elevator
        };
        assert!(run(true) != run(false));
    }

    #[test]
    fn reversal_fdi_latches_only_when_enabled_and_after_evidence_floor() {
        // Synthetic reversed response: pitch held above command
        // (positive inner demand) while pitch rate keeps rising
        // (same-sign pitch acceleration). With the FDI enabled at
        // the ev02 gate the detection latches inside the window and
        // flips the demand; disabled, nothing latches; with an
        // evidence floor beyond the run, nothing latches either.
        let run = |fdi: AnalyzerReversalFdi, steps: usize| {
            let mut params = slew010_params();
            params.inner.command_slew_rad_per_second = 100.0;
            params.protection.reversal_fdi = fdi;
            let mut memory = AnalyzerAutopilotMemory::INITIAL;
            let mut elevator = 0.0;
            for step in 0..steps {
                let mut input = cruise_input(0.0);
                input.pitch_rad = 0.30;
                input.pitch_rate_rad_per_second = 0.02 * f64::from(step as u32) * 0.01 * 50.0;
                let (value, next) =
                    evaluate_analyzer_autopilot(params, trim_table(), memory, input, 0.01);
                elevator = value;
                memory = next;
            }
            (elevator, memory)
        };
        let enabled = AnalyzerReversalFdi {
            enabled: true,
            ..AnalyzerReversalFdi::DISABLED
        };
        let (flipped, memory) = run(enabled, 200);
        assert!(memory.reversal_detected());
        let (plain, memory) = run(AnalyzerReversalFdi::DISABLED, 200);
        assert!(!memory.reversal_detected());
        assert!(flipped < plain, "{flipped} vs {plain}");
        let late_floor = AnalyzerReversalFdi {
            evidence_floor_seconds: 5.0,
            window_seconds: 8.0,
            ..enabled
        };
        let (_, memory) = run(late_floor, 200);
        assert!(!memory.reversal_detected());
        // A demand-variance floor above the demand's actual
        // variance (the var4 mechanism) blocks the latch: a
        // nearly constant demand cannot support detection.
        let variance_floor = AnalyzerReversalFdi {
            min_demand_variance_rad2: 1.0,
            ..enabled
        };
        let (_, memory) = run(variance_floor, 200);
        assert!(!memory.reversal_detected());
        // Healthy response (pitch rate falling under positive
        // demand) never latches.
        let mut params = slew010_params();
        params.inner.command_slew_rad_per_second = 100.0;
        params.protection.reversal_fdi = enabled;
        let mut memory = AnalyzerAutopilotMemory::INITIAL;
        for step in 0..200 {
            let mut input = cruise_input(0.0);
            input.pitch_rad = 0.30;
            input.pitch_rate_rad_per_second = 1.0 - 0.01 * f64::from(step);
            let (_, next) = evaluate_analyzer_autopilot(params, trim_table(), memory, input, 0.01);
            memory = next;
        }
        assert!(!memory.reversal_detected());
    }

    #[test]
    fn protection_validation_rejects_bad_fdi_gate() {
        let mut params = slew010_params();
        assert!(params.validate().is_ok());
        params.protection.reversal_fdi.evidence_floor_seconds = 3.0;
        assert!(params.validate().is_err());
        params.protection.reversal_fdi.evidence_floor_seconds = 0.2;
        params.protection.reversal_fdi.phase_mode = 3;
        assert!(params.validate().is_err());
        params.protection.reversal_fdi.phase_mode = 2;
        params.protection.reversal_fdi.min_demand_variance_rad2 = -1.0e-4;
        assert!(params.validate().is_err());
    }
}
