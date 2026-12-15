use super::*;

/// Truth at the currently accepted state and held actuator, before a new command.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TailControllerSensors {
    /// Existing composite-CG telemetry from the same state and wind field.
    pub telemetry: crate::FlightTelemetry,
    /// Composite-CG velocity including body rotation and pilot-relative motion, in NED m/s.
    pub composite_cg_velocity_ned_mps: crate::NedVector,
    /// Datum forward/down-flow angle; absent at undefined datum flow.
    pub datum_alpha_rad: Option<f64>,
    /// Total non-gravitational force divided by total mass, in current body FRD m/s².
    pub specific_force_frd_mps2: crate::BodyVector,
    /// Vertical clearance above the core's still-water D=0 plane, in metres.
    pub water_clearance_m: f64,
}

/// Derives controller truth without advancing physics or mixing a new controller output.
pub fn observe_tail_controller(
    aircraft: &AircraftModel,
    previous: TailFlightTickState,
    loads: &HybridAerodynamicLoad<'_>,
) -> Result<TailControllerSensors, TailFlightTickError> {
    let (telemetry, velocity) = crate::scenario::derive_flight_telemetry_with_velocity(
        aircraft,
        previous.flight_state,
        |position| loads.wind_velocity_at(position),
    )
    .map_err(TailFlightTickError::Telemetry)?;
    let datum_alpha_rad = datum_angle_of_attack(previous.flight_state, loads)
        .map_err(TailFlightTickError::Telemetry)?;
    let load = loads
        .evaluate_hybrid(&previous.flight_state, previous.incidence)
        .map_err(|error| {
            TailFlightTickError::Dynamics(DynamicsError::Load(LoadError::Aerodynamic(
                AerodynamicEvaluationError::Hybrid(error),
            )))
        })?;
    let force = load
        .total_wrench()
        .force_body_newtons()
        .scaled(1.0 / (aircraft.airframe_mass_kg() + aircraft.pilot_mass_kg()))
        .map_err(|error| {
            TailFlightTickError::Dynamics(match error {
                crate::MathError::NonFinite => DynamicsError::NonFinite,
                other => DynamicsError::InvalidMathValue(other),
            })
        })?;
    Ok(TailControllerSensors {
        telemetry,
        composite_cg_velocity_ned_mps: velocity,
        datum_alpha_rad,
        specific_force_frd_mps2: force,
        water_clearance_m: telemetry.altitude_m,
    })
}

/// Raw sensor frame delivered to an external controller: the single
/// observation contract shared with the analyzer division
/// (`SensorFrame` in birdman-sim-analyzer). Sink rate and angle of
/// attack deliberately do not exist as fields; estimating them is
/// the controller's own work. Values carry the bias, noise, lag,
/// delay and dropout of [`SensorObservationModel`], never truth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SensorFrame {
    /// Gyro pitch rate q (rad/s), with bias and vibration noise.
    pub pitch_rate_rad_s: f64,
    /// Attitude pitch (rad), with bias and noise.
    pub pitch_rad: f64,
    /// Pitot airspeed (m/s), lagged, with zero drift and noise.
    pub airspeed_mps: f64,
    /// Rangefinder altitude above the water plane (m), with bias,
    /// noise, spikes, dropouts and slant-range residual.
    pub altitude_m: f64,
    /// Headwind estimate input (m/s): measured pitot airspeed minus
    /// delayed GNSS ground speed along the measured heading.
    pub headwind_mps: f64,
    /// Vertical specific force (m/s², down positive) from the IMU
    /// accelerometer, with bias and vibration noise.
    pub specific_force_down_mps2: f64,
    /// Heading (rad), with bias and noise.
    pub heading_rad: f64,
    /// Yaw rate r (rad/s), with bias and vibration noise.
    pub yaw_rate_rad_s: f64,
    /// Pilot (CG) position (m) from the rail encoder channel.
    pub pilot_position_m: Option<f64>,
}

/// The single truth-receiving boundary of the sensor imitation:
/// truth-side inputs of one measurement, assembled by the
/// simulation owner from the accepted state and wrapped by
/// [`SensorObservationModel`] into the shared [`SensorFrame`].
/// This type never crosses the external-controller boundary, and
/// no second truth intake exists for external controllers.
#[derive(Clone, Copy, Debug)]
pub struct SensorTruth {
    /// True pitch rate q (rad/s).
    pub pitch_rate_rad_s: f64,
    /// True pitch (rad).
    pub pitch_rad: f64,
    /// True airspeed (m/s).
    pub airspeed_mps: f64,
    /// True altitude above water (m).
    pub altitude_m: f64,
    /// GNSS ground velocity (NED m/s) at the composite CG.
    pub ground_velocity_ned_mps: [f64; 3],
    /// True vertical specific force, down positive (m/s²).
    pub specific_force_down_mps2: f64,
    /// True heading (rad).
    pub heading_rad: f64,
    /// True yaw rate r (rad/s).
    pub yaw_rate_rad_s: f64,
    /// True pilot position (m).
    pub pilot_position_m: f64,
}

/// Stateful sensor model wrapping the truth into a [`SensorFrame`]:
/// the analyzer's representative real-sensor parameters (stage 2),
/// with per-flight biases drawn from the flight seed. The frame
/// updates at 50 Hz and is held between updates; re-measuring the
/// same tick returns the identical frame, so a repeated Evaluate
/// issue cannot advance the noise sequence.
#[derive(Clone, Debug)]
pub struct SensorObservationModel {
    rng: u64,
    gyro_bias_rad_s: f64,
    theta_bias_rad: f64,
    heading_bias_rad: f64,
    airspeed_bias_mps: f64,
    altitude_bias_m: f64,
    accel_bias_mps2: f64,
    lagged_airspeed_mps: Option<f64>,
    held_altitude_m: Option<f64>,
    gnss_delay_line: [f64; 31],
    gnss_delay_len: usize,
    wind_estimate_mps: Option<f64>,
    last_tick: Option<u64>,
    last_frame: Option<SensorFrame>,
}

impl SensorObservationModel {
    /// Seeds the per-flight biases and noise stream. The same seed
    /// reproduces the same sensor realization for the same flight.
    pub fn new(seed: u64) -> Self {
        let mut model = Self {
            rng: seed ^ 0x5EED_5E15_0B5E_1201,
            gyro_bias_rad_s: 0.0,
            theta_bias_rad: 0.0,
            heading_bias_rad: 0.0,
            airspeed_bias_mps: 0.0,
            altitude_bias_m: 0.0,
            accel_bias_mps2: 0.0,
            lagged_airspeed_mps: None,
            held_altitude_m: None,
            gnss_delay_line: [0.0; 31],
            gnss_delay_len: 0,
            wind_estimate_mps: None,
            last_tick: None,
            last_frame: None,
        };
        // Bias dispersions follow the analyzer Monte Carlo draw.
        model.gyro_bias_rad_s = 0.0017 * model.gaussian();
        model.theta_bias_rad = 0.0070 * model.gaussian();
        model.heading_bias_rad = 0.0070 * model.gaussian();
        model.airspeed_bias_mps = 0.15 * model.gaussian();
        model.altitude_bias_m = 0.075 * model.gaussian();
        model.accel_bias_mps2 = 0.05 * model.gaussian();
        model
    }

    fn uniform(&mut self) -> f64 {
        // SplitMix64: deterministic across platforms and builds.
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }

    fn gaussian(&mut self) -> f64 {
        let u1 = self.uniform().max(1e-300);
        let u2 = self.uniform();
        libm::sqrt(-2.0 * libm::log(u1)) * libm::cos(2.0 * core::f64::consts::PI * u2)
    }

    /// Measures one accepted tick. Odd ticks hold the previous
    /// 50 Hz frame; the same tick always yields the same frame.
    pub fn measure(&mut self, tick: u64, truth: SensorTruth) -> SensorFrame {
        if self.last_tick == Some(tick)
            && let Some(frame) = self.last_frame
        {
            return frame;
        }
        if tick % 2 == 1
            && let Some(frame) = self.last_frame
        {
            self.last_tick = Some(tick);
            return frame;
        }
        let dt = 2.0 * crate::PHYSICS_DT_SECONDS;
        let pitch_rate = truth.pitch_rate_rad_s + self.gyro_bias_rad_s + 0.005 * self.gaussian();
        let pitch = truth.pitch_rad + self.theta_bias_rad + 0.002 * self.gaussian();
        let heading = truth.heading_rad + self.heading_bias_rad + 0.002 * self.gaussian();
        let yaw_rate = truth.yaw_rate_rad_s + self.gyro_bias_rad_s + 0.005 * self.gaussian();

        // Pitot: first-order response lag, then zero drift and noise.
        let lagged = self.lagged_airspeed_mps.get_or_insert(truth.airspeed_mps);
        *lagged += dt / (0.25 + dt) * (truth.airspeed_mps - *lagged);
        let airspeed = (*lagged + self.airspeed_bias_mps + 0.08 * self.gaussian()).max(0.0);

        // Rangefinder: slant range along the body down axis, bias,
        // noise doubled in the flare band, spikes and dropout hold,
        // referred back with the measured pitch.
        let noise_scale = if truth.altitude_m < 2.5 { 2.0 } else { 1.0 };
        let slant = truth.altitude_m / libm::cos(truth.pitch_rad).max(0.5);
        let mut measured_range =
            slant + self.altitude_bias_m + noise_scale * 0.03 * self.gaussian();
        if self.uniform() < 0.005 {
            measured_range += 0.30 * self.gaussian();
        }
        if self.uniform() < 0.02
            && let Some(held) = self.held_altitude_m
        {
            measured_range = held;
        }
        self.held_altitude_m = Some(measured_range);
        let altitude = measured_range * libm::cos(pitch);

        // Headwind: measured pitot airspeed minus the GNSS ground
        // speed along the measured heading through a 0.3 s delay
        // line, then the 1 s estimate lag. Only the GNSS side is
        // delayed; no wind truth enters the computation.
        let ground_speed = truth.ground_velocity_ned_mps[0] * libm::cos(heading)
            + truth.ground_velocity_ned_mps[1] * libm::sin(heading);
        if self.gnss_delay_len < self.gnss_delay_line.len() {
            self.gnss_delay_line[self.gnss_delay_len] = ground_speed;
            self.gnss_delay_len += 1;
        } else {
            self.gnss_delay_line.copy_within(1.., 0);
            self.gnss_delay_line[30] = ground_speed;
        }
        let delayed_gnss = self.gnss_delay_line[0];
        let raw_headwind = airspeed - delayed_gnss;
        let estimate = self.wind_estimate_mps.get_or_insert(raw_headwind + 0.2);
        *estimate += dt / (1.0 + dt) * (raw_headwind - *estimate);
        let headwind = *estimate + 0.10 * self.gaussian();

        let frame = SensorFrame {
            pitch_rate_rad_s: pitch_rate,
            pitch_rad: pitch,
            airspeed_mps: airspeed,
            altitude_m: altitude,
            headwind_mps: headwind,
            specific_force_down_mps2: truth.specific_force_down_mps2
                + self.accel_bias_mps2
                + 0.15 * self.gaussian(),
            heading_rad: heading,
            yaw_rate_rad_s: yaw_rate,
            pilot_position_m: Some(truth.pilot_position_m),
        };
        self.last_tick = Some(tick);
        self.last_frame = Some(frame);
        frame
    }
}

#[cfg(test)]
mod sensor_tests {
    use super::*;

    fn truth() -> SensorTruth {
        SensorTruth {
            pitch_rate_rad_s: 0.01,
            pitch_rad: 0.02,
            airspeed_mps: 9.0,
            altitude_m: 8.0,
            ground_velocity_ned_mps: [8.0, 0.0, 0.25],
            specific_force_down_mps2: -9.8,
            heading_rad: 0.0,
            yaw_rate_rad_s: 0.0,
            pilot_position_m: 0.1,
        }
    }

    #[test]
    fn frame_is_sensor_observation_not_truth() {
        let mut model = SensorObservationModel::new(42);
        let frame = model.measure(0, truth());
        assert_ne!(frame.airspeed_mps, 9.0);
        assert_ne!(frame.altitude_m, 8.0);
        assert_ne!(frame.pitch_rad, 0.02);
        // Same tick re-measure and the held 50 Hz tick are identical.
        assert_eq!(model.measure(0, truth()), frame);
        assert_eq!(model.measure(1, truth()), frame);
        // The next update differs and the same seed reproduces it.
        let next = model.measure(2, truth());
        let mut replay = SensorObservationModel::new(42);
        assert_eq!(replay.measure(0, truth()), frame);
        assert_eq!(replay.measure(2, truth()), next);
    }
}
