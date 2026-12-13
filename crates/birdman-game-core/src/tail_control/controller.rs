use super::autopilot::{
    AnalyzerAutopilotInput, AnalyzerAutopilotMemory, evaluate_analyzer_autopilot,
};
use super::pid::{PidEvaluation, PidObstruction, angle_difference};
use super::*;

/// Accepted controller memory carried atomically with the physical flight state.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(verus_only, vstd::prelude::verus_verify)]
pub struct TailControllerState {
    stages: [PidMemory; 5],
    heading_target_rad: Option<f64>,
    observation_seconds: f64,
    autopilot: AnalyzerAutopilotMemory,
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
            autopilot: AnalyzerAutopilotMemory::INITIAL,
        }
    }
    /// Accepted histories in airspeed, pitch, heading, body-q, body-r order.
    pub const fn stages(self) -> [PidMemory; 5] {
        self.stages
    }
    /// Retained target heading, initialized from the launch attitude. The
    /// analyzer heading hold keeps this launch heading sealed; only the
    /// heading-rate cascade integrates it from pilot turn input.
    pub const fn heading_target_rad(self) -> Option<f64> {
        self.heading_target_rad
    }
    /// Accepted analyzer-autopilot memory.
    pub const fn autopilot(self) -> AnalyzerAutopilotMemory {
        self.autopilot
    }
}

/// True-state observation at the preceding accepted flight boundary: the
/// exact simulated values, with no sensor noise, bias, delay, update period
/// or estimator between the flight state and the controller. Templates that
/// consume it are therefore true-value controllers, not sensor controllers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrueStateTailObservation {
    /// Composite-CG altitude above the still-water plane in metres.
    pub altitude_m: f64,
    /// Composite-CG sink rate in m/s, positive downward.
    pub sink_rate_mps: f64,
    /// Current pilot position relative to the datum in metres. The movable
    /// centre of gravity is observed, never assumed fixed.
    pub pilot_position_m: f64,
    /// True heading in radians; absent at the canonical Euler singularity.
    pub heading_rad: Option<f64>,
    /// Headwind component in m/s opposing the sealed launch heading,
    /// derived from ground-minus-air velocity projected onto that heading.
    pub headwind_mps: f64,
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
    /// True-state observation for templates that consume altitude, sink,
    /// pilot position, heading and headwind; absent when the producer did
    /// not derive it for the selected template.
    pub true_state: Option<TrueStateTailObservation>,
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
    autopilot: Option<AnalyzerAutopilotMemory>,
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
            autopilot: self.autopilot.unwrap_or(self.previous.autopilot),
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
        || observation.true_state.is_some_and(|true_state| {
            ![
                true_state.altitude_m,
                true_state.sink_rate_mps,
                true_state.pilot_position_m,
                true_state.headwind_mps,
            ]
            .into_iter()
            .all(f64::is_finite)
                || true_state
                    .heading_rad
                    .is_some_and(|heading| !heading.is_finite())
        })
    {
        return Err(TailControlError::NonFinite);
    }
    let authority = match profile.resolve_mode(mode) {
        ControlMode::Manual => 0.0,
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
        autopilot: None,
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
    let mut elevator_feedback_rad = None;
    let pitch_pid = match profile.pitch() {
        PitchController::AnalyzerAutopilot { autopilot } => {
            let true_state = observation
                .true_state
                .ok_or(TailControlError::InvalidController)?;
            let trim_table = profile
                .reference()
                .autopilot_trim_table()
                .ok_or(TailControlError::InvalidController)?;
            match observation.euler_rad {
                Some([_, pitch, _]) => {
                    let (elevator, next_memory) = evaluate_analyzer_autopilot(
                        autopilot,
                        trim_table,
                        memory.autopilot,
                        AnalyzerAutopilotInput {
                            pitch_rad: pitch,
                            pitch_rate_rad_per_second: observed_q,
                            airspeed_mps: observation.airspeed_mps,
                            altitude_m: true_state.altitude_m,
                            sink_mps: true_state.sink_rate_mps,
                            pilot_position_m: true_state.pilot_position_m,
                            headwind_mps: true_state.headwind_mps,
                            alpha_rad: observation.datum_alpha_rad,
                        },
                        timestep_seconds,
                    );
                    elevator_feedback_rad = Some(elevator);
                    candidate.autopilot = Some(next_memory);
                }
                // At the Euler singularity pitch is unresolved; hold the
                // previous slew-limited command and keep autopilot memory.
                None => {
                    elevator_feedback_rad = Some(memory.autopilot.previous_elevator_rad());
                }
            }
            None
        }
        PitchController::Rate { rate } => {
            desired_q = target.pitch_rad_per_second();
            Some(rate)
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
            Some(rate)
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
            Some(rate)
        }
    };
    let mut heading_rate = None;
    let mut rudder_feedback_rad = None;
    let yaw_pid = match profile.yaw() {
        YawController::AnalyzerHeadingHold { heading_hold } => {
            // The target is the heading sealed at launch; pilot turn input
            // does not move it under this template.
            let heading_error = match (memory.heading_target_rad, observation.euler_rad) {
                (Some(target_heading), Some([_, _, heading])) => {
                    angle_difference(target_heading, heading)
                }
                _ => 0.0,
            };
            rudder_feedback_rad = Some(
                (-heading_hold.heading_gain * heading_error
                    + heading_hold.yaw_rate_gain * observed_r)
                    .clamp(
                        -heading_hold.rudder_limit_rad,
                        heading_hold.rudder_limit_rad,
                    ),
            );
            None
        }
        YawController::Rate { rate } => {
            desired_r = target.yaw_rad_per_second();
            Some(rate)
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
            Some(rate)
        }
    };
    if let Some([roll, pitch, _]) = observation.euler_rad {
        let (sin_roll, cos_roll) = (libm::sin(roll), libm::cos(roll));
        if let Some(rate) = pitch_rate {
            desired_q += rate * cos_roll;
            desired_r -= rate * sin_roll;
        }
        if let Some(rate) = heading_rate {
            let rate = rate * libm::cos(pitch);
            desired_q += rate * sin_roll;
            desired_r += rate * cos_roll;
        }
    }
    let bounded_q = desired_q.clamp(rate_bounds[0][0], rate_bounds[0][1]);
    let bounded_r = desired_r.clamp(rate_bounds[1][0], rate_bounds[1][1]);
    let pitch = match pitch_pid {
        Some(config) => Some(evaluate(
            config,
            3,
            bounded_q - observed_q,
            observed_q,
            false,
            -1.0,
        )?),
        None => None,
    };
    let yaw = match yaw_pid {
        Some(config) => Some(evaluate(
            config,
            4,
            bounded_r - observed_r,
            observed_r,
            false,
            -1.0,
        )?),
        None => None,
    };
    candidate.stages[3] = pitch;
    candidate.stages[4] = yaw;
    let feedback = TailIncidence::try_new(
        elevator_feedback_rad
            .unwrap_or_else(|| -pitch.expect("pitch PID or autopilot").output)
            .clamp(bounds[0][0], bounds[0][1]),
        rudder_feedback_rad
            .unwrap_or_else(|| -yaw.expect("yaw PID or heading hold").output)
            .clamp(bounds[1][0], bounds[1][1]),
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
    let body_obstruction = [
        pitch.map_or(PidObstruction::NONE, |pitch| {
            PidObstruction::difference(desired_q, bounded_q)
                .union(pitch.obstruction())
                .union(PidObstruction::difference(
                    pitch.output,
                    -feedback.elevator_rad(),
                ))
                .union(PidObstruction::difference(
                    -mixed.elevator_rad(),
                    -incidence.elevator_rad(),
                ))
        }),
        yaw.map_or(PidObstruction::NONE, |yaw| {
            PidObstruction::difference(desired_r, bounded_r)
                .union(yaw.obstruction())
                .union(PidObstruction::difference(
                    yaw.output,
                    -feedback.rudder_rad(),
                ))
                .union(PidObstruction::difference(
                    -mixed.rudder_rad(),
                    -incidence.rudder_rad(),
                ))
        }),
    ];
    candidate.obstruction[3] = body_obstruction[0];
    candidate.obstruction[4] = body_obstruction[1];
    if let Some([roll, pitch, _]) = observation.euler_rad {
        let (sin_roll, cos_roll) = (libm::sin(roll), libm::cos(roll));
        candidate.obstruction[1] = body_obstruction[0]
            .via(cos_roll)
            .union(body_obstruction[1].via(-sin_roll));
        candidate.obstruction[2] = body_obstruction[0]
            .via(sin_roll * libm::cos(pitch))
            .union(body_obstruction[1].via(cos_roll * libm::cos(pitch)));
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
