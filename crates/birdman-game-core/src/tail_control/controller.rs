use super::pid::{PidEvaluation, PidObstruction, angle_difference};
use super::*;

/// Accepted controller memory carried atomically with the physical flight state.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct TailControllerState {
    stages: [PidMemory; 5],
    heading_target_rad: Option<f64>,
    observation_seconds: f64,
}

impl TailControllerState {
    /// Initializes cooperative controller memory from a canonical optional heading.
    pub fn try_new(heading_target_rad: Option<f64>) -> Result<Self, TailControlError> {
        if heading_target_rad
            .is_some_and(|heading| !heading.is_finite() || heading.abs() > core::f64::consts::PI)
        {
            return Err(TailControlError::InvalidController);
        }
        Ok(Self::initial(heading_target_rad))
    }
    pub(crate) const fn initial(heading_target_rad: Option<f64>) -> Self {
        Self {
            stages: [PidMemory::ZERO; 5],
            heading_target_rad,
            observation_seconds: 0.0,
        }
    }
    /// Accepted histories in airspeed, pitch, heading, body-q, body-r order.
    pub const fn stages(self) -> [PidMemory; 5] {
        self.stages
    }
    /// Retained target heading, initialized from the launch attitude.
    pub const fn heading_target_rad(self) -> Option<f64> {
        self.heading_target_rad
    }
}

/// Physical observations at the preceding accepted flight boundary.
#[derive(Clone, Copy, Debug)]
pub struct TailControlObservation {
    /// Positive FRD angular velocity.
    pub body_rate: BodyVector,
    /// Regular roll, pitch and heading; absent at the canonical Euler singularity.
    pub euler_rad: Option<[f64; 3]>,
    /// Composite-CG airspeed in metres per second.
    pub airspeed_mps: f64,
    /// Datum angle of attack, absent for unresolved forward/down flow.
    pub datum_alpha_rad: Option<f64>,
}

/// One command evaluation awaiting successful physical interval admission.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ControllerCandidate {
    previous: TailControllerState,
    stages: [Option<PidEvaluation>; 5],
    unobserved: [bool; 5],
    authority: f64,
    obstruction: [PidObstruction; 5],
    heading_start: Option<f64>,
    heading_rate: f64,
}

impl ControllerCandidate {
    pub(super) fn admitted(self, seconds: f64) -> Result<TailControllerState, TailControlError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(TailControlError::InvalidController);
        }
        if seconds == 0.0 {
            return Ok(self.previous);
        }
        let mut stages = self.previous.stages;
        for (index, stage) in stages.iter_mut().enumerate() {
            if self.unobserved[index] {
                *stage = stage.unobserved();
            }
            if let Some(evaluation) = self.stages[index] {
                *stage = evaluation.admitted(seconds, self.authority, self.obstruction[index])?;
            }
        }
        let heading_target_rad = self.heading_start.map(|heading| {
            if self.heading_rate == 0.0 {
                heading
            } else {
                angle_difference(heading + self.heading_rate * seconds, 0.0)
            }
        });
        if heading_target_rad.is_some_and(|value| !value.is_finite()) {
            return Err(TailControlError::NonFinite);
        }
        Ok(TailControllerState {
            stages,
            heading_target_rad,
            observation_seconds: seconds,
        })
    }
}

/// Computes every cascade and one physical actuator command; admission updates memory separately.
#[expect(
    clippy::too_many_arguments,
    reason = "Explicit immutable controller state, aircraft limits and current observations form one tick input"
)]
pub fn advance_tail_control(
    previous: TailIncidence,
    memory: TailControllerState,
    profile: TailControlProfile,
    mode: ControlMode,
    pilot: TailPilotIntent,
    target: TailRateTarget,
    observation: TailControlObservation,
    timestep_seconds: f64,
    physical_limits: [TailActuatorLimits; 2],
) -> Result<TailControlUpdate, TailControlError> {
    if !timestep_seconds.is_finite() || timestep_seconds <= 0.0 {
        return Err(TailControlError::Actuator(ActuatorError::InvalidTimeStep));
    }
    if !observation.airspeed_mps.is_finite()
        || observation.airspeed_mps < 0.0
        || observation
            .euler_rad
            .is_some_and(|angles| !angles.into_iter().all(f64::is_finite))
        || observation
            .datum_alpha_rad
            .is_some_and(|alpha| !alpha.is_finite())
    {
        return Err(TailControlError::NonFinite);
    }
    let resolved_mode = profile.resolve_mode(mode);
    // Assist adds damping to the pilot command instead of blending the PID
    // cascade, so the cascade integral stays frozen as in Manual.
    let authority = match resolved_mode {
        ControlMode::Manual | ControlMode::Assist => 0.0,
        ControlMode::Shared(authority) => authority.value(),
        ControlMode::Automatic => 1.0,
    };
    let bounds = profile.incidence_bounds_rad();
    let rate_bounds = profile.body_rate_bounds_rad_per_second();
    let map_intent = |intent: f64, [low, high]: [f64; 2]| {
        if intent >= 0.0 {
            intent * high
        } else {
            -intent * low
        }
    };
    let manual = TailIncidence::try_new(
        map_intent(-pilot.nose_up(), bounds[0]),
        map_intent(-pilot.turn_right(), bounds[1]),
    )
    .map_err(TailControlError::Incidence)?;
    let [_, observed_q, observed_r] = observation.body_rate.components();
    let mut candidate = ControllerCandidate {
        previous: memory,
        stages: [None; 5],
        unobserved: [false; 5],
        authority,
        obstruction: [PidObstruction::NONE; 5],
        heading_start: memory.heading_target_rad,
        heading_rate: 0.0,
    };
    let evaluate = |config, index, error, measurement, periodic, sign| {
        PidEvaluation::evaluate(
            config,
            memory.stages[index],
            error,
            measurement,
            memory.observation_seconds,
            periodic,
            sign,
        )
    };
    let mut desired_q = 0.0;
    let mut desired_r = 0.0;
    let mut pitch_rate = None;
    let pitch_pid = match profile.pitch() {
        PitchController::Rate { rate } => {
            desired_q = target.pitch_rad_per_second();
            rate
        }
        PitchController::AttitudeRate {
            attitude,
            rate,
            pitch_offset_bounds_rad,
        } => {
            if let Some([_, pitch, _]) = observation.euler_rad {
                let desired_pitch = profile.reference().trim_pitch_rad()
                    + map_intent(pilot.nose_up(), pitch_offset_bounds_rad);
                let evaluated = evaluate(attitude, 1, desired_pitch - pitch, pitch, false, -1.0)?;
                pitch_rate = Some(evaluated.output);
                candidate.stages[1] = Some(evaluated);
            } else {
                candidate.unobserved[1] = true;
            }
            rate
        }
        PitchController::AirspeedAttitudeRate {
            airspeed,
            attitude,
            rate,
            airspeed_bounds_mps,
            pitch_offset_bounds_rad,
        } => {
            if let Some([_, pitch, _]) = observation.euler_rad {
                let trim_speed = profile.reference().trim_airspeed_mps();
                let speed_target = trim_speed
                    + if pilot.nose_up() >= 0.0 {
                        pilot.nose_up() * (airspeed_bounds_mps[0] - trim_speed)
                    } else {
                        -pilot.nose_up() * (airspeed_bounds_mps[1] - trim_speed)
                    };
                let speed = evaluate(
                    airspeed,
                    0,
                    observation.airspeed_mps - speed_target,
                    observation.airspeed_mps,
                    false,
                    1.0,
                )?;
                let pitch_offset = speed
                    .output
                    .clamp(pitch_offset_bounds_rad[0], pitch_offset_bounds_rad[1]);
                candidate.obstruction[0] = PidObstruction::difference(speed.output, pitch_offset);
                let evaluated = evaluate(
                    attitude,
                    1,
                    profile.reference().trim_pitch_rad() + pitch_offset - pitch,
                    pitch,
                    false,
                    -1.0,
                )?;
                pitch_rate = Some(evaluated.output);
                candidate.stages[0] = Some(speed);
                candidate.stages[1] = Some(evaluated);
            } else {
                candidate.unobserved[0] = true;
                candidate.unobserved[1] = true;
            }
            rate
        }
    };
    let mut heading_rate = None;
    let yaw_pid = match profile.yaw() {
        YawController::Rate { rate } => {
            desired_r = target.yaw_rad_per_second();
            rate
        }
        YawController::HeadingRate {
            heading: heading_pid,
            rate,
            heading_rate_bounds_rad_per_second,
        } => {
            if let Some([_, _, heading]) = observation.euler_rad {
                let heading_target = memory.heading_target_rad.unwrap_or(heading);
                candidate.heading_start = Some(heading_target);
                candidate.heading_rate =
                    map_intent(pilot.turn_right(), heading_rate_bounds_rad_per_second);
                let evaluated = evaluate(
                    heading_pid,
                    2,
                    angle_difference(heading_target, heading),
                    heading,
                    true,
                    -1.0,
                )?;
                heading_rate = Some(evaluated.output);
                candidate.stages[2] = Some(evaluated);
            } else {
                candidate.unobserved[2] = true;
            }
            rate
        }
    };
    // Each axis states one equation in the unknown body rates (q, r):
    // a rate axis fixes q or r directly, an attitude axis fixes the
    // Euler rate theta_dot = q cos(phi) - r sin(phi), and a heading
    // axis fixes psi_dot cos(theta) = q sin(phi) + r cos(phi). Solving
    // the pair jointly is required when the axes mix the two kinds;
    // superposing each demand's body-rate contribution would satisfy
    // neither equation. Without an Euler observation the attitude and
    // heading stages are unobserved and the direct body targets (zero
    // for those axes) stand.
    // Columns of d(q, r) / d(outer demand), for anti-windup propagation.
    let mut pitch_jacobian = [0.0; 2];
    let mut heading_jacobian = [0.0; 2];
    if let Some([roll, pitch, _]) = observation.euler_rad {
        let (sin_roll, cos_roll) = (libm::sin(roll), libm::cos(roll));
        let cos_pitch = libm::cos(pitch);
        let (pitch_row, pitch_rhs) = match pitch_rate {
            Some(theta_dot) => ([cos_roll, -sin_roll], theta_dot),
            None => ([1.0, 0.0], desired_q),
        };
        let (yaw_row, yaw_rhs) = match heading_rate {
            Some(psi_dot) => ([sin_roll, cos_roll], psi_dot * cos_pitch),
            None => ([0.0, 1.0], desired_r),
        };
        let determinant = pitch_row[0] * yaw_row[1] - pitch_row[1] * yaw_row[0];
        if determinant != 0.0 {
            // Inverse rows applied to the demands; a near-singular mixed
            // demand (roll near +/-90 degrees) yields a large body-rate
            // demand that the rate bounds below truncate, with the
            // truncation obstructing the outer stages.
            desired_q = (yaw_row[1] * pitch_rhs - pitch_row[1] * yaw_rhs) / determinant;
            desired_r = (pitch_row[0] * yaw_rhs - yaw_row[0] * pitch_rhs) / determinant;
            if pitch_rate.is_some() {
                pitch_jacobian = [yaw_row[1] / determinant, -yaw_row[0] / determinant];
            }
            if heading_rate.is_some() {
                heading_jacobian = [
                    -pitch_row[1] * cos_pitch / determinant,
                    pitch_row[0] * cos_pitch / determinant,
                ];
            }
        }
    }
    let bounded_q = desired_q.clamp(rate_bounds[0][0], rate_bounds[0][1]);
    let bounded_r = desired_r.clamp(rate_bounds[1][0], rate_bounds[1][1]);
    let pitch = evaluate(
        pitch_pid,
        3,
        bounded_q - observed_q,
        observed_q,
        false,
        -1.0,
    )?;
    let yaw = evaluate(yaw_pid, 4, bounded_r - observed_r, observed_r, false, -1.0)?;
    candidate.stages[3] = Some(pitch);
    candidate.stages[4] = Some(yaw);
    let (feedback, mixed) = if resolved_mode == ControlMode::Assist {
        // Elevator: pilot request plus pitch-rate damping, clamped to the
        // existing controller incidence range. Rudder: pilot request alone.
        // The recorded feedback component is the damping term alone.
        let damping = crate::ASSIST_PITCH_DAMPING_SECONDS * observed_q;
        if !damping.is_finite() {
            return Err(TailControlError::NonFinite);
        }
        (
            TailIncidence::try_new(damping.clamp(bounds[0][0], bounds[0][1]), 0.0)
                .map_err(TailControlError::Incidence)?,
            TailIncidence::try_new(
                (manual.elevator_rad() + damping).clamp(bounds[0][0], bounds[0][1]),
                manual.rudder_rad(),
            )
            .map_err(TailControlError::Incidence)?,
        )
    } else {
        let feedback = TailIncidence::try_new(
            (-pitch.output).clamp(bounds[0][0], bounds[0][1]),
            (-yaw.output).clamp(bounds[1][0], bounds[1][1]),
        )
        .map_err(TailControlError::Incidence)?;
        let blend = |manual, feedback| {
            if authority == 0.0 {
                manual
            } else if authority == 1.0 {
                feedback
            } else {
                manual + authority * (feedback - manual)
            }
        };
        let mixed = TailIncidence::try_new(
            blend(manual.elevator_rad(), feedback.elevator_rad()),
            blend(manual.rudder_rad(), feedback.rudder_rad()),
        )
        .map_err(TailControlError::Incidence)?;
        (feedback, mixed)
    };
    let guarded = if let Some((guard, alpha)) = profile
        .angle_of_attack_guard()
        .zip(observation.datum_alpha_rad)
    {
        guard
            .project_target(mixed, alpha, observed_q, bounds[0])
            .map_err(TailControlError::Incidence)?
    } else {
        mixed
    };
    for axis in 0..2 {
        let [low, high] = physical_limits[axis].incidence_bounds_rad();
        if bounds[axis][0] < low || bounds[axis][1] > high {
            return Err(TailControlError::Actuator(ActuatorError::InvalidLimit));
        }
    }
    let hardware =
        advance_tail_actuators(previous, guarded.into(), physical_limits, timestep_seconds)?;
    let incidence = hardware.incidence();
    // The body-rate target bounds limit what the inner rate stages are
    // asked to track; they are upstream of those stages, so they must not
    // stop the inner integrals from accumulating toward the bounded
    // target. They do obstruct the outer attitude/heading stages, whose
    // demand the bounds truncate, so they join the obstruction only
    // after the inner stages.
    let downstream_obstruction = [
        pitch
            .obstruction()
            .union(PidObstruction::difference(
                pitch.output,
                -feedback.elevator_rad(),
            ))
            .union(PidObstruction::difference(
                -mixed.elevator_rad(),
                -incidence.elevator_rad(),
            )),
        yaw.obstruction()
            .union(PidObstruction::difference(
                yaw.output,
                -feedback.rudder_rad(),
            ))
            .union(PidObstruction::difference(
                -mixed.rudder_rad(),
                -incidence.rudder_rad(),
            )),
    ];
    candidate.obstruction[3] = downstream_obstruction[0];
    candidate.obstruction[4] = downstream_obstruction[1];
    let body_obstruction = [
        PidObstruction::difference(desired_q, bounded_q).union(downstream_obstruction[0]),
        PidObstruction::difference(desired_r, bounded_r).union(downstream_obstruction[1]),
    ];
    if observation.euler_rad.is_some() {
        candidate.obstruction[1] = body_obstruction[0]
            .via(pitch_jacobian[0])
            .union(body_obstruction[1].via(pitch_jacobian[1]));
        candidate.obstruction[2] = body_obstruction[0]
            .via(heading_jacobian[0])
            .union(body_obstruction[1].via(heading_jacobian[1]));
        candidate.obstruction[0] = candidate.obstruction[0]
            .union(candidate.obstruction[1])
            .union(candidate.stages[1].map_or(PidObstruction::NONE, PidEvaluation::obstruction));
    }
    Ok(TailControlUpdate {
        commands: TailControlCommands {
            manual,
            feedback,
            mixed,
        },
        hardware,
        candidate,
    })
}
