use super::*;

fn tick(
    input: &mut FlightInputState,
    gamepads: &[FlightGamepadObservation],
    held: f64,
) -> Result<TailFlightTickInput, TailControlError> {
    let result = input.tick_input(
        [[-0.2, 0.2]; 2],
        gamepads,
        held,
        KeyboardControlSettings::default(),
        |step| TailPilotPositionIntent::try_new((held + step / 0.4).clamp(-1.0, 1.0)),
    )?;
    input.confirm_tick(result, false);
    Ok(result)
}

fn key(input: &mut FlightInputState, key: FlightControlKey, pressed: bool, repeat: bool) {
    input.observe_key(FlightKeyObservation {
        key,
        pressed,
        repeat,
    });
}

fn gamepad(slot: u32, generation: u32, axes: [f64; 3]) -> FlightGamepadObservation {
    FlightGamepadObservation {
        identity: FlightDeviceIdentity {
            slot_low: slot,
            slot_high: 0,
            generation,
        },
        connected: true,
        axes: axes.map(Some),
    }
}

fn set_value(input: TailFlightTickInput) -> f64 {
    let TailPilotPositionCommand::Set(value) = input.pilot_position_command() else {
        panic!("expected a pilot target command");
    };
    value.value()
}

#[test]
fn keyboard_pitch_inversion_keeps_other_demands_and_physical_keys() {
    for (pitch, sign) in [
        (FlightControlKey::ArrowUp, 1.0),
        (FlightControlKey::KeyW, 1.0),
        (FlightControlKey::ArrowDown, -1.0),
        (FlightControlKey::KeyS, -1.0),
    ] {
        let mut normal = FlightInputState::default();
        normal.set_active(true);
        let mut inverted = FlightInputState::default();
        inverted.set_active(true);
        for keycode in [pitch, FlightControlKey::ArrowRight, FlightControlKey::KeyL] {
            key(&mut normal, keycode, true, false);
            key(&mut inverted, keycode, true, false);
        }
        let defaults = KeyboardControlSettings::default();
        let settings = KeyboardControlSettings {
            invert_pitch: true,
            ..defaults
        };
        for _ in 0..50 {
            let direct = normal
                .tick_input([[-0.2, 0.2]; 2], &[], 0.0, defaults, |_| {
                    TailPilotPositionIntent::try_new(0.5)
                })
                .unwrap();
            let reversed = inverted
                .tick_input([[-0.2, 0.2]; 2], &[], 0.0, settings, |_| {
                    TailPilotPositionIntent::try_new(0.5)
                })
                .unwrap();
            assert_eq!(
                direct.manual_intent().nose_up(),
                -reversed.manual_intent().nose_up()
            );
            assert_eq!(
                direct.manual_intent().turn_right(),
                reversed.manual_intent().turn_right()
            );
            assert_eq!(
                direct.pilot_position_command(),
                reversed.pilot_position_command()
            );
            assert!(direct.manual_intent().nose_up() * sign > 0.0);
        }
        assert_eq!(normal.accepted_keys(), inverted.accepted_keys());
    }
}

#[test]
fn keyboard_integrates_the_confirmed_target_per_tick_and_clamps_at_its_limit() {
    for bounds in [[-0.1, 0.08], [-0.8, 0.6]] {
        let aircraft = birdman_game_core::AircraftModel::try_new(
            30.0,
            birdman_game_core::InertiaTensor::diagonal(1.0, 1.0, 1.0).unwrap(),
            70.0,
            0.0,
            bounds[0],
            bounds[1],
            0.5,
            1.0,
            [0.0; 3],
            [birdman_game_core::TailActuatorLimits::try_new([-0.2, 0.2], 1.0).unwrap(); 2],
        )
        .unwrap();
        let mapping = birdman_game_core::TailPilotPositionMapping::try_new(&aircraft, 0.0).unwrap();
        for (key_code, endpoint) in [
            (FlightControlKey::KeyJ, bounds[0]),
            (FlightControlKey::KeyL, bounds[1]),
        ] {
            let mut input = FlightInputState::default();
            input.set_active(true);
            key(&mut input, key_code, true, false);
            let held =
                birdman_game_core::PilotPositionTarget::try_new(&aircraft, endpoint).unwrap();
            let normalized = mapping.normalized_target(held).unwrap().value();
            let demand = input
                .tick_input(
                    [[-0.2, 0.2]; 2],
                    &[],
                    normalized,
                    KeyboardControlSettings::default(),
                    |step| {
                        let target = birdman_game_core::PilotPositionTarget::try_new(
                            &aircraft,
                            (held.position_m() + step).clamp(bounds[0], bounds[1]),
                        )
                        .map_err(|_| TailControlError::InvalidPilotIntent)?;
                        mapping
                            .normalized_target(target)
                            .map_err(|_| TailControlError::InvalidPilotIntent)
                    },
                )
                .unwrap();
            assert_eq!(
                mapping
                    .resolve(&aircraft, held, demand.pilot_position_command())
                    .unwrap()
                    .position_m(),
                endpoint
            );
            input.confirm_tick(demand, false);
            key(&mut input, key_code, false, false);
            assert_eq!(
                tick(&mut input, &[], normalized)
                    .unwrap()
                    .pilot_position_command(),
                TailPilotPositionCommand::Hold
            );
        }
    }
    let mut input = FlightInputState::default();
    input.set_active(true);
    key(&mut input, FlightControlKey::KeyL, true, false);
    let first = tick(&mut input, &[], 0.4).unwrap();
    assert_eq!(
        first.pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    assert_eq!(
        tick(&mut input, &[], 0.41)
            .unwrap()
            .pilot_motion_admission(),
        TailPilotMotionAdmission::Continued
    );
    assert!((set_value(first) - 0.41).abs() < 1e-12);
    let second = tick(&mut input, &[], set_value(first)).unwrap();
    assert!((set_value(second) - 0.42).abs() < 1e-12);
    assert_eq!(set_value(tick(&mut input, &[], 0.999).unwrap()), 1.0);
    key(&mut input, FlightControlKey::KeyL, false, false);
    assert_eq!(
        tick(&mut input, &[], 0.9).unwrap().pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    key(&mut input, FlightControlKey::KeyJ, true, false);
    assert_eq!(set_value(tick(&mut input, &[], -0.999).unwrap()), -1.0);
    key(&mut input, FlightControlKey::KeyJ, false, false);
    for curve in [
        KeyboardResponseCurve::Linear,
        KeyboardResponseCurve::Smoothstep,
    ] {
        input.invalidate();
        let settings = KeyboardControlSettings {
            curve,
            sensitivity: 0.5,
            ..KeyboardControlSettings::default()
        };
        key(&mut input, FlightControlKey::ArrowUp, true, false);
        let mut demand = 0.0;
        for _ in 0..50 {
            demand = input
                .tick_input([[-0.2, 0.2]; 2], &[], 0.0, settings, |_| unreachable!())
                .unwrap()
                .manual_intent()
                .nose_up();
        }
        assert_eq!(demand, 0.5);
        key(&mut input, FlightControlKey::ArrowUp, false, false);
        let release = input
            .tick_input([[-0.2, 0.2]; 2], &[], 0.0, settings, |_| unreachable!())
            .unwrap()
            .manual_intent()
            .nose_up();
        assert!(release > 0.0 && release < demand);
        key(&mut input, FlightControlKey::ArrowDown, true, false);
        for _ in 0..100 {
            demand = input
                .tick_input([[-0.2, 0.2]; 2], &[], 0.0, settings, |_| unreachable!())
                .unwrap()
                .manual_intent()
                .nose_up();
        }
        assert_eq!(demand, -0.5);
        key(&mut input, FlightControlKey::ArrowUp, true, false);
        for _ in 0..50 {
            demand = input
                .tick_input([[-0.2, 0.2]; 2], &[], 0.0, settings, |_| unreachable!())
                .unwrap()
                .manual_intent()
                .nose_up();
        }
        assert_eq!(demand, 0.0);
    }
    use FlightControlKey::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, KeyA, KeyD, KeyS, KeyW};
    for (arrow, alias, opposite, axis, sign) in [
        (ArrowUp, KeyW, KeyS, 0, 1.0),
        (ArrowDown, KeyS, KeyW, 0, -1.0),
        (ArrowLeft, KeyA, KeyD, 1, -1.0),
        (ArrowRight, KeyD, KeyA, 1, 1.0),
    ] {
        for release_order in [[arrow, alias], [alias, arrow]] {
            input.invalidate();
            key(&mut input, arrow, true, false);
            key(&mut input, alias, true, false);
            for _ in 0..50 {
                tick(&mut input, &[], 0.0).unwrap();
            }
            key(&mut input, release_order[0], false, false);
            let demand = tick(&mut input, &[], 0.0).unwrap().manual_intent();
            assert_eq!([demand.nose_up(), demand.turn_right()][axis], sign);
            key(&mut input, opposite, true, false);
            for _ in 0..50 {
                tick(&mut input, &[], 0.0).unwrap();
            }
            let demand = tick(&mut input, &[], 0.0).unwrap().manual_intent();
            assert_eq!([demand.nose_up(), demand.turn_right()][axis], 0.0);
            key(&mut input, opposite, false, false);
            key(&mut input, release_order[1], false, false);
            assert_eq!(input.accepted_keys(), [false; 13]);
        }
    }
}

#[test]
fn activation_and_resume_accept_release_then_fresh_press_instead_of_held_repeats() {
    let mut input = FlightInputState::default();
    key(&mut input, FlightControlKey::ArrowUp, true, false);
    input.set_active(true);
    key(&mut input, FlightControlKey::ArrowUp, true, true);
    assert_eq!(input.accepted_keys(), [false; 13]);
    assert_eq!(
        tick(&mut input, &[], 0.0)
            .unwrap()
            .manual_intent()
            .nose_up(),
        0.0
    );
    key(&mut input, FlightControlKey::KeyW, true, false);
    assert!(input.accepted_keys()[9] && !input.accepted_keys()[0]);
    assert_eq!(
        tick(&mut input, &[], 0.0)
            .unwrap()
            .manual_intent()
            .nose_up(),
        0.02
    );
    key(&mut input, FlightControlKey::KeyW, false, false);
    assert_eq!(
        tick(&mut input, &[], 0.0)
            .unwrap()
            .manual_intent()
            .nose_up(),
        0.0
    );
    assert_eq!(input.accepted_keys(), [false; 13]);
    key(&mut input, FlightControlKey::ArrowUp, false, false);
    key(&mut input, FlightControlKey::ArrowUp, true, false);
    assert!(input.accepted_keys()[0]);
    input.observe_action_key(FlightActionKey::Camera, true);
    assert!(input.accepted_keys()[6]);
    input.observe_action_key(FlightActionKey::Camera, false);
    assert!(!input.accepted_keys()[6]);
    assert_eq!(
        tick(&mut input, &[], 0.0)
            .unwrap()
            .manual_intent()
            .nose_up(),
        0.02
    );
    input.set_active(false);
    assert!(!input.accepted_keys()[0]);
    key(&mut input, FlightControlKey::ArrowUp, true, true);
    input.set_active(true);
    key(&mut input, FlightControlKey::ArrowUp, true, true);
    assert_eq!(
        tick(&mut input, &[], 0.0)
            .unwrap()
            .manual_intent()
            .nose_up(),
        0.0
    );
    key(&mut input, FlightControlKey::ArrowUp, false, false);
    key(&mut input, FlightControlKey::ArrowUp, true, false);
    assert!(input.accepted_keys()[0]);
    assert_eq!(
        tick(&mut input, &[], 0.0)
            .unwrap()
            .manual_intent()
            .nose_up(),
        0.02
    );
    input.invalidate();
    assert_eq!(input.accepted_keys(), [false; 13]);
    for alias in [
        FlightControlKey::KeyW,
        FlightControlKey::KeyS,
        FlightControlKey::KeyA,
        FlightControlKey::KeyD,
    ] {
        input.set_active(false);
        key(&mut input, alias, true, false);
        input.set_active(true);
        key(&mut input, alias, true, true);
        assert_eq!(input.accepted_keys(), [false; 13]);
        key(&mut input, alias, false, false);
        key(&mut input, alias, true, false);
        assert_ne!(input.accepted_keys, 0);
        input.invalidate();
        assert_eq!(input.accepted_keys(), [false; 13]);
    }
    input.set_active(true);
    key(&mut input, FlightControlKey::KeyL, true, false);
    let settings = KeyboardControlSettings::default();
    assert_eq!(
        input.tick_input([[-0.2, 0.2]; 2], &[], 0.0, settings, |_| Err(
            TailControlError::InvalidPilotIntent
        )),
        Err(TailControlError::InvalidPilotIntent)
    );
    let uncommitted = input
        .tick_input([[-0.2, 0.2]; 2], &[], 0.0, settings, |_| {
            TailPilotPositionIntent::try_new(0.1)
        })
        .unwrap();
    assert_eq!(
        uncommitted.pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    // NoElapsed and a failed tick do not call confirm_tick, so the same observation remains.
    assert_eq!(
        input
            .tick_input([[-0.2, 0.2]; 2], &[], 0.0, settings, |_| {
                TailPilotPositionIntent::try_new(0.1)
            })
            .unwrap()
            .pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    input.confirm_tick(uncommitted, false);
    assert_eq!(
        tick(&mut input, &[], 0.1).unwrap().pilot_motion_admission(),
        TailPilotMotionAdmission::Continued
    );
    key(&mut input, FlightControlKey::KeyL, false, false);
    assert_eq!(
        tick(&mut input, &[], 0.1).unwrap().pilot_motion_admission(),
        TailPilotMotionAdmission::Continued
    );
    key(&mut input, FlightControlKey::KeyL, true, false);
    assert_eq!(
        tick(&mut input, &[], 0.1).unwrap().pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    // The touch source uses the same one-shot admission and elapsed-tick confirmation.
    input.invalidate();
    let touch = |phase, value| FlightTouchObservation {
        generation: 1,
        control: FlightTouchControl::PilotSlider,
        phase,
        axes: [value, 0.0],
    };
    assert!(input.observe_touch(touch(FlightTouchPhase::Acquire, 0.0)));
    assert_eq!(
        tick(&mut input, &[], 0.0).unwrap().pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    let uncommitted_touch = |input: &mut FlightInputState| {
        input
            .tick_input(
                [[-0.2, 0.2]; 2],
                &[],
                0.0,
                KeyboardControlSettings::default(),
                |_| unreachable!(),
            )
            .unwrap()
    };
    let first = uncommitted_touch(&mut input);
    assert_eq!(
        first.pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    assert_eq!(
        uncommitted_touch(&mut input).pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    input.confirm_tick(first, false);
    assert_eq!(
        tick(&mut input, &[], 0.0).unwrap().pilot_motion_admission(),
        TailPilotMotionAdmission::Continued
    );
    input.observe_pilot_stop(true);
    assert!(input.observe_touch(touch(FlightTouchPhase::Change, 0.6)));
    tick(&mut input, &[], 0.0).unwrap(); // Existing target crossing reacquires the absolute axis.
    let rearmed = uncommitted_touch(&mut input);
    assert_eq!(
        rearmed.pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    input.confirm_tick(rearmed, true);
    assert!(input.observe_touch(touch(FlightTouchPhase::Change, 0.6)));
    assert_eq!(set_value(tick(&mut input, &[], 0.0).unwrap()), 0.6);
    assert!(input.observe_touch(touch(FlightTouchPhase::Release, 0.0)));
    assert!(!input.observe_touch(touch(FlightTouchPhase::Change, 0.0)));
    // Acquiring the displayed held demand admits even a small reverse movement.
    let held = -0.5;
    assert!(input.observe_touch(FlightTouchObservation {
        generation: 2,
        control: FlightTouchControl::PilotSlider,
        phase: FlightTouchPhase::Acquire,
        axes: [held, 0.0],
    }));
    assert_eq!(
        tick(&mut input, &[], held)
            .unwrap()
            .pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    assert!(input.observe_touch(FlightTouchObservation {
        generation: 2,
        control: FlightTouchControl::PilotSlider,
        phase: FlightTouchPhase::Change,
        axes: [held + 0.01, 0.0],
    }));
    assert_eq!(set_value(tick(&mut input, &[], held).unwrap()), held + 0.01);
    let same_finger = |phase, value| FlightTouchObservation {
        generation: 2,
        control: FlightTouchControl::PilotSlider,
        phase,
        axes: [value, 0.0],
    };
    input.observe_pilot_stop(false);
    input.observe_touch(same_finger(FlightTouchPhase::Change, 0.8));
    assert_eq!(set_value(tick(&mut input, &[], held).unwrap()), 0.8);
    input.observe_pilot_stop(true);
    assert_eq!(
        tick(&mut input, &[], 0.6).unwrap().pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    // Multiple observations in one tick retain the actual turning point.
    input.observe_touch(same_finger(FlightTouchPhase::Change, 0.9));
    input.observe_touch(same_finger(FlightTouchPhase::Change, 0.89));
    let retake_tick = |input: &mut FlightInputState| {
        input
            .tick_input(
                [[-0.2, 0.2]; 2],
                &[],
                0.6,
                KeyboardControlSettings::default(),
                |_| unreachable!(),
            )
            .unwrap()
    };
    let rearmed = retake_tick(&mut input);
    assert!((set_value(rearmed) - 0.59).abs() < 1e-12);
    assert_eq!(
        rearmed.pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    // No elapsed interval or failed tick consumes neither the mapped demand nor rearm.
    assert_eq!(retake_tick(&mut input), rearmed);
    input.confirm_tick(rearmed, true);
    input.observe_touch(same_finger(FlightTouchPhase::Change, 0.89));
    let unchanged = retake_tick(&mut input);
    assert_eq!(set_value(unchanged), set_value(rearmed));
    assert_eq!(
        unchanged.pilot_motion_admission(),
        TailPilotMotionAdmission::Continued
    );
    input.observe_pilot_stop(false);
    input.observe_pilot_stop(true);
    assert_eq!(
        retake_tick(&mut input).pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    input.observe_touch(same_finger(FlightTouchPhase::Release, 0.0));
    assert!(input.observe_touch(FlightTouchObservation {
        generation: 3,
        control: FlightTouchControl::PilotSlider,
        phase: FlightTouchPhase::Acquire,
        axes: [0.6, 0.0],
    }));
    tick(&mut input, &[], 0.6).unwrap();
    assert_eq!(set_value(tick(&mut input, &[], 0.6).unwrap()), 0.6);
}

#[test]
fn gamepad_waits_for_neutral_and_crosses_the_confirmed_pilot_target_before_takeover() {
    let mut input = FlightInputState::default();
    input.set_active(true);
    let mut sample = gamepad(0, 0, [1.0, 0.0, 1.0]);
    assert_eq!(
        tick(&mut input, &[sample], 0.4)
            .unwrap()
            .manual_intent()
            .nose_up(),
        0.0
    );
    assert_eq!(
        input.gamepad_surface,
        GamepadSurfaceAcquisition::WaitingNeutral
    );
    assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::WaitingNeutral);
    sample.axes = [Some(0.0); 3];
    tick(&mut input, &[sample], 0.4).unwrap();
    assert_eq!(input.gamepad_surface, GamepadSurfaceAcquisition::Active);
    assert!(matches!(
        input.gamepad_pilot,
        GamepadPilotAcquisition::WaitingPickup { .. }
    ));
    sample.axes = [Some(0.54), Some(-0.54), Some(1.2)];
    let crossing = tick(&mut input, &[sample], 0.4).unwrap();
    assert_eq!(
        crossing.pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::Active);
    let acquired = tick(&mut input, &[sample], 0.4).unwrap();
    assert!((acquired.manual_intent().nose_up() - 0.5).abs() < 1e-12);
    assert!((acquired.manual_intent().turn_right() + 0.5).abs() < 1e-12);
    let limits = [0.2; 2];
    assert!((acquired.desired_body_rate().pitch_rad_per_second() - limits[0] * 0.5).abs() < 1e-12);
    assert!((acquired.desired_body_rate().yaw_rad_per_second() + limits[1] * 0.5).abs() < 1e-12);
    assert_eq!(set_value(acquired), 1.0);
    assert_eq!(
        acquired.pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    input.retire_surface();
    let continued = tick(&mut input, &[sample], 0.4).unwrap();
    assert_eq!(continued.manual_intent(), acquired.manual_intent());
    assert_eq!(set_value(continued), 1.0);
    assert_eq!(
        continued.pilot_motion_admission(),
        TailPilotMotionAdmission::Continued
    );
    input.observe_pilot_stop(true);
    input.retire_surface();
    assert_eq!(
        tick(&mut input, &[sample], 0.4)
            .unwrap()
            .pilot_motion_admission(),
        TailPilotMotionAdmission::Continued
    );
    sample.axes = [Some(0.0); 3];
    tick(&mut input, &[sample], 0.4).unwrap();
    for value in [0.0799, 0.0801, 0.0799, 0.0801] {
        sample.axes[2] = Some(value);
        let waiting = tick(&mut input, &[sample], 0.4).unwrap();
        assert_eq!(
            waiting.pilot_position_command(),
            TailPilotPositionCommand::Hold
        );
        assert_eq!(
            waiting.pilot_motion_admission(),
            TailPilotMotionAdmission::Continued
        );
    }
    sample.axes[2] = Some(0.54);
    tick(&mut input, &[sample], 0.4).unwrap();
    let pending = input
        .tick_input(
            [[-0.2, 0.2]; 2],
            &[sample],
            0.4,
            KeyboardControlSettings::default(),
            |_| TailPilotPositionIntent::try_new(0.4),
        )
        .unwrap();
    assert_eq!(
        pending.pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
    key(&mut input, FlightControlKey::ArrowUp, false, false);
    input.retire_surface();
    assert_eq!(input.pilot_rearm_pending, Some(PilotRearmSource::Gamepad));
    input.confirm_tick(pending, true);
    assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::WaitingNeutral);
    // The surface channel is independent of the pilot rearm.
    assert_eq!(input.gamepad_surface, GamepadSurfaceAcquisition::Active);
    assert_eq!(
        tick(&mut input, &[sample], 0.4)
            .unwrap()
            .pilot_motion_admission(),
        TailPilotMotionAdmission::Continued
    );
    // A neutral standby pad must not pre-acquire the pilot axis while touch changes its target.
    input.invalidate();
    let touch = |phase, value| FlightTouchObservation {
        generation: 1,
        control: FlightTouchControl::PilotSlider,
        phase,
        axes: [value, 0.0],
    };
    assert!(input.observe_touch(touch(FlightTouchPhase::Acquire, 0.0)));
    let mut standby = gamepad(0, 1, [0.0; 3]);
    tick(&mut input, &[standby], 0.0).unwrap();
    assert!(input.observe_touch(touch(FlightTouchPhase::Change, 0.6)));
    let held = set_value(tick(&mut input, &[standby], 0.0).unwrap());
    tick(&mut input, &[standby], held).unwrap();
    standby.axes[0] = Some(0.54);
    let handed_over = tick(&mut input, &[standby], held).unwrap();
    assert!(handed_over.manual_intent().nose_up() > 0.0);
    // The touch slider keeps the pilot channel while the gamepad steers.
    assert_eq!(set_value(handed_over), held);
    assert_eq!(input.touch_generation(), Some(1));
    standby.axes[2] = Some(1.0);
    assert_eq!(set_value(tick(&mut input, &[standby], held).unwrap()), held);
    // After the slider releases, the body axis must pick up the held target.
    assert!(input.observe_touch(touch(FlightTouchPhase::Release, 0.0)));
    assert_eq!(
        tick(&mut input, &[standby], held)
            .unwrap()
            .pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    standby.axes[2] = Some(0.54);
    assert_eq!(
        tick(&mut input, &[standby], held)
            .unwrap()
            .pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    assert_eq!(set_value(tick(&mut input, &[standby], held).unwrap()), 0.5);
}

#[test]
fn surface_keys_take_only_the_surface_channel_even_when_opposite_keys_cancel() {
    let mut input = FlightInputState::default();
    input.set_active(true);
    let mut sample = gamepad(2, 7, [0.0; 3]);
    tick(&mut input, &[sample], 0.0).unwrap();
    sample.axes = [Some(1.0); 3];
    assert_eq!(set_value(tick(&mut input, &[sample], 0.0).unwrap()), 1.0);
    key(&mut input, FlightControlKey::ArrowUp, true, false);
    key(&mut input, FlightControlKey::ArrowDown, true, false);
    let keyboard = tick(&mut input, &[sample], 0.0).unwrap();
    assert_eq!(keyboard.manual_intent().nose_up(), 0.0);
    // The gamepad body axis keeps the pilot channel.
    assert_eq!(set_value(keyboard), 1.0);
    key(&mut input, FlightControlKey::ArrowUp, false, false);
    key(&mut input, FlightControlKey::ArrowDown, false, false);
    let released = tick(&mut input, &[sample], 0.0).unwrap();
    // Surface reacquisition still requires neutral confirmation.
    assert_eq!(released.manual_intent().nose_up(), 0.0);
    assert_eq!(set_value(released), 1.0);
    assert_eq!(
        input.gamepad_surface,
        GamepadSurfaceAcquisition::WaitingNeutral
    );
    assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::Active);
}

#[test]
fn device_order_is_retained_but_reconnection_and_replacement_restart_acquisition() {
    let mut input = FlightInputState::default();
    input.set_active(true);
    let first = gamepad(0, 1, [0.0; 3]);
    let other = gamepad(1, 0, [1.0; 3]);
    tick(&mut input, &[first, other], 0.0).unwrap();
    tick(&mut input, &[other, first], 0.0).unwrap();
    assert_eq!(input.gamepad_identity, Some(first.identity));
    assert_eq!(input.gamepad_surface, GamepadSurfaceAcquisition::Active);
    assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::Active);
    let reconnected = gamepad(0, 2, [1.0; 3]);
    tick(&mut input, &[reconnected, other], 0.0).unwrap();
    assert_eq!(input.gamepad_identity, Some(reconnected.identity));
    assert_eq!(
        input.gamepad_surface,
        GamepadSurfaceAcquisition::WaitingNeutral
    );
    assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::WaitingNeutral);
    tick(&mut input, &[other], 0.0).unwrap();
    assert_eq!(input.gamepad_identity, Some(other.identity));
    assert_eq!(
        input.gamepad_surface,
        GamepadSurfaceAcquisition::WaitingNeutral
    );
    tick(&mut input, &[], 0.0).unwrap();
    assert_eq!(input.gamepad_identity, None);
    assert_eq!(input.gamepad_surface, GamepadSurfaceAcquisition::Unselected);
    assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::Unselected);
}

#[test]
fn invalid_axes_delay_acquisition_and_invalid_targets_preserve_admission() {
    let mut input = FlightInputState::default();
    input.set_active(true);
    let mut sample = gamepad(0, 0, [0.0; 3]);
    sample.axes[0] = None;
    tick(&mut input, &[sample], 0.0).unwrap();
    assert_eq!(
        input.gamepad_surface,
        GamepadSurfaceAcquisition::WaitingNeutral
    );
    let previous = input.gamepad_surface;
    assert_eq!(
        tick(&mut input, &[], f64::NAN),
        Err(TailControlError::NonFinite)
    );
    assert_eq!(input.gamepad_surface, previous);
    sample.axes[0] = Some(f64::NAN);
    assert_eq!(
        tick(&mut input, &[sample], 0.0)
            .unwrap()
            .manual_intent()
            .nose_up(),
        0.0
    );
    sample.axes[0] = Some(0.0);
    tick(&mut input, &[sample], 0.0).unwrap();
    assert_eq!(input.gamepad_surface, GamepadSurfaceAcquisition::Active);
    input.invalidate();
    assert_eq!(
        input.gamepad_surface,
        GamepadSurfaceAcquisition::WaitingNeutral
    );
    assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::WaitingNeutral);
}

#[test]
fn missing_pilot_samples_hold_the_target_and_require_neutral_and_pickup_again() {
    for acquired in [false, true] {
        for missing in [None, Some(f64::NAN)] {
            let mut input = FlightInputState::default();
            input.set_active(true);
            let mut sample = gamepad(0, 0, [0.0; 3]);
            let initial_target = if acquired { 0.4 } else { 1.0 };
            tick(&mut input, &[sample], initial_target).unwrap();
            sample.axes[2] = Some(if acquired { 1.0 } else { 0.54 });
            tick(&mut input, &[sample], initial_target).unwrap();
            assert_eq!(
                input.gamepad_pilot == GamepadPilotAcquisition::Active,
                acquired
            );
            sample.axes[2] = missing;
            let lost = tick(&mut input, &[sample], 0.4).unwrap();
            assert_eq!(
                lost.pilot_position_command(),
                TailPilotPositionCommand::Hold
            );
            assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::WaitingNeutral);
            // Surface steering continues while the pilot channel rearms.
            assert_eq!(input.gamepad_surface, GamepadSurfaceAcquisition::Active);
            sample.axes[2] = Some(1.0);
            assert_eq!(
                tick(&mut input, &[sample], 0.4)
                    .unwrap()
                    .pilot_position_command(),
                TailPilotPositionCommand::Hold
            );
            assert_eq!(input.gamepad_pilot, GamepadPilotAcquisition::WaitingNeutral);
            sample.axes[2] = Some(0.0);
            tick(&mut input, &[sample], 0.4).unwrap();
            assert!(matches!(
                input.gamepad_pilot,
                GamepadPilotAcquisition::WaitingPickup { .. }
            ));
        }
    }
}

#[test]
fn jl_press_keeps_gamepad_steering_and_body_axis_picks_up_after_release() {
    let mut input = FlightInputState::default();
    input.set_active(true);
    let mut sample = gamepad(0, 0, [0.0; 3]);
    tick(&mut input, &[sample], 0.0).unwrap();
    sample.axes = [Some(0.54), Some(-0.54), Some(0.54)];
    let acquired = tick(&mut input, &[sample], 0.0).unwrap();
    assert!((acquired.manual_intent().nose_up() - 0.5).abs() < 1e-12);
    assert_eq!(set_value(acquired), 0.5);
    // J takes only the pilot channel; gamepad steering continues unchanged.
    key(&mut input, FlightControlKey::KeyJ, true, false);
    let held = 0.5;
    let during = tick(&mut input, &[sample], held).unwrap();
    assert!((during.manual_intent().nose_up() - 0.5).abs() < 1e-12);
    assert!((during.manual_intent().turn_right() + 0.5).abs() < 1e-12);
    assert!(set_value(during) < held);
    assert_eq!(input.surface_owner, ChannelOwner::Gamepad);
    assert_eq!(input.pilot_owner, ChannelOwner::Keyboard);
    let moved = set_value(during);
    let during = tick(&mut input, &[sample], moved).unwrap();
    assert!((during.manual_intent().nose_up() - 0.5).abs() < 1e-12);
    let moved = set_value(during);
    key(&mut input, FlightControlKey::KeyJ, false, false);
    // The body axis at 0.5 has not crossed the moved held target, so the
    // pilot channel holds while steering continues.
    let released = tick(&mut input, &[sample], moved).unwrap();
    assert!((released.manual_intent().nose_up() - 0.5).abs() < 1e-12);
    assert_eq!(
        released.pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    // Crossing the held target picks the body axis up; the next tick sets it.
    sample.axes[2] = Some(-0.54);
    let crossing = tick(&mut input, &[sample], moved).unwrap();
    assert!((crossing.manual_intent().nose_up() - 0.5).abs() < 1e-12);
    assert_eq!(
        crossing.pilot_position_command(),
        TailPilotPositionCommand::Hold
    );
    let resumed = tick(&mut input, &[sample], moved).unwrap();
    assert_eq!(set_value(resumed), -0.5);
    assert_eq!(
        resumed.pilot_motion_admission(),
        TailPilotMotionAdmission::Rearmed
    );
}

#[test]
fn touch_stick_and_slider_own_independent_channels() {
    let mut input = FlightInputState::default();
    input.set_active(true);
    let mut sample = gamepad(0, 0, [0.0; 3]);
    tick(&mut input, &[sample], 0.0).unwrap();
    sample.axes = [Some(0.54), Some(0.0), Some(0.54)];
    tick(&mut input, &[sample], 0.0).unwrap();
    // Slider acquisition takes the pilot channel; gamepad steering continues.
    let slider = |phase, value| FlightTouchObservation {
        generation: 1,
        control: FlightTouchControl::PilotSlider,
        phase,
        axes: [value, 0.0],
    };
    assert!(input.observe_touch(slider(FlightTouchPhase::Acquire, 0.5)));
    let during = tick(&mut input, &[sample], 0.5).unwrap();
    assert!((during.manual_intent().nose_up() - 0.5).abs() < 1e-12);
    assert_eq!(input.surface_owner, ChannelOwner::Gamepad);
    assert_eq!(input.pilot_owner, ChannelOwner::Touch);
    assert!(input.observe_touch(slider(FlightTouchPhase::Change, 0.8)));
    let during = tick(&mut input, &[sample], 0.5).unwrap();
    assert!((during.manual_intent().nose_up() - 0.5).abs() < 1e-12);
    assert_eq!(set_value(during), 0.8);
    // Stick acquisition takes the surface channel; the slider keeps pilot.
    let stick = |phase, axes| FlightTouchObservation {
        generation: 1,
        control: FlightTouchControl::Stick,
        phase,
        axes,
    };
    assert!(input.observe_touch(stick(FlightTouchPhase::Acquire, [0.0; 2])));
    assert!(input.observe_touch(stick(FlightTouchPhase::Change, [0.25, -0.5])));
    let during = tick(&mut input, &[sample], 0.8).unwrap();
    assert!((during.manual_intent().nose_up() - 0.17 / 0.92).abs() < 1e-12);
    assert!((during.manual_intent().turn_right() + 0.42 / 0.92).abs() < 1e-12);
    assert_eq!(set_value(during), 0.8);
    // Releasing the stick leaves the slider channel untouched.
    assert!(input.observe_touch(stick(FlightTouchPhase::Release, [0.0; 2])));
    let during = tick(&mut input, &[sample], 0.8).unwrap();
    assert_eq!(set_value(during), 0.8);
    assert_eq!(input.pilot_owner, ChannelOwner::Touch);
    // J retires only the slider; a fresh stick keeps steering.
    assert!(input.observe_touch(stick(FlightTouchPhase::Acquire, [0.0; 2])));
    assert!(input.observe_touch(stick(FlightTouchPhase::Change, [-0.25, 0.0])));
    key(&mut input, FlightControlKey::KeyJ, true, false);
    let during = tick(&mut input, &[sample], 0.8).unwrap();
    assert!((during.manual_intent().nose_up() + 0.17 / 0.92).abs() < 1e-12);
    assert!(set_value(during) < 0.8);
    assert_eq!(input.surface_owner, ChannelOwner::Touch);
    assert_eq!(input.pilot_owner, ChannelOwner::Keyboard);
}
