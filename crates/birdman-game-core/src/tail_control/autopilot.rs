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
//! estimator is modelled here.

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
}

/// Alpha-guard floor parameters of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct AnalyzerAutopilotAlphaGuard {
    /// Datum angle of attack threshold in radians.
    pub threshold_rad: f64,
    /// Elevator floor gain, incidence radians per radian beyond the threshold.
    pub floor_gain: f64,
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
        ];
        if nonnegative.into_iter().any(|value| value < 0.0)
            || positive.into_iter().any(|value| value <= 0.0)
            || self.schedule.target_speed_mps + self.schedule.cruise_offset_mps <= 0.0
            || self.outer.pitch_command_bounds_rad[0] >= self.outer.pitch_command_bounds_rad[1]
            || !(0.0..=2.0).contains(&self.inner.exp_command_feedforward)
            || self.inner.elevator_limit_rad > core::f64::consts::PI
            || self.flare.contact_altitude_m < 0.0
            || self.flare.contact_altitude_m >= self.flare.start_altitude_m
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
}

impl AnalyzerHeadingHoldParams {
    pub(super) fn validate(self) -> Result<(), TailControlError> {
        if ![self.heading_gain, self.yaw_rate_gain, self.rudder_limit_rad]
            .into_iter()
            .all(f64::is_finite)
        {
            return Err(TailControlError::NonFinite);
        }
        if self.heading_gain < 0.0
            || self.yaw_rate_gain < 0.0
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
    };

    /// Previous elevator command held by the internal command slew limit.
    pub const fn previous_elevator_rad(self) -> f64 {
        self.previous_elevator_rad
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
    let scheduled_speed = params.commanded_speed_mps(input.altitude_m, input.headwind_mps);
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

    next.update_flare(params.flare, input.altitude_m, input.sink_mps, dt_seconds);
    let in_flare = next.in_flare();

    let mut pitch_command_raw =
        trim_pitch_rad - params.outer.speed_pitch_gain_rad_per_mps * speed_error;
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
    if !in_flare && input.airspeed_mps < params.outer.speed_floor_mps {
        pitch_command_raw -= params.outer.speed_floor_gain_rad_per_mps
            * (params.outer.speed_floor_mps - input.airspeed_mps);
    }
    let pitch_command_raw = pitch_command_raw.clamp(
        params.outer.pitch_command_bounds_rad[0],
        params.outer.pitch_command_bounds_rad[1],
    );
    let pitch_command = next.pitch_command_rad.get_or_insert(pitch_command_raw);
    *pitch_command += dt_seconds / (params.outer.pitch_command_tau_seconds + dt_seconds)
        * (pitch_command_raw - *pitch_command);
    let pitch_command = *pitch_command;
    if let Some(previous) = next.previous_pitch_command_rad {
        let raw_rate = (pitch_command - previous) / dt_seconds;
        let alpha = dt_seconds / (params.inner.pitch_command_rate_tau_seconds + dt_seconds);
        next.pitch_command_rate_rad_per_second +=
            alpha * (raw_rate - next.pitch_command_rate_rad_per_second);
    }
    next.previous_pitch_command_rad = Some(pitch_command);

    let cruise_band =
        input.altitude_m > params.flare.start_altitude_m + params.trim.integral_altitude_margin_m;
    if cruise_band && speed_error.abs() < params.trim.integral_speed_error_gate_mps {
        let candidate = next.trim_integral_rad
            + params.trim.integral_rad_per_mps_second * speed_error * dt_seconds;
        let clamped = candidate.clamp(
            -params.trim.integral_limit_rad,
            params.trim.integral_limit_rad,
        );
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
        params.inner.pitch_gain * (input.pitch_rad - pitch_command)
            + params.inner.pitch_rate_gain * input.pitch_rate_rad_per_second
    };
    let mut elevator_rad = feedforward_rad + next.trim_integral_rad + inner_rad;

    let alpha_rad = input.alpha_rad.unwrap_or_else(|| {
        let horizontal = libm::sqrt(
            (input.airspeed_mps * input.airspeed_mps - input.sink_mps * input.sink_mps).max(0.0),
        );
        input.pitch_rad - libm::atan2(-input.sink_mps, horizontal.max(1.0))
    });
    let guard_floor_rad = if alpha_rad > params.alpha_guard.threshold_rad {
        (params.alpha_guard.floor_gain * (alpha_rad - params.alpha_guard.threshold_rad))
            .min(params.inner.elevator_limit_rad)
    } else {
        -params.inner.elevator_limit_rad
    };
    elevator_rad = elevator_rad.max(guard_floor_rad);
    next.elevator_saturated_high = elevator_rad >= params.inner.elevator_limit_rad;
    next.elevator_saturated_low = elevator_rad <= -params.inner.elevator_limit_rad;
    elevator_rad = elevator_rad.clamp(
        -params.inner.elevator_limit_rad,
        params.inner.elevator_limit_rad,
    );
    let max_step = params.inner.command_slew_rad_per_second * dt_seconds;
    elevator_rad = memory.previous_elevator_rad
        + (elevator_rad - memory.previous_elevator_rad).clamp(-max_step, max_step);
    next.previous_elevator_rad = elevator_rad;
    (elevator_rad, next)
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
            },
            inner: AnalyzerAutopilotInnerLoop {
                pitch_gain: 0.70,
                pitch_rate_gain: 0.75,
                exp_decay_lambda_per_second: 0.0,
                exp_command_feedforward: 0.0,
                pitch_command_rate_tau_seconds: 0.15,
                command_slew_rad_per_second: 0.10,
                elevator_limit_rad: 0.19,
            },
            trim: AnalyzerAutopilotTrim {
                feedforward_rad_per_m: 0.55,
                integral_rad_per_mps_second: 0.008,
                integral_limit_rad: 0.04,
                integral_altitude_margin_m: 1.0,
                integral_speed_error_gate_mps: 1.5,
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
            },
            alpha_guard: AnalyzerAutopilotAlphaGuard {
                threshold_rad: 0.115,
                floor_gain: 6.0,
            },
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
}
