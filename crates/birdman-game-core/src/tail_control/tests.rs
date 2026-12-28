use super::pid::PidObstruction;
use super::*;
use crate::FbwAuthority;

fn pid(kp: f64, ki: f64, kd: f64) -> PidConfig {
    PidConfig::try_new(kp, ki, kd, [-1.0, 1.0], [-2.0, 2.0], 0.0).unwrap()
}

#[test]
fn cooperative_candidate_checks_hardware_and_admits_the_actual_interval() {
    let profile = profile(
        PitchController::Rate {
            rate: pid(0.2, 0.4, 0.03),
        },
        YawController::Rate {
            rate: pid(0.2, 0.3, 0.02),
        },
        0.6,
    )
    .with_angle_of_attack_guard(
        TailAngleOfAttackGuard::try_new([-0.09, 0.09], 0.0, 0.5, 1.0, 1.6).unwrap(),
    );
    let memory = TailControllerState::try_new(Some(0.3)).unwrap();
    let previous = TailIncidence::try_new(0.03, -0.02).unwrap();
    let limits = [TailActuatorLimits::try_new([-0.2, 0.2], 0.2).unwrap(); 2];
    let mut observed = observation(0.1, -0.2, Some([0.2, 0.1, 0.3]));
    observed.datum_alpha_rad = Some(0.15);
    let candidate = advance_tail_control(
        previous,
        memory,
        profile,
        ControlMode::Shared(FbwAuthority::try_new(0.6).unwrap()),
        TailPilotIntent::try_new(0.4, -0.3).unwrap(),
        TailRateTarget::try_new(0.2, -0.1).unwrap(),
        observed,
        0.01,
        limits,
    )
    .unwrap();
    let host =
        advance_tail_actuators(previous, candidate.hardware().requested(), limits, 0.01).unwrap();
    assert_eq!(host, candidate.hardware());
    for actual_seconds in [0.0, 0.003, 0.01] {
        let accepted = candidate
            .admitted_state_with_hardware(actual_seconds, host)
            .unwrap();
        assert_eq!(accepted, candidate.admitted_state(actual_seconds).unwrap());
        if actual_seconds == 0.0 {
            assert_eq!(accepted, memory);
        }
    }
    let mismatched = TailActuatorUpdate::try_from_recorded(
        host.requested(),
        host.structural_target(),
        host.incidence(),
        host.obstruction_mask() ^ 1,
    )
    .unwrap();
    assert_eq!(
        candidate.admitted_state_with_hardware(0.01, mismatched),
        Err(TailControlError::InvalidController)
    );
    let limited = advance_tail_actuators(
        previous,
        TailIncidenceRequest::try_new(f64::MAX, -f64::MAX).unwrap(),
        limits,
        0.01,
    )
    .unwrap();
    assert_eq!(
        limited.structural_target(),
        TailIncidence::try_new(0.2, -0.2).unwrap()
    );
    assert_eq!(limited.obstruction_mask(), 0x5a);
    assert!(TailIncidenceRequest::try_new(f64::NAN, 0.0).is_err());
}

fn observation(q: f64, r: f64, euler_rad: Option<[f64; 3]>) -> TailControlObservation {
    TailControlObservation {
        body_rate: BodyVector::try_new(0.0, q, r).unwrap(),
        euler_rad,
        airspeed_mps: 10.0,
        datum_alpha_rad: None,
        true_state: None,
    }
}

fn profile(pitch: PitchController, yaw: YawController, authority: f64) -> TailControlProfile {
    TailControlProfile::try_new(
        pitch,
        yaw,
        [[-0.2, 0.2]; 2],
        [[-1.0, 1.0]; 2],
        authority,
        ControllerReference::try_new(0.0, 10.0).unwrap(),
    )
    .unwrap()
}

fn evaluated(
    memory: TailControllerState,
    profile: TailControlProfile,
    mode: ControlMode,
    pilot: TailPilotIntent,
    target: TailRateTarget,
    observation: TailControlObservation,
) -> TailControlUpdate {
    advance_tail_control(
        TailIncidence::neutral(),
        memory,
        profile,
        mode,
        pilot,
        target,
        observation,
        0.1,
        [TailActuatorLimits::try_new([-0.2, 0.2], 100.0).unwrap(); 2],
    )
    .unwrap()
}

#[test]
fn pid_uses_current_integral_and_only_admitted_time_for_next_integral() {
    let config = pid(1.0, 2.0, 3.0);
    let first =
        pid::PidEvaluation::evaluate(config, PidMemory::ZERO, 0.1, 1.0, 0.0, false, -1.0).unwrap();
    assert_eq!(first.output, 0.1);
    let admitted = first.admitted(0.025, 1.0, PidObstruction::NONE).unwrap();
    assert!((admitted.integral() - 0.005).abs() < 1e-15);
    let next =
        pid::PidEvaluation::evaluate(config, admitted, 0.1, 1.0025, 0.025, false, -1.0).unwrap();
    assert!((next.output - (0.1 + 0.005 - 0.3)).abs() < 1e-12);
    assert_eq!(
        first
            .admitted(0.1, 0.0, PidObstruction::NONE)
            .unwrap()
            .integral(),
        0.0
    );
    assert_eq!(
        first
            .admitted(0.1, 1.0, PidObstruction::difference(1.0, 0.0))
            .unwrap()
            .integral(),
        0.0
    );
    let unwind =
        pid::PidEvaluation::evaluate(config, admitted, -0.01, 1.0, 0.025, false, -1.0).unwrap();
    assert!(
        unwind
            .admitted(0.1, 1.0, PidObstruction::difference(1.0, 0.0))
            .unwrap()
            .integral()
            < admitted.integral()
    );
    assert_eq!(
        pid::angle_difference(core::f64::consts::PI, 0.0),
        -core::f64::consts::PI
    );
    let previous = pid::PidEvaluation::evaluate(
        pid(0.0, 0.0, 1.0),
        PidMemory::ZERO,
        0.0,
        core::f64::consts::PI - 0.01,
        0.0,
        true,
        -1.0,
    )
    .unwrap()
    .admitted(0.1, 1.0, PidObstruction::NONE)
    .unwrap();
    let heading = pid::PidEvaluation::evaluate(
        pid(0.0, 0.0, 1.0),
        previous,
        0.0,
        -core::f64::consts::PI + 0.01,
        0.1,
        true,
        -1.0,
    )
    .unwrap();
    assert!((heading.output + 0.2).abs() < 1e-12);
    let filtered = PidConfig::try_new(0.0, 0.0, 1.0, [0.0; 2], [-2.0, 2.0], 0.5).unwrap();
    let previous =
        pid::PidEvaluation::evaluate(filtered, PidMemory::ZERO, 0.0, 1.0, 0.0, false, -1.0)
            .unwrap()
            .admitted(0.1, 1.0, PidObstruction::NONE)
            .unwrap();
    let next =
        pid::PidEvaluation::evaluate(filtered, previous, 0.0, 1.1, 0.1, false, -1.0).unwrap();
    assert!((next.output + 1.0 / 6.0).abs() < 1e-14);
}

#[test]
fn upstream_rate_target_bound_does_not_stop_inner_integral() {
    // Counterexample: demanded q = 0.20 rad/s, target bound 0.10 rad/s,
    // observed q = 0, inner Kp = 0, Ki = 1, Kd = 0, dt = 0.01 s. The
    // inner stage tracks the bounded target, so its integral must grow
    // by Ki * (0.10 - 0) * dt = 0.001 even though the upstream demand
    // was truncated.
    let bounded_profile = |pitch: PitchController| {
        TailControlProfile::try_new(
            pitch,
            YawController::Rate {
                rate: pid(0.0, 0.0, 0.0),
            },
            [[-0.2, 0.2]; 2],
            [[-0.10, 0.10], [-1.0, 1.0]],
            1.0,
            ControllerReference::try_new(0.0, 10.0).unwrap(),
        )
        .unwrap()
    };
    let direct = evaluated(
        TailControllerState::initial(None),
        bounded_profile(PitchController::Rate {
            rate: pid(0.0, 1.0, 0.0),
        }),
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.0, 0.0).unwrap(),
        TailRateTarget::try_new(0.20, 0.0).unwrap(),
        observation(0.0, 0.0, None),
    )
    .admitted_state(0.01)
    .unwrap();
    assert!((direct.stages()[3].integral() - 0.001).abs() < 1e-15);

    // The same bound is downstream of the attitude stage, so it still
    // stops the attitude integral while the inner integral accumulates.
    let cascaded = evaluated(
        TailControllerState::initial(None),
        bounded_profile(PitchController::AttitudeRate {
            attitude: pid(1.0, 1.0, 0.0),
            rate: pid(0.0, 1.0, 0.0),
            pitch_offset_bounds_rad: [-0.5, 0.5],
        }),
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.4, 0.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        observation(0.0, 0.0, Some([0.0; 3])),
    )
    .admitted_state(0.01)
    .unwrap();
    assert_eq!(cascaded.stages()[1].integral(), 0.0);
    assert!((cascaded.stages()[3].integral() - 0.001).abs() < 1e-15);
}

#[test]
fn selected_authority_and_asymmetric_usage_ranges_control_manual_and_rate_p() {
    let selected = profile(
        PitchController::Rate {
            rate: pid(0.2, 0.0, 0.0),
        },
        YawController::Rate {
            rate: pid(0.3, 0.0, 0.0),
        },
        0.5,
    );
    let state = TailControllerState::initial(None);
    let pilot = TailPilotIntent::try_new(0.5, -0.25).unwrap();
    let target = TailRateTarget::try_new(0.1, -0.1).unwrap();
    let observe = observation(0.2, -0.2, None);
    let manual = evaluated(state, selected, ControlMode::Manual, pilot, target, observe);
    let automatic = evaluated(
        state,
        selected,
        ControlMode::Automatic,
        pilot,
        target,
        observe,
    );
    let shared = evaluated(
        state,
        selected,
        ControlMode::Shared(FbwAuthority::try_new(0.9).unwrap()),
        pilot,
        target,
        observe,
    );
    assert!((automatic.incidence().elevator_rad() - 0.02).abs() < 1e-15);
    assert!((automatic.incidence().rudder_rad() + 0.03).abs() < 1e-15);
    assert!(
        (shared.incidence().elevator_rad()
            - (manual.incidence().elevator_rad()
                + 0.5
                    * (automatic.incidence().elevator_rad() - manual.incidence().elevator_rad())))
        .abs()
            < 1e-15
    );
    for (authority, expected) in [(0.0, manual), (1.0, automatic)] {
        let selected = profile(selected.pitch(), selected.yaw(), authority);
        let result = evaluated(
            state,
            selected,
            ControlMode::Shared(FbwAuthority::try_new(0.5).unwrap()),
            pilot,
            target,
            observe,
        );
        assert_eq!(result.incidence(), expected.incidence());
        assert_eq!(
            result.admitted_state(0.1).unwrap(),
            expected.admitted_state(0.1).unwrap()
        );
    }
    let asymmetric = TailControlProfile::try_new(
        selected.pitch(),
        selected.yaw(),
        [[-0.03, 0.08], [-0.12, 0.02]],
        [[-1.0, 1.0]; 2],
        0.5,
        selected.reference(),
    )
    .unwrap();
    let result = evaluated(
        state,
        asymmetric,
        ControlMode::Manual,
        TailPilotIntent::try_new(1.0, -1.0).unwrap(),
        target,
        observe,
    );
    assert_eq!(
        result.incidence(),
        TailIncidence::try_new(-0.03, 0.02).unwrap()
    );
}

#[test]
fn euler_cascade_contributions_recover_requested_pitch_and_heading_rates() {
    let selected = profile(
        PitchController::AttitudeRate {
            attitude: pid(1.0, 0.0, 0.0),
            rate: pid(1.0, 0.0, 0.0),
            pitch_offset_bounds_rad: [-0.5, 0.5],
        },
        YawController::HeadingRate {
            heading: pid(1.0, 0.0, 0.0),
            rate: pid(1.0, 0.0, 0.0),
            heading_rate_bounds_rad_per_second: [-0.2, 0.2],
        },
        1.0,
    );
    let result = evaluated(
        TailControllerState::initial(Some(0.1)),
        selected,
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.2, 0.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        observation(0.0, 0.0, Some([0.7, 0.0, 0.0])),
    );
    let q = -result.incidence().elevator_rad();
    let r = -result.incidence().rudder_rad();
    assert!((q * libm::cos(0.7) - r * libm::sin(0.7) - 0.1).abs() < 1e-14);
    assert!((q * libm::sin(0.7) + r * libm::cos(0.7) - 0.1).abs() < 1e-14);
    let singular = evaluated(
        TailControllerState::initial(Some(0.1)),
        selected,
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.2, 1.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        observation(0.0, 0.0, None),
    );
    assert_eq!(singular.incidence(), TailIncidence::neutral());
    assert_eq!(
        singular.admitted_state(0.1).unwrap().heading_target_rad(),
        Some(0.1)
    );
    // A q-axis limitation blocks further pitch-I accumulation through cos(roll),
    // while the opposite pitch-error direction releases the retained integral.
    let selected = profile(
        PitchController::AttitudeRate {
            attitude: pid(1.0, 1.0, 0.0),
            rate: pid(1.0, 0.0, 0.0),
            pitch_offset_bounds_rad: [-0.5, 0.5],
        },
        selected.yaw(),
        1.0,
    );
    let target = TailRateTarget::try_new(0.0, 0.0).unwrap();
    let initial = TailControllerState::initial(Some(0.1));
    let accumulated = evaluated(
        initial,
        selected,
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.2, 0.0).unwrap(),
        target,
        observation(0.0, 0.0, Some([0.7, 0.0, 0.0])),
    )
    .admitted_state(0.1)
    .unwrap();
    assert!((accumulated.stages()[1].integral() - 0.01).abs() < 1e-14);
    let blocked = evaluated(
        accumulated,
        selected,
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.2, 0.0).unwrap(),
        target,
        observation(-1.0, 0.0, Some([0.7, 0.0, 0.0])),
    )
    .admitted_state(0.1)
    .unwrap();
    assert_eq!(
        blocked.stages()[1].integral(),
        accumulated.stages()[1].integral()
    );
    let released = evaluated(
        blocked,
        selected,
        ControlMode::Automatic,
        TailPilotIntent::try_new(-0.1, 0.0).unwrap(),
        target,
        observation(-1.0, 0.0, Some([0.7, 0.0, 0.0])),
    )
    .admitted_state(0.1)
    .unwrap();
    assert!((released.stages()[1].integral() - 0.005).abs() < 1e-14);
}

#[test]
fn mixed_euler_and_body_rate_axes_solve_the_joint_kinematics() {
    // Counterexample: roll phi = 30 degrees, pitch attitude demand
    // theta_dot* = 0.1 rad/s, yaw body-rate demand r* = 0. The joint
    // solution of q cos(phi) - r sin(phi) = 0.1 and r = 0 is
    // (q, r) = (0.1 / cos(30 deg), 0) = (0.11547..., 0); superposing
    // contributions would give (0.0866, -0.05) and satisfy neither.
    let roll = core::f64::consts::PI / 6.0;
    let attitude_pitch = profile(
        PitchController::AttitudeRate {
            attitude: pid(1.0, 0.0, 0.0),
            rate: pid(1.0, 0.0, 0.0),
            pitch_offset_bounds_rad: [-0.5, 0.5],
        },
        YawController::Rate {
            rate: pid(1.0, 0.0, 0.0),
        },
        1.0,
    );
    let result = evaluated(
        TailControllerState::initial(None),
        attitude_pitch,
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.2, 0.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        observation(0.0, 0.0, Some([roll, 0.0, 0.0])),
    );
    let q = -result.incidence().elevator_rad();
    let r = -result.incidence().rudder_rad();
    assert!((q - 0.1 / libm::cos(roll)).abs() < 1e-14, "q = {q}");
    assert!(r.abs() < 1e-14, "r = {r}");
    assert!((q * libm::cos(roll) - r * libm::sin(roll) - 0.1).abs() < 1e-14);

    // The opposite mixture: q* = 0 with heading demand psi_dot* = 0.1
    // at theta = 0 gives (q, r) = (0, 0.1 / cos(30 deg)).
    let heading_yaw = profile(
        PitchController::Rate {
            rate: pid(1.0, 0.0, 0.0),
        },
        YawController::HeadingRate {
            heading: pid(1.0, 0.0, 0.0),
            rate: pid(1.0, 0.0, 0.0),
            heading_rate_bounds_rad_per_second: [-0.2, 0.2],
        },
        1.0,
    );
    let result = evaluated(
        TailControllerState::initial(Some(0.1)),
        heading_yaw,
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.0, 0.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        observation(0.0, 0.0, Some([roll, 0.0, 0.0])),
    );
    let q = -result.incidence().elevator_rad();
    let r = -result.incidence().rudder_rad();
    assert!(q.abs() < 1e-14, "q = {q}");
    assert!((r - 0.1 / libm::cos(roll)).abs() < 1e-14, "r = {r}");
    assert!((q * libm::sin(roll) + r * libm::cos(roll) - 0.1).abs() < 1e-14);
}

#[test]
fn speed_cascade_sign_and_initial_d_prevent_a_recovery_kick() {
    let selected = profile(
        PitchController::AirspeedAttitudeRate {
            airspeed: pid(0.1, 0.0, 0.0),
            attitude: pid(1.0, 0.0, 10.0),
            rate: pid(1.0, 0.0, 0.0),
            airspeed_bounds_mps: [8.0, 12.0],
            pitch_offset_bounds_rad: [-0.3, 0.3],
        },
        YawController::Rate {
            rate: pid(0.2, 0.0, 0.0),
        },
        1.0,
    );
    let observe = TailControlObservation {
        airspeed_mps: 11.0,
        ..observation(0.0, 0.0, Some([0.0; 3]))
    };
    let update = evaluated(
        TailControllerState::initial(None),
        selected,
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.0, 0.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        observe,
    );
    assert!((update.incidence().elevator_rad() + 0.1).abs() < 1e-15);
    assert_eq!(
        update.admitted_state(0.0).unwrap(),
        TailControllerState::initial(None)
    );
    let memory = update.admitted_state(0.1).unwrap();
    assert_eq!(memory.stages()[1].filtered_derivative(), 0.0);
}

#[test]
fn invalid_controller_values_and_intermediate_overflow_are_rejected() {
    assert!(PidConfig::try_new(-1.0, 0.0, 0.0, [0.0; 2], [-0.2, 0.2], 0.0).is_err());
    assert!(PidConfig::try_new(1.0, f64::NAN, 0.0, [0.0; 2], [-0.2, 0.2], 0.0).is_err());
    assert!(PidConfig::try_new(1.0, 0.0, 0.0, [-1.0, -0.1], [-0.2, 0.2], 0.0).is_err());
    assert!(
        pid::PidEvaluation::evaluate(
            pid(f64::MAX, 0.0, 0.0),
            PidMemory::ZERO,
            2.0,
            0.0,
            0.0,
            false,
            -1.0
        )
        .is_err()
    );
    assert!(TailRateTarget::try_new(2.0, -3.0).is_ok());
}

#[test]
fn pilot_position_mapping_preserves_trim_endpoints_and_explicit_hold() {
    let aircraft = crate::TestAircraft::try_new().unwrap().aircraft();
    let mapping = TailPilotPositionMapping::try_new(&aircraft, 0.12).unwrap();
    let mut held = mapping.trim_target();
    assert_eq!(held.position_m(), 0.12);
    for (normalized, expected) in [
        (-1.0, -0.4),
        (-0.5, -0.14),
        (0.0, 0.12),
        (0.5, 0.26),
        (1.0, 0.4),
    ] {
        held = mapping
            .resolve(
                &aircraft,
                held,
                TailPilotPositionCommand::Set(
                    TailPilotPositionIntent::try_new(normalized).unwrap(),
                ),
            )
            .unwrap();
        assert!((held.position_m() - expected).abs() < 1.0e-16);
        assert_eq!(
            mapping
                .resolve(&aircraft, held, TailPilotPositionCommand::Hold)
                .unwrap(),
            held
        );
    }
    let neutral = mapping
        .resolve(
            &aircraft,
            held,
            TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(0.0).unwrap()),
        )
        .unwrap();
    assert_eq!(neutral, mapping.trim_target());
    assert_ne!(neutral.position_m(), 0.0);
}

#[test]
fn pilot_position_mapping_rejects_invalid_intent_and_trim_without_changing_the_target() {
    let aircraft = crate::TestAircraft::try_new().unwrap().aircraft();
    let mapping = TailPilotPositionMapping::try_new(&aircraft, 0.12).unwrap();
    let previous = mapping.trim_target();
    for invalid in [-1.0000000000000002, 1.0000000000000002] {
        assert_eq!(
            TailPilotPositionIntent::try_new(invalid),
            Err(TailControlError::InvalidPilotIntent)
        );
    }
    assert_eq!(
        TailPilotPositionIntent::try_new(f64::NAN),
        Err(TailControlError::NonFinite)
    );
    assert_eq!(
        TailPilotPositionMapping::try_new(&aircraft, 0.41),
        Err(crate::DynamicsError::PilotOutOfRange)
    );
    assert_eq!(
        TailPilotPositionMapping::try_new(&aircraft, f64::NAN),
        Err(crate::DynamicsError::NonFinite)
    );
    assert_eq!(previous, mapping.trim_target());
}

#[test]
fn pilot_position_inverse_preserves_trim_endpoints_and_round_trips_held_targets() {
    for bounds in [[-0.4, 0.4], [-0.1, 0.08], [-0.8, 0.6]] {
        let aircraft = crate::AircraftModel::try_new(
            30.0,
            crate::InertiaTensor::diagonal(1.0, 1.0, 1.0).unwrap(),
            70.0,
            0.0,
            bounds[0],
            bounds[1],
            0.5,
            1.0,
            [0.0; 3],
            [crate::TailActuatorLimits::try_new([-0.2, 0.2], 1.0).unwrap(); 2],
        )
        .unwrap();
        for trim in [bounds[0], (bounds[0] + bounds[1]) * 0.3, bounds[1]] {
            let mapping = TailPilotPositionMapping::try_new(&aircraft, trim).unwrap();
            for normalized in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                let held = mapping
                    .resolve(
                        &aircraft,
                        mapping.trim_target(),
                        TailPilotPositionCommand::Set(
                            TailPilotPositionIntent::try_new(normalized).unwrap(),
                        ),
                    )
                    .unwrap();
                let recovered = mapping.normalized_target(held).unwrap();
                if held == mapping.trim_target() {
                    assert_eq!(recovered.value(), 0.0);
                } else {
                    assert!((recovered.value() - normalized).abs() < 1.0e-15);
                }
                let reapplied = mapping
                    .resolve(&aircraft, held, TailPilotPositionCommand::Set(recovered))
                    .unwrap();
                assert!((reapplied.position_m() - held.position_m()).abs() <= 2.0 * f64::EPSILON);
            }
        }
    }
}

#[test]
fn pilot_position_inverse_rejects_targets_from_a_different_physical_travel() {
    let aircraft = crate::AircraftModel::try_new(
        30.0,
        crate::InertiaTensor::diagonal(1.0, 1.0, 1.0).unwrap(),
        70.0,
        0.0,
        -0.6,
        0.6,
        0.5,
        1.0,
        [0.0; 3],
        [crate::TailActuatorLimits::try_new([-0.2, 0.2], 1.0).unwrap(); 2],
    )
    .unwrap();
    let narrow_aircraft = crate::TestAircraft::try_new().unwrap().aircraft();
    let mapping = TailPilotPositionMapping::try_new(&narrow_aircraft, 0.12).unwrap();
    for position in [-0.5, -0.400_000_000_000_000_1, 0.400_000_000_000_000_1, 0.5] {
        let target = crate::PilotPositionTarget::try_new(&aircraft, position).unwrap();
        assert_eq!(
            mapping.normalized_target(target),
            Err(crate::DynamicsError::PilotOutOfRange)
        );
        assert_eq!(target.position_m(), position);
    }
}

/// Pre-parameterization pilot-position projection, with the onset fixed at
/// the midpoint of the trim-to-endpoint headroom.
fn legacy_project_pilot_position(
    alpha_interval_rad: [f64; 2],
    trim_alpha_rad: f64,
    preview_seconds: f64,
    requested_position_m: f64,
    trim_position_m: f64,
    datum_alpha_rad: f64,
    observed_pitch_rad_per_second: f64,
) -> f64 {
    let retained_fraction = if requested_position_m < trim_position_m {
        let risk_alpha = datum_alpha_rad + preview_seconds * observed_pitch_rad_per_second.max(0.0);
        let onset_alpha = 0.5 * trim_alpha_rad + 0.5 * alpha_interval_rad[1];
        ((alpha_interval_rad[1] - risk_alpha) / (alpha_interval_rad[1] - onset_alpha))
            .clamp(0.0, 1.0)
    } else if requested_position_m > trim_position_m {
        let risk_alpha = datum_alpha_rad + preview_seconds * observed_pitch_rad_per_second.min(0.0);
        let onset_alpha = 0.5 * alpha_interval_rad[0] + 0.5 * trim_alpha_rad;
        ((risk_alpha - alpha_interval_rad[0]) / (onset_alpha - alpha_interval_rad[0]))
            .clamp(0.0, 1.0)
    } else {
        return requested_position_m;
    };
    if retained_fraction == 1.0 {
        requested_position_m
    } else if retained_fraction == 0.0 {
        trim_position_m
    } else {
        trim_position_m * (1.0 - retained_fraction) + requested_position_m * retained_fraction
    }
}

#[test]
fn guard_onset_fraction_is_validated_and_exposed() {
    assert_eq!(
        TailAngleOfAttackGuard::try_new([-0.09, 0.09], 0.0, f64::NAN, 1.0, 1.6),
        Err(crate::ActuatorError::NonFinite)
    );
    for fraction in [1.0, -0.25] {
        assert_eq!(
            TailAngleOfAttackGuard::try_new([-0.09, 0.09], 0.0, fraction, 1.0, 1.6),
            Err(crate::ActuatorError::InvalidLimit)
        );
    }
    let guard = TailAngleOfAttackGuard::try_new([-0.09, 0.09], 0.0, 0.0, 1.0, 1.6).unwrap();
    assert_eq!(guard.pilot_position_onset_fraction(), 0.0);
    let guard = TailAngleOfAttackGuard::try_new([-0.09, 0.09], 0.0, 0.25, 1.0, 1.6).unwrap();
    assert_eq!(guard.pilot_position_onset_fraction(), 0.25);
}

#[test]
fn guard_midpoint_onset_reproduces_the_previous_projection() {
    let interval = [-0.09, 0.09];
    let trim_alpha = 0.04;
    let guard = TailAngleOfAttackGuard::try_new(interval, trim_alpha, 0.5, 1.0, 1.6).unwrap();
    for requested in [-0.3, -0.1, 0.0, 0.1, 0.3] {
        for datum_alpha in [-0.05, 0.0, 0.04, 0.08] {
            for pitch_rate in [-0.05, 0.0, 0.03, 0.09] {
                let projected =
                    guard.project_pilot_position(requested, 0.0, datum_alpha, pitch_rate);
                let legacy = legacy_project_pilot_position(
                    interval,
                    trim_alpha,
                    1.0,
                    requested,
                    0.0,
                    datum_alpha,
                    pitch_rate,
                );
                assert!(
                    (projected - legacy).abs() <= 1e-12,
                    "requested={requested} datum={datum_alpha} q={pitch_rate}: {projected} vs {legacy}"
                );
            }
        }
    }
}

#[test]
fn guard_onset_fraction_moves_the_attenuation_onset() {
    // Trim alpha 0 and risk alpha 0.03: an onset fraction of 0.5 keeps the
    // request fully, while 0.25 starts attenuation before the risk point.
    let retained = |fraction: f64| {
        let guard =
            TailAngleOfAttackGuard::try_new([-0.09, 0.09], 0.0, fraction, 1.0, 1.6).unwrap();
        guard.project_pilot_position(-0.2, 0.0, 0.03, 0.0)
    };
    assert_eq!(retained(0.5), -0.2);
    let expected_retained = (0.09_f64 - 0.03) / (0.09 - 0.25 * 0.09);
    assert!((retained(0.25) - (-0.2 * expected_retained)).abs() <= 1e-12);
}

fn autopilot_params() -> AnalyzerAutopilotParams {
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

fn autopilot_profile() -> TailControlProfile {
    let speeds = [7.2, 7.6, 8.0, 8.6, 9.25, 10.0, 10.6, 11.2];
    let trim_table =
        AnalyzerAutopilotTrimTable::try_new(&speeds.map(|speed_mps| AnalyzerAutopilotTrimPoint {
            speed_mps,
            pilot_position_m: 0.0,
            pitch_rad: 0.10,
        }))
        .unwrap();
    TailControlProfile::try_new(
        PitchController::AnalyzerAutopilot {
            autopilot: autopilot_params(),
        },
        YawController::AnalyzerHeadingHold {
            heading_hold: AnalyzerHeadingHoldParams {
                heading_gain: 0.6,
                yaw_rate_gain: 0.4,
                rudder_limit_rad: 0.06,
                rudder_tau_seconds: 0.0,
            },
        },
        [[-0.19, 0.19], [-0.06, 0.06]],
        [[-0.2, 0.2]; 2],
        1.0,
        ControllerReference::try_new(0.10, 9.35)
            .unwrap()
            .with_autopilot_trim_table(trim_table),
    )
    .unwrap()
}

#[test]
fn analyzer_heading_hold_keeps_the_sealed_launch_heading_at_315_degrees() {
    let launch_heading = -core::f64::consts::FRAC_PI_4;
    let memory = TailControllerState::try_new(Some(launch_heading)).unwrap();
    let mut observed = observation(0.0, 0.0, Some([0.0, 0.10, launch_heading + 0.05]));
    observed.true_state = Some(TrueStateTailObservation {
        altitude_m: 8.0,
        sink_rate_mps: 0.25,
        pilot_position_m: 0.0,
        heading_rad: Some(launch_heading + 0.05),
        headwind_mps: 0.0,
    });
    // Full right-turn pilot input does not move the sealed target.
    let update = evaluated(
        memory,
        autopilot_profile(),
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.0, 1.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        observed,
    );
    let expected_rudder = -0.6 * (-0.05);
    assert!(
        (update.commands().fbw_incidence_target().rudder_rad() - expected_rudder).abs() < 1.0e-12,
        "{:?}",
        update.commands().fbw_incidence_target()
    );
    let admitted = update.admitted_state(0.01).unwrap();
    assert_eq!(admitted.heading_target_rad(), Some(launch_heading));
}

#[test]
fn analyzer_autopilot_requires_trim_table_and_true_state_observation() {
    let without_table = TailControlProfile::try_new(
        PitchController::AnalyzerAutopilot {
            autopilot: autopilot_params(),
        },
        YawController::Rate {
            rate: pid(0.2, 0.0, 0.0),
        },
        [[-0.19, 0.19], [-0.06, 0.06]],
        [[-0.2, 0.2]; 2],
        1.0,
        ControllerReference::try_new(0.10, 9.35).unwrap(),
    );
    assert_eq!(without_table, Err(TailControlError::InvalidController));

    let result = advance_tail_control(
        TailIncidence::neutral(),
        TailControllerState::initial(Some(0.0)),
        autopilot_profile(),
        ControlMode::Automatic,
        TailPilotIntent::try_new(0.0, 0.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        observation(0.0, 0.0, Some([0.0, 0.10, 0.0])),
        0.01,
        [TailActuatorLimits::try_new([-0.2, 0.2], 100.0).unwrap(); 2],
    );
    assert_eq!(result, Err(TailControlError::InvalidController));
}

#[test]
fn assist_adds_pitch_rate_damping_to_manual_elevator_and_keeps_rudder_manual() {
    let selected = profile(
        PitchController::Rate {
            rate: pid(0.9, 1.0, 0.0),
        },
        YawController::Rate {
            rate: pid(0.9, 1.0, 0.0),
        },
        0.5,
    );
    let state = TailControllerState::initial(None);
    let pilot = TailPilotIntent::try_new(0.5, -0.25).unwrap();
    let target = TailRateTarget::try_new(-0.4, 0.4).unwrap();
    let observe = observation(0.2, -0.2, None);
    let manual = evaluated(state, selected, ControlMode::Manual, pilot, target, observe);
    let assist = evaluated(state, selected, ControlMode::Assist, pilot, target, observe);
    // Manual sensitivity is unchanged; only 0.2 s * q is added to the elevator.
    assert_eq!(
        assist.commands().manual_incidence_target(),
        manual.commands().manual_incidence_target()
    );
    assert!(
        (assist.incidence().elevator_rad()
            - (manual.incidence().elevator_rad() + crate::ASSIST_PITCH_DAMPING_SECONDS * 0.2))
            .abs()
            < 1e-15
    );
    assert_eq!(
        assist.incidence().rudder_rad(),
        manual.incidence().rudder_rad()
    );
    // The recorded feedback component is the damping term alone.
    assert!(
        (assist.commands().fbw_incidence_target().elevator_rad()
            - crate::ASSIST_PITCH_DAMPING_SECONDS * 0.2)
            .abs()
            < 1e-15
    );
    assert_eq!(assist.commands().fbw_incidence_target().rudder_rad(), 0.0);
    // The unused PID cascade integral stays frozen, as in Manual.
    assert!(
        assist
            .admitted_state(0.1)
            .unwrap()
            .stages()
            .iter()
            .all(|stage| stage.integral() == 0.0)
    );
    // The sum is clamped to the existing incidence range on both sides.
    for (nose_up, q, expected) in [(-1.0, 1.0, 0.2), (1.0, -1.0, -0.2)] {
        let clamped = evaluated(
            state,
            selected,
            ControlMode::Assist,
            TailPilotIntent::try_new(nose_up, 0.0).unwrap(),
            target,
            observation(q, 0.0, None),
        );
        assert_eq!(clamped.incidence().elevator_rad(), expected);
    }
}

#[test]
fn assist_keeps_the_builtin_angle_of_attack_guard() {
    let selected = profile(
        PitchController::Rate {
            rate: pid(0.2, 0.0, 0.0),
        },
        YawController::Rate {
            rate: pid(0.2, 0.0, 0.0),
        },
        0.5,
    )
    .with_angle_of_attack_guard(
        TailAngleOfAttackGuard::try_new([-0.09, 0.09], 0.0, 0.5, 1.0, 1.6).unwrap(),
    );
    let mut observe = observation(0.0, 0.0, None);
    observe.datum_alpha_rad = Some(0.09);
    let pilot = TailPilotIntent::try_new(1.0, 0.0).unwrap();
    let target = TailRateTarget::try_new(0.0, 0.0).unwrap();
    let assist = evaluated(
        TailControllerState::initial(None),
        selected,
        ControlMode::Assist,
        pilot,
        target,
        observe,
    );
    // At the upper alpha endpoint the guard projects the nose-up elevator
    // request to neutral, exactly as on the other built-in modes.
    assert_eq!(
        assist.commands().mixed_incidence_target().elevator_rad(),
        -0.2
    );
    assert_eq!(assist.incidence().elevator_rad(), 0.0);
}

#[test]
fn controller_output_carries_tail_incidence_without_a_pilot_position_field() {
    // Exhaustive destructuring is the type-level check: adding a
    // pilot-position (or any other) field to the controller output breaks
    // this test's compilation. Body-position demand enters a tick only as
    // the input owner's PilotPositionDemand; advance_tail_control has no
    // pilot-position parameter and its output cannot originate one.
    let selected = profile(
        PitchController::Rate {
            rate: pid(0.2, 0.0, 0.0),
        },
        YawController::Rate {
            rate: pid(0.2, 0.0, 0.0),
        },
        0.5,
    );
    for mode in [
        ControlMode::Manual,
        ControlMode::Assist,
        ControlMode::Shared(FbwAuthority::try_new(0.5).unwrap()),
        ControlMode::Automatic,
    ] {
        let update = evaluated(
            TailControllerState::initial(None),
            selected,
            mode,
            TailPilotIntent::try_new(0.5, -0.25).unwrap(),
            TailRateTarget::try_new(0.1, -0.1).unwrap(),
            observation(0.2, -0.2, None),
        );
        let TailControlCommands {
            manual,
            feedback,
            mixed,
        } = update.commands();
        assert_eq!(manual, update.commands().manual_incidence_target());
        assert_eq!(feedback, update.commands().fbw_incidence_target());
        assert_eq!(mixed, update.commands().mixed_incidence_target());
        let demand = crate::PilotPositionDemand::new(TailPilotPositionCommand::Hold);
        assert_eq!(demand.command(), TailPilotPositionCommand::Hold);
    }
}
