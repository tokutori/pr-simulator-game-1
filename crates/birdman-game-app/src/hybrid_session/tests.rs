use super::*;
use crate::DEFAULT_SESSION_SEED;
use birdman_game_core::{
    FbwAuthority, FlightRecordControls, GameSession, SessionEndReason, SessionPhase,
    TailFlightTickInput, TailPilotIntent, TailPilotPositionCommand, TailPilotPositionIntent,
    TailRateTarget,
};
use birdman_game_format::{
    AssistanceLevel, DifficultySettings, InformationLevel, TailFlightRecordDocument, WeatherClass,
};

fn launch(
    selected: &crate::SelectedAircraft,
    configuration: GameSessionConfiguration,
) -> GameSession {
    let mut session = GameSession::new();
    session.open_setup().unwrap();
    let definition = selected.definition();
    let mut contact = birdman_game_content::AircraftContactBuffer::try_new(
        definition,
        definition.contact_points().to_vec(),
    )
    .unwrap();
    let configuration = configuration
        .with_contact_shape(&mut contact.bind(definition))
        .unwrap();
    session.prepare_flight(configuration).unwrap();
    session.mark_briefing_ready().unwrap();
    session.start_countdown(1).unwrap();
    session
        .observe_countdown(session.countdown_token().unwrap(), 1.0, true)
        .unwrap();
    session
}

fn neutral_input() -> TailFlightTickInput {
    TailFlightTickInput::new(
        TailPilotIntent::try_new(0.0, 0.0).unwrap(),
        TailRateTarget::try_new(0.0, 0.0).unwrap(),
        TailPilotPositionCommand::Hold,
    )
}

#[test]
fn selected_definition_survives_preparation_moves_and_shares_environment_telemetry() {
    let selected = crate::SelectedAircraft::bundled().unwrap();
    let definition = selected.definition();
    let surfaces = definition.surfaces().unwrap();
    let (configuration, control_identity) = HybridSessionPreparation::try_new(
        &selected,
        &crate::SelectedController::bundled().unwrap(),
        ControlMode::Manual,
        42,
    )
    .unwrap()
    .into_parts();
    assert_eq!(
        control_identity.aircraft_configuration_id,
        definition.document().configuration_id
    );
    assert_eq!(
        control_identity.controller_profile_id,
        crate::SelectedController::bundled()
            .unwrap()
            .document()
            .controller_id
    );
    let identity = configuration.identity();
    assert_eq!(identity.catalog_version, CATALOG_VERSION);
    assert_eq!(identity.scenario_version, SCENARIO_VERSION);
    assert_eq!(identity.environment_version, 6);
    assert_eq!(
        identity.aircraft_model_version,
        definition.document().model_version
    );
    assert_eq!(
        identity.controller_identity,
        Some(crate::SelectedController::bundled().unwrap().identity())
    );
    assert_eq!(identity.seed, 42);
    let mut session = launch(&selected, configuration);
    let initial = session.snapshot().tail_flight_state().unwrap();
    assert_eq!(initial.incidence(), TailIncidence::neutral());
    assert_eq!(
        initial.pilot_position_target().position_m(),
        definition.trim().unwrap().pilot_position_m()
    );
    let telemetry = session.telemetry().unwrap();
    assert_eq!(
        telemetry.wind_velocity_ned_mps,
        bundled_environment()
            .unwrap()
            .wind_field()
            .unwrap()
            .velocity_at(telemetry.composite_cg_position_ned_m)
            .unwrap()
    );
    assert!((telemetry.airspeed_mps - definition.document().trim.airspeed_mps).abs() < 1.0e-12);
    let cg = launch_position(definition).unwrap();
    assert_eq!(&cg.components()[..2], &[0.0, 0.0]);
    assert!((telemetry.altitude_m + cg.components()[2]).abs() < 1.0e-12);
    let platform = launch_venue().unwrap().platform;
    let reference = definition
        .trim()
        .unwrap()
        .initial_state_for_ground_launch(cg, platform.heading_rad())
        .unwrap();
    let state = initial.flight_state();
    assert_eq!(state.datum_position_ned(), reference.datum_position_ned());
    assert_eq!(
        state.attitude_body_to_ned(),
        reference.attitude_body_to_ned()
    );
    assert_eq!(
        state.angular_velocity_body(),
        reference.angular_velocity_body()
    );
    for (ground, (wind, air)) in state.datum_velocity_ned().components().into_iter().zip(
        telemetry
            .wind_velocity_ned_mps
            .components()
            .into_iter()
            .zip(reference.datum_velocity_ned().components()),
    ) {
        assert!((ground - wind - air).abs() < 1.0e-12);
    }
    let mut points = definition.contact_points().to_vec();
    definition
        .write_deformed_contact_points(
            telemetry.airspeed_mps,
            TailIncidence::neutral(),
            &mut points,
        )
        .unwrap();
    let [north, east] = platform.horizontal_direction_ned();
    let slope = platform.downward_slope_degrees.to_radians().tan();
    let mut finite_minimum = f64::INFINITY;
    for point in points {
        let [x, y, z] = point.components();
        let offset = state
            .attitude_body_to_ned()
            .body_to_ned(BodyVector::try_new(x, y, z).unwrap())
            .unwrap();
        let position = state
            .datum_position_ned()
            .translated(offset)
            .unwrap()
            .components();
        let along = position[0] * north + position[1] * east;
        let across = -position[0] * east + position[1] * north;
        let clearance = -platform.front_lip_above_water_meters + along * slope - position[2];
        assert!(clearance >= -32.0 * f64::EPSILON * position[2].abs().max(1.0));
        if (-platform.length_meters..=0.0).contains(&along)
            && across.abs() <= platform.width_meters / 2.0
        {
            finite_minimum = finite_minimum.min(clearance);
        }
    }
    // A finite-deck vertex gives a lower bound on the necessary height, so this
    // bounds the conservatism without assuming face intersections occur at vertices.
    assert!(finite_minimum.is_finite() && (0.0..=0.014_74).contains(&finite_minimum));
    let loads = HybridAerodynamicLoad::try_new(
        HybridModel::try_new(definition.polar().unwrap(), &surfaces).unwrap(),
        definition.document().trim.air_density_kg_m3,
        bundled_environment().unwrap().wind_field().unwrap(),
    )
    .unwrap();
    let mut contact = birdman_game_content::AircraftContactBuffer::try_new(
        definition,
        definition.contact_points().to_vec(),
    )
    .unwrap();
    for _ in 0..2 {
        session
            .advance_tail_flight_tick_with_shape_provider(
                neutral_input(),
                &mut contact.bind(definition),
                &loads,
            )
            .unwrap();
    }
    session.abort_flight().unwrap();
    assert_eq!(session.snapshot().phase(), SessionPhase::Result);
    let record = session.flight_record().unwrap();
    assert!(record.samples().iter().all(|sample| {
        sample
            .tail_wrenches
            .is_some_and(|loads| loads.iter().all(Option::is_some))
    }));
    assert!(
        record
            .sample(0)
            .unwrap()
            .controls
            .input_from_previous
            .is_none()
    );
    let document = TailFlightRecordDocument::from_record(
        record,
        DifficultySettings::custom(
            InformationLevel::Full,
            AssistanceLevel::Manual,
            WeatherClass::Typical,
        ),
        control_identity,
    )
    .unwrap();
    assert_eq!(
        document.schema_version,
        birdman_game_format::TAIL_FLIGHT_RECORD_SCHEMA_VERSION
    );
    assert_eq!(
        TailFlightRecordDocument::decode_json(&document.encode_json().unwrap()).unwrap(),
        document
    );
    assert_eq!(document.header.environment_version, 6);
    assert_eq!(document.header.seed, 42);
    assert_eq!(
        document.control_identity.controller_profile_id,
        crate::SelectedController::bundled()
            .unwrap()
            .document()
            .controller_id
    );
    assert_eq!(document.samples.len(), 3);
}

#[test]
fn repeated_hybrid_preparation_is_deterministic() {
    let selected = crate::SelectedAircraft::bundled().unwrap();
    let mut first = launch(
        &selected,
        HybridSessionPreparation::try_new(
            &selected,
            &crate::SelectedController::bundled().unwrap(),
            ControlMode::Automatic,
            7,
        )
        .unwrap()
        .into_parts()
        .0,
    );
    let mut second = launch(
        &selected,
        HybridSessionPreparation::try_new(
            &selected,
            &crate::SelectedController::bundled().unwrap(),
            ControlMode::Automatic,
            7,
        )
        .unwrap()
        .into_parts()
        .0,
    );
    let definition = selected.definition();
    let surfaces = definition.surfaces().unwrap();
    let loads = HybridAerodynamicLoad::try_new(
        HybridModel::try_new(definition.polar().unwrap(), &surfaces).unwrap(),
        definition.document().trim.air_density_kg_m3,
        bundled_environment().unwrap().wind_field().unwrap(),
    )
    .unwrap();
    let mut first_contact = birdman_game_content::AircraftContactBuffer::try_new(
        definition,
        definition.contact_points().to_vec(),
    )
    .unwrap();
    let mut second_contact = birdman_game_content::AircraftContactBuffer::try_new(
        definition,
        definition.contact_points().to_vec(),
    )
    .unwrap();
    for _ in 0..2 {
        assert_eq!(
            first
                .advance_tail_flight_tick_with_shape_provider(
                    neutral_input(),
                    &mut first_contact.bind(definition),
                    &loads
                )
                .unwrap(),
            second
                .advance_tail_flight_tick_with_shape_provider(
                    neutral_input(),
                    &mut second_contact.bind(definition),
                    &loads
                )
                .unwrap()
        );
    }
    assert_eq!(
        first.flight_record().unwrap().samples(),
        second.flight_record().unwrap().samples()
    );
}

#[test]
fn registered_weather_keeps_catalog_identity_and_provider_values() {
    let selected = crate::SelectedAircraft::bundled().unwrap();
    let controller = crate::SelectedController::bundled().unwrap();
    for weather in [
        WeatherClass::Calm,
        WeatherClass::Mild,
        WeatherClass::Typical,
        WeatherClass::Challenging,
        WeatherClass::NearLimit,
    ] {
        let selection = HybridSessionPreparation::select_scenario(
            weather,
            42,
            selected.definition().document().model_version,
        )
        .unwrap();
        let preparation = HybridSessionPreparation::try_new_for_weather(
            &selected,
            &controller,
            ControlMode::Manual,
            42,
            weather,
        )
        .unwrap();
        let session = launch(&selected, preparation.into_parts().0);
        let mut expected_identity = identity_for_selection(selection);
        expected_identity.aircraft_identity = selected.identity();
        expected_identity.controller_identity = Some(controller.identity());
        assert_eq!(session.configuration_identity(), Some(expected_identity));
        let telemetry = session.telemetry().unwrap();
        let expected = if selection.environment_version == 6 {
            bundled_environment()
                .unwrap()
                .wind_field()
                .unwrap()
                .velocity_at(telemetry.composite_cg_position_ned_m)
                .unwrap()
                .components()
        } else {
            preset_wind_for_version(selection.environment_version).unwrap()
        };
        assert_eq!(telemetry.wind_velocity_ned_mps.components(), expected);
        assert!(
            (telemetry.airspeed_mps - selected.definition().document().trim.airspeed_mps).abs()
                < 1.0e-12
        );
    }
}

#[test]
fn every_hybrid_selection_launches_and_scores_along_the_shared_northwest_bearing() {
    let selected = crate::SelectedAircraft::bundled().unwrap();
    let platform = launch_venue().unwrap().platform;
    let direction = platform.horizontal_direction_ned();
    for mode in [
        ControlMode::Manual,
        ControlMode::Shared(birdman_game_core::FbwAuthority::try_new(0.5).unwrap()),
        ControlMode::Automatic,
    ] {
        for weather in [
            WeatherClass::Calm,
            WeatherClass::Mild,
            WeatherClass::Typical,
            WeatherClass::Challenging,
            WeatherClass::NearLimit,
        ] {
            let preparation = HybridSessionPreparation::try_new_for_weather(
                &selected,
                &crate::SelectedController::bundled().unwrap(),
                mode,
                42,
                weather,
            )
            .unwrap();
            let axis = preparation.course_axis();
            assert!((axis.components()[0] - direction[0]).abs() < 1.0e-15);
            assert!((axis.components()[1] - direction[1]).abs() < 1.0e-15);
            let session = launch(&selected, preparation.into_parts().0);
            let state = session
                .snapshot()
                .tail_flight_state()
                .unwrap()
                .flight_state();
            let telemetry = session.telemetry().unwrap();
            let ground = state.datum_velocity_ned().components();
            let wind = telemetry.wind_velocity_ned_mps.components();
            let air = core::array::from_fn::<_, 3, _>(|index| ground[index] - wind[index]);
            let horizontal_speed = air[0].hypot(air[1]);
            assert!((air[0] / horizontal_speed - direction[0]).abs() < 1.0e-14);
            assert!((air[1] / horizontal_speed - direction[1]).abs() < 1.0e-14);
            assert!(air[0] > 0.0 && air[1] < 0.0);
            let forward = state
                .attitude_body_to_ned()
                .body_to_ned(BodyVector::try_new(1.0, 0.0, 0.0).unwrap())
                .unwrap()
                .components();
            let horizontal_forward = forward[0].hypot(forward[1]);
            assert!((forward[0] / horizontal_forward - direction[0]).abs() < 1.0e-14);
            assert!((forward[1] / horizontal_forward - direction[1]).abs() < 1.0e-14);
            let expected_wind = if weather == WeatherClass::Typical {
                bundled_environment()
                    .unwrap()
                    .wind_field()
                    .unwrap()
                    .velocity_at(telemetry.composite_cg_position_ned_m)
                    .unwrap()
                    .components()
            } else {
                preset_wind_for_version(
                    session
                        .configuration_identity()
                        .unwrap()
                        .environment_version,
                )
                .unwrap()
            };
            assert_eq!(wind, expected_wind);
            let score = birdman_game_core::course_distance_score(
                NedPoint::origin(),
                NedPoint::try_new(direction[0] * 100.0, direction[1] * 100.0, 0.0).unwrap(),
                axis,
            )
            .unwrap();
            assert!((score.course_parallel_m() - 100.0).abs() < 1.0e-12);
            assert!(score.cross_track_m().abs() < 1.0e-12);
            assert!((score.net_horizontal_m() - 100.0).abs() < 1.0e-12);
            assert_eq!(
                session.configuration_identity().unwrap().scenario_version,
                SCENARIO_VERSION
            );
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum PlayabilitySequence {
    Neutral,
    SmallNoseUp,
    SmallNoseDown,
    ShortFullNoseUp,
    PilotForward,
    PilotBackward,
    FullNoseUp,
    FullNoseDown,
    PilotForwardEndpoint,
    PilotBackwardEndpoint,
    OneSecondNoseUp,
    ContinuousPilotForwardEndpoint,
    ContinuousPilotBackwardEndpoint,
}

impl PlayabilitySequence {
    fn input(self, tick: u64, rate_bounds: [[f64; 2]; 2]) -> TailFlightTickInput {
        let pitch = match self {
            Self::SmallNoseUp => 0.05,
            Self::SmallNoseDown => -0.05,
            Self::FullNoseUp => 1.0,
            Self::FullNoseDown => -1.0,
            Self::ShortFullNoseUp if (100..110).contains(&tick) => 1.0,
            Self::OneSecondNoseUp if (100..200).contains(&tick) => 1.0,
            _ => 0.0,
        };
        let position = match self {
            Self::PilotForward | Self::PilotBackward if (100..110).contains(&tick) => {
                let sign = if matches!(self, Self::PilotForward) {
                    1.0
                } else {
                    -1.0
                };
                TailPilotPositionCommand::Set(
                    TailPilotPositionIntent::try_new(sign * (tick - 99) as f64 * 0.01).unwrap(),
                )
            }
            Self::PilotForwardEndpoint
            | Self::PilotBackwardEndpoint
            | Self::ContinuousPilotForwardEndpoint
            | Self::ContinuousPilotBackwardEndpoint
                if (100..200).contains(&tick) =>
            {
                let sign = if matches!(
                    self,
                    Self::PilotForwardEndpoint | Self::ContinuousPilotForwardEndpoint
                ) {
                    1.0
                } else {
                    -1.0
                };
                TailPilotPositionCommand::Set(
                    TailPilotPositionIntent::try_new(sign * (tick - 99) as f64 * 0.01).unwrap(),
                )
            }
            Self::ContinuousPilotForwardEndpoint | Self::ContinuousPilotBackwardEndpoint
                if tick >= 200 =>
            {
                let normalized = if matches!(self, Self::ContinuousPilotForwardEndpoint) {
                    1.0
                } else {
                    -1.0
                };
                TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(normalized).unwrap())
            }
            _ => TailPilotPositionCommand::Hold,
        };
        TailFlightTickInput::new(
            TailPilotIntent::try_new(pitch, 0.0).unwrap(),
            TailRateTarget::try_new(
                if pitch < 0.0 {
                    -pitch * rate_bounds[0][0]
                } else {
                    pitch * rate_bounds[0][1]
                },
                0.0,
            )
            .unwrap(),
            position,
        )
    }
}

#[test]
fn playable_normal_input_sequences_remain_inside_all_load_boundaries_until_natural_termination() {
    for sequence in [
        PlayabilitySequence::Neutral,
        PlayabilitySequence::SmallNoseUp,
        PlayabilitySequence::SmallNoseDown,
        PlayabilitySequence::ShortFullNoseUp,
        PlayabilitySequence::PilotForward,
        PlayabilitySequence::PilotBackward,
    ] {
        assert_playable_sequence(sequence);
    }
}

#[test]
fn playable_held_pitch_pulse_and_pilot_endpoint_requests_use_guarded_physics_and_preserved_record_inputs()
 {
    for sequence in [
        PlayabilitySequence::FullNoseUp,
        PlayabilitySequence::FullNoseDown,
        PlayabilitySequence::PilotForwardEndpoint,
        PlayabilitySequence::PilotBackwardEndpoint,
        PlayabilitySequence::OneSecondNoseUp,
    ] {
        assert_playable_sequence(sequence);
    }
}

/// Generous generation bound for the playability sequences; every sequence
/// glides to water contact far inside it now that flights are unlimited.
const PLAYABLE_SEQUENCE_MAX_TICKS: u64 = 12_000;

fn assert_playable_sequence(sequence: PlayabilitySequence) {
    let selected = crate::SelectedAircraft::bundled().unwrap();
    let definition = selected.definition();
    let surfaces = definition.surfaces().unwrap();
    let wind = bundled_environment().unwrap().wind_field().unwrap();
    let loads = HybridAerodynamicLoad::try_new(
        HybridModel::try_new(definition.polar().unwrap(), &surfaces).unwrap(),
        definition.document().trim.air_density_kg_m3,
        wind,
    )
    .unwrap();
    for mode in [
        ControlMode::Manual,
        ControlMode::Shared(FbwAuthority::try_new(0.5).unwrap()),
        ControlMode::Automatic,
    ] {
        let preparation = HybridSessionPreparation::try_new_for_weather(
            &selected,
            &crate::SelectedController::bundled().unwrap(),
            mode,
            DEFAULT_SESSION_SEED,
            DEFAULT_WEATHER,
        )
        .unwrap();
        let rate_bounds = preparation
            .controller_profile()
            .unwrap()
            .body_rate_bounds_rad_per_second();
        let guard = preparation
            .controller_profile()
            .unwrap()
            .angle_of_attack_guard()
            .unwrap();
        assert_eq!(guard.alpha_interval_rad(), [-0.09, 0.09]);
        assert_eq!(
            guard.trim_alpha_rad(),
            definition.trim().unwrap().alpha_rad()
        );
        let mut session = launch(&selected, preparation.into_parts().0);
        let mut contact = birdman_game_content::AircraftContactBuffer::try_new(
            definition,
            definition.contact_points().to_vec(),
        )
        .unwrap();
        for tick in 1..=PLAYABLE_SEQUENCE_MAX_TICKS {
            assert!(
                session
                    .advance_tail_flight_tick_with_shape_provider(
                        sequence.input(tick, rate_bounds),
                        &mut contact.bind(definition),
                        &loads
                    )
                    .is_ok(),
                "{mode:?} {sequence:?} tick={tick} {:?}",
                session.snapshot().result()
            );
            if session.snapshot().phase() == SessionPhase::Result {
                break;
            }
        }
        let snapshot = session.snapshot();
        let result = snapshot.result().unwrap();
        assert_eq!(
            result.reason,
            SessionEndReason::WaterContact,
            "{mode:?} {sequence:?}: {result:?}"
        );
        assert_eq!(result.failure, None);
        let record = session.flight_record().unwrap();
        assert_eq!(record.finalization().unwrap().reason, result.reason);
        assert_eq!(record.finalization().unwrap().failure, result.failure);
        assert_eq!(
            record.samples().last().unwrap().flight_state,
            result.state.flight_state()
        );
        let samples = record.samples();
        for index in [0, samples.len() / 2, samples.len() - 1] {
            let sample = &samples[index];
            loads
                .evaluate_hybrid(&sample.flight_state, sample.controls.incidence)
                .unwrap();
        }
        for sample in samples {
            let FlightRecordControls {
                input_from_previous,
                ..
            } = sample.controls;
            let relative = sample
                .flight_state
                .datum_velocity_ned()
                .minus(
                    wind.velocity_at(sample.flight_state.datum_position_ned())
                        .unwrap(),
                )
                .unwrap();
            let velocity = sample
                .flight_state
                .attitude_body_to_ned()
                .ned_to_body(relative)
                .unwrap()
                .components();
            let alpha = velocity[2].atan2(velocity[0]);
            assert!((-0.20..=0.35).contains(&alpha));
            if let Some(input) = input_from_previous {
                let input_tick = sample.tick_index + u64::from(sample.fraction > 0.0);
                let expected = sequence.input(input_tick, rate_bounds);
                assert_eq!(input.manual_intent(), expected.manual_intent());
                assert_eq!(input.desired_body_rate(), expected.desired_body_rate());
                assert_eq!(
                    input.pilot_position_command(),
                    expected.pilot_position_command()
                );
            }
        }
    }
}

#[test]
fn playable_continuous_pilot_endpoint_requests_survive_repeated_set_after_guard_projection() {
    let rate_bounds = crate::SelectedController::bundled()
        .unwrap()
        .document()
        .body_rate_bounds_rad_per_second;
    for (sequence, normalized) in [
        (PlayabilitySequence::ContinuousPilotForwardEndpoint, 1.0),
        (PlayabilitySequence::ContinuousPilotBackwardEndpoint, -1.0),
    ] {
        for tick in [199, 200, 201, 400, 4_000] {
            assert_eq!(
                sequence.input(tick, rate_bounds).pilot_position_command(),
                TailPilotPositionCommand::Set(
                    TailPilotPositionIntent::try_new(normalized).unwrap()
                )
            );
        }
        assert_playable_sequence(sequence);
    }
}

fn fly_neutral(
    controller: &crate::SelectedController,
    mode: ControlMode,
    pilot_command: TailPilotPositionCommand,
) -> (f64, GameSession) {
    let selected = crate::SelectedAircraft::bundled().unwrap();
    let definition = selected.definition();
    let surfaces = definition.surfaces().unwrap();
    let wind = bundled_environment().unwrap().wind_field().unwrap();
    let loads = HybridAerodynamicLoad::try_new(
        HybridModel::try_new(definition.polar().unwrap(), &surfaces).unwrap(),
        definition.document().trim.air_density_kg_m3,
        wind,
    )
    .unwrap();
    let preparation = HybridSessionPreparation::try_new_for_weather(
        &selected,
        controller,
        mode,
        DEFAULT_SESSION_SEED,
        WeatherClass::Calm,
    )
    .unwrap();
    let mut session = launch(&selected, preparation.into_parts().0);
    let mut contact = birdman_game_content::AircraftContactBuffer::try_new(
        definition,
        definition.contact_points().to_vec(),
    )
    .unwrap();
    for tick in 1..=PLAYABLE_SEQUENCE_MAX_TICKS {
        let input = TailFlightTickInput::new(
            TailPilotIntent::try_new(0.0, 0.0).unwrap(),
            TailRateTarget::try_new(0.0, 0.0).unwrap(),
            if tick == 1 {
                pilot_command
            } else {
                TailPilotPositionCommand::Hold
            },
        );
        session
            .advance_tail_flight_tick_with_shape_provider(
                input,
                &mut contact.bind(definition),
                &loads,
            )
            .unwrap();
        if session.snapshot().phase() == SessionPhase::Result {
            break;
        }
    }
    let result = session.snapshot().result().unwrap();
    assert_eq!(result.reason, SessionEndReason::WaterContact, "{result:?}");
    assert_eq!(result.failure, None);
    (result.score.unwrap().course_parallel_m(), session)
}

#[test]
fn bundled_autopilots_fly_further_than_the_uncontrolled_aircraft() {
    use birdman_game_format::controller::BundledControllerKind;
    // Uncontrolled baseline: manual mode, neutral surfaces, pilot held at trim.
    let (baseline_m, _) = fly_neutral(
        &crate::SelectedController::bundled().unwrap(),
        ControlMode::Manual,
        TailPilotPositionCommand::Hold,
    );
    for kind in BundledControllerKind::ALL
        .into_iter()
        .filter(|kind| *kind != BundledControllerKind::DefaultRate)
    {
        let controller = crate::SelectedController::from_bundled(kind).unwrap();
        assert_eq!(controller.bundled_kind(), Some(kind));
        let (distance_m, session) = fly_neutral(
            &controller,
            ControlMode::Automatic,
            TailPilotPositionCommand::Hold,
        );
        eprintln!("{kind:?}: {distance_m:.1} m, uncontrolled {baseline_m:.1} m");
        assert!(
            distance_m > baseline_m,
            "{kind:?}: autopilot {distance_m} m, uncontrolled {baseline_m} m"
        );
        // The controller never demands a pilot position: with Hold input the
        // resolved target stays at the launch trim for the whole flight.
        let record = session.flight_record().unwrap();
        let trim_position_m = record.samples()[0].flight_state.pilot_position_m();
        for sample in record.samples() {
            if let Some(target_m) = sample.controls.pilot_position_target_m() {
                assert_eq!(target_m, trim_position_m, "{kind:?}");
            }
        }
    }
}

#[test]
fn bundled_autopilot_compensates_a_moved_pilot_without_demanding_position() {
    use birdman_game_format::controller::BundledControllerKind;
    let controller =
        crate::SelectedController::from_bundled(BundledControllerKind::AutopilotSlew010).unwrap();
    // The pilot moves aft once at launch and holds; the trim feedforward
    // observes the new position and compensates with the elevator.
    let (distance_m, session) = fly_neutral(
        &controller,
        ControlMode::Automatic,
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.5).unwrap()),
    );
    eprintln!("moved pilot slew010: {distance_m:.1} m");
    assert!(distance_m > 0.0, "{distance_m}");
    let record = session.flight_record().unwrap();
    let trim_position_m = record.samples()[0].flight_state.pilot_position_m();
    let targets: Vec<f64> = record
        .samples()
        .iter()
        .filter_map(|sample| sample.controls.pilot_position_target_m())
        .collect();
    // One user-demanded target, retained by Hold; no controller-made target.
    assert!(targets.iter().all(|target| *target == targets[0]));
    assert_ne!(targets[0], trim_position_m);
    let final_pilot_m = record
        .samples()
        .last()
        .unwrap()
        .flight_state
        .pilot_position_m();
    assert!(
        (final_pilot_m - targets[0]).abs() < 0.05,
        "pilot {final_pilot_m}, target {}",
        targets[0]
    );
}

#[test]
fn bundled_autopilot_record_identity_separates_by_controller_sha() {
    use birdman_game_format::controller::BundledControllerKind;
    let selected = crate::SelectedAircraft::bundled().unwrap();
    let mut identities = Vec::new();
    for kind in BundledControllerKind::ALL {
        let controller = crate::SelectedController::from_bundled(kind).unwrap();
        let (_, identity) = HybridSessionPreparation::try_new_for_weather(
            &selected,
            &controller,
            ControlMode::Automatic,
            DEFAULT_SESSION_SEED,
            WeatherClass::Calm,
        )
        .unwrap()
        .into_parts();
        assert_eq!(identity.controller_profile_id, kind.controller_id());
        assert_eq!(
            identity.controller_sha256.as_deref(),
            Some(controller.raw_sha256())
        );
        identities.push(identity.controller_sha256.unwrap());
    }
    identities.sort();
    identities.dedup();
    assert_eq!(identities.len(), BundledControllerKind::ALL.len());
}

// ---- Stage 55 measurement harness (ignored; run explicitly) ----
// Canonical flight path: preparation-sealed wind and the height-level
// polar, mirroring application reference generation. Seed 42, neutral
// tail input, pilot held at trim unless a schedule is supplied.

struct Stage55Measure {
    distance_m: f64,
    cross_track_m: f64,
    elevator_movement_deg: f64,
    rudder_movement_deg: f64,
    duration_s: f64,
    pilot_min_m: f64,
    pilot_max_m: f64,
}

fn stage55_fly(
    controller: &crate::SelectedController,
    mode: ControlMode,
    weather: WeatherClass,
    seed: u64,
    pilot: &dyn Fn(u64) -> TailPilotPositionCommand,
) -> Stage55Measure {
    let selected = crate::SelectedAircraft::bundled().unwrap();
    let definition = selected.definition();
    let surfaces = definition.surfaces().unwrap();
    let height_levels = definition.height_levels().unwrap();
    let preparation =
        HybridSessionPreparation::try_new_for_weather(&selected, controller, mode, seed, weather)
            .unwrap();
    let wind = preparation.wind();
    let loads = HybridAerodynamicLoad::try_new(
        HybridModel::try_new(
            definition.polar_with_levels(&height_levels).unwrap(),
            &surfaces,
        )
        .unwrap(),
        definition.document().trim.air_density_kg_m3,
        wind,
    )
    .unwrap();
    let mut session = launch(&selected, preparation.into_parts().0);
    let mut contact = birdman_game_content::AircraftContactBuffer::try_new(
        definition,
        definition.contact_points().to_vec(),
    )
    .unwrap();
    for tick in 1..=PLAYABLE_SEQUENCE_MAX_TICKS {
        let input = TailFlightTickInput::new(
            TailPilotIntent::try_new(0.0, 0.0).unwrap(),
            TailRateTarget::try_new(0.0, 0.0).unwrap(),
            pilot(tick),
        );
        session
            .advance_tail_flight_tick_with_shape_provider(
                input,
                &mut contact.bind(definition),
                &loads,
            )
            .unwrap();
        if session.snapshot().phase() == SessionPhase::Result {
            break;
        }
    }
    let result = session.snapshot().result().unwrap();
    assert_eq!(result.reason, SessionEndReason::WaterContact, "{result:?}");
    let score = result.score.unwrap();
    let record = session.flight_record().unwrap();
    let mut elevator_movement = 0.0;
    let mut rudder_movement = 0.0;
    for pair in record.samples().windows(2) {
        elevator_movement += (pair[1].controls.incidence.elevator_rad()
            - pair[0].controls.incidence.elevator_rad())
        .abs();
        rudder_movement += (pair[1].controls.incidence.rudder_rad()
            - pair[0].controls.incidence.rudder_rad())
        .abs();
    }
    let pilot_positions: Vec<f64> = record
        .samples()
        .iter()
        .map(|sample| sample.flight_state.pilot_position_m())
        .collect();
    Stage55Measure {
        distance_m: score.course_parallel_m(),
        cross_track_m: score.cross_track_m(),
        elevator_movement_deg: elevator_movement.to_degrees(),
        rudder_movement_deg: rudder_movement.to_degrees(),
        duration_s: record.duration_seconds().unwrap(),
        pilot_min_m: pilot_positions.iter().copied().fold(f64::MAX, f64::min),
        pilot_max_m: pilot_positions.iter().copied().fold(f64::MIN, f64::max),
    }
}

fn stage55_variant(
    kind: birdman_game_format::controller::BundledControllerKind,
    replacements: &[(&str, &str)],
) -> crate::SelectedController {
    let mut text = String::from_utf8(crate::bundled_controller_json(kind).to_vec()).unwrap();
    for (from, to) in replacements {
        assert!(text.contains(from), "pattern {from} in {kind:?}");
        text = text.replacen(from, to, 1);
    }
    crate::SelectedController::decode(text.into_bytes()).unwrap()
}

const STAGE55_WEATHERS: [(&str, WeatherClass); 5] = [
    ("calm", WeatherClass::Calm),
    ("mild", WeatherClass::Mild),
    ("typical", WeatherClass::Typical),
    ("challenging", WeatherClass::Challenging),
    ("near-limit", WeatherClass::NearLimit),
];

fn stage55_measure_one(kind: birdman_game_format::controller::BundledControllerKind) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let controller = crate::SelectedController::from_bundled(kind).unwrap();
    for (name, weather) in STAGE55_WEATHERS {
        let m = stage55_fly(&controller, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "{} {name}: dist {:.1} cross {:+.1} elev {:.2}deg rud {:.2}deg dur {:.1}s pilot [{:.3},{:.3}]",
            kind.slug(),
            m.distance_m,
            m.cross_track_m,
            m.elevator_movement_deg,
            m.rudder_movement_deg,
            m.duration_s,
            m.pilot_min_m,
            m.pilot_max_m
        );
    }
}

macro_rules! stage55_controller_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage55 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage55_measure_one($kind);
        }
    };
}

use birdman_game_format::controller::BundledControllerKind as Stage55Kind;
stage55_controller_test!(stage55_measure_default_rate, Stage55Kind::DefaultRate);
stage55_controller_test!(stage55_measure_slew010, Stage55Kind::AutopilotSlew010);
stage55_controller_test!(stage55_measure_exp06, Stage55Kind::AutopilotExp06G0110);
stage55_controller_test!(
    stage55_measure_guardkq,
    Stage55Kind::AutopilotGuardKqCruise87
);
stage55_controller_test!(
    stage55_measure_cruise87_quiet,
    Stage55Kind::AutopilotCruise87Slew009Flare05
);
stage55_controller_test!(stage55_measure_dob, Stage55Kind::AutopilotDob);
stage55_controller_test!(stage55_measure_turb212, Stage55Kind::AutopilotTurb212);
stage55_controller_test!(stage55_measure_quiet1, Stage55Kind::AutopilotQuiet1);
stage55_controller_test!(stage55_measure_turb231, Stage55Kind::AutopilotTurb231);
stage55_controller_test!(
    stage55_measure_quiet_relerr14,
    Stage55Kind::AutopilotQuietRelerr14
);
stage55_controller_test!(stage55_measure_ev015, Stage55Kind::AutopilotEv015);
stage55_controller_test!(
    stage55_measure_quiet_ev015,
    Stage55Kind::AutopilotQuietEv015
);
stage55_controller_test!(stage55_measure_cg_var4, Stage55Kind::AutopilotCgVar4);

#[test]
#[ignore = "stage55 measurement harness; run explicitly with --ignored --nocapture"]
fn stage55_measure_hands_off() {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    for (name, weather) in STAGE55_WEATHERS {
        let m = stage55_fly(
            &crate::SelectedController::bundled().unwrap(),
            ControlMode::Manual,
            weather,
            42,
            &hold,
        );
        eprintln!(
            "hands-off {name}: dist {:.1} cross {:+.1} elev {:.2}deg rud {:.2}deg dur {:.1}s pilot [{:.3},{:.3}]",
            m.distance_m,
            m.cross_track_m,
            m.elevator_movement_deg,
            m.rudder_movement_deg,
            m.duration_s,
            m.pilot_min_m,
            m.pilot_max_m
        );
    }
}

#[test]
#[ignore = "stage55 measurement harness; run explicitly with --ignored --nocapture"]
fn stage55_measure_cg_schedule() {
    use birdman_game_format::controller::BundledControllerKind;
    let set = |value: f64| {
        move |tick: u64| {
            if tick == 1 {
                TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(value).unwrap())
            } else {
                TailPilotPositionCommand::Hold
            }
        }
    };
    // cg-var4 with constant pilot offsets (calm) to locate the schedule
    // direction, then monotone ramps in every weather. Normalized
    // pilot intent: 0 = trim, negative = aft (see moved-pilot test).
    let cg =
        crate::SelectedController::from_bundled(BundledControllerKind::AutopilotCgVar4).unwrap();
    for offset in [-1.0, -0.75, -0.5, -0.25, 0.0, 0.25, 0.5, 0.75, 1.0] {
        let m = stage55_fly(
            &cg,
            ControlMode::Automatic,
            WeatherClass::Calm,
            42,
            &set(offset),
        );
        eprintln!(
            "cg-var4 calm constant pilot {offset:+.2}: dist {:.1} elev {:.2}deg dur {:.1}s pilot [{:.3},{:.3}]",
            m.distance_m, m.elevator_movement_deg, m.duration_s, m.pilot_min_m, m.pilot_max_m
        );
    }
    // Monotone ramps: intent moves linearly from trim to the endpoint
    // over the ramp window, then holds. Two endpoints x two rates,
    // plus hands-off with the same schedule (damper isolation).
    for (label, endpoint, start_s, end_s) in [
        ("aft50-fast", -0.5, 2.0, 12.0),
        ("aft50-slow", -0.5, 5.0, 45.0),
        ("aft25-slow", -0.25, 5.0, 45.0),
        ("aft75-slow", -0.75, 5.0, 45.0),
        ("fwd25-slow", 0.25, 5.0, 45.0),
    ] {
        let ramp = move |tick: u64| {
            let t = tick as f64 / 100.0;
            let fraction = ((t - start_s) / (end_s - start_s)).clamp(0.0, 1.0);
            TailPilotPositionCommand::Set(
                TailPilotPositionIntent::try_new(endpoint * fraction).unwrap(),
            )
        };
        for (name, weather) in STAGE55_WEATHERS {
            let m = stage55_fly(&cg, ControlMode::Automatic, weather, 42, &ramp);
            let h = stage55_fly(
                &crate::SelectedController::bundled().unwrap(),
                ControlMode::Manual,
                weather,
                42,
                &ramp,
            );
            eprintln!(
                "cg-var4+{label} {name}: dist {:.1} elev {:.2}deg dur {:.1}s | hands-off+schedule {:.1} delta {:+.1}",
                m.distance_m,
                m.elevator_movement_deg,
                m.duration_s,
                h.distance_m,
                m.distance_m - h.distance_m
            );
        }
    }
}

#[test]
#[ignore = "stage55 measurement harness; run explicitly with --ignored --nocapture"]
fn stage55_measure_heading_gain() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    // Heading gain sweep for both ev015 forms, every weather.
    for kind in [
        BundledControllerKind::AutopilotEv015,
        BundledControllerKind::AutopilotQuietEv015,
    ] {
        for gain in ["0.3", "0.6", "1.0", "1.5"] {
            let controller = stage55_variant(
                kind,
                &[(
                    "\"heading_gain\": 1.0",
                    &format!("\"heading_gain\": {gain}"),
                )],
            );
            for (name, weather) in STAGE55_WEATHERS {
                let m = stage55_fly(&controller, ControlMode::Automatic, weather, 42, &hold);
                eprintln!(
                    "{} heading {gain} {name}: dist {:.1} cross {:+.1} elev {:.2}deg rud {:.2}deg",
                    kind.slug(),
                    m.distance_m,
                    m.cross_track_m,
                    m.elevator_movement_deg,
                    m.rudder_movement_deg
                );
            }
        }
    }
}

#[test]
#[ignore = "stage55 measurement harness; run explicitly with --ignored --nocapture"]
fn stage55_measure_fdi_on_off() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    // FDI on/off truth identity for the three new documents.
    for kind in [
        BundledControllerKind::AutopilotEv015,
        BundledControllerKind::AutopilotQuietEv015,
        BundledControllerKind::AutopilotCgVar4,
    ] {
        let off = stage55_variant(kind, &[("\"enabled\": true", "\"enabled\": false")]);
        let on = crate::SelectedController::from_bundled(kind).unwrap();
        for (name, weather) in STAGE55_WEATHERS {
            let a = stage55_fly(&on, ControlMode::Automatic, weather, 42, &hold);
            let b = stage55_fly(&off, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
        }
    }
}

/// Stage 55 FDI mechanism replica: the core gate recurrence
/// (evidence floor/window, phase consistency, hold-aware decay,
/// demand-variance floor, 0.25 s latch, product threshold 2e-4)
/// driven by a synthetic pitch plant through the shared
/// SensorObservationModel (ABI 2 frame: 50 Hz hold, gyro noise
/// sigma 0.005 rad/s). Plan 1 = FDI disabled (truth configuration),
/// plan 2 = ev015 enabled. Healthy and reversed elevator plants.
#[test]
#[ignore = "stage55 measurement harness; run explicitly with --ignored --nocapture"]
fn stage55_measure_fdi_sensor_replica() {
    use birdman_game_core::{SensorObservationModel, SensorTruth};
    #[derive(Clone, Copy)]
    struct Gate {
        enabled: bool,
        floor_s: f64,
        phase_mode: u8,
        hold_aware: bool,
        variance_floor: f64,
        product_threshold: f64,
        evidence_latch_s: f64,
    }
    let base = Gate {
        enabled: true,
        floor_s: 0.15,
        phase_mode: 2,
        hold_aware: true,
        variance_floor: 0.0,
        product_threshold: 2.0e-4,
        evidence_latch_s: 0.25,
    };
    // (label, pitch_gain, pitch_rate_gain, slew rad/s)
    let laws = [
        ("turb-ev015", 0.75, 0.35, 0.15),
        ("quiet-ev015", 0.8, 0.45, 0.09),
    ];
    let variants: [(&str, Gate); 8] = [
        (
            "plan1-fdi-off",
            Gate {
                enabled: false,
                ..base
            },
        ),
        ("plan2-ev015", base),
        (
            "ev02-floor",
            Gate {
                floor_s: 0.2,
                ..base
            },
        ),
        (
            "phase0",
            Gate {
                phase_mode: 0,
                ..base
            },
        ),
        (
            "hold-unaware",
            Gate {
                hold_aware: false,
                ..base
            },
        ),
        (
            "var4-floor",
            Gate {
                variance_floor: 4.0e-4,
                ..base
            },
        ),
        (
            "product-1e-3",
            Gate {
                product_threshold: 1.0e-3,
                ..base
            },
        ),
        (
            "evidence-0.35",
            Gate {
                evidence_latch_s: 0.35,
                ..base
            },
        ),
    ];
    let run = |pitch_gain: f64,
               rate_gain: f64,
               slew: f64,
               gate: Gate,
               seed: u64,
               reversed: bool|
     -> Option<f64> {
        let dt = 0.01;
        let pitch_command = 0.02;
        // Per-seed launch pitch offset and a slow gust pitch accel.
        let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
        let mut uniform = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 11) as f64 / (1_u64 << 53) as f64
        };
        let mut pitch = pitch_command + (uniform() - 0.5) * 0.10;
        let mut q = (uniform() - 0.5) * 0.04;
        let gust_phase = uniform() * std::f64::consts::TAU;
        let mut sensor = SensorObservationModel::new(seed);
        let mut elevator = 0.0_f64;
        let mut evidence = 0.0_f64;
        let mut filtered_accel = 0.0_f64;
        let mut previous_q: Option<f64> = None;
        let mut demand_mean = 0.0_f64;
        let mut demand_variance = 0.0_f64;
        let mut demand_initialized = false;
        let mut detected_at = None;
        for tick in 0..400_u64 {
            let t = tick as f64 * dt;
            let frame = sensor.measure(
                tick,
                SensorTruth {
                    pitch_rate_rad_s: q,
                    pitch_rad: pitch,
                    airspeed_mps: 9.0,
                    altitude_m: 10.0,
                    ground_velocity_ned_mps: [9.0, 0.0, 0.3],
                    specific_force_down_mps2: -9.8,
                    heading_rad: 0.0,
                    yaw_rate_rad_s: 0.0,
                    pilot_position_m: 0.0,
                },
            );
            let error = frame.pitch_rad - pitch_command;
            let inner = pitch_gain * error + rate_gain * frame.pitch_rate_rad_s;
            let demand = if detected_at.is_some() { -inner } else { inner };
            let step = slew * dt;
            elevator += (demand.clamp(-0.19, 0.19) - elevator).clamp(-step, step);
            // FDI gate recurrence, mirroring the core implementation.
            if gate.enabled && detected_at.is_none() {
                if let Some(previous) = previous_q {
                    let raw = (frame.pitch_rate_rad_s - previous) / dt;
                    filtered_accel += dt / (0.1 + dt) * (raw - filtered_accel);
                }
                let in_window = t >= gate.floor_s && t <= 2.7;
                let phase_consistent = gate.phase_mode < 2 || error.signum() == inner.signum();
                if !demand_initialized {
                    demand_mean = inner;
                    demand_initialized = true;
                }
                let weight = dt / (0.5 + dt);
                let delta = inner - demand_mean;
                demand_mean += weight * delta;
                demand_variance += weight * (delta * (inner - demand_mean) - demand_variance);
                let reversed_response = inner * filtered_accel > gate.product_threshold;
                if in_window
                    && phase_consistent
                    && reversed_response
                    && demand_variance >= gate.variance_floor
                {
                    evidence += dt;
                } else if inner.abs() > 0.01 || !gate.hold_aware {
                    evidence = (evidence - dt).max(0.0);
                }
                if evidence >= gate.evidence_latch_s {
                    detected_at = Some(t);
                }
            }
            previous_q = Some(frame.pitch_rate_rad_s);
            // Synthetic plant: positive elevator is nose-down.
            let sign = if reversed { 1.0 } else { -1.0 };
            let gust = 0.02 * (0.9 * t + gust_phase).sin();
            let q_dot = sign * 2.2 * elevator - 0.6 * q + gust;
            q += q_dot * dt;
            pitch += q * dt;
        }
        detected_at
    };
    for (law, pitch_gain, rate_gain, slew) in laws {
        for (label, gate) in variants {
            for reversed in [false, true] {
                let mut latches = Vec::new();
                for seed in 0..100_u64 {
                    if let Some(t) = run(pitch_gain, rate_gain, slew, gate, seed, reversed) {
                        latches.push((seed, t));
                    }
                }
                let times: Vec<f64> = latches.iter().map(|(_, t)| *t).collect();
                let median = if times.is_empty() {
                    f64::NAN
                } else {
                    let mut sorted = times.clone();
                    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    sorted[sorted.len() / 2]
                };
                eprintln!(
                    "FDI replica {law} {label} {}: latch {}/100 median {:.2}s seeds {:?}",
                    if reversed { "reversed" } else { "healthy" },
                    latches.len(),
                    median,
                    latches.iter().take(12).map(|(s, _)| *s).collect::<Vec<_>>()
                );
            }
        }
    }
}

// ---- Stage 56 measurement harness (ignored; run explicitly) ----
// Both truth-adaptation plans for the stage55 representatives:
// plan 1 = law only, reversal FDI disabled (truth configuration);
// plan 2 = protection-template form with the analyzer gate values
// the template can express (evidence floor, window, phase mode,
// hold-aware jump, demand-variance floor). q_dot lag, probe
// amplitude/ticks and estimator elements price sensor error and
// have no template field. Seed 42, pilot held at trim, all weathers,
// plus a seed sweep for FDI on/off identity.

fn stage56_distance(fdi_enabled: bool, heading_gain: &str) -> crate::SelectedController {
    use birdman_game_format::controller::BundledControllerKind;
    // Distance law (slew015-guardkq-cruise875-ksink023) on the ev015
    // document skeleton, which already carries a protection block.
    let enabled = if fdi_enabled { "true" } else { "false" };
    stage55_variant(
        BundledControllerKind::AutopilotEv015,
        &[
            (
                "\"cruise_offset_mps\": -0.75",
                "\"cruise_offset_mps\": -0.5",
            ),
            (
                "\"sink_pitch_gain_rad_per_mps\": 0.24",
                "\"sink_pitch_gain_rad_per_mps\": 0.23",
            ),
            (
                "\"speed_floor_gain_rad_per_mps\": 0.12",
                "\"speed_floor_gain_rad_per_mps\": 0.06",
            ),
            (
                "\"energy_rate_gain_rad_per_mps\": 0.04",
                "\"energy_rate_gain_rad_per_mps\": 0.0",
            ),
            (
                "\"maccready_tau_seconds\": 0.8",
                "\"maccready_tau_seconds\": 2.5",
            ),
            ("\"pitch_gain\": 0.75", "\"pitch_gain\": 0.7"),
            (
                "\"slew_relax_max_rad_per_second\": 0.3",
                "\"slew_relax_max_rad_per_second\": 0.0",
            ),
            (
                "\"nosedown_pitch_gain_extra\": 0.45",
                "\"nosedown_pitch_gain_extra\": 0.0",
            ),
            (
                "\"nosedown_launch_only\": true",
                "\"nosedown_launch_only\": false",
            ),
            (
                "\"launch_fade_seconds\": 6.0",
                "\"launch_fade_seconds\": 8.0",
            ),
            (
                "\"pitch_floor_launch_rad\": -0.03",
                "\"pitch_floor_launch_rad\": -1.0",
            ),
            ("\"enabled\": true", &format!("\"enabled\": {enabled}")),
            (
                "\"evidence_floor_seconds\": 0.15",
                "\"evidence_floor_seconds\": 0.2",
            ),
            ("\"window_seconds\": 2.7", "\"window_seconds\": 2.0"),
            ("\"phase_mode\": 2", "\"phase_mode\": 0"),
            (
                "\"min_demand_variance_rad2\": 0.0",
                "\"min_demand_variance_rad2\": 0.0004",
            ),
            (
                "\"heading_gain\": 1.0",
                &format!("\"heading_gain\": {heading_gain}"),
            ),
        ],
    )
}

fn stage56_quiet_exact(fdi_enabled: bool) -> crate::SelectedController {
    use birdman_game_format::controller::BundledControllerKind;
    // q-ev015 analyzer gate exactly: ev0.15, var4e-4, window1.5,
    // phase0, holdjump (bundled quiet-ev015 carries window2.7,
    // phase2, var0 from the stage54 approximation).
    let enabled = if fdi_enabled { "true" } else { "false" };
    stage55_variant(
        BundledControllerKind::AutopilotQuietEv015,
        &[
            ("\"enabled\": true", &format!("\"enabled\": {enabled}")),
            ("\"window_seconds\": 2.7", "\"window_seconds\": 1.5"),
            ("\"phase_mode\": 2", "\"phase_mode\": 0"),
            (
                "\"min_demand_variance_rad2\": 0.0",
                "\"min_demand_variance_rad2\": 0.0004",
            ),
        ],
    )
}

fn stage56_cg_ticks8(fdi_enabled: bool) -> crate::SelectedController {
    use birdman_game_format::controller::BundledControllerKind;
    // CG amp05trap ticks8: same sched90 damper as cg-var4; the
    // settle-probe gate (amp0.05, ticks8, window1.8, evidence from
    // probe start) maps to window1.8 with the var4 floor kept.
    let enabled = if fdi_enabled { "true" } else { "false" };
    stage55_variant(
        BundledControllerKind::AutopilotCgVar4,
        &[
            ("\"enabled\": true", &format!("\"enabled\": {enabled}")),
            ("\"window_seconds\": 2.7", "\"window_seconds\": 1.8"),
        ],
    )
}

fn stage56_fly_all(label: &str, controller: &crate::SelectedController) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    for (name, weather) in STAGE55_WEATHERS {
        let m = stage55_fly(controller, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "{label} {name}: dist {:.4} cross {:+.1} elev {:.2}deg rud {:.2}deg dur {:.1}s",
            m.distance_m,
            m.cross_track_m,
            m.elevator_movement_deg,
            m.rudder_movement_deg,
            m.duration_s
        );
    }
}

fn stage56_fly_one(
    label: &str,
    controller: &crate::SelectedController,
    weather: WeatherClass,
    seed: u64,
) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let m = stage55_fly(controller, ControlMode::Automatic, weather, seed, &hold);
    eprintln!(
        "{label}: dist {:.4} cross {:+.1} elev {:.2}deg rud {:.2}deg dur {:.1}s",
        m.distance_m, m.cross_track_m, m.elevator_movement_deg, m.rudder_movement_deg, m.duration_s
    );
}

// Distance d-win20lag01 plan 2 (bundled form) in every weather;
// plan 1 identity and heading-gain pricing on a subset. Existing
// guardkq-cruise87 all-weather numbers are the stage55 record
// (528.7/519.6/399.0/484.9/468.6 m, seed 42). Quiet q-ev015 exact
// gate and CG ticks8 laws are identical to the bundled quiet-ev015
// / cg-var4 documents (stage55 all-weather 525.6/516.6/396.5/
// 482.0/465.8 m and 423.0/415.7/322.2/386.9/372.6 m), so plan 2 on
// a subset plus plan 1 typical prices the gate change. Split into
// four tests so the harness parallelises.
#[test]
#[ignore = "stage56 measurement harness; run explicitly with --ignored --nocapture"]
fn stage56_measure_a_distance_plan2() {
    stage56_fly_all(
        "d-win20lag01 plan2-fdion heading1.0",
        &stage56_distance(true, "1.0"),
    );
    stage56_fly_one(
        "d-win20lag01 plan1-fdioff heading1.0 calm",
        &stage56_distance(false, "1.0"),
        WeatherClass::Calm,
        42,
    );
}

#[test]
#[ignore = "stage56 measurement harness; run explicitly with --ignored --nocapture"]
fn stage56_measure_b_distance_plan1_heading_seed() {
    for (name, weather) in [STAGE55_WEATHERS[2], STAGE55_WEATHERS[4]] {
        stage56_fly_one(
            &format!("d-win20lag01 plan1-fdioff heading1.0 {name}"),
            &stage56_distance(false, "1.0"),
            weather,
            42,
        );
    }
    for gain in ["0.6", "1.5"] {
        stage56_fly_one(
            &format!("d-win20lag01 plan2-fdion heading{gain} typical"),
            &stage56_distance(true, gain),
            WeatherClass::Typical,
            42,
        );
    }
    stage56_fly_one(
        "d-win20lag01 plan2-fdion calm seed777",
        &stage56_distance(true, "1.0"),
        WeatherClass::Calm,
        777,
    );
    stage56_fly_one(
        "d-win20lag01 plan1-fdioff calm seed777",
        &stage56_distance(false, "1.0"),
        WeatherClass::Calm,
        777,
    );
}

#[test]
#[ignore = "stage56 measurement harness; run explicitly with --ignored --nocapture"]
fn stage56_measure_c_quiet_exact() {
    use birdman_game_format::controller::BundledControllerKind;
    for (name, weather) in [
        STAGE55_WEATHERS[0],
        STAGE55_WEATHERS[2],
        STAGE55_WEATHERS[4],
    ] {
        stage56_fly_one(
            &format!("q-ev015-exact plan2-fdion {name}"),
            &stage56_quiet_exact(true),
            weather,
            42,
        );
    }
    stage56_fly_one(
        "q-ev015-exact plan1-fdioff typical",
        &stage56_quiet_exact(false),
        WeatherClass::Typical,
        42,
    );
    stage56_fly_one(
        "autopilot-quiet-ev015-exact bundled calm",
        &crate::SelectedController::from_bundled(BundledControllerKind::AutopilotQuietEv015Exact)
            .unwrap(),
        WeatherClass::Calm,
        42,
    );
}

#[test]
#[ignore = "stage56 measurement harness; run explicitly with --ignored --nocapture"]
fn stage56_measure_d_cg_ticks8() {
    use birdman_game_format::controller::BundledControllerKind;
    for (name, weather) in [
        STAGE55_WEATHERS[0],
        STAGE55_WEATHERS[2],
        STAGE55_WEATHERS[4],
    ] {
        stage56_fly_one(
            &format!("cg-ticks8 plan2-fdion {name}"),
            &stage56_cg_ticks8(true),
            weather,
            42,
        );
    }
    stage56_fly_one(
        "cg-ticks8 plan1-fdioff typical",
        &stage56_cg_ticks8(false),
        WeatherClass::Typical,
        42,
    );
    stage56_fly_one(
        "autopilot-cg-ticks8 bundled calm",
        &crate::SelectedController::from_bundled(BundledControllerKind::AutopilotCgTicks8).unwrap(),
        WeatherClass::Calm,
        42,
    );
    stage56_fly_one(
        "autopilot-distance-win20lag01 bundled calm",
        &crate::SelectedController::from_bundled(
            BundledControllerKind::AutopilotDistanceWin20Lag01,
        )
        .unwrap(),
        WeatherClass::Calm,
        42,
    );
}

// ---- Stage 57 measurement harness (ignored; run explicitly) ----
// Verification of all 16 bundled controllers (stage56 E added
// distance-win20lag01, quiet-ev015-exact and cg-ticks8 to the
// stage55-verified 13): the three new documents in every weather,
// FDI on/off identity in every weather (filling the stage56
// unverified mild/challenging cells), identity against the
// preserved base documents, a seed sweep, and the cg-ticks8
// monotone pilot-CG schedule. Seed 42, pilot held at trim unless
// a schedule is supplied, mirroring the stage55 harness.

stage55_controller_test!(
    stage57_measure_distance_win20lag01,
    Stage55Kind::AutopilotDistanceWin20Lag01
);
stage55_controller_test!(
    stage57_measure_quiet_ev015_exact,
    Stage55Kind::AutopilotQuietEv015Exact
);
stage55_controller_test!(stage57_measure_cg_ticks8, Stage55Kind::AutopilotCgTicks8);

#[test]
#[ignore = "stage57 measurement harness; run explicitly with --ignored --nocapture"]
fn stage57_measure_fdi_on_off_new3() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    // FDI on/off truth identity for the three stage56 documents in
    // every weather, plus calm/near-limit at seeds 777 and 2026.
    for kind in [
        BundledControllerKind::AutopilotDistanceWin20Lag01,
        BundledControllerKind::AutopilotQuietEv015Exact,
        BundledControllerKind::AutopilotCgTicks8,
    ] {
        let off = stage55_variant(kind, &[("\"enabled\": true", "\"enabled\": false")]);
        let on = crate::SelectedController::from_bundled(kind).unwrap();
        for (name, weather) in STAGE55_WEATHERS {
            let a = stage55_fly(&on, ControlMode::Automatic, weather, 42, &hold);
            let b = stage55_fly(&off, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
        }
        for seed in [777_u64, 2026] {
            for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
                let a = stage55_fly(&on, ControlMode::Automatic, weather, seed, &hold);
                let b = stage55_fly(&off, ControlMode::Automatic, weather, seed, &hold);
                eprintln!(
                    "{} FDI on/off {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                    kind.slug(),
                    a.distance_m,
                    b.distance_m,
                    a.distance_m - b.distance_m,
                    a.elevator_movement_deg,
                    b.elevator_movement_deg
                );
            }
        }
    }
}

#[test]
#[ignore = "stage57 measurement harness; run explicitly with --ignored --nocapture"]
fn stage57_measure_base_identity() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    // quiet-ev015-exact / cg-ticks8 against the preserved
    // quiet-ev015 / cg-var4 documents, and distance-win20lag01
    // against guardkq-cruise87, in every weather.
    for (new, base) in [
        (
            BundledControllerKind::AutopilotQuietEv015Exact,
            BundledControllerKind::AutopilotQuietEv015,
        ),
        (
            BundledControllerKind::AutopilotCgTicks8,
            BundledControllerKind::AutopilotCgVar4,
        ),
        (
            BundledControllerKind::AutopilotDistanceWin20Lag01,
            BundledControllerKind::AutopilotGuardKqCruise87,
        ),
    ] {
        let a_controller = crate::SelectedController::from_bundled(new).unwrap();
        let b_controller = crate::SelectedController::from_bundled(base).unwrap();
        for (name, weather) in STAGE55_WEATHERS {
            let a = stage55_fly(&a_controller, ControlMode::Automatic, weather, 42, &hold);
            let b = stage55_fly(&b_controller, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{} vs {} {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4} cross {:+.2}/{:+.2}",
                new.slug(),
                base.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg,
                a.cross_track_m,
                b.cross_track_m
            );
        }
    }
}

#[test]
#[ignore = "stage57 measurement harness; run explicitly with --ignored --nocapture"]
fn stage57_measure_cg_ticks8_schedule() {
    use birdman_game_format::controller::BundledControllerKind;
    // cg-ticks8 with the stage55 monotone pilot CG schedule (trim
    // to 25% aft over 5-45 s, then hold) in every weather: the
    // damper law is identical to cg-var4, so this prices whether
    // the window-1.8 s gate stays silent under pilot CG movement.
    let ramp = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    let cg =
        crate::SelectedController::from_bundled(BundledControllerKind::AutopilotCgTicks8).unwrap();
    for (name, weather) in STAGE55_WEATHERS {
        let m = stage55_fly(&cg, ControlMode::Automatic, weather, 42, &ramp);
        eprintln!(
            "cg-ticks8+aft25-slow {name}: dist {:.4} elev {:.4}deg dur {:.1}s pilot [{:.3},{:.3}]",
            m.distance_m, m.elevator_movement_deg, m.duration_s, m.pilot_min_m, m.pilot_max_m
        );
    }
}

// ---- Stage 58 measurement harness (ignored; run explicitly) ----
// gateT2 (cg ticks8 tail damper, evidence floor 0.15 s, window
// 2.0 s; q_dot lag 0.1 s, probe injection and pilot CG schedule
// have no template field) and win27lag01 (cg var4 gate plus
// q_dot lag 0.1 s only, so the truth document is expected to be
// identical to bundled cg-var4). Both plans in every weather:
// plan 1 FDI disabled, plan 2 protection-template FDI enabled.
// Seed 42, pilot held at trim unless a schedule is supplied.

fn stage58_gate_t2(fdi_enabled: bool) -> crate::SelectedController {
    use birdman_game_format::controller::BundledControllerKind;
    let enabled = if fdi_enabled { "true" } else { "false" };
    stage55_variant(
        BundledControllerKind::AutopilotCgTicks8,
        &[
            ("\"enabled\": true", &format!("\"enabled\": {enabled}")),
            (
                "\"evidence_floor_seconds\": 0.2",
                "\"evidence_floor_seconds\": 0.15",
            ),
            ("\"window_seconds\": 1.8", "\"window_seconds\": 2.0"),
        ],
    )
}

fn stage58_win27(fdi_enabled: bool) -> crate::SelectedController {
    use birdman_game_format::controller::BundledControllerKind;
    // win27lag01 differs from cg-var4 only in q_dot lag, which has
    // no template field: the variant is the cg-var4 document with
    // the FDI switch set per plan.
    let enabled = if fdi_enabled { "true" } else { "false" };
    stage55_variant(
        BundledControllerKind::AutopilotCgVar4,
        &[("\"enabled\": true", &format!("\"enabled\": {enabled}"))],
    )
}

#[test]
#[ignore = "stage58 measurement harness; run explicitly with --ignored --nocapture"]
fn stage58_measure_a_gate_t2_plans() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let plan2 = stage58_gate_t2(true);
    let plan1 = stage58_gate_t2(false);
    let ticks8 =
        crate::SelectedController::from_bundled(BundledControllerKind::AutopilotCgTicks8).unwrap();
    for (name, weather) in STAGE55_WEATHERS {
        let a = stage55_fly(&plan2, ControlMode::Automatic, weather, 42, &hold);
        let b = stage55_fly(&plan1, ControlMode::Automatic, weather, 42, &hold);
        let c = stage55_fly(&ticks8, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "gateT2 {name}: plan2 dist {:.4} elev {:.4} cross {:+.2} dur {:.1} | plan1 dist {:.4} elev {:.4} diff {:+.4} | cg-ticks8 dist {:.4} elev {:.4} diff {:+.4}",
            a.distance_m,
            a.elevator_movement_deg,
            a.cross_track_m,
            a.duration_s,
            b.distance_m,
            b.elevator_movement_deg,
            a.distance_m - b.distance_m,
            c.distance_m,
            c.elevator_movement_deg,
            a.distance_m - c.distance_m
        );
    }
    for seed in [777_u64, 2026] {
        for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
            let a = stage55_fly(&plan2, ControlMode::Automatic, weather, seed, &hold);
            let b = stage55_fly(&plan1, ControlMode::Automatic, weather, seed, &hold);
            eprintln!(
                "gateT2 {name} seed{seed}: plan2 dist {:.4} elev {:.4} | plan1 dist {:.4} elev {:.4} diff {:+.4}",
                a.distance_m,
                a.elevator_movement_deg,
                b.distance_m,
                b.elevator_movement_deg,
                a.distance_m - b.distance_m
            );
        }
    }
}

#[test]
#[ignore = "stage58 measurement harness; run explicitly with --ignored --nocapture"]
fn stage58_measure_b_win27_identity() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let plan2 = stage58_win27(true);
    let plan1 = stage58_win27(false);
    let var4 =
        crate::SelectedController::from_bundled(BundledControllerKind::AutopilotCgVar4).unwrap();
    for (name, weather) in STAGE55_WEATHERS {
        let a = stage55_fly(&plan2, ControlMode::Automatic, weather, 42, &hold);
        let b = stage55_fly(&plan1, ControlMode::Automatic, weather, 42, &hold);
        let c = stage55_fly(&var4, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "win27lag01 {name}: plan2 dist {:.4} elev {:.4} cross {:+.2} dur {:.1} | plan1 dist {:.4} elev {:.4} diff {:+.4} | cg-var4 dist {:.4} elev {:.4} diff {:+.4}",
            a.distance_m,
            a.elevator_movement_deg,
            a.cross_track_m,
            a.duration_s,
            b.distance_m,
            b.elevator_movement_deg,
            a.distance_m - b.distance_m,
            c.distance_m,
            c.elevator_movement_deg,
            a.distance_m - c.distance_m
        );
    }
    for seed in [777_u64, 2026] {
        for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
            let a = stage55_fly(&plan2, ControlMode::Automatic, weather, seed, &hold);
            let b = stage55_fly(&plan1, ControlMode::Automatic, weather, seed, &hold);
            eprintln!(
                "win27lag01 {name} seed{seed}: plan2 dist {:.4} elev {:.4} | plan1 dist {:.4} elev {:.4} diff {:+.4}",
                a.distance_m,
                a.elevator_movement_deg,
                b.distance_m,
                b.elevator_movement_deg,
                a.distance_m - b.distance_m
            );
        }
    }
}

#[test]
#[ignore = "stage58 measurement harness; run explicitly with --ignored --nocapture"]
fn stage58_measure_c_cg_schedule() {
    use birdman_game_format::controller::BundledControllerKind;
    // Monotone pilot CG schedule (trim to 25% aft over 5-45 s,
    // then hold) under gateT2 plan2/plan1 and win27lag01 plan2:
    // prices whether the exact gates stay silent while the pilot
    // moves the centre of gravity. cg-var4 schedule record is
    // 516.0/507.3/307.1/470.8/451.9 m (stage55/57).
    let ramp = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    let _ = BundledControllerKind::AutopilotCgVar4;
    for (label, controller) in [
        ("gateT2 plan2", stage58_gate_t2(true)),
        ("gateT2 plan1", stage58_gate_t2(false)),
        ("win27lag01 plan2", stage58_win27(true)),
    ] {
        for (name, weather) in STAGE55_WEATHERS {
            let m = stage55_fly(&controller, ControlMode::Automatic, weather, 42, &ramp);
            eprintln!(
                "{label}+aft25-slow {name}: dist {:.4} elev {:.4}deg dur {:.1}s pilot [{:.3},{:.3}]",
                m.distance_m, m.elevator_movement_deg, m.duration_s, m.pilot_min_m, m.pilot_max_m
            );
        }
    }
}

// ---- Stage 59 measurement harness (ignored; run explicitly) ----
// Verification of all 17 bundled controllers (default rate plus
// 16 autopilots, stage58 D added cg-gatet2): every kind in every
// weather, FDI on/off truth identity for every FDI-enabled
// document, identity of cg-gatet2 against the preserved
// cg-ticks8/cg-var4 documents (trim hold and monotone pilot CG
// schedule), and the quiet-ev015-exact / distance-win20lag01
// base comparisons. Seed 42, pilot held at trim unless a
// schedule is supplied, mirroring the stage55 harness.

#[test]
#[ignore = "stage59 measurement harness; run explicitly with --ignored --nocapture"]
fn stage59_measure_all17() {
    for kind in birdman_game_format::controller::BundledControllerKind::ALL {
        stage55_measure_one(kind);
    }
}

#[test]
#[ignore = "stage59 measurement harness; run explicitly with --ignored --nocapture"]
fn stage59_measure_fdi_on_off_all() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    // Every bundled document with reversal FDI enabled: truth
    // flight must be identical with the FDI disabled, in every
    // weather and at calm/near-limit seeds 777 and 2026.
    for kind in [
        BundledControllerKind::AutopilotEv015,
        BundledControllerKind::AutopilotQuietEv015,
        BundledControllerKind::AutopilotCgVar4,
        BundledControllerKind::AutopilotDistanceWin20Lag01,
        BundledControllerKind::AutopilotQuietEv015Exact,
        BundledControllerKind::AutopilotCgTicks8,
        BundledControllerKind::AutopilotCgGateT2,
    ] {
        let off = stage55_variant(kind, &[("\"enabled\": true", "\"enabled\": false")]);
        let on = crate::SelectedController::from_bundled(kind).unwrap();
        for (name, weather) in STAGE55_WEATHERS {
            let a = stage55_fly(&on, ControlMode::Automatic, weather, 42, &hold);
            let b = stage55_fly(&off, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
            assert_eq!(a.distance_m, b.distance_m, "{} {name}", kind.slug());
            assert_eq!(
                a.elevator_movement_deg,
                b.elevator_movement_deg,
                "{} {name}",
                kind.slug()
            );
        }
        for seed in [777_u64, 2026] {
            for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
                let a = stage55_fly(&on, ControlMode::Automatic, weather, seed, &hold);
                let b = stage55_fly(&off, ControlMode::Automatic, weather, seed, &hold);
                eprintln!(
                    "{} FDI on/off {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4}",
                    kind.slug(),
                    a.distance_m,
                    b.distance_m,
                    a.distance_m - b.distance_m
                );
                assert_eq!(a.distance_m, b.distance_m, "{} {name} {seed}", kind.slug());
            }
        }
    }
}

#[test]
#[ignore = "stage59 measurement harness; run explicitly with --ignored --nocapture"]
fn stage59_measure_base_identity() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    // cg-gatet2 against preserved cg-ticks8/cg-var4 and
    // quiet-ev015-exact against quiet-ev015 must be identical in
    // every weather; distance-win20lag01 against guardkq-cruise87
    // is printed as the priced difference.
    for (new, base, identical) in [
        (
            BundledControllerKind::AutopilotCgGateT2,
            BundledControllerKind::AutopilotCgTicks8,
            true,
        ),
        (
            BundledControllerKind::AutopilotCgGateT2,
            BundledControllerKind::AutopilotCgVar4,
            true,
        ),
        (
            BundledControllerKind::AutopilotQuietEv015Exact,
            BundledControllerKind::AutopilotQuietEv015,
            true,
        ),
        (
            BundledControllerKind::AutopilotDistanceWin20Lag01,
            BundledControllerKind::AutopilotGuardKqCruise87,
            false,
        ),
    ] {
        let a_controller = crate::SelectedController::from_bundled(new).unwrap();
        let b_controller = crate::SelectedController::from_bundled(base).unwrap();
        for (name, weather) in STAGE55_WEATHERS {
            let a = stage55_fly(&a_controller, ControlMode::Automatic, weather, 42, &hold);
            let b = stage55_fly(&b_controller, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{} vs {} {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4} cross {:+.2}/{:+.2}",
                new.slug(),
                base.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg,
                a.cross_track_m,
                b.cross_track_m
            );
            if identical {
                assert_eq!(a.distance_m, b.distance_m, "{} {name}", new.slug());
                assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
            }
        }
    }
}

#[test]
#[ignore = "stage59 measurement harness; run explicitly with --ignored --nocapture"]
fn stage59_measure_cg_schedule() {
    use birdman_game_format::controller::BundledControllerKind;
    // Monotone pilot CG schedule (trim to 25% aft over 5-45 s,
    // then hold) under cg-gatet2, cg-ticks8 and cg-var4: the
    // damper law is shared, so this prices whether the exact
    // gates stay silent while the pilot moves the centre of
    // gravity. Record is 516.0/507.3/307.1/470.8/451.9 m.
    let ramp = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    let mut reference = Vec::new();
    for kind in [
        BundledControllerKind::AutopilotCgGateT2,
        BundledControllerKind::AutopilotCgTicks8,
        BundledControllerKind::AutopilotCgVar4,
    ] {
        let controller = crate::SelectedController::from_bundled(kind).unwrap();
        for (index, (name, weather)) in STAGE55_WEATHERS.iter().enumerate() {
            let m = stage55_fly(&controller, ControlMode::Automatic, *weather, 42, &ramp);
            eprintln!(
                "{}+aft25-slow {name}: dist {:.4} elev {:.4}deg dur {:.1}s pilot [{:.3},{:.3}]",
                kind.slug(),
                m.distance_m,
                m.elevator_movement_deg,
                m.duration_s,
                m.pilot_min_m,
                m.pilot_max_m
            );
            if kind == BundledControllerKind::AutopilotCgGateT2 {
                reference.push(m.distance_m);
            } else {
                assert_eq!(m.distance_m, reference[index], "{} {name}", kind.slug());
            }
        }
    }
}

// ---- Stage 60 measurement harness (ignored; run explicitly) ----
// Truth adaptation of the two stage59 analyzer candidates, both
// options priced (bundle as a new plan-2 document, or reject as a
// duplicate of a preserved document):
//
// * Quiet q-win16 (stage59 C, quiet representative candidate):
//   analyzer gate evidence 0.15 s, variance floor 4e-4, window
//   1.6 s, phase 0, hold-aware jump, early threshold 1.7 and
//   q_dot lag 0.1 s on the relerr14 quiet law. The game template
//   carries evidence/window/phase/hold/variance only, so the
//   plan-2 form is quiet-ev015-exact with window 1.5 -> 1.6 s;
//   early threshold and q_dot lag have no template field. The
//   priced question is whether that distinct document flies
//   identically to the preserved exact document in truth (then
//   bundling buys only the gate window, as with exact/ticks8/
//   gateT2, and its sensor-plant efficacy stays unverified).
// * CG lag02 (stage59 B, CG representative candidate):
//   win27lag01 gate with q_dot lag 0.2 s instead of 0.1 s, every
//   other gate field and the sched90 damper unchanged. q_dot lag
//   has no template field, so the plan-2 form is byte-identical
//   to cg-var4 apart from the controller id, exactly as
//   win27lag01 was; the priced question is that identity.

#[test]
#[ignore = "stage60 measurement harness; run explicitly with --ignored --nocapture"]
fn stage60_measure_q_win16_and_cg_lag02() {
    use birdman_game_format::controller::BundledControllerKind;
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let ramp = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    // (candidate label, candidate controller, preserved base kind)
    let candidates = [
        (
            "q-win16-plan2",
            stage55_variant(
                BundledControllerKind::AutopilotQuietEv015Exact,
                &[
                    (
                        "\"controller_id\": \"autopilot-quiet-ev015-exact-v1\"",
                        "\"controller_id\": \"autopilot-quiet-win16-v1\"",
                    ),
                    ("\"window_seconds\": 1.5", "\"window_seconds\": 1.6"),
                ],
            ),
            BundledControllerKind::AutopilotQuietEv015Exact,
        ),
        (
            "cg-lag02-plan2",
            stage55_variant(
                BundledControllerKind::AutopilotCgVar4,
                &[(
                    "\"controller_id\": \"autopilot-cg-var4-v1\"",
                    "\"controller_id\": \"autopilot-cg-lag02-v1\"",
                )],
            ),
            BundledControllerKind::AutopilotCgVar4,
        ),
    ];
    for (label, candidate, base_kind) in &candidates {
        let base = crate::SelectedController::from_bundled(*base_kind).unwrap();
        for (name, weather) in STAGE55_WEATHERS {
            let a = stage55_fly(candidate, ControlMode::Automatic, weather, 42, &hold);
            let b = stage55_fly(&base, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{label} vs {} {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4} cross {:+.2}/{:+.2}",
                base_kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg,
                a.cross_track_m,
                b.cross_track_m
            );
            assert_eq!(a.distance_m, b.distance_m, "{label} {name}");
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
            assert_eq!(a.cross_track_m, b.cross_track_m);
        }
        for seed in [777_u64, 2026] {
            for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
                let a = stage55_fly(candidate, ControlMode::Automatic, weather, seed, &hold);
                let b = stage55_fly(&base, ControlMode::Automatic, weather, seed, &hold);
                eprintln!(
                    "{label} vs {} {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4}",
                    base_kind.slug(),
                    a.distance_m,
                    b.distance_m,
                    a.distance_m - b.distance_m
                );
                assert_eq!(a.distance_m, b.distance_m, "{label} {name} {seed}");
            }
        }
        // Monotone pilot CG schedule: the candidate gate must stay
        // silent exactly as the preserved base gate does.
        for (name, weather) in STAGE55_WEATHERS {
            let a = stage55_fly(candidate, ControlMode::Automatic, weather, 42, &ramp);
            let b = stage55_fly(&base, ControlMode::Automatic, weather, 42, &ramp);
            eprintln!(
                "{label}+aft25-slow vs {} {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                base_kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
            assert_eq!(a.distance_m, b.distance_m, "{label} ramp {name}");
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
        }
    }
}

// ---- Stage 61 measurement harness (ignored; run explicitly) ----
// Verification of all 18 bundled controllers (default rate plus
// 17 autopilots, stage60 D added quiet-win16): every kind in
// every weather, FDI on/off truth identity for all 8 FDI-enabled
// documents (quiet-win16 included, closing the stage59/60
// seven-document list), quiet-win16 identity against the
// preserved quiet-ev015-exact document, cg-gatet2 identity
// against cg-ticks8/cg-var4, and the monotone pilot CG schedule
// under quiet-win16/quiet-ev015-exact and the cg trio. Seed 42,
// pilot held at trim unless a schedule is supplied, mirroring
// the stage55 harness. Split for parallel execution.

fn stage61_measure_kinds(kinds: &[birdman_game_format::controller::BundledControllerKind]) {
    for kind in kinds {
        stage55_measure_one(*kind);
    }
}

#[test]
#[ignore = "stage61 measurement harness; run explicitly with --ignored --nocapture"]
fn stage61_measure_all18_a() {
    use birdman_game_format::controller::BundledControllerKind as K;
    stage61_measure_kinds(&[
        K::DefaultRate,
        K::AutopilotSlew010,
        K::AutopilotExp06G0110,
        K::AutopilotGuardKqCruise87,
        K::AutopilotCruise87Slew009Flare05,
        K::AutopilotDob,
    ]);
}

#[test]
#[ignore = "stage61 measurement harness; run explicitly with --ignored --nocapture"]
fn stage61_measure_all18_b() {
    use birdman_game_format::controller::BundledControllerKind as K;
    stage61_measure_kinds(&[
        K::AutopilotTurb212,
        K::AutopilotQuiet1,
        K::AutopilotTurb231,
        K::AutopilotQuietRelerr14,
        K::AutopilotEv015,
        K::AutopilotQuietEv015,
    ]);
}

#[test]
#[ignore = "stage61 measurement harness; run explicitly with --ignored --nocapture"]
fn stage61_measure_all18_c() {
    use birdman_game_format::controller::BundledControllerKind as K;
    stage61_measure_kinds(&[
        K::AutopilotCgVar4,
        K::AutopilotDistanceWin20Lag01,
        K::AutopilotQuietEv015Exact,
        K::AutopilotCgTicks8,
        K::AutopilotCgGateT2,
        K::AutopilotQuietWin16,
    ]);
}

fn stage61_measure_fdi_on_off(kinds: &[birdman_game_format::controller::BundledControllerKind]) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    for kind in kinds {
        let off = stage55_variant(*kind, &[("\"enabled\": true", "\"enabled\": false")]);
        let on = crate::SelectedController::from_bundled(*kind).unwrap();
        for (name, weather) in STAGE55_WEATHERS {
            let a = stage55_fly(&on, ControlMode::Automatic, weather, 42, &hold);
            let b = stage55_fly(&off, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
            assert_eq!(a.distance_m, b.distance_m, "{} {name}", kind.slug());
            assert_eq!(
                a.elevator_movement_deg,
                b.elevator_movement_deg,
                "{} {name}",
                kind.slug()
            );
            assert_eq!(a.cross_track_m, b.cross_track_m, "{} {name}", kind.slug());
        }
        for seed in [777_u64, 2026] {
            for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
                let a = stage55_fly(&on, ControlMode::Automatic, weather, seed, &hold);
                let b = stage55_fly(&off, ControlMode::Automatic, weather, seed, &hold);
                eprintln!(
                    "{} FDI on/off {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4}",
                    kind.slug(),
                    a.distance_m,
                    b.distance_m,
                    a.distance_m - b.distance_m
                );
                assert_eq!(a.distance_m, b.distance_m, "{} {name} {seed}", kind.slug());
            }
        }
    }
}

macro_rules! stage61_fdi_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage61 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage61_measure_fdi_on_off(&[$kind]);
        }
    };
}

use birdman_game_format::controller::BundledControllerKind as Stage61Kind;
stage61_fdi_test!(stage61_measure_fdi_ev015, Stage61Kind::AutopilotEv015);
stage61_fdi_test!(
    stage61_measure_fdi_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015
);
stage61_fdi_test!(stage61_measure_fdi_cg_var4, Stage61Kind::AutopilotCgVar4);
stage61_fdi_test!(
    stage61_measure_fdi_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01
);
stage61_fdi_test!(
    stage61_measure_fdi_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact
);
stage61_fdi_test!(
    stage61_measure_fdi_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8
);
stage61_fdi_test!(
    stage61_measure_fdi_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2
);
stage61_fdi_test!(
    stage61_measure_fdi_quiet_win16,
    Stage61Kind::AutopilotQuietWin16
);

fn stage61_measure_identity_pair(
    new: birdman_game_format::controller::BundledControllerKind,
    base: birdman_game_format::controller::BundledControllerKind,
) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let ramp = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    // Trim hold and monotone pilot CG schedule identity pair.
    {
        let a_controller = crate::SelectedController::from_bundled(new).unwrap();
        let b_controller = crate::SelectedController::from_bundled(base).unwrap();
        for (label, pilot) in [
            ("trim", &hold as &dyn Fn(u64) -> TailPilotPositionCommand),
            (
                "aft25-slow",
                &ramp as &dyn Fn(u64) -> TailPilotPositionCommand,
            ),
        ] {
            for (name, weather) in STAGE55_WEATHERS {
                let a = stage55_fly(&a_controller, ControlMode::Automatic, weather, 42, pilot);
                let b = stage55_fly(&b_controller, ControlMode::Automatic, weather, 42, pilot);
                eprintln!(
                    "{} vs {} {label} {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4} cross {:+.2}/{:+.2}",
                    new.slug(),
                    base.slug(),
                    a.distance_m,
                    b.distance_m,
                    a.distance_m - b.distance_m,
                    a.elevator_movement_deg,
                    b.elevator_movement_deg,
                    a.cross_track_m,
                    b.cross_track_m
                );
                assert_eq!(a.distance_m, b.distance_m, "{} {label} {name}", new.slug());
                assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
                assert_eq!(a.cross_track_m, b.cross_track_m);
            }
        }
        for seed in [777_u64, 2026] {
            for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
                let a = stage55_fly(&a_controller, ControlMode::Automatic, weather, seed, &hold);
                let b = stage55_fly(&b_controller, ControlMode::Automatic, weather, seed, &hold);
                eprintln!(
                    "{} vs {} {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4}",
                    new.slug(),
                    base.slug(),
                    a.distance_m,
                    b.distance_m,
                    a.distance_m - b.distance_m
                );
                assert_eq!(a.distance_m, b.distance_m, "{} {name} {seed}", new.slug());
            }
        }
    }
}

#[test]
#[ignore = "stage61 measurement harness; run explicitly with --ignored --nocapture"]
fn stage61_measure_identity_quiet_win16() {
    stage61_measure_identity_pair(
        Stage61Kind::AutopilotQuietWin16,
        Stage61Kind::AutopilotQuietEv015Exact,
    );
}

#[test]
#[ignore = "stage61 measurement harness; run explicitly with --ignored --nocapture"]
fn stage61_measure_identity_cg_gatet2_ticks8() {
    stage61_measure_identity_pair(
        Stage61Kind::AutopilotCgGateT2,
        Stage61Kind::AutopilotCgTicks8,
    );
}

#[test]
#[ignore = "stage61 measurement harness; run explicitly with --ignored --nocapture"]
fn stage61_measure_identity_cg_gatet2_var4() {
    stage61_measure_identity_pair(Stage61Kind::AutopilotCgGateT2, Stage61Kind::AutopilotCgVar4);
}

// ---- Stage 62 measurement harness (ignored; run explicitly) ----
// Re-verification of all 18 bundled kinds plus truth-adaptation
// pricing of the stage61 analyzer candidates, both options priced
// (bundle a new plan-2 protection document, or reject as a
// duplicate / untransferable form of a preserved document):
//
// * CG lag026 (stage61 B, CG representative candidate replacing
//   lag02): win27 gate (evidence 0.2 s, window 2.7 s, phase 0,
//   hold-aware jump, variance floor 4e-4) with q_dot lag 0.26 s.
//   q_dot lag has no template field, so the plan-2 form is
//   byte-identical to cg-var4 apart from the controller id,
//   exactly as win27lag01 and lag02 were.
// * CG persistGate (stage61 B deep-specialized candidate
//   alpha6theta03lim5persistGatetau10thr002 on the lag02 base):
//   damper-assist (alpha gain 6 above 0.11 rad capped 0.03 rad
//   with cap release at pitch error 0.14 rad, theta gain 0.3,
//   total assist limit 5 deg) scaled by a smoothstep gate on
//   the 1.0 s low-passed pitch error above 0.02 rad. The game
//   template has no damper-assist or persist-gate field, so two
//   forms are priced: (a) drop the assist, which is cg-var4
//   byte-identical apart from the id; (b) an always-on
//   approximation the template can express (pitch gain
//   0.08 + theta 0.3 = 0.38, alpha guard enabled with the
//   already-present threshold 0.115 rad / floor gain 6 / cap
//   0.03 rad), which drops the persist gate, the cap release
//   and the 5 deg assist limit and is therefore not the
//   measured analyzer form (the always-on assist was rejected
//   in the analyzer at stage60: boundary -9, LF airspeed
//   1.14x). The cg-var4 FDI gate is retained in both forms.
// * Spanwise vf91+kbank025 (stage61 E deep successor on the
//   turb231/settle/amp065/holdjump lineage: cruise 10.0 m/s,
//   vfloor 9.1 m/s, rudder kpsi 2.75, kbank -0.25, rudder tau
//   0.1 s, dob limit 0.17, deadband 0.01, adapt limit 0.06 rad,
//   heading estimator tau 0.1 s). Two forms are priced:
//   (a) drop every element, which is the preserved ev015
//   plan-2 document byte-identical apart from the id;
//   (b) transfer only what the template can express onto
//   ev015 (cruise offset for 10.0 m/s, speed floor 9.1 m/s,
//   heading gain 2.75, rudder tau 0.1 s, disturbance limit
//   0.17 rad, rudder limit kept at the 0.06 rad adapt limit,
//   ev015 FDI gate retained); kbank, deadband, adapt,
//   estimator, settle probe, amp065 and holdjump have no
//   template field, so form (b) is not the measured analyzer
//   form either.
// * Quiet win16 (stage61 C second confirmation) is already
//   bundled as quiet-win16; its identity against the preserved
//   quiet-ev015-exact document is re-flown.
//
// Seed 42, pilot held at trim unless the monotone pilot CG
// schedule (trim to 25% aft over 5-45 s, then hold) is stated;
// calm/mild/typical/challenging/near-limit weathers, mirroring
// the stage55 harness. Split for parallel execution.

fn stage62_variant_text(
    kind: birdman_game_format::controller::BundledControllerKind,
    replacements: &[(&str, &str)],
) -> String {
    let mut text = String::from_utf8(crate::bundled_controller_json(kind).to_vec()).unwrap();
    for (from, to) in replacements {
        assert!(text.contains(from), "pattern {from} in {kind:?}");
        text = text.replacen(from, to, 1);
    }
    text
}

fn stage62_compare(
    label: &str,
    candidate: &crate::SelectedController,
    base_kind: birdman_game_format::controller::BundledControllerKind,
    assert_identical: bool,
) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let ramp = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    let base = crate::SelectedController::from_bundled(base_kind).unwrap();
    for (name, weather) in STAGE55_WEATHERS {
        let a = stage55_fly(candidate, ControlMode::Automatic, weather, 42, &hold);
        let b = stage55_fly(&base, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "{label} vs {} {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4} rud {:.4}/{:.4} cross {:+.2}/{:+.2}",
            base_kind.slug(),
            a.distance_m,
            b.distance_m,
            a.distance_m - b.distance_m,
            a.elevator_movement_deg,
            b.elevator_movement_deg,
            a.rudder_movement_deg,
            b.rudder_movement_deg,
            a.cross_track_m,
            b.cross_track_m
        );
        if assert_identical {
            assert_eq!(a.distance_m, b.distance_m, "{label} {name}");
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
            assert_eq!(a.rudder_movement_deg, b.rudder_movement_deg);
            assert_eq!(a.cross_track_m, b.cross_track_m);
        }
    }
    for seed in [777_u64, 2026] {
        for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
            let a = stage55_fly(candidate, ControlMode::Automatic, weather, seed, &hold);
            let b = stage55_fly(&base, ControlMode::Automatic, weather, seed, &hold);
            eprintln!(
                "{label} vs {} {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                base_kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
            if assert_identical {
                assert_eq!(a.distance_m, b.distance_m, "{label} {name} {seed}");
            }
        }
    }
    for (name, weather) in STAGE55_WEATHERS {
        let a = stage55_fly(candidate, ControlMode::Automatic, weather, 42, &ramp);
        let b = stage55_fly(&base, ControlMode::Automatic, weather, 42, &ramp);
        eprintln!(
            "{label}+aft25-slow vs {} {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
            base_kind.slug(),
            a.distance_m,
            b.distance_m,
            a.distance_m - b.distance_m,
            a.elevator_movement_deg,
            b.elevator_movement_deg
        );
        if assert_identical {
            assert_eq!(a.distance_m, b.distance_m, "{label} ramp {name}");
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
        }
    }
}

fn stage62_fdi_on_off(label: &str, on_text: &str) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    assert!(on_text.contains("\"enabled\": true"), "{label} FDI gate");
    let on = crate::SelectedController::decode(on_text.as_bytes().to_vec()).unwrap();
    let off = crate::SelectedController::decode(
        on_text
            .replacen("\"enabled\": true", "\"enabled\": false", 1)
            .into_bytes(),
    )
    .unwrap();
    for (name, weather) in STAGE55_WEATHERS {
        let a = stage55_fly(&on, ControlMode::Automatic, weather, 42, &hold);
        let b = stage55_fly(&off, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "{label} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
            a.distance_m,
            b.distance_m,
            a.distance_m - b.distance_m,
            a.elevator_movement_deg,
            b.elevator_movement_deg
        );
        assert_eq!(a.distance_m, b.distance_m, "{label} FDI {name}");
        assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
        assert_eq!(a.cross_track_m, b.cross_track_m);
    }
    for seed in [777_u64, 2026] {
        for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
            let a = stage55_fly(&on, ControlMode::Automatic, weather, seed, &hold);
            let b = stage55_fly(&off, ControlMode::Automatic, weather, seed, &hold);
            eprintln!(
                "{label} FDI on/off {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4}",
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m
            );
            assert_eq!(a.distance_m, b.distance_m, "{label} FDI {name} {seed}");
        }
    }
}

#[test]
#[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
fn stage62_measure_all18_a() {
    use birdman_game_format::controller::BundledControllerKind as K;
    stage61_measure_kinds(&[
        K::DefaultRate,
        K::AutopilotSlew010,
        K::AutopilotExp06G0110,
        K::AutopilotGuardKqCruise87,
        K::AutopilotCruise87Slew009Flare05,
        K::AutopilotDob,
    ]);
}

#[test]
#[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
fn stage62_measure_all18_b() {
    use birdman_game_format::controller::BundledControllerKind as K;
    stage61_measure_kinds(&[
        K::AutopilotTurb212,
        K::AutopilotQuiet1,
        K::AutopilotTurb231,
        K::AutopilotQuietRelerr14,
        K::AutopilotEv015,
        K::AutopilotQuietEv015,
    ]);
}

#[test]
#[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
fn stage62_measure_all18_c() {
    use birdman_game_format::controller::BundledControllerKind as K;
    stage61_measure_kinds(&[
        K::AutopilotCgVar4,
        K::AutopilotDistanceWin20Lag01,
        K::AutopilotQuietEv015Exact,
        K::AutopilotCgTicks8,
        K::AutopilotCgGateT2,
        K::AutopilotQuietWin16,
    ]);
}

#[test]
#[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
fn stage62_measure_hands_off_and_rate() {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    for (name, weather) in STAGE55_WEATHERS {
        let hands_off = stage55_fly(
            &crate::SelectedController::bundled().unwrap(),
            ControlMode::Manual,
            weather,
            42,
            &hold,
        );
        let rate = stage55_fly(
            &crate::SelectedController::from_bundled(Stage61Kind::DefaultRate).unwrap(),
            ControlMode::Automatic,
            weather,
            42,
            &hold,
        );
        eprintln!(
            "hands-off {name}: dist {:.4} elev {:.4} | default-rate dist {:.4} elev {:.4} rud {:.4}",
            hands_off.distance_m,
            hands_off.elevator_movement_deg,
            rate.distance_m,
            rate.elevator_movement_deg,
            rate.rudder_movement_deg
        );
    }
}

macro_rules! stage62_fdi_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage61_measure_fdi_on_off(&[$kind]);
        }
    };
}

stage62_fdi_test!(stage62_measure_fdi_ev015, Stage61Kind::AutopilotEv015);
stage62_fdi_test!(
    stage62_measure_fdi_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015
);
stage62_fdi_test!(stage62_measure_fdi_cg_var4, Stage61Kind::AutopilotCgVar4);
stage62_fdi_test!(
    stage62_measure_fdi_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01
);
stage62_fdi_test!(
    stage62_measure_fdi_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact
);
stage62_fdi_test!(
    stage62_measure_fdi_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8
);
stage62_fdi_test!(
    stage62_measure_fdi_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2
);
stage62_fdi_test!(
    stage62_measure_fdi_quiet_win16,
    Stage61Kind::AutopilotQuietWin16
);

#[test]
#[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
fn stage62_measure_identity_quiet_win16() {
    stage61_measure_identity_pair(
        Stage61Kind::AutopilotQuietWin16,
        Stage61Kind::AutopilotQuietEv015Exact,
    );
}

#[test]
#[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
fn stage62_measure_cg_lag026() {
    let text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[(
            "\"controller_id\": \"autopilot-cg-var4-v1\"",
            "\"controller_id\": \"autopilot-cg-lag026-v1\"",
        )],
    );
    // Byte identity apart from the controller id.
    let base_text =
        String::from_utf8(crate::bundled_controller_json(Stage61Kind::AutopilotCgVar4).to_vec())
            .unwrap();
    assert_eq!(
        text.replacen("autopilot-cg-lag026-v1", "autopilot-cg-var4-v1", 1),
        base_text
    );
    let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
    stage62_compare(
        "cg-lag026-plan2",
        &candidate,
        Stage61Kind::AutopilotCgVar4,
        true,
    );
    stage62_fdi_on_off("cg-lag026-plan2", &text);
}

#[test]
#[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
fn stage62_measure_cg_persist_gate() {
    // (a) Assist dropped: cg-var4 apart from the id.
    let drop_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[(
            "\"controller_id\": \"autopilot-cg-var4-v1\"",
            "\"controller_id\": \"autopilot-cg-persistgate-v1\"",
        )],
    );
    let base_text =
        String::from_utf8(crate::bundled_controller_json(Stage61Kind::AutopilotCgVar4).to_vec())
            .unwrap();
    assert_eq!(
        drop_text.replacen("autopilot-cg-persistgate-v1", "autopilot-cg-var4-v1", 1),
        base_text
    );
    let dropped = crate::SelectedController::decode(drop_text.into_bytes()).unwrap();
    stage62_compare(
        "cg-persistgate-drop-plan2",
        &dropped,
        Stage61Kind::AutopilotCgVar4,
        true,
    );
    // (b) Always-on approximation the template can express.
    let approx_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[
            (
                "\"controller_id\": \"autopilot-cg-var4-v1\"",
                "\"controller_id\": \"autopilot-cg-persistgate-v1\"",
            ),
            ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.38"),
            (
                "\"alpha_guard_enabled\": false",
                "\"alpha_guard_enabled\": true",
            ),
        ],
    );
    let approx = crate::SelectedController::decode(approx_text.clone().into_bytes()).unwrap();
    stage62_compare(
        "cg-persistgate-approx-plan2",
        &approx,
        Stage61Kind::AutopilotCgVar4,
        false,
    );
    stage62_fdi_on_off("cg-persistgate-approx-plan2", &approx_text);
}

#[test]
#[ignore = "stage62 measurement harness; run explicitly with --ignored --nocapture"]
fn stage62_measure_spanwise_vf91_kbank025() {
    // (a) Every element dropped: ev015 apart from the id.
    let drop_text = stage62_variant_text(
        Stage61Kind::AutopilotEv015,
        &[(
            "\"controller_id\": \"autopilot-ev015-v1\"",
            "\"controller_id\": \"autopilot-spanwise-vf91kbank025-v1\"",
        )],
    );
    let base_text =
        String::from_utf8(crate::bundled_controller_json(Stage61Kind::AutopilotEv015).to_vec())
            .unwrap();
    assert_eq!(
        drop_text.replacen(
            "autopilot-spanwise-vf91kbank025-v1",
            "autopilot-ev015-v1",
            1
        ),
        base_text
    );
    let dropped = crate::SelectedController::decode(drop_text.into_bytes()).unwrap();
    stage62_compare(
        "spanwise-vf91kbank025-drop-plan2",
        &dropped,
        Stage61Kind::AutopilotEv015,
        true,
    );
    // (b) Transferable subset onto ev015.
    let transfer_text = stage62_variant_text(
        Stage61Kind::AutopilotEv015,
        &[
            (
                "\"controller_id\": \"autopilot-ev015-v1\"",
                "\"controller_id\": \"autopilot-spanwise-vf91kbank025-v1\"",
            ),
            (
                "\"cruise_offset_mps\": -0.75",
                "\"cruise_offset_mps\": 0.75",
            ),
            ("\"speed_floor_mps\": 8.2", "\"speed_floor_mps\": 9.1"),
            (
                "\"disturbance_limit_rad\": 0.0",
                "\"disturbance_limit_rad\": 0.17",
            ),
            ("\"heading_gain\": 1.0", "\"heading_gain\": 2.75"),
            ("\"rudder_tau_seconds\": 0.0", "\"rudder_tau_seconds\": 0.1"),
        ],
    );
    let transfer = crate::SelectedController::decode(transfer_text.clone().into_bytes()).unwrap();
    stage62_compare(
        "spanwise-vf91kbank025-transfer-plan2",
        &transfer,
        Stage61Kind::AutopilotEv015,
        false,
    );
    stage62_compare(
        "spanwise-vf91kbank025-transfer-plan2",
        &transfer,
        Stage61Kind::AutopilotTurb231,
        false,
    );
    stage62_fdi_on_off("spanwise-vf91kbank025-transfer-plan2", &transfer_text);
}

// ---- Stage 63 measurement harness (ignored; run explicitly) ----
// Complete re-flight closing the stage62 gap: all 19 bundled
// kinds (default rate plus 18 autopilots, spanwise-vf91
// included) in every weather, FDI on/off truth identity for
// all 9 FDI-enabled documents (spanwise-vf91 included), and
// the bundled spanwise-vf91 document against ev015/turb231
// (trim hold, calm/near-limit seeds 777/2026, monotone pilot
// CG schedule). Seed 42, pilot held at trim unless a schedule
// is stated; calm/mild/typical/challenging/near-limit
// weathers, mirroring the stage55 harness. Split per kind for
// parallel execution.

macro_rules! stage63_controller_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage63 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage55_measure_one($kind);
        }
    };
}

stage63_controller_test!(stage63_measure_all19_default_rate, Stage61Kind::DefaultRate);
stage63_controller_test!(stage63_measure_all19_slew010, Stage61Kind::AutopilotSlew010);
stage63_controller_test!(
    stage63_measure_all19_exp06,
    Stage61Kind::AutopilotExp06G0110
);
stage63_controller_test!(
    stage63_measure_all19_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87
);
stage63_controller_test!(
    stage63_measure_all19_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05
);
stage63_controller_test!(stage63_measure_all19_dob, Stage61Kind::AutopilotDob);
stage63_controller_test!(stage63_measure_all19_turb212, Stage61Kind::AutopilotTurb212);
stage63_controller_test!(stage63_measure_all19_quiet1, Stage61Kind::AutopilotQuiet1);
stage63_controller_test!(stage63_measure_all19_turb231, Stage61Kind::AutopilotTurb231);
stage63_controller_test!(
    stage63_measure_all19_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14
);
stage63_controller_test!(stage63_measure_all19_ev015, Stage61Kind::AutopilotEv015);
stage63_controller_test!(
    stage63_measure_all19_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015
);
stage63_controller_test!(stage63_measure_all19_cg_var4, Stage61Kind::AutopilotCgVar4);
stage63_controller_test!(
    stage63_measure_all19_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01
);
stage63_controller_test!(
    stage63_measure_all19_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact
);
stage63_controller_test!(
    stage63_measure_all19_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8
);
stage63_controller_test!(
    stage63_measure_all19_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2
);
stage63_controller_test!(
    stage63_measure_all19_quiet_win16,
    Stage61Kind::AutopilotQuietWin16
);
stage63_controller_test!(
    stage63_measure_all19_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91
);

macro_rules! stage63_fdi_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage63 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage61_measure_fdi_on_off(&[$kind]);
        }
    };
}

stage63_fdi_test!(stage63_measure_fdi_ev015, Stage61Kind::AutopilotEv015);
stage63_fdi_test!(
    stage63_measure_fdi_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015
);
stage63_fdi_test!(stage63_measure_fdi_cg_var4, Stage61Kind::AutopilotCgVar4);
stage63_fdi_test!(
    stage63_measure_fdi_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01
);
stage63_fdi_test!(
    stage63_measure_fdi_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact
);
stage63_fdi_test!(
    stage63_measure_fdi_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8
);
stage63_fdi_test!(
    stage63_measure_fdi_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2
);
stage63_fdi_test!(
    stage63_measure_fdi_quiet_win16,
    Stage61Kind::AutopilotQuietWin16
);
stage63_fdi_test!(
    stage63_measure_fdi_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91
);

#[test]
#[ignore = "stage63 measurement harness; run explicitly with --ignored --nocapture"]
fn stage63_measure_spanwise_vf91_bundled() {
    let bundled =
        crate::SelectedController::from_bundled(Stage61Kind::AutopilotSpanwiseVf91).unwrap();
    stage62_compare(
        "spanwise-vf91-bundled",
        &bundled,
        Stage61Kind::AutopilotEv015,
        false,
    );
    stage62_compare(
        "spanwise-vf91-bundled",
        &bundled,
        Stage61Kind::AutopilotTurb231,
        false,
    );
}

// ---- Stage 64 measurement harness (ignored; run explicitly) ----
// Identity-limited re-confirmation of the 19 bundled kinds
// (documents unchanged since the stage63 complete 19x5
// re-flight at 33d7c7a4, so only representative spot flights
// plus manifest/contract/description checks are repeated)
// and truth-adaptation pricing of the stage63 analyzer
// candidates, both options priced for each (bundle a new
// plan-2 protection document, or reject as a duplicate /
// untransferable form of a preserved document):
//
// * CG imm2 (stage63 B best balanced deep form,
//   alpha9theta07lim9persistGatetau02thr0 on the lag02 base;
//   deep 10/90, boundary -9 vs lag026, rejected in the
//   analyzer and preserved): damper-assist persist gate has
//   no template field. (a) Drop the assist: cg-var4
//   byte-identical apart from the id. (b) Always-on
//   approximation the template can express (pitch gain
//   0.08 + theta 0.7 = 0.78, alpha guard enabled with floor
//   gain 9), dropping the persist gate (tau 0.2 s, thr 0),
//   the 9 deg assist limit and the cap release; not the
//   measured analyzer form. imm3 (boundary -30, normal
//   worsened) is the same family and is not priced beyond
//   this representative.
// * Spanwise vf90+kbank025 (stage62 E deep successor,
//   surviving stage63 E; cruise 10.0 m/s, vfloor 9.0 m/s,
//   rudder kpsi 2.75, kbank -0.25, rudder tau 0.1 s, dob
//   limit 0.17): the transferable subset differs from the
//   bundled spanwise-vf91 document only in speed floor
//   9.0 vs 9.1 m/s; kbank/deadband/adapt/estimator/probe/
//   settle/amp065/holdjump have no template field.
// * Balanced c96k275rtau025 (stage63 E balanced survivor;
//   cruise 9.6 m/s, rudder kpsi 2.75, rudder tau 0.25 s on
//   the turb231 lineage): transferable subset onto ev015
//   (cruise offset for 9.6 m/s, heading gain 2.75, rudder
//   tau 0.25 s, ev015 FDI gate retained); dobadapt/probe/
//   settle/amp065/holdjump/estimator have no template field.
// * Quiet win15875 (stage63 C preserved midpoint, window
//   1.5875 s, lag01/thr17; material gain not reached):
//   plan-2 form is quiet-win16 with window 1.5875 s only;
//   q_dot lag and early threshold have no template field.
// * CG lag026var35 (stage63 B peripheral, variance floor
//   3.5e-4 rad2) and the stage63 F lag026 transplants onto
//   distance/quiet: q_dot lag has no template field, so the
//   transplant forms are the preserved distance-win20lag01 /
//   quiet-win16 documents byte-identical apart from the id;
//   var35 differs from cg-var4 only in the FDI variance
//   floor, which is truth-inert if FDI never latches.
//
// Seed 42, pilot held at trim unless the monotone pilot CG
// schedule (trim to 25% aft over 5-45 s, then hold) is
// stated; calm/mild/typical/challenging/near-limit weathers,
// mirroring the stage55 harness. Split per candidate for
// parallel execution.

// Lean stage64 comparison: five weathers, pilot held at trim,
// seed 42. The stage63 complete 19x5 re-flight already covers
// the unchanged bundled documents, and byte-identical forms
// need no re-flight; seed sweeps are omitted in stage64 and
// stated as unverified where they would matter.
fn stage64_compare5(
    label: &str,
    candidate: &crate::SelectedController,
    base_kind: Stage61Kind,
    assert_identical: bool,
    ramp: bool,
) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let ramp_fn = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    let base = crate::SelectedController::from_bundled(base_kind).unwrap();
    for (name, weather) in STAGE55_WEATHERS {
        let pilot: &dyn Fn(u64) -> TailPilotPositionCommand = if ramp { &ramp_fn } else { &hold };
        let a = stage55_fly(candidate, ControlMode::Automatic, weather, 42, pilot);
        let b = stage55_fly(&base, ControlMode::Automatic, weather, 42, pilot);
        eprintln!(
            "{label}{} vs {} {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4} rud {:.4}/{:.4} cross {:+.2}/{:+.2}",
            if ramp { "+aft25-slow" } else { "" },
            base_kind.slug(),
            a.distance_m,
            b.distance_m,
            a.distance_m - b.distance_m,
            a.elevator_movement_deg,
            b.elevator_movement_deg,
            a.rudder_movement_deg,
            b.rudder_movement_deg,
            a.cross_track_m,
            b.cross_track_m
        );
        if assert_identical {
            assert_eq!(a.distance_m, b.distance_m, "{label} {name}");
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
            assert_eq!(a.cross_track_m, b.cross_track_m);
        }
    }
}

fn stage64_fdi5(label: &str, on_text: &str) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    assert!(on_text.contains("\"enabled\": true"), "{label} FDI gate");
    let on = crate::SelectedController::decode(on_text.as_bytes().to_vec()).unwrap();
    let off = crate::SelectedController::decode(
        on_text
            .replacen("\"enabled\": true", "\"enabled\": false", 1)
            .into_bytes(),
    )
    .unwrap();
    for (name, weather) in STAGE55_WEATHERS {
        let a = stage55_fly(&on, ControlMode::Automatic, weather, 42, &hold);
        let b = stage55_fly(&off, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "{label} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
            a.distance_m,
            b.distance_m,
            a.distance_m - b.distance_m,
            a.elevator_movement_deg,
            b.elevator_movement_deg
        );
        assert_eq!(a.distance_m, b.distance_m, "{label} FDI {name}");
        assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
    }
}

#[test]
#[ignore = "stage64 measurement harness; run explicitly with --ignored --nocapture"]
fn stage64_measure_cg_imm2() {
    // (a) Assist dropped: cg-var4 apart from the id.
    let drop_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[(
            "\"controller_id\": \"autopilot-cg-var4-v1\"",
            "\"controller_id\": \"autopilot-cg-imm2-v1\"",
        )],
    );
    let base_text =
        String::from_utf8(crate::bundled_controller_json(Stage61Kind::AutopilotCgVar4).to_vec())
            .unwrap();
    assert_eq!(
        drop_text.replacen("autopilot-cg-imm2-v1", "autopilot-cg-var4-v1", 1),
        base_text
    );
    let _dropped = crate::SelectedController::decode(drop_text.into_bytes()).unwrap();
    eprintln!("cg-imm2-drop-plan2: byte-identical to cg-var4 apart from id");
    // (b) Always-on approximation the template can express.
    let approx_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[
            (
                "\"controller_id\": \"autopilot-cg-var4-v1\"",
                "\"controller_id\": \"autopilot-cg-imm2-v1\"",
            ),
            ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.78"),
            ("\"floor_gain\": 6.0", "\"floor_gain\": 9.0"),
            (
                "\"alpha_guard_enabled\": false",
                "\"alpha_guard_enabled\": true",
            ),
        ],
    );
    let approx = crate::SelectedController::decode(approx_text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "cg-imm2-approx-plan2",
        &approx,
        Stage61Kind::AutopilotCgVar4,
        false,
        false,
    );
    stage64_compare5(
        "cg-imm2-approx-plan2",
        &approx,
        Stage61Kind::AutopilotCgVar4,
        false,
        true,
    );
    stage64_fdi5("cg-imm2-approx-plan2", &approx_text);
}

#[test]
#[ignore = "stage64 measurement harness; run explicitly with --ignored --nocapture"]
fn stage64_measure_spanwise_vf90() {
    let text = stage62_variant_text(
        Stage61Kind::AutopilotSpanwiseVf91,
        &[
            (
                "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                "\"controller_id\": \"autopilot-spanwise-vf90-v1\"",
            ),
            ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
        ],
    );
    let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "spanwise-vf90-transfer-plan2",
        &candidate,
        Stage61Kind::AutopilotSpanwiseVf91,
        false,
        false,
    );
    stage64_fdi5("spanwise-vf90-transfer-plan2", &text);
}

#[test]
#[ignore = "stage64 measurement harness; run explicitly with --ignored --nocapture"]
fn stage64_measure_balanced_c96() {
    let text = stage62_variant_text(
        Stage61Kind::AutopilotEv015,
        &[
            (
                "\"controller_id\": \"autopilot-ev015-v1\"",
                "\"controller_id\": \"autopilot-balanced-c96-v1\"",
            ),
            (
                "\"cruise_offset_mps\": -0.75",
                "\"cruise_offset_mps\": 0.35",
            ),
            ("\"heading_gain\": 1.0", "\"heading_gain\": 2.75"),
            (
                "\"rudder_tau_seconds\": 0.0",
                "\"rudder_tau_seconds\": 0.25",
            ),
        ],
    );
    let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "balanced-c96-transfer-plan2",
        &candidate,
        Stage61Kind::AutopilotEv015,
        false,
        false,
    );
    stage64_compare5(
        "balanced-c96-transfer-plan2",
        &candidate,
        Stage61Kind::AutopilotEv015,
        false,
        true,
    );
    stage64_fdi5("balanced-c96-transfer-plan2", &text);
}

#[test]
#[ignore = "stage64 measurement harness; run explicitly with --ignored --nocapture"]
fn stage64_measure_quiet_win15875() {
    let text = stage62_variant_text(
        Stage61Kind::AutopilotQuietWin16,
        &[
            (
                "\"controller_id\": \"autopilot-quiet-win16-v1\"",
                "\"controller_id\": \"autopilot-quiet-win15875-v1\"",
            ),
            ("\"window_seconds\": 1.6", "\"window_seconds\": 1.5875"),
        ],
    );
    let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "quiet-win15875-plan2",
        &candidate,
        Stage61Kind::AutopilotQuietWin16,
        true,
        false,
    );
    stage64_fdi5("quiet-win15875-plan2", &text);
}

#[test]
#[ignore = "stage64 measurement harness; run explicitly with --ignored --nocapture"]
fn stage64_measure_cg_lag026var35_and_transplants() {
    // var35: cg-var4 with FDI variance floor 3.5e-4 only.
    let text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[
            (
                "\"controller_id\": \"autopilot-cg-var4-v1\"",
                "\"controller_id\": \"autopilot-cg-lag026var35-v1\"",
            ),
            (
                "\"min_demand_variance_rad2\": 0.0004",
                "\"min_demand_variance_rad2\": 0.00035",
            ),
        ],
    );
    let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "cg-lag026var35-plan2",
        &candidate,
        Stage61Kind::AutopilotCgVar4,
        true,
        false,
    );
    stage64_fdi5("cg-lag026var35-plan2", &text);
    // Stage63 F lag026 transplants: q_dot lag has no template
    // field, so both forms are byte-identical to the preserved
    // documents apart from the controller id.
    for (kind, id, transplant_id) in [
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win20lag026-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win16lag026-v1",
        ),
    ] {
        let transplant = stage62_variant_text(
            kind,
            &[(
                &format!("\"controller_id\": \"{id}\""),
                &format!("\"controller_id\": \"{transplant_id}\""),
            )],
        );
        let base_text = String::from_utf8(crate::bundled_controller_json(kind).to_vec()).unwrap();
        assert_eq!(transplant.replacen(transplant_id, id, 1), base_text);
        eprintln!(
            "lag026 transplant onto {}: byte-identical apart from id",
            kind.slug()
        );
    }
}

// ---- Stage 65 measurement harness (ignored; run explicitly) ----
// Complete re-flight of all 20 bundled kinds (default rate plus
// 19 autopilots, balanced-c96 included) in every weather, FDI
// on/off truth identity for all 10 FDI-enabled documents
// (balanced-c96 included), the bundled balanced-c96 document
// against ev015/spanwise-vf91 (trim hold, calm/near-limit seeds
// 777/2026, monotone pilot CG schedule), and truth-adaptation
// pricing of the stage64 analyzer candidates, both options
// priced for each (bundle a new plan-2 protection document, or
// reject as a duplicate / untransferable / specialized form of a
// preserved document):
//
// * CG theta05slew005 (stage64 B deep-specialized replacement
//   candidate over persistGate: alpha6theta05lim5 persist gate
//   tau 2.0 s thr 0.04, assist slew 0.05, on the lag02 base).
//   Damper-assist persist gate has no template field. (a) Drop
//   the assist: cg-var4 byte-identical apart from the id.
//   (b) Always-on approximation the template can express (pitch
//   gain 0.08 + theta 0.5 = 0.58, alpha guard enabled with the
//   already-present floor gain 6), dropping the persist gate,
//   assist slew, 5 deg assist limit and cap release; not the
//   measured analyzer form. imm2 combinations, confAlpha and
//   kqThetaSlewA were rejected/preserved in the analyzer and
//   share this assist family.
// * Spanwise c102vf90 (stage64 E C4 spanwise-specialized:
//   cruise 10.2 m/s, vfloor 9.0 m/s, rudder kpsi 2.75, kbank
//   -0.25, rudder tau 0.1 s, dob limit 0.17): transferable
//   subset on the spanwise-vf91 document (cruise offset for
//   10.2 m/s, speed floor 9.0 m/s); kbank/deadband/adapt/
//   estimator/probe/settle/amp065/holdjump have no template
//   field.
// * Exchange c99vf92 (stage64 E C2 preserved) and noise
//   c97vf91 (stage64 E B3): transferable subsets on the
//   spanwise-vf91 document (cruise offsets for 9.9 / 9.7 m/s,
//   speed floors 9.2 / 9.1 m/s), priced against balanced-c96.
//   c98vf92 is the midpoint of the same family.
// * Quiet ticks14 / var35 and distance thr1325 / ticks12
//   (stage64 C gate-only finer forms, material gain not
//   reached, preserved): signature ticks and early threshold
//   have no template field, so ticks14 and thr1325/ticks12
//   plan-2 forms are the preserved quiet-win16 /
//   distance-win20lag01 documents byte-identical apart from
//   the id; var35 differs from quiet-win16 only in the FDI
//   variance floor 3.5e-4 rad2.
// * Cross-division amp04875eth4125 / lag021 (stage64 F
//   preserved undecided): probe amplitude / early threshold /
//   q_dot lag have no template field, so the tail-element
//   representative form is the preserved cg-ticks8 document
//   byte-identical apart from the id. The stage64 C robust
//   amp04875trapeth41875 probe form is the same family.
//   confAlpha and kbank dose forms were rejected in the
//   analyzer; kbank has no template field either.
//
// Seed 42, pilot held at trim unless the monotone pilot CG
// schedule (trim to 25% aft over 5-45 s, then hold) is stated;
// calm/mild/typical/challenging/near-limit weathers, mirroring
// the stage55 harness. Split per kind/candidate for parallel
// execution.

macro_rules! stage65_controller_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage65 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage55_measure_one($kind);
        }
    };
}

stage65_controller_test!(stage65_measure_all20_default_rate, Stage61Kind::DefaultRate);
stage65_controller_test!(stage65_measure_all20_slew010, Stage61Kind::AutopilotSlew010);
stage65_controller_test!(
    stage65_measure_all20_exp06,
    Stage61Kind::AutopilotExp06G0110
);
stage65_controller_test!(
    stage65_measure_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87
);
stage65_controller_test!(
    stage65_measure_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05
);
stage65_controller_test!(stage65_measure_all20_dob, Stage61Kind::AutopilotDob);
stage65_controller_test!(stage65_measure_all20_turb212, Stage61Kind::AutopilotTurb212);
stage65_controller_test!(stage65_measure_all20_quiet1, Stage61Kind::AutopilotQuiet1);
stage65_controller_test!(stage65_measure_all20_turb231, Stage61Kind::AutopilotTurb231);
stage65_controller_test!(
    stage65_measure_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14
);
stage65_controller_test!(stage65_measure_all20_ev015, Stage61Kind::AutopilotEv015);
stage65_controller_test!(
    stage65_measure_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015
);
stage65_controller_test!(stage65_measure_all20_cg_var4, Stage61Kind::AutopilotCgVar4);
stage65_controller_test!(
    stage65_measure_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01
);
stage65_controller_test!(
    stage65_measure_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact
);
stage65_controller_test!(
    stage65_measure_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8
);
stage65_controller_test!(
    stage65_measure_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2
);
stage65_controller_test!(
    stage65_measure_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16
);
stage65_controller_test!(
    stage65_measure_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91
);
stage65_controller_test!(
    stage65_measure_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96
);

macro_rules! stage65_fdi_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage65 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage61_measure_fdi_on_off(&[$kind]);
        }
    };
}

stage65_fdi_test!(stage65_measure_fdi_ev015, Stage61Kind::AutopilotEv015);
stage65_fdi_test!(
    stage65_measure_fdi_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015
);
stage65_fdi_test!(stage65_measure_fdi_cg_var4, Stage61Kind::AutopilotCgVar4);
stage65_fdi_test!(
    stage65_measure_fdi_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01
);
stage65_fdi_test!(
    stage65_measure_fdi_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact
);
stage65_fdi_test!(
    stage65_measure_fdi_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8
);
stage65_fdi_test!(
    stage65_measure_fdi_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2
);
stage65_fdi_test!(
    stage65_measure_fdi_quiet_win16,
    Stage61Kind::AutopilotQuietWin16
);
stage65_fdi_test!(
    stage65_measure_fdi_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91
);
stage65_fdi_test!(
    stage65_measure_fdi_balanced_c96,
    Stage61Kind::AutopilotBalancedC96
);

#[test]
#[ignore = "stage65 measurement harness; run explicitly with --ignored --nocapture"]
fn stage65_measure_balanced_c96_bundled() {
    let bundled =
        crate::SelectedController::from_bundled(Stage61Kind::AutopilotBalancedC96).unwrap();
    stage62_compare(
        "balanced-c96-bundled",
        &bundled,
        Stage61Kind::AutopilotEv015,
        false,
    );
    stage62_compare(
        "balanced-c96-bundled",
        &bundled,
        Stage61Kind::AutopilotSpanwiseVf91,
        false,
    );
}

fn stage65_byte_identical_apart_from_id(
    label: &str,
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
) {
    let text = stage62_variant_text(
        kind,
        &[(
            &format!("\"controller_id\": \"{id}\""),
            &format!("\"controller_id\": \"{candidate_id}\""),
        )],
    );
    let base_text = String::from_utf8(crate::bundled_controller_json(kind).to_vec()).unwrap();
    assert_eq!(text.replacen(candidate_id, id, 1), base_text);
    let _decoded = crate::SelectedController::decode(text.into_bytes()).unwrap();
    eprintln!("{label}: byte-identical to {} apart from id", kind.slug());
}

#[test]
#[ignore = "stage65 measurement harness; run explicitly with --ignored --nocapture"]
fn stage65_measure_cg_theta05slew005() {
    stage65_byte_identical_apart_from_id(
        "cg-theta05slew005-drop-plan2",
        Stage61Kind::AutopilotCgVar4,
        "autopilot-cg-var4-v1",
        "autopilot-cg-theta05slew005-v1",
    );
    let approx_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[
            (
                "\"controller_id\": \"autopilot-cg-var4-v1\"",
                "\"controller_id\": \"autopilot-cg-theta05slew005-v1\"",
            ),
            ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.58"),
            (
                "\"alpha_guard_enabled\": false",
                "\"alpha_guard_enabled\": true",
            ),
        ],
    );
    let approx = crate::SelectedController::decode(approx_text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "cg-theta05slew005-approx-plan2",
        &approx,
        Stage61Kind::AutopilotCgVar4,
        false,
        false,
    );
    stage64_compare5(
        "cg-theta05slew005-approx-plan2",
        &approx,
        Stage61Kind::AutopilotCgVar4,
        false,
        true,
    );
    stage64_fdi5("cg-theta05slew005-approx-plan2", &approx_text);
}

#[test]
#[ignore = "stage65 measurement harness; run explicitly with --ignored --nocapture"]
fn stage65_measure_spanwise_c102vf90() {
    let text = stage62_variant_text(
        Stage61Kind::AutopilotSpanwiseVf91,
        &[
            (
                "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                "\"controller_id\": \"autopilot-spanwise-c102vf90-v1\"",
            ),
            ("\"cruise_offset_mps\": 0.75", "\"cruise_offset_mps\": 0.95"),
            ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
        ],
    );
    let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "spanwise-c102vf90-transfer-plan2",
        &candidate,
        Stage61Kind::AutopilotSpanwiseVf91,
        false,
        false,
    );
    stage64_compare5(
        "spanwise-c102vf90-transfer-plan2",
        &candidate,
        Stage61Kind::AutopilotBalancedC96,
        false,
        false,
    );
    stage64_compare5(
        "spanwise-c102vf90-transfer-plan2",
        &candidate,
        Stage61Kind::AutopilotSpanwiseVf91,
        false,
        true,
    );
    stage64_fdi5("spanwise-c102vf90-transfer-plan2", &text);
}

#[test]
#[ignore = "stage65 measurement harness; run explicitly with --ignored --nocapture"]
fn stage65_measure_exchange_c99vf92_c97vf91() {
    for (label, id, cruise_offset, speed_floor) in [
        (
            "exchange-c99vf92-transfer-plan2",
            "autopilot-exchange-c99vf92-v1",
            "0.65",
            "9.2",
        ),
        (
            "noise-c97vf91-transfer-plan2",
            "autopilot-noise-c97vf91-v1",
            "0.45",
            "9.1",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                (
                    "\"cruise_offset_mps\": 0.75",
                    &format!("\"cruise_offset_mps\": {cruise_offset}"),
                ),
                (
                    "\"speed_floor_mps\": 9.1",
                    &format!("\"speed_floor_mps\": {speed_floor}"),
                ),
            ],
        );
        let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
        stage64_compare5(
            label,
            &candidate,
            Stage61Kind::AutopilotBalancedC96,
            false,
            false,
        );
        stage64_compare5(
            label,
            &candidate,
            Stage61Kind::AutopilotSpanwiseVf91,
            false,
            false,
        );
        stage64_fdi5(label, &text);
    }
}

#[test]
#[ignore = "stage65 measurement harness; run explicitly with --ignored --nocapture"]
fn stage65_measure_gate_only_ticks_var_thr() {
    stage65_byte_identical_apart_from_id(
        "quiet-ticks14-plan2",
        Stage61Kind::AutopilotQuietWin16,
        "autopilot-quiet-win16-v1",
        "autopilot-quiet-ticks14-v1",
    );
    stage65_byte_identical_apart_from_id(
        "distance-thr1325ticks11-plan2",
        Stage61Kind::AutopilotDistanceWin20Lag01,
        "autopilot-distance-win20lag01-v1",
        "autopilot-distance-thr1325ticks11-v1",
    );
    stage65_byte_identical_apart_from_id(
        "distance-ticks12thr13-plan2",
        Stage61Kind::AutopilotDistanceWin20Lag01,
        "autopilot-distance-win20lag01-v1",
        "autopilot-distance-ticks12thr13-v1",
    );
    let text = stage62_variant_text(
        Stage61Kind::AutopilotQuietWin16,
        &[
            (
                "\"controller_id\": \"autopilot-quiet-win16-v1\"",
                "\"controller_id\": \"autopilot-quiet-var35-v1\"",
            ),
            (
                "\"min_demand_variance_rad2\": 0.0004",
                "\"min_demand_variance_rad2\": 0.00035",
            ),
        ],
    );
    let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "quiet-var35-plan2",
        &candidate,
        Stage61Kind::AutopilotQuietWin16,
        true,
        false,
    );
    stage64_fdi5("quiet-var35-plan2", &text);
}

#[test]
#[ignore = "stage65 measurement harness; run explicitly with --ignored --nocapture"]
fn stage65_measure_probe_amp_eth_lag() {
    stage65_byte_identical_apart_from_id(
        "probe-amp04875eth4125-tail-plan2",
        Stage61Kind::AutopilotCgTicks8,
        "autopilot-cg-ticks8-v1",
        "autopilot-probe-amp04875eth4125-v1",
    );
    stage65_byte_identical_apart_from_id(
        "probe-lag021-tail-plan2",
        Stage61Kind::AutopilotCgTicks8,
        "autopilot-cg-ticks8-v1",
        "autopilot-probe-lag021-v1",
    );
    stage65_byte_identical_apart_from_id(
        "probe-amp04875trapeth41875-tail-plan2",
        Stage61Kind::AutopilotCgTicks8,
        "autopilot-cg-ticks8-v1",
        "autopilot-probe-amp04875trapeth41875-v1",
    );
}

// ---- Stage 66 measurement harness (ignored; run explicitly) ----
// Complete re-flight of all 20 bundled kinds in every weather,
// FDI on/off truth identity for all 10 FDI-enabled documents,
// and truth-adaptation pricing of the stage65 analyzer
// candidates, both options priced for each (bundle a new plan-2
// protection document, or reject as duplicate / untransferable /
// specialized):
//
// * CG theta05slew005 (stage65 B third fresh confirmation:
//   boundary 164, deep 3/90, all66 174/196; form unchanged from
//   stage64) and B_cmdSlew30 (stage65 B imm2kq04 exchange:
//   alpha9theta07lim9 persist gate tau 0.2 s thr 0, kq 0.4,
//   damper cmd slew 30 deg/s; deep 24/90 cap 127.71, movement
//   10.79 deg, rejected in the analyzer on movement/exchange
//   gates). Damper-assist persist gate has no template field.
//   (a) Drop the assist: cg-var4 byte-identical apart from id.
//   (b) Always-on approximations the template can express:
//   theta05slew005 pitch gain 0.58; B_cmdSlew30 pitch gain
//   0.78, alpha guard floor gain 9, command slew 0.5236 rad/s
//   (30 deg/s). Neither is the measured analyzer form.
//   A_mode3 / A_width008 / B_kq03 share the imm2kq04 assist
//   family and were rejected in the analyzer.
// * Spanwise/balanced stage65 E forms (no successor adopted):
//   c102vf91 (cruise 10.2 m/s, floor 9.1), c98vf90 (9.8/9.0),
//   c97vf92rtau015 (9.7/9.2, rudder tau 0.15 s) transferable
//   subsets on spanwise-vf91; balrtau02 (balanced cruise
//   9.6 m/s, rudder tau 0.20 s) on balanced-c96. kbank /
//   deadband / adapt / estimator (est015) have no template
//   field, so c102vf90est015 / c99vf91est015 reduce to their
//   cruise/floor subsets.
// * Stage65 C gate-only finer forms: quiet win159375 (window
//   1.59375 s), quiet win16var35 (variance floor 3.5e-4 rad2),
//   distance win19875 (window 1.9875 s); lag/ticks/thr/probe
//   subdivisions have no template field.
// * Stage65 F transplants: win175 gate and
//   amp04875trapeth41875 probe elements are inert /
//   template-less on the robust-probe tail element (cg-ticks8
//   byte-identical apart from id); thetaSlewConf assist drop
//   is cg-var4 byte-identical apart from id; kbank package
//   has no template field.
//
// Seed 42, pilot held at trim unless the monotone pilot CG
// schedule is stated; five weathers as in the stage55 harness.

macro_rules! stage66_controller_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage66 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage55_measure_one($kind);
        }
    };
}

stage66_controller_test!(stage66_measure_all20_default_rate, Stage61Kind::DefaultRate);
stage66_controller_test!(stage66_measure_all20_slew010, Stage61Kind::AutopilotSlew010);
stage66_controller_test!(
    stage66_measure_all20_exp06,
    Stage61Kind::AutopilotExp06G0110
);
stage66_controller_test!(
    stage66_measure_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87
);
stage66_controller_test!(
    stage66_measure_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05
);
stage66_controller_test!(stage66_measure_all20_dob, Stage61Kind::AutopilotDob);
stage66_controller_test!(stage66_measure_all20_turb212, Stage61Kind::AutopilotTurb212);
stage66_controller_test!(stage66_measure_all20_quiet1, Stage61Kind::AutopilotQuiet1);
stage66_controller_test!(stage66_measure_all20_turb231, Stage61Kind::AutopilotTurb231);
stage66_controller_test!(
    stage66_measure_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14
);
stage66_controller_test!(stage66_measure_all20_ev015, Stage61Kind::AutopilotEv015);
stage66_controller_test!(
    stage66_measure_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015
);
stage66_controller_test!(stage66_measure_all20_cg_var4, Stage61Kind::AutopilotCgVar4);
stage66_controller_test!(
    stage66_measure_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01
);
stage66_controller_test!(
    stage66_measure_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact
);
stage66_controller_test!(
    stage66_measure_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8
);
stage66_controller_test!(
    stage66_measure_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2
);
stage66_controller_test!(
    stage66_measure_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16
);
stage66_controller_test!(
    stage66_measure_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91
);
stage66_controller_test!(
    stage66_measure_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96
);

macro_rules! stage66_fdi_test {
    ($name:ident, $kind:expr) => {
        #[test]
        #[ignore = "stage66 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage61_measure_fdi_on_off(&[$kind]);
        }
    };
}

stage66_fdi_test!(stage66_measure_fdi_ev015, Stage61Kind::AutopilotEv015);
stage66_fdi_test!(
    stage66_measure_fdi_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015
);
stage66_fdi_test!(stage66_measure_fdi_cg_var4, Stage61Kind::AutopilotCgVar4);
stage66_fdi_test!(
    stage66_measure_fdi_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01
);
stage66_fdi_test!(
    stage66_measure_fdi_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact
);
stage66_fdi_test!(
    stage66_measure_fdi_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8
);
stage66_fdi_test!(
    stage66_measure_fdi_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2
);
stage66_fdi_test!(
    stage66_measure_fdi_quiet_win16,
    Stage61Kind::AutopilotQuietWin16
);
stage66_fdi_test!(
    stage66_measure_fdi_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91
);
stage66_fdi_test!(
    stage66_measure_fdi_balanced_c96,
    Stage61Kind::AutopilotBalancedC96
);

#[test]
#[ignore = "stage66 measurement harness; run explicitly with --ignored --nocapture"]
fn stage66_measure_cg_theta05slew005_cmdslew30() {
    for candidate_id in [
        "autopilot-cg-theta05slew005-v1",
        "autopilot-cg-cmdslew30-v1",
        "autopilot-cg-thetaslewconf-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "cg-assist-drop-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            candidate_id,
        );
    }
    // theta05slew005 always-on approximation (fresh-confirmed
    // form, unchanged since stage64 pricing).
    let theta_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[
            (
                "\"controller_id\": \"autopilot-cg-var4-v1\"",
                "\"controller_id\": \"autopilot-cg-theta05slew005-v1\"",
            ),
            ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.58"),
            (
                "\"alpha_guard_enabled\": false",
                "\"alpha_guard_enabled\": true",
            ),
        ],
    );
    let theta = crate::SelectedController::decode(theta_text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "cg-theta05slew005-approx-plan2",
        &theta,
        Stage61Kind::AutopilotCgVar4,
        false,
        false,
    );
    stage64_fdi5("cg-theta05slew005-approx-plan2", &theta_text);
    // B_cmdSlew30 always-on approximation: imm2kq04 assist as
    // pitch gain 0.78 with alpha guard floor gain 9, plus the
    // damper cmd slew 30 deg/s as command slew 0.5236 rad/s.
    let slew_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[
            (
                "\"controller_id\": \"autopilot-cg-var4-v1\"",
                "\"controller_id\": \"autopilot-cg-cmdslew30-v1\"",
            ),
            ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.78"),
            ("\"floor_gain\": 6.0", "\"floor_gain\": 9.0"),
            (
                "\"alpha_guard_enabled\": false",
                "\"alpha_guard_enabled\": true",
            ),
            (
                "\"command_slew_rad_per_second\": 0.0349",
                "\"command_slew_rad_per_second\": 0.5236",
            ),
        ],
    );
    let slew = crate::SelectedController::decode(slew_text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "cg-cmdslew30-approx-plan2",
        &slew,
        Stage61Kind::AutopilotCgVar4,
        false,
        false,
    );
    stage64_compare5(
        "cg-cmdslew30-approx-plan2",
        &slew,
        Stage61Kind::AutopilotCgVar4,
        false,
        true,
    );
    stage64_fdi5("cg-cmdslew30-approx-plan2", &slew_text);
}

#[test]
#[ignore = "stage66 measurement harness; run explicitly with --ignored --nocapture"]
fn stage66_measure_spanwise_balanced_stage65e() {
    for (label, id, cruise_offset, speed_floor, rudder_tau) in [
        (
            "spanwise-c102vf91-transfer-plan2",
            "autopilot-spanwise-c102vf91-v1",
            "0.95",
            "9.1",
            "0.1",
        ),
        (
            "exchange-c98vf90-transfer-plan2",
            "autopilot-exchange-c98vf90-v1",
            "0.55",
            "9.0",
            "0.1",
        ),
        (
            "noise-c97vf92rtau015-transfer-plan2",
            "autopilot-noise-c97vf92rtau015-v1",
            "0.45",
            "9.2",
            "0.15",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                (
                    "\"cruise_offset_mps\": 0.75",
                    &format!("\"cruise_offset_mps\": {cruise_offset}"),
                ),
                (
                    "\"speed_floor_mps\": 9.1",
                    &format!("\"speed_floor_mps\": {speed_floor}"),
                ),
                (
                    "\"rudder_tau_seconds\": 0.1",
                    &format!("\"rudder_tau_seconds\": {rudder_tau}"),
                ),
            ],
        );
        let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
        stage64_compare5(
            label,
            &candidate,
            Stage61Kind::AutopilotSpanwiseVf91,
            false,
            false,
        );
        stage64_compare5(
            label,
            &candidate,
            Stage61Kind::AutopilotBalancedC96,
            false,
            false,
        );
        stage64_fdi5(label, &text);
    }
    // balrtau02: balanced-c96 with rudder tau 0.20 s only.
    let text = stage62_variant_text(
        Stage61Kind::AutopilotBalancedC96,
        &[
            (
                "\"controller_id\": \"autopilot-balanced-c96-v1\"",
                "\"controller_id\": \"autopilot-balanced-rtau02-v1\"",
            ),
            (
                "\"rudder_tau_seconds\": 0.25",
                "\"rudder_tau_seconds\": 0.2",
            ),
        ],
    );
    let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
    stage64_compare5(
        "balanced-rtau02-transfer-plan2",
        &candidate,
        Stage61Kind::AutopilotBalancedC96,
        false,
        false,
    );
    stage64_compare5(
        "balanced-rtau02-transfer-plan2",
        &candidate,
        Stage61Kind::AutopilotSpanwiseVf91,
        false,
        false,
    );
    stage64_fdi5("balanced-rtau02-transfer-plan2", &text);
}

#[test]
#[ignore = "stage66 measurement harness; run explicitly with --ignored --nocapture"]
fn stage66_measure_gate_only_stage65c() {
    for (label, kind, id, candidate_id, from, to) in [
        (
            "quiet-win159375-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win16var35-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win16var35-v1",
            "\"min_demand_variance_rad2\": 0.0004",
            "\"min_demand_variance_rad2\": 0.00035",
        ),
        (
            "distance-win19875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win19875-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.9875",
        ),
    ] {
        let text = stage62_variant_text(
            kind,
            &[
                (
                    &format!("\"controller_id\": \"{id}\""),
                    &format!("\"controller_id\": \"{candidate_id}\""),
                ),
                (from, to),
            ],
        );
        let candidate = crate::SelectedController::decode(text.clone().into_bytes()).unwrap();
        stage64_compare5(label, &candidate, kind, true, false);
        stage64_fdi5(label, &text);
    }
}

#[test]
#[ignore = "stage66 measurement harness; run explicitly with --ignored --nocapture"]
fn stage66_measure_transplant_stage65f() {
    for candidate_id in [
        "autopilot-probe-win175-v1",
        "autopilot-probe-amp04875trapeth41875-v1",
        "autopilot-probe-kbank0125est015-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "transplant-tail-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            candidate_id,
        );
    }
}

// Stage67 D: complete re-flight of all 20 bundled kinds in
// every weather, FDI on/off truth identity for all 10
// FDI-enabled documents (5 weathers seed 42 plus calm and
// near-limit seeds 777/2026, 90 pairs, sharing the all-20
// on-flights), and truth-adaptation pricing of the stage66
// analyzer candidates, both options priced for each (bundle a
// new plan-2 protection document, or reject as duplicate /
// untransferable / specialized). Candidate flights are lean:
// the candidate flies once per weather and FDI-off once per
// weather; base distances come from the all-20 re-flight in
// the same run, so bases are not re-flown per candidate.
//
// * CG stage66 B/F: lag026 maintained as CG representative
//   candidate (q_dot lag only, cg-var4 byte-identical apart
//   from id); theta05slew005 LF-gate failure and persistGate
//   maintained (both priced in stage66, forms unchanged);
//   B_cmdSlew dose 45/60, gateAssist003, assistSlew052,
//   slew30theta and F immCmdSlew15/mode3/kq03 rejected in
//   the analyzer. Persist gate / gated slew / assist slew
//   have no template field: assist drop is cg-var4
//   byte-identical apart from id; always-on approximations
//   pitch 0.78 + alpha guard floor gain 9 + command slew
//   45/60/15 deg/s, and theta-base pitch 0.58 + slew
//   30 deg/s, are priced. None is the measured form.
// * Spanwise/balanced stage66 E: adaptau075 adopted deep
//   successor (adapt tau 1.5 -> 0.75; adapt has no template
//   field, so its transferable subset is the deep parent
//   vf90 form, identical to adaptlim009 / adaptlim012kpsi015
//   / adaptkpsi015 subsets); A c101k250 / c101k300 /
//   rtau0075 / c1005 spanwise-specialized or screen forms;
//   B c97vf93rtau02 / c96vf93rtau015 / c97vf92rtau02 /
//   kbank075rtau025 balanced exchange/rejected forms
//   (kbank has no template field). Transferable cruise /
//   speed-floor / heading-gain / rudder-tau subsets are
//   priced on spanwise-vf91 (deep) and balanced-c96
//   (balanced) documents.
// * Gate-only stage66 C/F: quiet win159375 /
//   win15875var35 / win15875, distance win19875 / var35 /
//   win15875 plan-2 forms; lag/ticks/thr subdivisions and
//   probe amp/trap/eth and kbank transplants have no
//   template field (byte-identical tail / parent forms).
//
// Seed 42, pilot held at trim unless the monotone pilot CG
// schedule is stated; five weathers as in the stage55 harness.

fn stage67_fly5(label: &str, text: &str, ramp: bool, fdi_off: bool) -> Vec<(f64, f64, f64)> {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let ramp_fn = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    let controller = crate::SelectedController::decode(text.as_bytes().to_vec()).unwrap();
    let off = if fdi_off {
        assert!(text.contains("\"enabled\": true"), "{label} FDI gate");
        Some(
            crate::SelectedController::decode(
                text.replacen("\"enabled\": true", "\"enabled\": false", 1)
                    .into_bytes(),
            )
            .unwrap(),
        )
    } else {
        None
    };
    let mut out = Vec::new();
    for (name, weather) in STAGE55_WEATHERS {
        let pilot: &dyn Fn(u64) -> TailPilotPositionCommand = if ramp { &ramp_fn } else { &hold };
        let a = stage55_fly(&controller, ControlMode::Automatic, weather, 42, pilot);
        eprintln!(
            "{label}{} {name}: dist {:.4} elev {:.4} rud {:.4} cross {:+.2}",
            if ramp { "+aft25-slow" } else { "" },
            a.distance_m,
            a.elevator_movement_deg,
            a.rudder_movement_deg,
            a.cross_track_m
        );
        if let Some(off) = &off {
            let b = stage55_fly(off, ControlMode::Automatic, weather, 42, pilot);
            eprintln!(
                "{label} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
            assert_eq!(a.distance_m, b.distance_m, "{label} FDI {name}");
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
            assert_eq!(a.cross_track_m, b.cross_track_m);
        }
        out.push((a.distance_m, a.elevator_movement_deg, a.cross_track_m));
    }
    out
}

fn stage67_measure_all20(kind: Stage61Kind, fdi: bool) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let on = crate::SelectedController::from_bundled(kind).unwrap();
    let off = fdi.then(|| stage55_variant(kind, &[("\"enabled\": true", "\"enabled\": false")]));
    for (name, weather) in STAGE55_WEATHERS {
        let a = stage55_fly(&on, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "{} {name}: dist {:.4} cross {:+.2} elev {:.4}deg rud {:.4}deg dur {:.1}s pilot [{:.3},{:.3}]",
            kind.slug(),
            a.distance_m,
            a.cross_track_m,
            a.elevator_movement_deg,
            a.rudder_movement_deg,
            a.duration_s,
            a.pilot_min_m,
            a.pilot_max_m
        );
        if let Some(off) = &off {
            let b = stage55_fly(off, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
            assert_eq!(a.distance_m, b.distance_m, "{} {name}", kind.slug());
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
            assert_eq!(a.cross_track_m, b.cross_track_m);
        }
    }
    if let Some(off) = &off {
        for seed in [777_u64, 2026] {
            for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
                let a = stage55_fly(&on, ControlMode::Automatic, weather, seed, &hold);
                let b = stage55_fly(off, ControlMode::Automatic, weather, seed, &hold);
                eprintln!(
                    "{} FDI on/off {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4}",
                    kind.slug(),
                    a.distance_m,
                    b.distance_m,
                    a.distance_m - b.distance_m
                );
                assert_eq!(a.distance_m, b.distance_m, "{} {name} {seed}", kind.slug());
            }
        }
    }
}

macro_rules! stage67_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage67 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage67_measure_all20($kind, $fdi);
        }
    };
}

stage67_controller_test!(
    stage67_measure_all20_default_rate,
    Stage61Kind::DefaultRate,
    false
);
stage67_controller_test!(
    stage67_measure_all20_slew010,
    Stage61Kind::AutopilotSlew010,
    false
);
stage67_controller_test!(
    stage67_measure_all20_exp06,
    Stage61Kind::AutopilotExp06G0110,
    false
);
stage67_controller_test!(
    stage67_measure_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage67_controller_test!(
    stage67_measure_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage67_controller_test!(stage67_measure_all20_dob, Stage61Kind::AutopilotDob, false);
stage67_controller_test!(
    stage67_measure_all20_turb212,
    Stage61Kind::AutopilotTurb212,
    false
);
stage67_controller_test!(
    stage67_measure_all20_quiet1,
    Stage61Kind::AutopilotQuiet1,
    false
);
stage67_controller_test!(
    stage67_measure_all20_turb231,
    Stage61Kind::AutopilotTurb231,
    false
);
stage67_controller_test!(
    stage67_measure_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage67_controller_test!(
    stage67_measure_all20_ev015,
    Stage61Kind::AutopilotEv015,
    true
);
stage67_controller_test!(
    stage67_measure_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage67_controller_test!(
    stage67_measure_all20_cg_var4,
    Stage61Kind::AutopilotCgVar4,
    true
);
stage67_controller_test!(
    stage67_measure_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage67_controller_test!(
    stage67_measure_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage67_controller_test!(
    stage67_measure_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage67_controller_test!(
    stage67_measure_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage67_controller_test!(
    stage67_measure_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage67_controller_test!(
    stage67_measure_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage67_controller_test!(
    stage67_measure_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

#[test]
#[ignore = "stage67 measurement harness; run explicitly with --ignored --nocapture"]
fn stage67_measure_cg_stage66b_f() {
    for candidate_id in [
        "autopilot-cg-lag026-v1",
        "autopilot-cg-assistslew052-v1",
        "autopilot-cg-gateassist003-v1",
        "autopilot-cg-imm-mode3-v1",
        "autopilot-cg-imm-kq03-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "cg-assist-drop-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            candidate_id,
        );
    }
    for (label, id, pitch, floor_gain, slew) in [
        (
            "cg-slew45-approx-plan2",
            "autopilot-cg-slew45-v1",
            "0.78",
            "9.0",
            "0.7854",
        ),
        (
            "cg-slew60-approx-plan2",
            "autopilot-cg-slew60-v1",
            "0.78",
            "9.0",
            "1.0472",
        ),
        (
            "cg-immcmdslew15-approx-plan2",
            "autopilot-cg-immcmdslew15-v1",
            "0.78",
            "9.0",
            "0.2618",
        ),
        (
            "cg-slew30theta-approx-plan2",
            "autopilot-cg-slew30theta-v1",
            "0.58",
            "6.0",
            "0.5236",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotCgVar4,
            &[
                (
                    "\"controller_id\": \"autopilot-cg-var4-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"floor_gain\": 6.0",
                    &format!("\"floor_gain\": {floor_gain}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
            ],
        );
        stage67_fly5(label, &text, false, true);
        if label == "cg-slew45-approx-plan2" {
            stage67_fly5(label, &text, true, false);
        }
    }
}

#[test]
#[ignore = "stage67 measurement harness; run explicitly with --ignored --nocapture"]
fn stage67_measure_spanwise_stage66e_a() {
    for (label, id, cruise_offset, heading_gain) in [
        (
            "spanwise-c101k250-transfer-plan2",
            "autopilot-spanwise-c101k250-v1",
            "0.85",
            "2.5",
        ),
        (
            "spanwise-c101k300-transfer-plan2",
            "autopilot-spanwise-c101k300-v1",
            "0.85",
            "3.0",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                (
                    "\"cruise_offset_mps\": 0.75",
                    &format!("\"cruise_offset_mps\": {cruise_offset}"),
                ),
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading_gain}"),
                ),
            ],
        );
        stage67_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage67 measurement harness; run explicitly with --ignored --nocapture"]
fn stage67_measure_spanwise_stage66e_adapt() {
    // adaptau075 / adaptlim009 / adaptlim012kpsi015 /
    // adaptkpsi015 subsets are the same vf90 document apart
    // from the id; fly it once.
    let mut texts = Vec::new();
    for id in [
        "autopilot-spanwise-adaptau075-v1",
        "autopilot-spanwise-adaptlim009-v1",
        "autopilot-spanwise-adaptlim012kpsi015-v1",
        "autopilot-spanwise-adaptkpsi015-v1",
    ] {
        texts.push(stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
            ],
        ));
    }
    for text in &texts[1..] {
        let normalized = text.replacen(
            text.split('"').nth(5).unwrap(),
            "autopilot-spanwise-adaptau075-v1",
            1,
        );
        assert_eq!(normalized, texts[0]);
    }
    eprintln!("spanwise-adapt-subsets: byte-identical apart from id");
    stage67_fly5("spanwise-adaptau075-transfer-plan2", &texts[0], false, true);
    for (label, id, cruise_offset, rudder_tau) in [
        (
            "spanwise-rtau0075-transfer-plan2",
            "autopilot-spanwise-rtau0075-v1",
            "0.75",
            "0.075",
        ),
        (
            "spanwise-c1005-transfer-plan2",
            "autopilot-spanwise-c1005-v1",
            "0.8",
            "0.1",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                (
                    "\"cruise_offset_mps\": 0.75",
                    &format!("\"cruise_offset_mps\": {cruise_offset}"),
                ),
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"rudder_tau_seconds\": 0.1",
                    &format!("\"rudder_tau_seconds\": {rudder_tau}"),
                ),
            ],
        );
        stage67_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage67 measurement harness; run explicitly with --ignored --nocapture"]
fn stage67_measure_balanced_stage66e_b1() {
    for (label, id, cruise_offset, speed_floor, rudder_tau) in [
        (
            "balanced-c97vf93rtau02-transfer-plan2",
            "autopilot-balanced-c97vf93rtau02-v1",
            "0.45",
            "9.3",
            "0.2",
        ),
        (
            "balanced-c96vf93rtau015-transfer-plan2",
            "autopilot-balanced-c96vf93rtau015-v1",
            "0.35",
            "9.3",
            "0.15",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotBalancedC96,
            &[
                (
                    "\"controller_id\": \"autopilot-balanced-c96-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                (
                    "\"cruise_offset_mps\": 0.35",
                    &format!("\"cruise_offset_mps\": {cruise_offset}"),
                ),
                (
                    "\"speed_floor_mps\": 8.2",
                    &format!("\"speed_floor_mps\": {speed_floor}"),
                ),
                (
                    "\"rudder_tau_seconds\": 0.25",
                    &format!("\"rudder_tau_seconds\": {rudder_tau}"),
                ),
            ],
        );
        stage67_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage67 measurement harness; run explicitly with --ignored --nocapture"]
fn stage67_measure_balanced_stage66e_b2() {
    for (label, id, cruise_offset, speed_floor, rudder_tau) in [
        (
            "balanced-c97vf92rtau02-transfer-plan2",
            "autopilot-balanced-c97vf92rtau02-v1",
            "0.45",
            "9.2",
            "0.2",
        ),
        (
            "balanced-kbank075rtau025-transfer-plan2",
            "autopilot-balanced-kbank075rtau025-v1",
            "0.35",
            "9.3",
            "0.25",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotBalancedC96,
            &[
                (
                    "\"controller_id\": \"autopilot-balanced-c96-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                (
                    "\"cruise_offset_mps\": 0.35",
                    &format!("\"cruise_offset_mps\": {cruise_offset}"),
                ),
                (
                    "\"speed_floor_mps\": 8.2",
                    &format!("\"speed_floor_mps\": {speed_floor}"),
                ),
                (
                    "\"rudder_tau_seconds\": 0.25",
                    &format!("\"rudder_tau_seconds\": {rudder_tau}"),
                ),
            ],
        );
        stage67_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage67 measurement harness; run explicitly with --ignored --nocapture"]
fn stage67_measure_gate_stage66c_f() {
    for candidate_id in [
        "autopilot-quiet-win16ticks14-v1",
        "autopilot-probe-amp04875eth415625-v1",
        "autopilot-probe-kbank025only-v1",
        "autopilot-probe-kbank00625only-v1",
    ] {
        let (kind, id) = if candidate_id.contains("quiet") {
            (Stage61Kind::AutopilotQuietWin16, "autopilot-quiet-win16-v1")
        } else {
            (Stage61Kind::AutopilotCgTicks8, "autopilot-cg-ticks8-v1")
        };
        stage65_byte_identical_apart_from_id("gate-probe-drop-plan2", kind, id, candidate_id);
    }
    for (label, kind, id, candidate_id, replacements) in [
        (
            "quiet-win15875var35-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15875var35-v1",
            vec![
                ("\"window_seconds\": 1.6", "\"window_seconds\": 1.5875"),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.00035",
                ),
            ],
        ),
        (
            "quiet-win15875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15875-v1",
            vec![("\"window_seconds\": 1.6", "\"window_seconds\": 1.5875")],
        ),
        (
            "distance-win15875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win15875-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.5875")],
        ),
        (
            "distance-var35-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-var35-v1",
            vec![(
                "\"min_demand_variance_rad2\": 0.0004",
                "\"min_demand_variance_rad2\": 0.00035",
            )],
        ),
    ] {
        let mut all = vec![(
            format!("\"controller_id\": \"{id}\""),
            format!("\"controller_id\": \"{candidate_id}\""),
        )];
        for (from, to) in replacements {
            all.push((from.to_string(), to.to_string()));
        }
        let refs: Vec<(&str, &str)> = all
            .iter()
            .map(|(from, to)| (from.as_str(), to.as_str()))
            .collect();
        let text = stage62_variant_text(kind, &refs);
        stage67_fly5(label, &text, false, true);
    }
}

// Stage68 D: complete re-flight of all 20 bundled kinds in
// every weather, FDI on/off truth identity for all 10
// FDI-enabled documents (5 weathers seed 42 plus calm and
// near-limit seeds 777/2026, 90 pairs, sharing the all-20
// on-flights), and truth-adaptation pricing of the stage67
// analyzer candidates, both options priced for each (bundle a
// new plan-2 protection document, or reject as duplicate /
// untransferable / worsened / specialized). Candidate flights
// are lean: the candidate flies once per weather and FDI-off
// once per weather; base distances come from the all-20
// re-flight in the same run, so bases are not re-flown per
// candidate.
//
// * CG stage67 B: lag026 maintained (q_dot lag only, cg-var4
//   byte-identical apart from id); lag0245 periphery rejected
//   (lag only, byte-identical); lag026ev0175win25 plan-2 form
//   (evidence floor 0.175 s, window 2.5 s) priced;
//   theta05slew01 / theta04slew01 / theta05kq03 LF-separation
//   forms rejected in the analyzer (persist gate / assist
//   slew have no template field; always-on approximations
//   pitch 0.58 / 0.48, and pitch 0.58 with pitch-rate gain
//   0.15 on the cg-var4 document scale, alpha guard on);
//   gateAssist008 strong-gate and slew30theta09 deep forms
//   rejected in the analyzer (gate condition has no template
//   field; always-on approximations pitch 0.78 / 0.98, alpha
//   guard floor gain 9, command slew 30 deg/s). None of the
//   approximations is the measured persist-gate form.
// * Gate-only stage67 C: quiet win159375lag011var35 and
//   distance win19875 / win199375 plan-2 forms priced
//   (window / variance floor only; lag/ticks/thr have no
//   template field); distance lag0115 and quiet-robust probe
//   amp/trap/eth forms are byte-identical tail / parent
//   forms. Representatives stand in the analyzer.
// * Spanwise/balanced stage67 E: adaptau075 deep successor
//   and balanced c96 survive, no successor adopted;
//   adaptau0375/050/100/1125, adaptlim0075, adaptkpsi0075,
//   kbank100 and balanced+atau075 subsets are byte-identical
//   vf90 / balanced-c96 forms apart from id (adapt / kbank
//   have no template field); rtau0075-on-adapt, rudlim009 /
//   rudlim0105 and kpsi350 transferable subsets priced on
//   the vf90 form (speed floor 9.0 m/s).
// * Cross-division stage67 F: thetaWin16 / persistWin16,
//   pkgAdaptau075 drob/qrob, adaptEnd075 cgrob/drob/qrob and
//   kbank-dose drob/qrob transplants are byte-identical
//   parent forms apart from id (assist / adapt / kbank /
//   estimator package have no template field);
//   win159375lag0105 gate element priced as plan-2 window
//   1.59375 s on cg-var4 / distance / quiet documents.
//
// Seed 42, pilot held at trim unless the monotone pilot CG
// schedule is stated; five weathers as in the stage55 harness.

fn stage68_fly5(label: &str, text: &str, ramp: bool, fdi_off: bool) -> Vec<(f64, f64, f64)> {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let ramp_fn = |tick: u64| {
        let t = tick as f64 / 100.0;
        let fraction = ((t - 5.0) / 40.0).clamp(0.0, 1.0);
        TailPilotPositionCommand::Set(TailPilotPositionIntent::try_new(-0.25 * fraction).unwrap())
    };
    let controller = crate::SelectedController::decode(text.as_bytes().to_vec()).unwrap();
    let off = if fdi_off {
        assert!(text.contains("\"enabled\": true"), "{label} FDI gate");
        Some(
            crate::SelectedController::decode(
                text.replacen("\"enabled\": true", "\"enabled\": false", 1)
                    .into_bytes(),
            )
            .unwrap(),
        )
    } else {
        None
    };
    let mut out = Vec::new();
    for (name, weather) in STAGE55_WEATHERS {
        let pilot: &dyn Fn(u64) -> TailPilotPositionCommand = if ramp { &ramp_fn } else { &hold };
        let a = stage55_fly(&controller, ControlMode::Automatic, weather, 42, pilot);
        eprintln!(
            "{label}{} {name}: dist {:.4} elev {:.4} rud {:.4} cross {:+.2}",
            if ramp { "+aft25-slow" } else { "" },
            a.distance_m,
            a.elevator_movement_deg,
            a.rudder_movement_deg,
            a.cross_track_m
        );
        if let Some(off) = &off {
            let b = stage55_fly(off, ControlMode::Automatic, weather, 42, pilot);
            eprintln!(
                "{label} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
            assert_eq!(a.distance_m, b.distance_m, "{label} FDI {name}");
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
            assert_eq!(a.cross_track_m, b.cross_track_m);
        }
        out.push((a.distance_m, a.elevator_movement_deg, a.cross_track_m));
    }
    out
}

fn stage68_measure_all20(kind: Stage61Kind, fdi: bool) {
    let hold = |_: u64| TailPilotPositionCommand::Hold;
    let on = crate::SelectedController::from_bundled(kind).unwrap();
    let off = fdi.then(|| stage55_variant(kind, &[("\"enabled\": true", "\"enabled\": false")]));
    for (name, weather) in STAGE55_WEATHERS {
        let a = stage55_fly(&on, ControlMode::Automatic, weather, 42, &hold);
        eprintln!(
            "{} {name}: dist {:.4} cross {:+.2} elev {:.4}deg rud {:.4}deg dur {:.1}s pilot [{:.3},{:.3}]",
            kind.slug(),
            a.distance_m,
            a.cross_track_m,
            a.elevator_movement_deg,
            a.rudder_movement_deg,
            a.duration_s,
            a.pilot_min_m,
            a.pilot_max_m
        );
        if let Some(off) = &off {
            let b = stage55_fly(off, ControlMode::Automatic, weather, 42, &hold);
            eprintln!(
                "{} FDI on/off {name}: dist {:.4}/{:.4} diff {:+.4} elev {:.4}/{:.4}",
                kind.slug(),
                a.distance_m,
                b.distance_m,
                a.distance_m - b.distance_m,
                a.elevator_movement_deg,
                b.elevator_movement_deg
            );
            assert_eq!(a.distance_m, b.distance_m, "{} {name}", kind.slug());
            assert_eq!(a.elevator_movement_deg, b.elevator_movement_deg);
            assert_eq!(a.cross_track_m, b.cross_track_m);
        }
    }
    if let Some(off) = &off {
        for seed in [777_u64, 2026] {
            for (name, weather) in [STAGE55_WEATHERS[0], STAGE55_WEATHERS[4]] {
                let a = stage55_fly(&on, ControlMode::Automatic, weather, seed, &hold);
                let b = stage55_fly(off, ControlMode::Automatic, weather, seed, &hold);
                eprintln!(
                    "{} FDI on/off {name} seed{seed}: dist {:.4}/{:.4} diff {:+.4}",
                    kind.slug(),
                    a.distance_m,
                    b.distance_m,
                    a.distance_m - b.distance_m
                );
                assert_eq!(a.distance_m, b.distance_m, "{} {name} {seed}", kind.slug());
            }
        }
    }
}

macro_rules! stage68_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage68 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage68_controller_test!(
    stage68_measure_all20_default_rate,
    Stage61Kind::DefaultRate,
    false
);
stage68_controller_test!(
    stage68_measure_all20_slew010,
    Stage61Kind::AutopilotSlew010,
    false
);
stage68_controller_test!(
    stage68_measure_all20_exp06,
    Stage61Kind::AutopilotExp06G0110,
    false
);
stage68_controller_test!(
    stage68_measure_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage68_controller_test!(
    stage68_measure_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage68_controller_test!(stage68_measure_all20_dob, Stage61Kind::AutopilotDob, false);
stage68_controller_test!(
    stage68_measure_all20_turb212,
    Stage61Kind::AutopilotTurb212,
    false
);
stage68_controller_test!(
    stage68_measure_all20_quiet1,
    Stage61Kind::AutopilotQuiet1,
    false
);
stage68_controller_test!(
    stage68_measure_all20_turb231,
    Stage61Kind::AutopilotTurb231,
    false
);
stage68_controller_test!(
    stage68_measure_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage68_controller_test!(
    stage68_measure_all20_ev015,
    Stage61Kind::AutopilotEv015,
    true
);
stage68_controller_test!(
    stage68_measure_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage68_controller_test!(
    stage68_measure_all20_cg_var4,
    Stage61Kind::AutopilotCgVar4,
    true
);
stage68_controller_test!(
    stage68_measure_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage68_controller_test!(
    stage68_measure_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage68_controller_test!(
    stage68_measure_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage68_controller_test!(
    stage68_measure_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage68_controller_test!(
    stage68_measure_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage68_controller_test!(
    stage68_measure_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage68_controller_test!(
    stage68_measure_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

#[test]
#[ignore = "stage68 measurement harness; run explicitly with --ignored --nocapture"]
fn stage68_measure_cg_stage67b_a() {
    stage65_byte_identical_apart_from_id(
        "cg-lag0245-drop-plan2",
        Stage61Kind::AutopilotCgVar4,
        "autopilot-cg-var4-v1",
        "autopilot-cg-lag0245-v1",
    );
    let gate_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[
            (
                "\"controller_id\": \"autopilot-cg-var4-v1\"",
                "\"controller_id\": \"autopilot-cg-lag026ev0175win25-v1\"",
            ),
            (
                "\"evidence_floor_seconds\": 0.2",
                "\"evidence_floor_seconds\": 0.175",
            ),
            ("\"window_seconds\": 2.7", "\"window_seconds\": 2.5"),
        ],
    );
    stage68_fly5("cg-lag026ev0175win25-plan2", &gate_text, false, true);
    for (label, id, pitch) in [
        (
            "cg-theta05slew01-approx-plan2",
            "autopilot-cg-theta05slew01-v1",
            "0.58",
        ),
        (
            "cg-theta04slew01-approx-plan2",
            "autopilot-cg-theta04slew01-v1",
            "0.48",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotCgVar4,
            &[
                (
                    "\"controller_id\": \"autopilot-cg-var4-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage68 measurement harness; run explicitly with --ignored --nocapture"]
fn stage68_measure_cg_stage67b_b() {
    let kq_text = stage62_variant_text(
        Stage61Kind::AutopilotCgVar4,
        &[
            (
                "\"controller_id\": \"autopilot-cg-var4-v1\"",
                "\"controller_id\": \"autopilot-cg-theta05kq03-v1\"",
            ),
            ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.58"),
            ("\"pitch_rate_gain\": 0.2", "\"pitch_rate_gain\": 0.15"),
            (
                "\"alpha_guard_enabled\": false",
                "\"alpha_guard_enabled\": true",
            ),
        ],
    );
    stage68_fly5("cg-theta05kq03-approx-plan2", &kq_text, false, true);
    for (label, id, pitch) in [
        (
            "cg-gateassist008-approx-plan2",
            "autopilot-cg-gateassist008-v1",
            "0.78",
        ),
        (
            "cg-slew30theta09-approx-plan2",
            "autopilot-cg-slew30theta09-v1",
            "0.98",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotCgVar4,
            &[
                (
                    "\"controller_id\": \"autopilot-cg-var4-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                ("\"floor_gain\": 6.0", "\"floor_gain\": 9.0"),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    "\"command_slew_rad_per_second\": 0.5236",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-slew30theta09-approx-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
}

#[test]
#[ignore = "stage68 measurement harness; run explicitly with --ignored --nocapture"]
fn stage68_measure_gate_stage67c() {
    for candidate_id in [
        "autopilot-distance-lag0115ticks11thr12875-v1",
        "autopilot-probe-amp048125trap00975eth41875-v1",
        "autopilot-probe-amp04875trap00975ticks11eth41875-v1",
    ] {
        let (kind, id) = if candidate_id.contains("distance") {
            (
                Stage61Kind::AutopilotDistanceWin20Lag01,
                "autopilot-distance-win20lag01-v1",
            )
        } else {
            (Stage61Kind::AutopilotCgTicks8, "autopilot-cg-ticks8-v1")
        };
        stage65_byte_identical_apart_from_id("gate-probe-drop-plan2", kind, id, candidate_id);
    }
    for (label, kind, id, candidate_id, replacements) in [
        (
            "quiet-win159375var35-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375var35-v1",
            vec![
                ("\"window_seconds\": 1.6", "\"window_seconds\": 1.59375"),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.00035",
                ),
            ],
        ),
        (
            "distance-win19875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win19875-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.9875")],
        ),
        (
            "distance-win199375-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.99375")],
        ),
    ] {
        let mut all = vec![(
            format!("\"controller_id\": \"{id}\""),
            format!("\"controller_id\": \"{candidate_id}\""),
        )];
        for (from, to) in replacements {
            all.push((from.to_string(), to.to_string()));
        }
        let refs: Vec<(&str, &str)> = all
            .iter()
            .map(|(from, to)| (from.as_str(), to.as_str()))
            .collect();
        let text = stage62_variant_text(kind, &refs);
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage68 measurement harness; run explicitly with --ignored --nocapture"]
fn stage68_measure_spanwise_stage67e_a() {
    // adaptau dose / adaptlim0075 / adaptkpsi0075 subsets are
    // the same vf90 document apart from the id; fly it once.
    let mut texts = Vec::new();
    for id in [
        "autopilot-spanwise-adaptau0375-v1",
        "autopilot-spanwise-adaptau050-v1",
        "autopilot-spanwise-adaptau100-v1",
        "autopilot-spanwise-adaptau1125-v1",
        "autopilot-spanwise-adaptlim0075-v1",
        "autopilot-spanwise-adaptkpsi0075-v1",
    ] {
        texts.push(stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
            ],
        ));
    }
    for text in &texts[1..] {
        let normalized = text.replacen(
            text.split('"').nth(5).unwrap(),
            "autopilot-spanwise-adaptau0375-v1",
            1,
        );
        assert_eq!(normalized, texts[0]);
    }
    eprintln!("spanwise-adapt-subsets: byte-identical apart from id");
    stage68_fly5(
        "spanwise-adaptau-dose-transfer-plan2",
        &texts[0],
        false,
        true,
    );
    for (label, id, rudder_tau, rudder_limit) in [
        (
            "spanwise-rtau0075-on-adapt-transfer-plan2",
            "autopilot-spanwise-rtau0075-on-adapt-v1",
            "0.075",
            "0.06",
        ),
        (
            "spanwise-rudlim009-transfer-plan2",
            "autopilot-spanwise-rudlim009-v1",
            "0.1",
            "0.09",
        ),
        (
            "spanwise-rudlim0105-transfer-plan2",
            "autopilot-spanwise-rudlim0105-v1",
            "0.1",
            "0.105",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"rudder_tau_seconds\": 0.1",
                    &format!("\"rudder_tau_seconds\": {rudder_tau}"),
                ),
                (
                    "\"rudder_limit_rad\": 0.06",
                    &format!("\"rudder_limit_rad\": {rudder_limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage68 measurement harness; run explicitly with --ignored --nocapture"]
fn stage68_measure_spanwise_stage67e_b() {
    let kpsi_text = stage62_variant_text(
        Stage61Kind::AutopilotSpanwiseVf91,
        &[
            (
                "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                "\"controller_id\": \"autopilot-spanwise-kpsi350-v1\"",
            ),
            ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
            ("\"heading_gain\": 2.75", "\"heading_gain\": 3.5"),
        ],
    );
    stage68_fly5("spanwise-kpsi350-transfer-plan2", &kpsi_text, false, true);
    stage65_byte_identical_apart_from_id(
        "balanced-atau075-drop-plan2",
        Stage61Kind::AutopilotBalancedC96,
        "autopilot-balanced-c96-v1",
        "autopilot-balanced-atau075-v1",
    );
    // kbank100 subset is the vf90 document apart from id.
    let kbank_text = stage62_variant_text(
        Stage61Kind::AutopilotSpanwiseVf91,
        &[
            (
                "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                "\"controller_id\": \"autopilot-spanwise-kbank100-v1\"",
            ),
            ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
        ],
    );
    stage68_fly5("spanwise-kbank100-transfer-plan2", &kbank_text, false, true);
}

#[test]
#[ignore = "stage68 measurement harness; run explicitly with --ignored --nocapture"]
fn stage68_measure_crossdiv_stage67f_a() {
    for (label, kind, id, candidate_id, window) in [
        (
            "cg-win159375-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            "autopilot-cg-win159375-v1",
            "2.7",
        ),
        (
            "distance-win159375-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win159375-v1",
            "2.0",
        ),
        (
            "quiet-win159375-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375-v1",
            "1.6",
        ),
    ] {
        let text = stage62_variant_text(
            kind,
            &[
                (
                    &format!("\"controller_id\": \"{id}\""),
                    &format!("\"controller_id\": \"{candidate_id}\""),
                ),
                (
                    &format!("\"window_seconds\": {window}"),
                    "\"window_seconds\": 1.59375",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage68 measurement harness; run explicitly with --ignored --nocapture"]
fn stage68_measure_crossdiv_stage67f_b() {
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-thetawin16-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-persistwin16-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-pkgadaptau075-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-pkgadaptau075-v1",
        ),
        (
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            "autopilot-cg-adaptend075-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend075-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend075-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank0125-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank0375-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 69 D: re-fly all 20 bundled controllers and price
// the stage68 A/B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau, persist gate, q_dot lag,
// probe, kbank, estimator) have no template item and are
// dropped; the transferable subset / always-on approximation
// is flown in both plans (FDI on/off) at seed 42, 5 weathers.
macro_rules! stage69_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage69 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage69_controller_test!(stage69_all20_default_rate, Stage61Kind::DefaultRate, false);
stage69_controller_test!(stage69_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage69_controller_test!(stage69_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage69_controller_test!(
    stage69_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage69_controller_test!(
    stage69_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage69_controller_test!(stage69_all20_dob, Stage61Kind::AutopilotDob, false);
stage69_controller_test!(stage69_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage69_controller_test!(stage69_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage69_controller_test!(stage69_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage69_controller_test!(
    stage69_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage69_controller_test!(stage69_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage69_controller_test!(
    stage69_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage69_controller_test!(stage69_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage69_controller_test!(
    stage69_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage69_controller_test!(
    stage69_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage69_controller_test!(
    stage69_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage69_controller_test!(
    stage69_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage69_controller_test!(
    stage69_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage69_controller_test!(
    stage69_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage69_controller_test!(
    stage69_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage69_cg_variant(id: &str, extra: &[(&str, &str)]) -> String {
    let mut all = vec![(
        "\"controller_id\": \"autopilot-cg-var4-v1\"".to_string(),
        format!("\"controller_id\": \"{id}\""),
    )];
    for (from, to) in extra {
        all.push((from.to_string(), to.to_string()));
    }
    let refs: Vec<(&str, &str)> = all
        .iter()
        .map(|(from, to)| (from.as_str(), to.as_str()))
        .collect();
    stage62_variant_text(Stage61Kind::AutopilotCgVar4, &refs)
}

#[test]
#[ignore = "stage69 measurement harness; run explicitly with --ignored --nocapture"]
fn stage69_cg_stage68b_gate() {
    for id in ["autopilot-cg-lag0255-v1", "autopilot-cg-lag027-v1"] {
        stage65_byte_identical_apart_from_id(
            "cg-lag-dose-drop-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
        );
    }
    for (label, id, evidence, window, variance) in [
        (
            "cg-lag026ev01625win25-plan2",
            "autopilot-cg-lag026ev01625win25-v1",
            "0.1625",
            "2.5",
            "0.0004",
        ),
        (
            "cg-lag026ev0175win25var35-plan2",
            "autopilot-cg-lag026ev0175win25var35-v1",
            "0.175",
            "2.5",
            "0.00035",
        ),
        (
            "cg-lag026ev0175win26-plan2",
            "autopilot-cg-lag026ev0175win26-v1",
            "0.175",
            "2.6",
            "0.0004",
        ),
    ] {
        let text = stage69_cg_variant(
            id,
            &[
                (
                    "\"evidence_floor_seconds\": 0.2",
                    &format!("\"evidence_floor_seconds\": {evidence}"),
                ),
                (
                    "\"window_seconds\": 2.7",
                    &format!("\"window_seconds\": {window}"),
                ),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    &format!("\"min_demand_variance_rad2\": {variance}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage69 measurement harness; run explicitly with --ignored --nocapture"]
fn stage69_cg_stage68b_persist() {
    for id in [
        "autopilot-cg-persist-tau15-v1",
        "autopilot-cg-persist-thr003-v1",
        "autopilot-cg-persist-slew005-v1",
        "autopilot-cg-persistgate-v1",
        "autopilot-cg-theta05slew005-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "cg-persist-drop-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
        );
    }
    for (label, id, pitch, rate, floor) in [
        (
            "cg-persist-theta035-approx-plan2",
            "autopilot-cg-persist-theta035-v1",
            "0.43",
            "0.2",
            "6.0",
        ),
        (
            "cg-persist-kq035-approx-plan2",
            "autopilot-cg-persist-kq035-v1",
            "0.38",
            "0.175",
            "6.0",
        ),
        (
            "cg-persist-alpha7-approx-plan2",
            "autopilot-cg-persist-alpha7-v1",
            "0.38",
            "0.2",
            "7.0",
        ),
    ] {
        let text = stage69_cg_variant(
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                ("\"floor_gain\": 6.0", &format!("\"floor_gain\": {floor}")),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage69 measurement harness; run explicitly with --ignored --nocapture"]
fn stage69_cg_stage68b_slew() {
    for (label, id, pitch, rate, slew) in [
        (
            "cg-slew20theta09-approx-plan2",
            "autopilot-cg-slew20theta09-v1",
            "0.98",
            "0.2",
            "0.3491",
        ),
        (
            "cg-slew30theta09lim11-approx-plan2",
            "autopilot-cg-slew30theta09lim11-v1",
            "0.98",
            "0.2",
            "0.5236",
        ),
        (
            "cg-slew30theta10-approx-plan2",
            "autopilot-cg-slew30theta10-v1",
            "1.08",
            "0.2",
            "0.5236",
        ),
        (
            "cg-slew30theta09kq035-approx-plan2",
            "autopilot-cg-slew30theta09kq035-v1",
            "0.98",
            "0.175",
            "0.5236",
        ),
    ] {
        let text = stage69_cg_variant(
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                ("\"floor_gain\": 6.0", "\"floor_gain\": 9.0"),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-slew20theta09-approx-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
}

#[test]
#[ignore = "stage69 measurement harness; run explicitly with --ignored --nocapture"]
fn stage69_spanwise_stage68e_a() {
    let mut texts = Vec::new();
    for id in [
        "autopilot-spanwise-atau0875kpsi3125-v1",
        "autopilot-spanwise-atau075kpsi3125-v1",
        "autopilot-spanwise-kpsi3125kbank0375-v1",
        "autopilot-spanwise-kpsi3125atau100-v1",
    ] {
        texts.push(stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                ("\"heading_gain\": 2.75", "\"heading_gain\": 3.125"),
            ],
        ));
    }
    for text in &texts[1..] {
        let normalized = text.replacen(
            text.split('"').nth(5).unwrap(),
            "autopilot-spanwise-atau0875kpsi3125-v1",
            1,
        );
        assert_eq!(normalized, texts[0]);
    }
    eprintln!("spanwise-A4-subsets: byte-identical apart from id");
    stage68_fly5(
        "spanwise-atau0875kpsi3125-transfer-plan2",
        &texts[0],
        false,
        true,
    );
    stage68_fly5(
        "spanwise-atau0875kpsi3125-transfer-plan2",
        &texts[0],
        true,
        false,
    );
    let vf90 = stage62_variant_text(
        Stage61Kind::AutopilotSpanwiseVf91,
        &[
            (
                "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                "\"controller_id\": \"autopilot-spanwise-atau0875-v1\"",
            ),
            ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
        ],
    );
    stage68_fly5("spanwise-atau0875-transfer-plan2", &vf90, false, true);
}

#[test]
#[ignore = "stage69 measurement harness; run explicitly with --ignored --nocapture"]
fn stage69_spanwise_stage68e_b() {
    for (label, id, heading, tau) in [
        (
            "spanwise-kpsi325-transfer-plan2",
            "autopilot-spanwise-kpsi325-v1",
            "3.25",
            "0.1",
        ),
        (
            "spanwise-kpsi3125rtau0125-transfer-plan2",
            "autopilot-spanwise-kpsi3125rtau0125-v1",
            "3.125",
            "0.125",
        ),
    ] {
        let text = stage62_variant_text(
            Stage61Kind::AutopilotSpanwiseVf91,
            &[
                (
                    "\"controller_id\": \"autopilot-spanwise-vf91-v1\"",
                    &format!("\"controller_id\": \"{id}\""),
                ),
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
                (
                    "\"rudder_tau_seconds\": 0.1",
                    &format!("\"rudder_tau_seconds\": {tau}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage69 measurement harness; run explicitly with --ignored --nocapture"]
fn stage69_gate_stage68c() {
    for id in [
        "autopilot-probe-amp0478125trap00975eth41875-v1",
        "autopilot-probe-amp048125trap009875eth41875-v1",
        "autopilot-probe-amp0484375trap00975eth415625-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "probe-drop-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            id,
        );
    }
    for (label, kind, id, candidate_id, replacements) in [
        (
            "quiet-win15875lag011var35-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15875lag011var35-v1",
            vec![
                ("\"window_seconds\": 1.6", "\"window_seconds\": 1.5875"),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.00035",
                ),
            ],
        ),
        (
            "quiet-win16lag011ticks14var35-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win16lag011ticks14var35-v1",
            vec![(
                "\"min_demand_variance_rad2\": 0.0004",
                "\"min_demand_variance_rad2\": 0.00035",
            )],
        ),
        (
            "distance-win199375lag01125-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag01125-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.99375")],
        ),
        (
            "distance-win19875lag0115-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win19875lag0115-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.9875")],
        ),
    ] {
        let mut all = vec![(
            format!("\"controller_id\": \"{id}\""),
            format!("\"controller_id\": \"{candidate_id}\""),
        )];
        for (from, to) in replacements {
            all.push((from.to_string(), to.to_string()));
        }
        let refs: Vec<(&str, &str)> = all
            .iter()
            .map(|(from, to)| (from.as_str(), to.as_str()))
            .collect();
        let text = stage62_variant_text(kind, &refs);
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage69 measurement harness; run explicitly with --ignored --nocapture"]
fn stage69_crossdiv_stage68f() {
    for (label, kind, id, candidate_id, window) in [
        (
            "cg-win159375lag011ticks8-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            "autopilot-cg-win159375lag011ticks8-v1",
            "2.7",
        ),
        (
            "distance-win159375lag011ticks8-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win159375lag011ticks8-v1",
            "2.0",
        ),
        (
            "quiet-win159375lag011ticks8-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks8-v1",
            "1.6",
        ),
    ] {
        let text = stage62_variant_text(
            kind,
            &[
                (
                    &format!("\"controller_id\": \"{id}\""),
                    &format!("\"controller_id\": \"{candidate_id}\""),
                ),
                (
                    &format!("\"window_seconds\": {window}"),
                    "\"window_seconds\": 1.59375",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            "autopilot-probe-amp048125trap00975ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend100-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend1125-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 70 D: re-fly all 20 bundled controllers and price
// the stage69 B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau, persist gate, q_dot lag,
// probe, kbank, estimator, early threshold, signature ticks)
// have no template item and are dropped; the transferable
// subset / always-on approximation is flown in both plans
// (FDI on/off) at seed 42, 5 weathers, pilot held at trim
// unless the monotone pilot CG schedule is stated.
macro_rules! stage70_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage70 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage70_controller_test!(stage70_all20_default_rate, Stage61Kind::DefaultRate, false);
stage70_controller_test!(stage70_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage70_controller_test!(stage70_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage70_controller_test!(
    stage70_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage70_controller_test!(
    stage70_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage70_controller_test!(stage70_all20_dob, Stage61Kind::AutopilotDob, false);
stage70_controller_test!(stage70_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage70_controller_test!(stage70_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage70_controller_test!(stage70_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage70_controller_test!(
    stage70_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage70_controller_test!(stage70_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage70_controller_test!(
    stage70_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage70_controller_test!(stage70_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage70_controller_test!(
    stage70_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage70_controller_test!(
    stage70_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage70_controller_test!(
    stage70_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage70_controller_test!(
    stage70_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage70_controller_test!(
    stage70_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage70_controller_test!(
    stage70_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage70_controller_test!(
    stage70_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage70_variant(
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
    extra: &[(&str, &str)],
) -> String {
    let mut all = vec![(
        format!("\"controller_id\": \"{id}\""),
        format!("\"controller_id\": \"{candidate_id}\""),
    )];
    for (from, to) in extra {
        all.push((from.to_string(), to.to_string()));
    }
    let refs: Vec<(&str, &str)> = all
        .iter()
        .map(|(from, to)| (from.as_str(), to.as_str()))
        .collect();
    stage62_variant_text(kind, &refs)
}

#[test]
#[ignore = "stage70 measurement harness; run explicitly with --ignored --nocapture"]
fn stage70_cg_stage69b_gate() {
    for id in ["autopilot-cg-lag02575-v1", "autopilot-cg-lag02625-v1"] {
        stage65_byte_identical_apart_from_id(
            "cg-lag-dose-drop-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
        );
    }
    for (label, id, evidence, window, variance) in [
        (
            "cg-lag026ev01625win26-plan2",
            "autopilot-cg-lag026ev01625win26-v1",
            "0.1625",
            "2.6",
            "0.0004",
        ),
        (
            "cg-lag026ev01875win26var375-plan2",
            "autopilot-cg-lag026ev01875win26var375-v1",
            "0.1875",
            "2.6",
            "0.000375",
        ),
        (
            "cg-lag026ev0175win25lag0255-plan2",
            "autopilot-cg-lag026ev0175win25lag0255-v1",
            "0.175",
            "2.5",
            "0.0004",
        ),
        (
            "cg-lag026win275-plan2",
            "autopilot-cg-lag026win275-v1",
            "0.2",
            "2.75",
            "0.0004",
        ),
    ] {
        let text = stage70_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                (
                    "\"evidence_floor_seconds\": 0.2",
                    &format!("\"evidence_floor_seconds\": {evidence}"),
                ),
                (
                    "\"window_seconds\": 2.7",
                    &format!("\"window_seconds\": {window}"),
                ),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    &format!("\"min_demand_variance_rad2\": {variance}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage70 measurement harness; run explicitly with --ignored --nocapture"]
fn stage70_cg_stage69b_persist() {
    // Always-on approximation, as stage69: pitch gain =
    // damper 0.08 + assist theta gain, floor gain = assist
    // alpha gain, pitch-rate gain = damper kq / 2, assist
    // limit as elevator_limit_rad. None is the measured
    // persist-gate form.
    for (label, id, pitch, rate, floor, limit) in [
        (
            "cg-persist-lim6kq035-approx-plan2",
            "autopilot-cg-persist-lim6kq035-v1",
            "0.38",
            "0.175",
            "6.0",
            "0.1047",
        ),
        (
            "cg-persist-theta04kq035-approx-plan2",
            "autopilot-cg-persist-theta04kq035-v1",
            "0.48",
            "0.175",
            "6.0",
            "0.15",
        ),
        (
            "cg-persist-theta035kq035-approx-plan2",
            "autopilot-cg-persist-theta035kq035-v1",
            "0.43",
            "0.175",
            "6.0",
            "0.15",
        ),
        (
            "cg-persist-kq03-approx-plan2",
            "autopilot-cg-persist-kq03-v1",
            "0.38",
            "0.15",
            "6.0",
            "0.15",
        ),
        (
            "cg-persist-alpha7kq035-approx-plan2",
            "autopilot-cg-persist-alpha7kq035-v1",
            "0.38",
            "0.175",
            "7.0",
            "0.15",
        ),
    ] {
        let text = stage70_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                ("\"floor_gain\": 6.0", &format!("\"floor_gain\": {floor}")),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-persist-lim6kq035-approx-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    // persistTau15Kq035 drops to the persistKq035
    // approximation priced at stage69 (tau has no field).
    eprintln!("cg-persist-tau15kq035: drops to stage69 persist-kq035 approximation");
}

#[test]
#[ignore = "stage70 measurement harness; run explicitly with --ignored --nocapture"]
fn stage70_cg_stage69b_slew() {
    for (label, id, pitch, rate, slew, limit) in [
        (
            "cg-slew15theta09-approx-plan2",
            "autopilot-cg-slew15theta09-v1",
            "0.98",
            "0.2",
            "0.2618",
            "0.15",
        ),
        (
            "cg-slew20theta10lim11-approx-plan2",
            "autopilot-cg-slew20theta10lim11-v1",
            "1.08",
            "0.2",
            "0.3491",
            "0.192",
        ),
        (
            "cg-slew20theta09kq035-approx-plan2",
            "autopilot-cg-slew20theta09kq035-v1",
            "0.98",
            "0.175",
            "0.3491",
            "0.15",
        ),
        (
            "cg-slew25theta09lim11-approx-plan2",
            "autopilot-cg-slew25theta09lim11-v1",
            "0.98",
            "0.2",
            "0.4363",
            "0.192",
        ),
        (
            "cg-slew20theta09lim11-approx-plan2",
            "autopilot-cg-slew20theta09lim11-v1",
            "0.98",
            "0.2",
            "0.3491",
            "0.192",
        ),
        (
            "cg-slew30theta09lim13-approx-plan2",
            "autopilot-cg-slew30theta09lim13-v1",
            "0.98",
            "0.2",
            "0.5236",
            "0.2269",
        ),
    ] {
        let text = stage70_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                ("\"floor_gain\": 6.0", "\"floor_gain\": 9.0"),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage70 measurement harness; run explicitly with --ignored --nocapture"]
fn stage70_spanwise_stage69e_a() {
    // A1 kpsi29375+atau0875 (deep successor candidate),
    // A2 kpsi300+atau0875, A3 kpsi3125+atau08125,
    // A4 kpsi29375+atau08125: adapt tau drops, transferable
    // subset is speed floor 9.0 m/s and heading gain kpsi.
    let mut a1 = String::new();
    for (label, id, heading) in [
        (
            "spanwise-kpsi29375atau0875-transfer-plan2",
            "autopilot-spanwise-kpsi29375atau0875-v1",
            "2.9375",
        ),
        (
            "spanwise-kpsi300atau0875-transfer-plan2",
            "autopilot-spanwise-kpsi300atau0875-v1",
            "3.0",
        ),
        (
            "spanwise-kpsi3125atau08125-transfer-plan2",
            "autopilot-spanwise-kpsi3125atau08125-v1",
            "3.125",
        ),
    ] {
        let text = stage70_variant(
            Stage61Kind::AutopilotSpanwiseVf91,
            "autopilot-spanwise-vf91-v1",
            id,
            &[
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
            ],
        );
        if a1.is_empty() {
            a1 = text.clone();
        }
        stage68_fly5(label, &text, false, true);
    }
    // A4 subset equals A1 apart from id (atau drops).
    let a4 = stage70_variant(
        Stage61Kind::AutopilotSpanwiseVf91,
        "autopilot-spanwise-vf91-v1",
        "autopilot-spanwise-kpsi29375atau08125-v1",
        &[
            ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
            ("\"heading_gain\": 2.75", "\"heading_gain\": 2.9375"),
        ],
    );
    assert_eq!(
        a4.replacen(
            "autopilot-spanwise-kpsi29375atau08125-v1",
            "autopilot-spanwise-kpsi29375atau0875-v1",
            1
        ),
        a1
    );
    eprintln!("spanwise-A4-stage69: byte-identical to A1 subset apart from id");
    stage68_fly5(
        "spanwise-kpsi29375atau0875-transfer-plan2",
        &a1,
        true,
        false,
    );
}

#[test]
#[ignore = "stage70 measurement harness; run explicitly with --ignored --nocapture"]
fn stage70_spanwise_stage69e_b() {
    // B2 balanced+atau0875 drops to balanced-c96; B3
    // balanced+kpsi3125+atau0875 drops to B1.
    stage65_byte_identical_apart_from_id(
        "balanced-atau0875-drop-plan2",
        Stage61Kind::AutopilotBalancedC96,
        "autopilot-balanced-c96-v1",
        "autopilot-balanced-atau0875-v1",
    );
    for (label, id, heading, tau) in [
        (
            "balanced-kpsi3125-transfer-plan2",
            "autopilot-balanced-kpsi3125-v1",
            "3.125",
            "0.25",
        ),
        (
            "balanced-rtau0125-transfer-plan2",
            "autopilot-balanced-rtau0125-v1",
            "2.75",
            "0.125",
        ),
    ] {
        let text = stage70_variant(
            Stage61Kind::AutopilotBalancedC96,
            "autopilot-balanced-c96-v1",
            id,
            &[
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
                (
                    "\"rudder_tau_seconds\": 0.25",
                    &format!("\"rudder_tau_seconds\": {tau}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    eprintln!("balanced-kpsi3125atau0875: drops to balanced-kpsi3125 subset");
}

#[test]
#[ignore = "stage70 measurement harness; run explicitly with --ignored --nocapture"]
fn stage70_gate_stage69c() {
    for id in [
        "autopilot-probe-amp0475trap00975eth41875-v1",
        "autopilot-probe-amp0478125trap009625eth41875-v1",
        "autopilot-probe-amp0478125trap00975eth415625-v1",
        "autopilot-probe-amp0478125trap00975ticks11eth41875-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "probe-drop-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            id,
        );
    }
    stage65_byte_identical_apart_from_id(
        "quiet-win16lag0105thr16875-drop-plan2",
        Stage61Kind::AutopilotQuietWin16,
        "autopilot-quiet-win16-v1",
        "autopilot-quiet-win16lag0105thr16875-v1",
    );
    for (label, kind, id, candidate_id, replacements) in [
        (
            "quiet-win15875lag011ticks14thr17-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15875lag011ticks14thr17-v1",
            vec![("\"window_seconds\": 1.6", "\"window_seconds\": 1.5875")],
        ),
        (
            "quiet-win159375lag011ticks14thr17-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks14thr17-v1",
            vec![("\"window_seconds\": 1.6", "\"window_seconds\": 1.59375")],
        ),
        (
            "quiet-ev01625win16lag01thr17-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-ev01625win16lag01thr17-v1",
            vec![(
                "\"evidence_floor_seconds\": 0.15",
                "\"evidence_floor_seconds\": 0.1625",
            )],
        ),
        (
            "distance-win199375lag0115ticks11thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag0115ticks11thr12875-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.99375")],
        ),
        (
            "distance-win19875lag01125ticks11thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win19875lag01125ticks11thr12875-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.9875")],
        ),
    ] {
        let text = stage70_variant(kind, id, candidate_id, &replacements);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "distance win199375lag01175ticks11thr13 / win19875lag0115ticks10thr13: \
         drop to the two window subsets above apart from id"
    );
}

#[test]
#[ignore = "stage70 measurement harness; run explicitly with --ignored --nocapture"]
fn stage70_crossdiv_stage69f() {
    // kpsi dose transplants: heading gain is the
    // transferable element; adaptEnd drops.
    for (label, kind, id, candidate_id, heading) in [
        (
            "distance-adaptend0875kpsi3125-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875kpsi3125-v1",
            "3.125",
        ),
        (
            "quiet-adaptend0875kpsi3125-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875kpsi3125-v1",
            "3.125",
        ),
        (
            "distance-adaptend0875kpsi065625-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875kpsi065625-v1",
            "0.65625",
        ),
        (
            "quiet-adaptend0875kpsi065625-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875kpsi065625-v1",
            "0.65625",
        ),
    ] {
        let text = stage70_variant(
            kind,
            id,
            candidate_id,
            &[(
                "\"heading_gain\": 1.0",
                &format!("\"heading_gain\": {heading}"),
            )],
        );
        stage68_fly5(label, &text, false, true);
    }
    // win16lag011ticks8 gate element on cg / distance
    // documents (quiet document already has window 1.6 s).
    for (label, kind, id, candidate_id, window) in [
        (
            "cg-win16lag011ticks8-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            "autopilot-cg-win16lag011ticks8-v1",
            "2.7",
        ),
        (
            "distance-win16lag011ticks8-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win16lag011ticks8-v1",
            "2.0",
        ),
        (
            "cg-win15875lag0105ticks14-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            "autopilot-cg-win15875lag0105ticks14-v1",
            "2.7",
        ),
        (
            "quiet-win15875lag0105ticks14-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15875lag0105ticks14-v1",
            "1.6",
        ),
    ] {
        let target = if label.contains("win15875") {
            "1.5875"
        } else {
            "1.6"
        };
        let text = stage70_variant(
            kind,
            id,
            candidate_id,
            &[(
                &format!("\"window_seconds\": {window}"),
                &format!("\"window_seconds\": {target}"),
            )],
        );
        stage68_fly5(label, &text, false, true);
    }
    // persist assist transplants onto the cg-robust
    // (gateT2) document, always-on approximation.
    for (label, id, pitch, rate) in [
        (
            "cgrob-persist-kq035-approx-plan2",
            "autopilot-cgrob-persist-kq035-v1",
            "0.38",
            "0.175",
        ),
        (
            "cgrob-persist-theta035-approx-plan2",
            "autopilot-cgrob-persist-theta035-v1",
            "0.43",
            "0.2",
        ),
    ] {
        let text = stage70_variant(
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win16lag011ticks8-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp0478125trap00975ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp0478125trap00975ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap009875ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap009875ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank0375adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank0375adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank05only-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank05only-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 71 D: re-fly all 20 bundled controllers and price
// the stage70 B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau, persist gate, q_dot lag,
// probe, kbank, estimator, deadband, early threshold,
// signature ticks) have no template item and are dropped;
// the transferable subset / always-on approximation is flown
// in both plans (FDI on/off) at seed 42, 5 weathers, pilot
// held at trim unless the monotone pilot CG schedule is
// stated.
macro_rules! stage71_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage71 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage71_controller_test!(stage71_all20_default_rate, Stage61Kind::DefaultRate, false);
stage71_controller_test!(stage71_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage71_controller_test!(stage71_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage71_controller_test!(
    stage71_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage71_controller_test!(
    stage71_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage71_controller_test!(stage71_all20_dob, Stage61Kind::AutopilotDob, false);
stage71_controller_test!(stage71_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage71_controller_test!(stage71_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage71_controller_test!(stage71_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage71_controller_test!(
    stage71_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage71_controller_test!(stage71_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage71_controller_test!(
    stage71_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage71_controller_test!(stage71_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage71_controller_test!(
    stage71_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage71_controller_test!(
    stage71_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage71_controller_test!(
    stage71_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage71_controller_test!(
    stage71_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage71_controller_test!(
    stage71_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage71_controller_test!(
    stage71_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage71_controller_test!(
    stage71_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage71_variant(
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
    extra: &[(&str, &str)],
) -> String {
    stage70_variant(kind, id, candidate_id, extra)
}

#[test]
#[ignore = "stage71 measurement harness; run explicitly with --ignored --nocapture"]
fn stage71_cg_stage70b_gate() {
    // Pure q_dot-lag doses drop to cg-var4 apart from id.
    for id in ["autopilot-cg-lag02525-v1", "autopilot-cg-lag02675-v1"] {
        stage65_byte_identical_apart_from_id(
            "cg-lag-dose-drop-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
        );
    }
    for (label, id, evidence, window, variance) in [
        (
            "cg-lag026ev01625win265-plan2",
            "autopilot-cg-lag026ev01625win265-v1",
            "0.1625",
            "2.65",
            "0.0004",
        ),
        (
            "cg-lag026ev01875win265var375-plan2",
            "autopilot-cg-lag026ev01875win265var375-v1",
            "0.1875",
            "2.65",
            "0.000375",
        ),
        (
            "cg-lag0255ev0175win26var375-plan2",
            "autopilot-cg-lag0255ev0175win26var375-v1",
            "0.175",
            "2.6",
            "0.000375",
        ),
    ] {
        let text = stage71_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                (
                    "\"evidence_floor_seconds\": 0.2",
                    &format!("\"evidence_floor_seconds\": {evidence}"),
                ),
                (
                    "\"window_seconds\": 2.7",
                    &format!("\"window_seconds\": {window}"),
                ),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    &format!("\"min_demand_variance_rad2\": {variance}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage71 measurement harness; run explicitly with --ignored --nocapture"]
fn stage71_cg_stage70b_persist() {
    // Always-on approximation, as stage70: pitch gain =
    // damper 0.08 + assist theta gain, floor gain = assist
    // alpha gain, pitch-rate gain = damper kq / 2, assist
    // limit as elevator_limit_rad. None is the measured
    // persist-gate form. persistLim6Theta035Kq035 is the
    // stage70 B adopted CG deep-specialized candidate.
    let mut adopted = String::new();
    for (label, id, pitch, rate, floor, limit, slew) in [
        (
            "cg-persist-lim6theta035kq035-approx-plan2",
            "autopilot-cg-persist-lim6theta035kq035-v1",
            "0.43",
            "0.175",
            "6.0",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim7theta035kq035-approx-plan2",
            "autopilot-cg-persist-lim7theta035kq035-v1",
            "0.43",
            "0.175",
            "6.0",
            "0.1222",
            "0.0349",
        ),
        (
            "cg-persist-lim6kq0375-approx-plan2",
            "autopilot-cg-persist-lim6kq0375-v1",
            "0.38",
            "0.1875",
            "6.0",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim6kq0325-approx-plan2",
            "autopilot-cg-persist-lim6kq0325-v1",
            "0.38",
            "0.1625",
            "6.0",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim65kq035-approx-plan2",
            "autopilot-cg-persist-lim65kq035-v1",
            "0.38",
            "0.175",
            "6.0",
            "0.1134",
            "0.0349",
        ),
        (
            "cg-persist-lim6alpha7kq035-approx-plan2",
            "autopilot-cg-persist-lim6alpha7kq035-v1",
            "0.38",
            "0.175",
            "7.0",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-lag026persist-lim65kq0375-approx-plan2",
            "autopilot-cg-lag026persist-lim65kq0375-v1",
            "0.38",
            "0.1875",
            "6.0",
            "0.1134",
            "0.0349",
        ),
        (
            "cg-persist-lim6kq035cmdslew30-approx-plan2",
            "autopilot-cg-persist-lim6kq035cmdslew30-v1",
            "0.38",
            "0.175",
            "6.0",
            "0.1047",
            "0.5236",
        ),
    ] {
        let text = stage71_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                ("\"floor_gain\": 6.0", &format!("\"floor_gain\": {floor}")),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        if adopted.is_empty() {
            adopted = text.clone();
        }
        stage68_fly5(label, &text, false, true);
        if label == "cg-persist-lim6theta035kq035-approx-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    // lag026PersistLim6Theta035Kq035 drops the q_dot lag and
    // equals the adopted approximation apart from id.
    let lag = stage71_variant(
        Stage61Kind::AutopilotCgVar4,
        "autopilot-cg-var4-v1",
        "autopilot-cg-lag026persist-lim6theta035kq035-v1",
        &[
            ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.43"),
            ("\"pitch_rate_gain\": 0.2", "\"pitch_rate_gain\": 0.175"),
            (
                "\"alpha_guard_enabled\": false",
                "\"alpha_guard_enabled\": true",
            ),
            (
                "\"elevator_limit_rad\": 0.15",
                "\"elevator_limit_rad\": 0.1047",
            ),
        ],
    );
    assert_eq!(
        lag.replacen(
            "autopilot-cg-lag026persist-lim6theta035kq035-v1",
            "autopilot-cg-persist-lim6theta035kq035-v1",
            1
        ),
        adopted
    );
    eprintln!(
        "cg-lag026persist-lim6theta035kq035 / persistLim6Tau15Kq035 / \
         lag026PersistLim6Kq035 / persistLim6Kq035Slew005: drop to the \
         persist approximations above (tau, lag, assist slew have no field)"
    );
}

#[test]
#[ignore = "stage71 measurement harness; run explicitly with --ignored --nocapture"]
fn stage71_spanwise_stage70e() {
    // A1 kpsi296875, A2 kpsi303125, A3 kpsi30625, A4/k300ref
    // kpsi300 (atau 0.9375/0.875 drops), B1 kpsi3125+rtau0125,
    // B2 est015 and B3 deadband002 (estimator/deadband drop to
    // the kpsi3125 subset), B4 cruise1005 (cruise offset
    // 0.75 -> 0.80 m/s on the vf90/kpsi3125 subset).
    for (label, id, heading, tau, cruise) in [
        (
            "spanwise-kpsi296875atau0875-transfer-plan2",
            "autopilot-spanwise-kpsi296875atau0875-v1",
            "2.96875",
            "0.1",
            "0.75",
        ),
        (
            "spanwise-kpsi303125atau0875-transfer-plan2",
            "autopilot-spanwise-kpsi303125atau0875-v1",
            "3.03125",
            "0.1",
            "0.75",
        ),
        (
            "spanwise-kpsi30625atau0875-transfer-plan2",
            "autopilot-spanwise-kpsi30625atau0875-v1",
            "3.0625",
            "0.1",
            "0.75",
        ),
        (
            "spanwise-kpsi300atau09375-transfer-plan2",
            "autopilot-spanwise-kpsi300atau09375-v1",
            "3.0",
            "0.1",
            "0.75",
        ),
        (
            "spanwise-kpsi3125rtau0125-transfer-plan2",
            "autopilot-spanwise-kpsi3125rtau0125-v1",
            "3.125",
            "0.125",
            "0.75",
        ),
        (
            "spanwise-kpsi3125cruise1005-transfer-plan2",
            "autopilot-spanwise-kpsi3125cruise1005-v1",
            "3.125",
            "0.1",
            "0.8",
        ),
    ] {
        let text = stage71_variant(
            Stage61Kind::AutopilotSpanwiseVf91,
            "autopilot-spanwise-vf91-v1",
            id,
            &[
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
                (
                    "\"rudder_tau_seconds\": 0.1",
                    &format!("\"rudder_tau_seconds\": {tau}"),
                ),
                (
                    "\"cruise_offset_mps\": 0.75",
                    &format!("\"cruise_offset_mps\": {cruise}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "spanwise-kpsi3125cruise1005-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "spanwise est015 / deadband002 / k300ref-atau0875: drop to the \
         kpsi3125 / kpsi300 subsets above apart from id"
    );
}

#[test]
#[ignore = "stage71 measurement harness; run explicitly with --ignored --nocapture"]
fn stage71_gate_stage70c() {
    for id in [
        "autopilot-probe-amp04796875trap00975eth41875-v1",
        "autopilot-probe-amp048125trap009625eth41875-v1",
        "autopilot-probe-amp048125trap00975eth4171875-v1",
        "autopilot-probe-amp04796875trap0096875eth4171875-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "probe-drop-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            id,
        );
    }
    for (label, kind, id, candidate_id, replacements) in [
        (
            "quiet-win159375lag011ticks13thr17-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks13thr17-v1",
            vec![("\"window_seconds\": 1.6", "\"window_seconds\": 1.59375")],
        ),
        (
            "quiet-ev014375win159375lag011ticks14thr17-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-ev014375win159375lag011ticks14thr17-v1",
            vec![
                ("\"window_seconds\": 1.6", "\"window_seconds\": 1.59375"),
                (
                    "\"evidence_floor_seconds\": 0.15",
                    "\"evidence_floor_seconds\": 0.14375",
                ),
            ],
        ),
        (
            "distance-win1990625lag011375ticks11thr128125-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win1990625lag011375ticks11thr128125-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.990625")],
        ),
        (
            "distance-win199375lag0115ticks9thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag0115ticks9thr12875-v1",
            vec![("\"window_seconds\": 2.0", "\"window_seconds\": 1.99375")],
        ),
    ] {
        let text = stage71_variant(kind, id, candidate_id, &replacements);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "quiet thr16875/thr17125 and distance thr12625 / lag011875thr13: \
         drop to the window subsets above apart from id"
    );
}

#[test]
#[ignore = "stage71 measurement harness; run explicitly with --ignored --nocapture"]
fn stage71_crossdiv_stage70f() {
    // persistLim on the cg-robust (gateT2) document, always-on
    // approximation: lim6 alone and full (kq035).
    for (label, id, rate) in [
        (
            "cgrob-persist-lim6-approx-plan2",
            "autopilot-cgrob-persist-lim6-v1",
            "0.2",
        ),
        (
            "cgrob-persist-lim6kq035-approx-plan2",
            "autopilot-cgrob-persist-lim6kq035-v1",
            "0.175",
        ),
    ] {
        let text = stage71_variant(
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.38"),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    "\"elevator_limit_rad\": 0.1047",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    // A1 adaptEnd transplants: heading gain is the
    // transferable element; adaptEnd drops.
    for (label, kind, id, candidate_id, heading) in [
        (
            "distance-adaptend0875kpsi29375-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875kpsi29375-v1",
            "2.9375",
        ),
        (
            "quiet-adaptend0875kpsi29375-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875kpsi29375-v1",
            "2.9375",
        ),
        (
            "distance-adaptend0875kpsi06409-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875kpsi06409-v1",
            "0.6409",
        ),
        (
            "quiet-adaptend0875kpsi06409-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875kpsi06409-v1",
            "0.6409",
        ),
    ] {
        let text = stage71_variant(
            kind,
            id,
            candidate_id,
            &[(
                "\"heading_gain\": 1.0",
                &format!("\"heading_gain\": {heading}"),
            )],
        );
        stage68_fly5(label, &text, false, true);
    }
    // win159375lag011ticks14 gate element on cg / distance /
    // quiet documents.
    for (label, kind, id, candidate_id, window) in [
        (
            "cg-win159375lag011ticks14-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            "autopilot-cg-win159375lag011ticks14-v1",
            "2.7",
        ),
        (
            "distance-win159375lag011ticks14-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win159375lag011ticks14-v1",
            "2.0",
        ),
        (
            "quiet-win159375lag011ticks14-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks14-v1",
            "1.6",
        ),
    ] {
        let text = stage71_variant(
            kind,
            id,
            candidate_id,
            &[(
                &format!("\"window_seconds\": {window}"),
                "\"window_seconds\": 1.59375",
            )],
        );
        stage68_fly5(label, &text, false, true);
    }
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp0478125trap00975ticks10eth415625-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp0478125trap00975ticks10eth415625-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap00975ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap00975ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank03125adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank03125adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank04375adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank04375adaptend0875-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 72 D: re-fly all 20 bundled controllers and price
// the stage71 B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau, adapt-kpsi/adapt-limit
// noise-end gains, persist gate, q_dot lag, probe, kbank,
// estimator, deadband, early threshold, signature ticks,
// gate-err condition) have no template item and are dropped;
// the transferable subset / always-on approximation is flown
// in both plans (FDI on/off) at seed 42, 5 weathers, pilot
// held at trim unless the monotone pilot CG schedule is
// stated. The controller operates the tail only; the pilot
// CG position is pilot-operated.
macro_rules! stage72_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage72 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage72_controller_test!(stage72_all20_default_rate, Stage61Kind::DefaultRate, false);
stage72_controller_test!(stage72_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage72_controller_test!(stage72_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage72_controller_test!(
    stage72_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage72_controller_test!(
    stage72_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage72_controller_test!(stage72_all20_dob, Stage61Kind::AutopilotDob, false);
stage72_controller_test!(stage72_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage72_controller_test!(stage72_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage72_controller_test!(stage72_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage72_controller_test!(
    stage72_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage72_controller_test!(stage72_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage72_controller_test!(
    stage72_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage72_controller_test!(stage72_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage72_controller_test!(
    stage72_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage72_controller_test!(
    stage72_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage72_controller_test!(
    stage72_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage72_controller_test!(
    stage72_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage72_controller_test!(
    stage72_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage72_controller_test!(
    stage72_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage72_controller_test!(
    stage72_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage72_variant(
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
    extra: &[(&str, &str)],
) -> String {
    stage70_variant(kind, id, candidate_id, extra)
}

#[test]
#[ignore = "stage72 measurement harness; run explicitly with --ignored --nocapture"]
fn stage72_cg_stage71b_gate() {
    // Pure q_dot-lag doses drop to cg-var4 apart from id.
    for id in ["autopilot-cg-lag02575-v1", "autopilot-cg-lag02625-v1"] {
        stage65_byte_identical_apart_from_id(
            "cg-lag-dose-drop-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
        );
    }
    for (label, id, evidence, window, variance) in [
        (
            "cg-lag026ev015win26-plan2",
            "autopilot-cg-lag026ev015win26-v1",
            "0.15",
            "2.6",
            "0.0004",
        ),
        (
            "cg-lag026ev01625win26var375-plan2",
            "autopilot-cg-lag026ev01625win26var375-v1",
            "0.1625",
            "2.6",
            "0.000375",
        ),
        (
            "cg-lag026ev0175win265-plan2",
            "autopilot-cg-lag026ev0175win265-v1",
            "0.175",
            "2.65",
            "0.0004",
        ),
        (
            "cg-lag026win2675-plan2",
            "autopilot-cg-lag026win2675-v1",
            "0.2",
            "2.675",
            "0.0004",
        ),
    ] {
        let text = stage72_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                (
                    "\"evidence_floor_seconds\": 0.2",
                    &format!("\"evidence_floor_seconds\": {evidence}"),
                ),
                (
                    "\"window_seconds\": 2.7",
                    &format!("\"window_seconds\": {window}"),
                ),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    &format!("\"min_demand_variance_rad2\": {variance}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage72 measurement harness; run explicitly with --ignored --nocapture"]
fn stage72_cg_stage71b_persist() {
    // Always-on approximation, as stage70/71: pitch gain =
    // damper 0.08 + assist theta gain, floor gain = assist
    // alpha gain, pitch-rate gain = damper kq / 2, assist
    // limit as elevator_limit_rad, assist cmd slew as
    // command_slew_rad_per_second. None is the measured
    // persist-gate form. persistLim6Theta0375Kq035 is the
    // stage71 B adopted CG deep-specialized candidate.
    let mut texts: Vec<(&str, String)> = Vec::new();
    for (label, id, pitch, rate, floor, limit, slew) in [
        (
            "cg-persist-lim6theta0375kq035-approx-plan2",
            "autopilot-cg-persist-lim6theta0375kq035-v1",
            "0.455",
            "0.175",
            "6.0",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim55theta035kq035-approx-plan2",
            "autopilot-cg-persist-lim55theta035kq035-v1",
            "0.43",
            "0.175",
            "6.0",
            "0.0960",
            "0.0349",
        ),
        (
            "cg-persist-lim6theta0325kq035-approx-plan2",
            "autopilot-cg-persist-lim6theta0325kq035-v1",
            "0.405",
            "0.175",
            "6.0",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim6theta035kq0375-approx-plan2",
            "autopilot-cg-persist-lim6theta035kq0375-v1",
            "0.43",
            "0.1875",
            "6.0",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim6alpha7theta035kq035-approx-plan2",
            "autopilot-cg-persist-lim6alpha7theta035kq035-v1",
            "0.43",
            "0.175",
            "7.0",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim6theta035kq035cmdslew15-approx-plan2",
            "autopilot-cg-persist-lim6theta035kq035cmdslew15-v1",
            "0.43",
            "0.175",
            "6.0",
            "0.1047",
            "0.2618",
        ),
        (
            "cg-persist-lim6theta035kq035cmdslew20-approx-plan2",
            "autopilot-cg-persist-lim6theta035kq035cmdslew20-v1",
            "0.43",
            "0.175",
            "6.0",
            "0.1047",
            "0.3491",
        ),
        (
            "cg-slew20theta10lim11gateerr006-approx-plan2",
            "autopilot-cg-slew20theta10lim11gateerr006-v1",
            "1.08",
            "0.175",
            "6.0",
            "0.1920",
            "0.3491",
        ),
        (
            "cg-slew15theta10lim11-approx-plan2",
            "autopilot-cg-slew15theta10lim11-v1",
            "1.08",
            "0.175",
            "6.0",
            "0.1920",
            "0.2618",
        ),
        (
            "cg-slew20theta08lim9-approx-plan2",
            "autopilot-cg-slew20theta08lim9-v1",
            "0.88",
            "0.175",
            "6.0",
            "0.1571",
            "0.3491",
        ),
    ] {
        let text = stage72_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                ("\"floor_gain\": 6.0", &format!("\"floor_gain\": {floor}")),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-persist-lim6theta0375kq035-approx-plan2" {
            stage68_fly5(label, &text, true, false);
        }
        texts.push((label, text));
    }
    // Dropped-element forms equal a flown approximation apart
    // from id: persistLim6Theta035Tau15Kq035 (tau drops),
    // persistLim6Theta035Kq035CmdSlew20GateErr006 (gate-err
    // drops), slew20theta10lim11 (gate-err absent).
    let theta035 = stage72_variant(
        Stage61Kind::AutopilotCgVar4,
        "autopilot-cg-var4-v1",
        "autopilot-cg-persist-lim6theta035tau15kq035-v1",
        &[
            ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.43"),
            ("\"pitch_rate_gain\": 0.2", "\"pitch_rate_gain\": 0.175"),
            (
                "\"alpha_guard_enabled\": false",
                "\"alpha_guard_enabled\": true",
            ),
            (
                "\"elevator_limit_rad\": 0.15",
                "\"elevator_limit_rad\": 0.1047",
            ),
        ],
    );
    eprintln!(
        "cg-persist-lim6theta035tau15kq035: tau drops; approx pitch \
         0.43/rate 0.175/limit 0.1047 (stage71 theta035 approx), \
         text {} bytes",
        theta035.len()
    );
    for (label, candidate_id, flown_label) in [
        (
            "cg-persist-lim6theta035kq035cmdslew20gateerr006-approx-plan2",
            "autopilot-cg-persist-lim6theta035kq035cmdslew20gateerr006-v1",
            "cg-persist-lim6theta035kq035cmdslew20-approx-plan2",
        ),
        (
            "cg-slew20theta10lim11-approx-plan2",
            "autopilot-cg-slew20theta10lim11-v1",
            "cg-slew20theta10lim11gateerr006-approx-plan2",
        ),
    ] {
        let flown = &texts
            .iter()
            .find(|(name, _)| *name == flown_label)
            .unwrap()
            .1;
        let flown_id = flown
            .split("\"controller_id\": \"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string();
        let candidate = flown.replacen(&flown_id, candidate_id, 1);
        assert_eq!(candidate.replacen(candidate_id, &flown_id, 1), *flown);
        let _decoded = crate::SelectedController::decode(candidate.into_bytes()).unwrap();
        eprintln!("{label}: byte-identical to {flown_label} apart from id");
    }
}

#[test]
#[ignore = "stage72 measurement harness; run explicitly with --ignored --nocapture"]
fn stage72_spanwise_stage71e() {
    // B4 k300+adapt-kpsi0.025: the noise-end adapt-kpsi gain
    // has no template item and drops; the transferable subset
    // is kpsi3.0 / cruise10.0 (offset 0.75) / vfloor9.0 on the
    // spanwise-vf91 document (atau0.875 also drops). B1
    // adapt-limit0.075, B2 adapt-limit0.045, B3
    // adapt-kpsi0.10 and the proposed adapt-kpsi0.0375 drop to
    // the same subset apart from id. A1-A4 cruise doses move
    // cruise_offset_mps (10.025 -> 0.775, 10.05 -> 0.80).
    let mut subset = String::new();
    for (label, id, heading, cruise) in [
        (
            "spanwise-k300adaptkpsi0025-transfer-plan2",
            "autopilot-spanwise-k300adaptkpsi0025-v1",
            "3.0",
            "0.75",
        ),
        (
            "spanwise-k300cruise10025-transfer-plan2",
            "autopilot-spanwise-k300cruise10025-v1",
            "3.0",
            "0.775",
        ),
        (
            "spanwise-k300cruise1005-transfer-plan2",
            "autopilot-spanwise-k300cruise1005-v1",
            "3.0",
            "0.8",
        ),
        (
            "spanwise-k29375cruise10025-transfer-plan2",
            "autopilot-spanwise-k29375cruise10025-v1",
            "2.9375",
            "0.775",
        ),
        (
            "spanwise-k29375cruise1005-transfer-plan2",
            "autopilot-spanwise-k29375cruise1005-v1",
            "2.9375",
            "0.8",
        ),
    ] {
        let text = stage72_variant(
            Stage61Kind::AutopilotSpanwiseVf91,
            "autopilot-spanwise-vf91-v1",
            id,
            &[
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
                (
                    "\"cruise_offset_mps\": 0.75",
                    &format!("\"cruise_offset_mps\": {cruise}"),
                ),
            ],
        );
        if subset.is_empty() {
            subset = text.clone();
        }
        stage68_fly5(label, &text, false, true);
        if label == "spanwise-k300adaptkpsi0025-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    for candidate_id in [
        "autopilot-spanwise-k300adaptlimit0075-v1",
        "autopilot-spanwise-k300adaptlimit0045-v1",
        "autopilot-spanwise-k300adaptkpsi010-v1",
        "autopilot-spanwise-k300adaptkpsi00375-v1",
    ] {
        assert_eq!(
            subset
                .replacen("autopilot-spanwise-k300adaptkpsi0025-v1", candidate_id, 1)
                .replacen(candidate_id, "autopilot-spanwise-k300adaptkpsi0025-v1", 1),
            subset
        );
        eprintln!(
            "spanwise {candidate_id}: noise-end element drops to the \
             k300 subset apart from id"
        );
    }
}

#[test]
#[ignore = "stage72 measurement harness; run explicitly with --ignored --nocapture"]
fn stage72_gate_stage71c() {
    // Probe doses have no template item (probe amplitude,
    // trap, early threshold, signature ticks) and drop to
    // cg-ticks8 apart from id.
    for id in [
        "autopilot-probe-amp0484375trap009625eth41875-v1",
        "autopilot-probe-amp048125trap0095eth4171875-v1",
        "autopilot-probe-amp048125trap00975eth41640625-v1",
        "autopilot-probe-amp048125trap009625eth4171875-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "probe-drop-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            id,
        );
    }
    // Gate doses: ticks and threshold drop; the window dose is
    // the transferable subset. Quiet ticks13thr16875 /
    // ticks12thr17 / ticks14thr16625 share window 1.59375;
    // distance ticks10 / ticks12 / thr125 / lag011 share
    // window 1.99375.
    for (label, kind, id, candidate_id, from, to) in [
        (
            "quiet-win159375lag011ticks13thr16875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks13thr16875-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win1596875lag011ticks14thr17-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win1596875lag011ticks14thr17-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.596875",
        ),
        (
            "distance-win199375lag0115ticks11thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag0115ticks11thr12875-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.99375",
        ),
    ] {
        let text = stage72_variant(kind, id, candidate_id, &[(from, to)]);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "quiet ticks12thr17 / ticks14thr16625 and distance ticks10 / \
         ticks12 / thr125 / lag011: drop to the window subsets above \
         apart from id"
    );
}

#[test]
#[ignore = "stage72 measurement harness; run explicitly with --ignored --nocapture"]
fn stage72_crossdiv_stage71f() {
    // P persistLimTheta on the cg-robust (gateT2) document,
    // always-on approximation: lim6 and lim7.
    for (label, id, limit) in [
        (
            "cgrob-persist-lim6theta035kq035-approx-plan2",
            "autopilot-cgrob-persist-lim6theta035kq035-v1",
            "0.1047",
        ),
        (
            "cgrob-persist-lim7theta035kq035-approx-plan2",
            "autopilot-cgrob-persist-lim7theta035kq035-v1",
            "0.1222",
        ),
    ] {
        let text = stage72_variant(
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.43"),
                ("\"pitch_rate_gain\": 0.2", "\"pitch_rate_gain\": 0.175"),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    // A A1-dose transplants: heading gain is the transferable
    // element; adaptEnd0875 drops. Parent kpsi0.6, +3.409%
    // is 0.62045 and +1.705% is 0.61023.
    for (label, kind, id, candidate_id, heading) in [
        (
            "distance-adaptend0875kpsi062045-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875kpsi062045-v1",
            "0.62045",
        ),
        (
            "distance-adaptend0875kpsi061023-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875kpsi061023-v1",
            "0.61023",
        ),
        (
            "quiet-adaptend0875kpsi062045-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875kpsi062045-v1",
            "0.62045",
        ),
        (
            "quiet-adaptend0875kpsi061023-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875kpsi061023-v1",
            "0.61023",
        ),
    ] {
        let text = stage72_variant(
            kind,
            id,
            candidate_id,
            &[(
                "\"heading_gain\": 1.0",
                &format!("\"heading_gain\": {heading}"),
            )],
        );
        stage68_fly5(label, &text, false, true);
    }
    // W win16 ticks13/11 on the cg-robust document: ticks and
    // threshold drop, window 1.59375 is the subset. The
    // distance/quiet subsets are flown in stage72_gate_stage71c.
    let text = stage72_variant(
        Stage61Kind::AutopilotCgGateT2,
        "autopilot-cg-gatet2-v1",
        "autopilot-cgrob-win159375lag011ticks13-v1",
        &[("\"window_seconds\": 2.0", "\"window_seconds\": 1.59375")],
    );
    stage68_fly5("cgrob-win159375lag011ticks13-plan2", &text, false, true);
    // R robust-probe and K kbank doses drop apart from id.
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap00975ticks10eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap00975ticks10eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap009625ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap009625ticks10eth41875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank025-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank025-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank05-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank05-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 73 D: re-fly all 20 bundled controllers and price
// the stage72 B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau, adapt-kpsi/adapt-limit
// noise-end gains, persist gate, q_dot lag, probe, kbank,
// estimator, deadband, early threshold, signature ticks,
// gate-err/gate-assist conditions) have no template item and
// are dropped; the transferable subset / always-on
// approximation is flown in both plans (FDI on/off) at seed
// 42, 5 weathers, pilot held at trim unless the monotone
// pilot CG schedule is stated. The controller operates the
// tail only; the pilot CG position is pilot-operated.
macro_rules! stage73_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage73 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage73_controller_test!(stage73_all20_default_rate, Stage61Kind::DefaultRate, false);
stage73_controller_test!(stage73_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage73_controller_test!(stage73_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage73_controller_test!(
    stage73_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage73_controller_test!(
    stage73_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage73_controller_test!(stage73_all20_dob, Stage61Kind::AutopilotDob, false);
stage73_controller_test!(stage73_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage73_controller_test!(stage73_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage73_controller_test!(stage73_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage73_controller_test!(
    stage73_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage73_controller_test!(stage73_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage73_controller_test!(
    stage73_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage73_controller_test!(stage73_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage73_controller_test!(
    stage73_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage73_controller_test!(
    stage73_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage73_controller_test!(
    stage73_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage73_controller_test!(
    stage73_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage73_controller_test!(
    stage73_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage73_controller_test!(
    stage73_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage73_controller_test!(
    stage73_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage73_variant(
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
    extra: &[(&str, &str)],
) -> String {
    stage70_variant(kind, id, candidate_id, extra)
}

#[test]
#[ignore = "stage73 measurement harness; run explicitly with --ignored --nocapture"]
fn stage73_cg_stage72b_gate() {
    // Pure q_dot-lag doses drop to cg-var4 apart from id.
    for id in ["autopilot-cg-lag02625-v1", "autopilot-cg-lag025875-v1"] {
        stage65_byte_identical_apart_from_id(
            "cg-lag-dose-drop-plan2",
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
        );
    }
    for (label, id, evidence, window, variance) in [
        (
            "cg-lag026ev0125win255-plan2",
            "autopilot-cg-lag026ev0125win255-v1",
            "0.125",
            "2.55",
            "0.0004",
        ),
        (
            "cg-lag026win2675-plan2",
            "autopilot-cg-lag026win2675-v1",
            "0.2",
            "2.675",
            "0.0004",
        ),
        (
            "cg-lag026ev01625win26var375-plan2",
            "autopilot-cg-lag026ev01625win26var375-v1",
            "0.1625",
            "2.6",
            "0.000375",
        ),
        (
            "cg-lag026ev0175win265-plan2",
            "autopilot-cg-lag026ev0175win265-v1",
            "0.175",
            "2.65",
            "0.0004",
        ),
    ] {
        let text = stage73_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                (
                    "\"evidence_floor_seconds\": 0.2",
                    &format!("\"evidence_floor_seconds\": {evidence}"),
                ),
                (
                    "\"window_seconds\": 2.7",
                    &format!("\"window_seconds\": {window}"),
                ),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    &format!("\"min_demand_variance_rad2\": {variance}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
}

#[test]
#[ignore = "stage73 measurement harness; run explicitly with --ignored --nocapture"]
fn stage73_cg_stage72b_persist() {
    // Always-on approximation, as stage70-72: pitch gain =
    // damper 0.08 + assist theta gain, floor gain = assist
    // alpha gain 6, pitch-rate gain = damper kq / 2, assist
    // limit as elevator_limit_rad, assist cmd slew as
    // command_slew_rad_per_second. Gate-err/gate-assist
    // conditions drop. None is the measured persist-gate
    // form. persistLim6Theta0375Kq0375 and
    // persistLim55Theta0375Kq035 are the stage72 B Q1 tops;
    // persistTheta0375CmdSlew20GateErr004 and
    // slew20theta10lim11GateBoth0404 are the Q3 tops.
    for (label, id, pitch, rate, limit, slew) in [
        (
            "cg-persist-lim6theta0375kq0375-approx-plan2",
            "autopilot-cg-persist-lim6theta0375kq0375-v1",
            "0.455",
            "0.1875",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim55theta0375kq035-approx-plan2",
            "autopilot-cg-persist-lim55theta0375kq035-v1",
            "0.455",
            "0.175",
            "0.0960",
            "0.0349",
        ),
        (
            "cg-persist-lim6theta03625kq035-approx-plan2",
            "autopilot-cg-persist-lim6theta03625kq035-v1",
            "0.4425",
            "0.175",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim6theta04kq035-approx-plan2",
            "autopilot-cg-persist-lim6theta04kq035-v1",
            "0.48",
            "0.175",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-lim65theta0375kq035-approx-plan2",
            "autopilot-cg-persist-lim65theta0375kq035-v1",
            "0.455",
            "0.175",
            "0.1134",
            "0.0349",
        ),
        (
            "cg-persist-lim6theta0375kq0325-approx-plan2",
            "autopilot-cg-persist-lim6theta0375kq0325-v1",
            "0.455",
            "0.1625",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-theta0375cmdslew20gateerr004-approx-plan2",
            "autopilot-cg-persist-theta0375cmdslew20gateerr004-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.3491",
        ),
        (
            "cg-persist-theta0375cmdslew20gateassist005-approx-plan2",
            "autopilot-cg-persist-theta0375cmdslew20gateassist005-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.3491",
        ),
        (
            "cg-persist-theta0375cmdslew15gateboth0606-approx-plan2",
            "autopilot-cg-persist-theta0375cmdslew15gateboth0606-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.2618",
        ),
        (
            "cg-slew20theta10lim11gateboth0404-approx-plan2",
            "autopilot-cg-slew20theta10lim11gateboth0404-v1",
            "1.08",
            "0.175",
            "0.1920",
            "0.3491",
        ),
        (
            "cg-slew20theta10lim11gateassist006-approx-plan2",
            "autopilot-cg-slew20theta10lim11gateassist006-v1",
            "1.08",
            "0.175",
            "0.1920",
            "0.3491",
        ),
        (
            "cg-slew17theta10lim11gateerr004-approx-plan2",
            "autopilot-cg-slew17theta10lim11gateerr004-v1",
            "1.08",
            "0.175",
            "0.1920",
            "0.2967",
        ),
    ] {
        let text = stage73_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-persist-lim6theta0375kq0375-approx-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
}

#[test]
#[ignore = "stage73 measurement harness; run explicitly with --ignored --nocapture"]
fn stage73_spanwise_stage72e() {
    // B1 bal+adapt-kpsi0.025 is the stage72 E adopted
    // balanced successor; the noise-end adapt-kpsi gain has
    // no template item and drops to balanced-c96 apart from
    // id. B4 bal+k29375+adapt-kpsi0.025 and B2 bal+kpsi2.9375
    // share the heading-gain subset on balanced-c96; B3
    // bal+cruise9.7 moves cruise_offset_mps 0.35 -> 0.45.
    stage65_byte_identical_apart_from_id(
        "balanced-adaptkpsi0025-drop-plan2",
        Stage61Kind::AutopilotBalancedC96,
        "autopilot-balanced-c96-v1",
        "autopilot-balanced-adaptkpsi0025-v1",
    );
    for (label, id, heading, cruise) in [
        (
            "balanced-k29375adaptkpsi0025-transfer-plan2",
            "autopilot-balanced-k29375adaptkpsi0025-v1",
            "2.9375",
            "0.35",
        ),
        (
            "balanced-cruise97-transfer-plan2",
            "autopilot-balanced-cruise97-v1",
            "2.75",
            "0.45",
        ),
    ] {
        let text = stage73_variant(
            Stage61Kind::AutopilotBalancedC96,
            "autopilot-balanced-c96-v1",
            id,
            &[
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
                (
                    "\"cruise_offset_mps\": 0.35",
                    &format!("\"cruise_offset_mps\": {cruise}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "balanced-k29375adaptkpsi0025-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!("balanced B2 kpsi2.9375: same heading subset as B4 apart from id");
    // A1-A5 adapt-kpsi doses on the deep chassis drop to the
    // k300 / k29375 subsets (cruise10.0 offset 0.75, vfloor
    // 9.0, atau0.875 drops) on spanwise-vf91.
    for (label, id, heading) in [
        (
            "spanwise-k300adaptkpsi00375-transfer-plan2",
            "autopilot-spanwise-k300adaptkpsi00375-v1",
            "3.0",
        ),
        (
            "spanwise-k29375adaptkpsi0025-transfer-plan2",
            "autopilot-spanwise-k29375adaptkpsi0025-v1",
            "2.9375",
        ),
    ] {
        let text = stage73_variant(
            Stage61Kind::AutopilotSpanwiseVf91,
            "autopilot-spanwise-vf91-v1",
            id,
            &[
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "spanwise-k300adaptkpsi00375-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "spanwise A2 akpsi0.01875 / A3 akpsi0.0125 drop to the k300 \
         subset, A5 k29375+akpsi0.0375 to the k29375 subset, apart from id"
    );
}

#[test]
#[ignore = "stage73 measurement harness; run explicitly with --ignored --nocapture"]
fn stage73_gate_stage72c() {
    // Probe doses have no template item (probe amplitude,
    // trap, early threshold, signature ticks) and drop to
    // cg-ticks8 apart from id.
    for id in [
        "autopilot-probe-amp048125trap00975eth415625-v1",
        "autopilot-probe-amp048125trap009375eth4171875-v1",
        "autopilot-probe-amp04796875trap009625eth4171875-v1",
        "autopilot-probe-amp04828125trap009625eth41875-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "probe-drop-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            id,
        );
    }
    // Gate doses: ticks and threshold drop; the window dose is
    // the transferable subset.
    for (label, kind, id, candidate_id, from, to) in [
        (
            "quiet-win159375lag011ticks12thr16875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks12thr16875-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win15953125lag011ticks14thr17-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15953125lag011ticks14thr17-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.5953125",
        ),
        (
            "distance-win199375lag0115ticks10thr125-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag0115ticks10thr125-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.99375",
        ),
        (
            "distance-win1996875lag0115ticks11thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win1996875lag0115ticks11thr12875-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.996875",
        ),
    ] {
        let text = stage73_variant(kind, id, candidate_id, &[(from, to)]);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "quiet ticks13thr16625 / ticks14thr165 share window 1.59375; \
         distance ticks12thr125 / thr12125 share window 1.99375"
    );
}

#[test]
#[ignore = "stage73 measurement harness; run explicitly with --ignored --nocapture"]
fn stage73_crossdiv_stage72f() {
    // P persistLimTheta0375/04 on the cg-robust (gateT2)
    // document, always-on approximation (screen-rejected in
    // the analyzer, priced here in both plans).
    for (label, id, pitch) in [
        (
            "cgrob-persist-lim6theta0375kq035-approx-plan2",
            "autopilot-cgrob-persist-lim6theta0375kq035-v1",
            "0.455",
        ),
        (
            "cgrob-persist-lim6theta04kq035-approx-plan2",
            "autopilot-cgrob-persist-lim6theta04kq035-v1",
            "0.48",
        ),
    ] {
        let text = stage73_variant(
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                ("\"pitch_rate_gain\": 0.2", "\"pitch_rate_gain\": 0.175"),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    "\"elevator_limit_rad\": 0.1047",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    // W win16 ticks9/12 subsets on cg-robust / distance /
    // quiet documents: ticks and threshold drop, window
    // 1.59375 is the subset.
    for (label, kind, id, candidate_id, from) in [
        (
            "cgrob-win159375lag011ticks9-plan2",
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            "autopilot-cgrob-win159375lag011ticks9-v1",
            "\"window_seconds\": 2.0",
        ),
        (
            "distance-win159375lag011ticks9-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win159375lag011ticks9-v1",
            "\"window_seconds\": 2.0",
        ),
        (
            "quiet-win159375lag011ticks9-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks9-v1",
            "\"window_seconds\": 1.6",
        ),
    ] {
        let text = stage73_variant(
            kind,
            id,
            candidate_id,
            &[(from, "\"window_seconds\": 1.59375")],
        );
        stage68_fly5(label, &text, false, true);
    }
    eprintln!("ticks12 shares the window 1.59375 subset on all three documents");
    // E adapt-kpsi doses, R robust-probe and K kbank doses
    // drop apart from id on distance / quiet documents.
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875akpsi0025-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875akpsi0025-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875akpsi00375-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875akpsi00375-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap00975ticks10eth41640625-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap00975ticks10eth41640625-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap0095ticks10eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap0095ticks10eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank0125-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank0125-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank01875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank01875-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 74 D: re-fly all 20 bundled controllers and price
// the stage73 B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau, adapt-kpsi/adapt-limit
// noise-end gains, persist gate, q_dot lag, probe, kbank,
// estimator, deadband, early threshold, signature ticks,
// gate-err/gate-assist conditions) have no template item and
// are dropped; the transferable subset / always-on
// approximation is flown in both plans (FDI on/off) at seed
// 42, 5 weathers, pilot held at trim unless the monotone
// pilot CG schedule is stated. The controller operates the
// tail only; the pilot CG position is pilot-operated.
macro_rules! stage74_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage74 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage74_controller_test!(stage74_all20_default_rate, Stage61Kind::DefaultRate, false);
stage74_controller_test!(stage74_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage74_controller_test!(stage74_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage74_controller_test!(
    stage74_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage74_controller_test!(
    stage74_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage74_controller_test!(stage74_all20_dob, Stage61Kind::AutopilotDob, false);
stage74_controller_test!(stage74_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage74_controller_test!(stage74_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage74_controller_test!(stage74_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage74_controller_test!(
    stage74_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage74_controller_test!(stage74_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage74_controller_test!(
    stage74_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage74_controller_test!(stage74_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage74_controller_test!(
    stage74_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage74_controller_test!(
    stage74_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage74_controller_test!(
    stage74_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage74_controller_test!(
    stage74_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage74_controller_test!(
    stage74_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage74_controller_test!(
    stage74_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage74_controller_test!(
    stage74_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage74_variant(
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
    extra: &[(&str, &str)],
) -> String {
    stage70_variant(kind, id, candidate_id, extra)
}

#[test]
#[ignore = "stage74 measurement harness; run explicitly with --ignored --nocapture"]
fn stage74_cg_stage73b() {
    // Gate doses: q_dot lag drops; evidence/window/variance
    // are the transferable subset on cg-var4.
    for (label, id, evidence, window, variance) in [
        (
            "cg-lag026ev0125win26var35-plan2",
            "autopilot-cg-lag026ev0125win26var35-v1",
            "0.125",
            "2.6",
            "0.00035",
        ),
        (
            "cg-lag026win26875-plan2",
            "autopilot-cg-lag026win26875-v1",
            "0.2",
            "2.6875",
            "0.0004",
        ),
    ] {
        let text = stage74_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                (
                    "\"evidence_floor_seconds\": 0.2",
                    &format!("\"evidence_floor_seconds\": {evidence}"),
                ),
                (
                    "\"window_seconds\": 2.7",
                    &format!("\"window_seconds\": {window}"),
                ),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    &format!("\"min_demand_variance_rad2\": {variance}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    // Always-on persist approximation, as stage70-73: pitch
    // gain = damper 0.08 + assist theta gain, floor gain =
    // assist alpha gain 6, pitch-rate gain = damper kq / 2,
    // assist limit as elevator_limit_rad, assist cmd slew as
    // command_slew_rad_per_second. Persist gate, tau, thr and
    // gate-err conditions drop. None is the measured form.
    // persistTheta0375Tau08 (Q1B top) drops tau and shares
    // the persistLim6Theta0375Kq035 approximation;
    // persistTheta0375Kq04 is the Q1A top;
    // persistTheta0375CmdSlew20GateErr008 is the Q3A top;
    // slew20theta10lim11Kq035 is the Q3B top;
    // persistTheta04Kq0375 is a screen-only Q1A dose.
    for (label, id, pitch, rate, limit, slew) in [
        (
            "cg-persist-theta0375tau08-approx-plan2",
            "autopilot-cg-persist-theta0375tau08-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-theta0375kq04-approx-plan2",
            "autopilot-cg-persist-theta0375kq04-v1",
            "0.455",
            "0.2",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-theta04kq0375-approx-plan2",
            "autopilot-cg-persist-theta04kq0375-v1",
            "0.48",
            "0.1875",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-theta0375cmdslew20gateerr008-approx-plan2",
            "autopilot-cg-persist-theta0375cmdslew20gateerr008-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.3491",
        ),
        (
            "cg-slew20theta10lim11kq035-approx-plan2",
            "autopilot-cg-slew20theta10lim11kq035-v1",
            "1.08",
            "0.175",
            "0.1920",
            "0.3491",
        ),
    ] {
        let text = stage74_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-persist-theta0375tau08-approx-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "screen-only persistTheta0425Kq035 / Thr001 / Alpha65 and \
         lag026ev015win2625var375 / lag026125 share the subsets above apart from id"
    );
}

#[test]
#[ignore = "stage74 measurement harness; run explicitly with --ignored --nocapture"]
fn stage74_gate_stage73c() {
    // Probe doses have no template item (probe amplitude,
    // trap, early threshold, signature ticks) and drop to
    // cg-ticks8 apart from id.
    for id in [
        "autopilot-probe-amp048125trap009625eth41640625-v1",
        "autopilot-probe-amp04796875trap009625eth41640625-v1",
        "autopilot-probe-amp04828125trap009625eth4171875-v1",
        "autopilot-probe-amp048125trap0096875eth4171875-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "probe-drop-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            id,
        );
    }
    // Gate doses: ticks, threshold and q_dot lag drop; the
    // window dose is the transferable subset.
    for (label, kind, id, candidate_id, from, to) in [
        (
            "quiet-win159375lag011ticks11thr16875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks11thr16875-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win15953125lag011ticks12thr16875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15953125lag011ticks12thr16875-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.5953125",
        ),
        (
            "distance-win199375lag0115ticks11thr13125-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag0115ticks11thr13125-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.99375",
        ),
        (
            "distance-win1996875lag0115ticks11thr125-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win1996875lag0115ticks11thr125-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.996875",
        ),
    ] {
        let text = stage74_variant(kind, id, candidate_id, &[(from, to)]);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "quiet ticks11thr16625 / ticks12thr16625 share window 1.59375; \
         distance ticks10thr13125 shares window 1.99375, \
         win199375lag01125ticks11thr125 shares window 1.99375"
    );
}

#[test]
#[ignore = "stage74 measurement harness; run explicitly with --ignored --nocapture"]
fn stage74_spanwise_stage73e() {
    // B1 bal+adapt-kpsi0.0125 and B2 bal+adapt-kpsi0.01875:
    // the noise-end adapt-kpsi gain has no template item and
    // drops to balanced-c96 apart from id.
    for id in [
        "autopilot-balanced-adaptkpsi00125-v1",
        "autopilot-balanced-adaptkpsi001875-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "balanced-adaptkpsi-drop-plan2",
            Stage61Kind::AutopilotBalancedC96,
            "autopilot-balanced-c96-v1",
            id,
        );
    }
    // B3/B4 bal+k28125+adapt-kpsi doses share the heading
    // subset; B5 bal+cruise9.65+adapt-kpsi0.025 moves
    // cruise_offset_mps 0.35 -> 0.40.
    for (label, id, heading, cruise) in [
        (
            "balanced-k28125adaptkpsi0025-transfer-plan2",
            "autopilot-balanced-k28125adaptkpsi0025-v1",
            "2.8125",
            "0.35",
        ),
        (
            "balanced-cruise965adaptkpsi0025-transfer-plan2",
            "autopilot-balanced-cruise965adaptkpsi0025-v1",
            "2.75",
            "0.40",
        ),
    ] {
        let text = stage74_variant(
            Stage61Kind::AutopilotBalancedC96,
            "autopilot-balanced-c96-v1",
            id,
            &[
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
                (
                    "\"cruise_offset_mps\": 0.35",
                    &format!("\"cruise_offset_mps\": {cruise}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "balanced-cruise965adaptkpsi0025-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!("balanced B4 k28125+akpsi0.0125 shares the B3 heading subset apart from id");
    // A1-A5 deep doses drop adapt-kpsi/atau to the heading
    // subsets (cruise10.0 offset 0.75, vfloor 9.0) on
    // spanwise-vf91: A1/A2 k3125, A3/A5 k300, A4 k29375.
    for (label, id, heading) in [
        (
            "spanwise-k3125adaptkpsi0025-transfer-plan2",
            "autopilot-spanwise-k3125adaptkpsi0025-v1",
            "3.125",
        ),
        (
            "spanwise-k300adaptkpsi004375-transfer-plan2",
            "autopilot-spanwise-k300adaptkpsi004375-v1",
            "3.0",
        ),
        (
            "spanwise-k29375adaptkpsi004375-transfer-plan2",
            "autopilot-spanwise-k29375adaptkpsi004375-v1",
            "2.9375",
        ),
    ] {
        let text = stage74_variant(
            Stage61Kind::AutopilotSpanwiseVf91,
            "autopilot-spanwise-vf91-v1",
            id,
            &[
                ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "spanwise-k3125adaptkpsi0025-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "spanwise A2 k3125+akpsi0.0375 shares the k3125 subset, \
         A5 k300+akpsi0.025+atau0.75 shares the k300 subset, apart from id"
    );
}

#[test]
#[ignore = "stage74 measurement harness; run explicitly with --ignored --nocapture"]
fn stage74_crossdiv_stage73f() {
    // P persist kq/lim doses on the cg-robust (gateT2)
    // document, always-on approximation (screen-rejected in
    // the analyzer, priced here in both plans).
    for (label, id, rate, limit) in [
        (
            "cgrob-persist-theta0375lim6kq0375-approx-plan2",
            "autopilot-cgrob-persist-theta0375lim6kq0375-v1",
            "0.1875",
            "0.1047",
        ),
        (
            "cgrob-persist-theta0375lim55kq035-approx-plan2",
            "autopilot-cgrob-persist-theta0375lim55kq035-v1",
            "0.175",
            "0.0960",
        ),
    ] {
        let text = stage74_variant(
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.455"),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    // W win16 ticks10 subsets on cg-robust / distance /
    // quiet documents: ticks and threshold drop, window
    // 1.59375 (win159375) and 1.5953125 (win midpoint) are
    // the subsets.
    for (label, kind, id, candidate_id, from, to) in [
        (
            "cgrob-win159375lag011ticks10-plan2",
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            "autopilot-cgrob-win159375lag011ticks10-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.59375",
        ),
        (
            "distance-win159375lag011ticks10-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win159375lag011ticks10-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win159375lag011ticks10-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks10-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win15953125lag011ticks10-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15953125lag011ticks10-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.5953125",
        ),
    ] {
        let text = stage74_variant(kind, id, candidate_id, &[(from, to)]);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!("win midpoint shares the 1.5953125 subset on cgrob/distance documents");
    // E adapt-kpsi low doses, R robust-probe, X stacking
    // (adapt-kpsi/kbank + probe) drop apart from id on
    // distance / quiet documents.
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875akpsi00125-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875akpsi00125-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875akpsi001875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875akpsi001875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp04796875trap009625ticks10eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap00975ticks10eth415625-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-stack-akpsi0025probe-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-stack-akpsi0025probe-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-stack-kbank0125probe-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-stack-kbank0125probe-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 75 D: re-fly all 20 bundled controllers and price
// the stage74 B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau/limit, adapt-kpsi
// noise-end gain, persist gate/tau/thr, q_dot lag, probe,
// kbank, estimator, deadband, early threshold, signature
// ticks, gate-err conditions) have no template item and are
// dropped; the transferable subset / always-on approximation
// is flown in both plans (FDI on/off) at seed 42, 5
// weathers, pilot held at trim unless the monotone pilot CG
// schedule is stated. The controller operates the tail only;
// the pilot CG position is pilot-operated.
macro_rules! stage75_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage75 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage75_controller_test!(stage75_all20_default_rate, Stage61Kind::DefaultRate, false);
stage75_controller_test!(stage75_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage75_controller_test!(stage75_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage75_controller_test!(
    stage75_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage75_controller_test!(
    stage75_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage75_controller_test!(stage75_all20_dob, Stage61Kind::AutopilotDob, false);
stage75_controller_test!(stage75_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage75_controller_test!(stage75_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage75_controller_test!(stage75_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage75_controller_test!(
    stage75_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage75_controller_test!(stage75_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage75_controller_test!(
    stage75_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage75_controller_test!(stage75_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage75_controller_test!(
    stage75_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage75_controller_test!(
    stage75_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage75_controller_test!(
    stage75_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage75_controller_test!(
    stage75_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage75_controller_test!(
    stage75_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage75_controller_test!(
    stage75_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage75_controller_test!(
    stage75_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage75_variant(
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
    extra: &[(&str, &str)],
) -> String {
    stage70_variant(kind, id, candidate_id, extra)
}

#[test]
#[ignore = "stage75 measurement harness; run explicitly with --ignored --nocapture"]
fn stage75_cg_stage74b() {
    // lag026ev015win27var375: q_dot lag drops; evidence/
    // window/variance are the transferable subset on cg-var4.
    // lag02575 drops to cg-var4 apart from id.
    stage65_byte_identical_apart_from_id(
        "cg-lag02575-drop-plan2",
        Stage61Kind::AutopilotCgVar4,
        "autopilot-cg-var4-v1",
        "autopilot-cg-lag02575-v1",
    );
    let text = stage75_variant(
        Stage61Kind::AutopilotCgVar4,
        "autopilot-cg-var4-v1",
        "autopilot-cg-lag026ev015win27var375-v1",
        &[
            (
                "\"evidence_floor_seconds\": 0.2",
                "\"evidence_floor_seconds\": 0.15",
            ),
            (
                "\"min_demand_variance_rad2\": 0.0004",
                "\"min_demand_variance_rad2\": 0.000375",
            ),
        ],
    );
    stage68_fly5("cg-lag026ev015win27var375-plan2", &text, false, true);
    // Always-on persist approximation, as stage70-74: pitch
    // gain = damper 0.08 + assist theta gain, floor gain =
    // assist alpha gain 6, pitch-rate gain = damper kq / 2,
    // assist limit as elevator_limit_rad, assist cmd slew as
    // command_slew_rad_per_second. Persist gate, tau, thr and
    // gate-err conditions drop. None is the measured form.
    // persistTheta0375Tau08Thr001 is the stage74 B adopted
    // deep candidate; persistTheta0375Tau08Kq0375 is Q1A top;
    // persistTau08CmdSlew08GateErr002 is Q3B top (cmd slew
    // 8 deg/s = 0.1396 rad/s); slew20theta10lim11Kq0325 is
    // Q3A top / exchange candidate.
    for (label, id, pitch, rate, limit, slew) in [
        (
            "cg-persist-theta0375tau08thr001-approx-plan2",
            "autopilot-cg-persist-theta0375tau08thr001-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-theta0375tau08kq0375-approx-plan2",
            "autopilot-cg-persist-theta0375tau08kq0375-v1",
            "0.455",
            "0.1875",
            "0.1047",
            "0.0349",
        ),
        (
            "cg-persist-tau08cmdslew08gateerr002-approx-plan2",
            "autopilot-cg-persist-tau08cmdslew08gateerr002-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.1396",
        ),
        (
            "cg-slew20theta10lim11kq0325-approx-plan2",
            "autopilot-cg-slew20theta10lim11kq0325-v1",
            "1.08",
            "0.1625",
            "0.1920",
            "0.3491",
        ),
    ] {
        let text = stage75_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-persist-theta0375tau08thr001-approx-plan2"
            || label == "cg-slew20theta10lim11kq0325-approx-plan2"
        {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "screen-only tau07/tau09/alpha65tau08/lim55tau08 share the theta0375 subset; \
         lag026ev0175win265var375/win27125 share gate subsets; \
         slew20theta095/lim105 and cmdSlew10/12 share approx subsets above apart from id"
    );
}

#[test]
#[ignore = "stage75 measurement harness; run explicitly with --ignored --nocapture"]
fn stage75_gate_stage74c() {
    // Robust probe doses have no template item (probe
    // amplitude, trap, early threshold, signature ticks) and
    // drop to cg-ticks8 apart from id. Distance ticks10thr12875
    // has no window dose and drops to distance apart from id.
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            "autopilot-probe-amp048125trap0096875eth41640625-v1",
        ),
        (
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            "autopilot-probe-amp048125trap009625eth41796875-v1",
        ),
        (
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            "autopilot-probe-amp04828125trap0096875eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            "autopilot-probe-amp048125trap0095625eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win20ticks10thr12875-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("gate-probe-drop-plan2", kind, id, candidate_id);
    }
    // Gate doses: ticks, threshold and q_dot lag drop; the
    // window dose is the transferable subset.
    for (label, kind, id, candidate_id, from, to) in [
        (
            "quiet-win159375lag011ticks11thr17-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks11thr17-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win15953125lag011ticks11thr16875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win15953125lag011ticks11thr16875-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.5953125",
        ),
        (
            "quiet-win159375lag011ticks10thr16875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks10thr16875-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "distance-win1996875thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win1996875thr12875-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.996875",
        ),
        (
            "distance-win199375lag0115ticks11thr134375-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag0115ticks11thr134375-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.99375",
        ),
        (
            "distance-win1990625lag0115ticks11thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win1990625lag0115ticks11thr12875-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.990625",
        ),
    ] {
        let text = stage75_variant(kind, id, candidate_id, &[(from, to)]);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "quiet lag01125ticks11thr16875 shares window 1.59375; \
         distance ticks9thr13125/lag011875thr12875 share window subsets above"
    );
}

#[test]
#[ignore = "stage75 measurement harness; run explicitly with --ignored --nocapture"]
fn stage75_spanwise_stage74e() {
    // Balanced cruise doses: cruise9.6 is cruise_offset
    // 0.35 on balanced-c96, so 9.625/9.6375/9.65 are offsets
    // 0.375/0.3875/0.40. adapt-kpsi doses drop, so B1/B4
    // share the 9.625 subset and B3 shares the stage74
    // cruise9.65 subset. B5 vfloor9.4 is priced both as
    // cruise-only (stage74 subset) and cruise+speed_floor.
    for (label, id, cruise, floor) in [
        (
            "balanced-cruise9625adaptkpsi0025-transfer-plan2",
            "autopilot-balanced-cruise9625adaptkpsi0025-v1",
            "0.375",
            "8.2",
        ),
        (
            "balanced-cruise96375adaptkpsi0025-transfer-plan2",
            "autopilot-balanced-cruise96375adaptkpsi0025-v1",
            "0.3875",
            "8.2",
        ),
        (
            "balanced-cruise965adaptkpsi00125-transfer-plan2",
            "autopilot-balanced-cruise965adaptkpsi00125-v1",
            "0.40",
            "8.2",
        ),
        (
            "balanced-cruise965vfloor94adaptkpsi0025-transfer-plan2",
            "autopilot-balanced-cruise965vfloor94adaptkpsi0025-v1",
            "0.40",
            "9.4",
        ),
    ] {
        let text = stage75_variant(
            Stage61Kind::AutopilotBalancedC96,
            "autopilot-balanced-c96-v1",
            id,
            &[
                (
                    "\"cruise_offset_mps\": 0.35",
                    &format!("\"cruise_offset_mps\": {cruise}"),
                ),
                (
                    "\"speed_floor_mps\": 8.2",
                    &format!("\"speed_floor_mps\": {floor}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "balanced-cruise9625adaptkpsi0025-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!("balanced B4 cruise9.625+akpsi0.0125 shares the B1 subset apart from id");
    // A1-A5 deep doses on k300+akpsi0.025 base drop
    // adapt-limit/adapt-tau/kbank/deadband/adapt-kpsi to the
    // heading subset (cruise10.0 offset 0.75, vfloor 9.0,
    // heading 3.0) on spanwise-vf91.
    let text = stage75_variant(
        Stage61Kind::AutopilotSpanwiseVf91,
        "autopilot-spanwise-vf91-v1",
        "autopilot-spanwise-k300alim0045-v1",
        &[
            ("\"speed_floor_mps\": 9.1", "\"speed_floor_mps\": 9.0"),
            ("\"heading_gain\": 2.75", "\"heading_gain\": 3.0"),
        ],
    );
    stage68_fly5("spanwise-k300alim0045-transfer-plan2", &text, false, true);
    stage68_fly5("spanwise-k300alim0045-transfer-plan2", &text, true, false);
    eprintln!(
        "spanwise A2 alim0.075, A3 atau1.0, A4 kbank-0.5, A5 deadband0.02 \
         share the k300 subset apart from id"
    );
}

#[test]
#[ignore = "stage75 measurement harness; run explicitly with --ignored --nocapture"]
fn stage75_crossdiv_stage74f() {
    // P persist tau/thr doses on the cg-robust (gateT2)
    // document, always-on approximation (screen-rejected in
    // the analyzer, priced here in both plans).
    for (label, id) in [
        (
            "cgrob-persist-tau08thr002-approx-plan2",
            "autopilot-cgrob-persist-tau08thr002-v1",
        ),
        (
            "cgrob-persist-tau10thr001-approx-plan2",
            "autopilot-cgrob-persist-tau10thr001-v1",
        ),
    ] {
        let text = stage75_variant(
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.455"),
                ("\"pitch_rate_gain\": 0.2", "\"pitch_rate_gain\": 0.175"),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    "\"elevator_limit_rad\": 0.1047",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    // W win159375lag011ticks8 subsets on cg-robust /
    // distance / quiet documents: ticks and lag drop, window
    // 1.59375 is the subset.
    for (label, kind, id, candidate_id, from) in [
        (
            "cgrob-win159375lag011ticks8-plan2",
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            "autopilot-cgrob-win159375lag011ticks8-v1",
            "\"window_seconds\": 2.0",
        ),
        (
            "distance-win159375lag011ticks8-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win159375lag011ticks8-v1",
            "\"window_seconds\": 2.0",
        ),
        (
            "quiet-win159375lag011ticks8-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks8-v1",
            "\"window_seconds\": 1.6",
        ),
    ] {
        let text = stage75_variant(
            kind,
            id,
            candidate_id,
            &[(from, "\"window_seconds\": 1.59375")],
        );
        stage68_fly5(label, &text, false, true);
    }
    eprintln!("W ticks11lag01 3 forms share the window subsets above apart from id");
    // B1 stacking, E adapt chassis / akpsi cut doses, R
    // robust-probe and K kbank low doses drop apart from id
    // on distance / quiet documents (adapt, kbank, probe have
    // no template item).
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank0125adaptend0875akpsi00125-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-probestack-akpsi00125-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875akpsi000625-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875akpsi000625-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap0096875ticks10eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap0096875ticks10eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank00625adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank00625adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank003125adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank003125adaptend0875-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 76 D: re-fly all 20 bundled controllers and price
// the stage75 B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau/limit, adapt-kpsi
// noise-end gain, persist gate/tau/thr, q_dot lag, probe,
// kbank, estimator, deadband, early threshold, signature
// ticks, gate-err conditions) have no template item and are
// dropped; the transferable subset / always-on approximation
// is flown in both plans (FDI on/off) at seed 42, 5
// weathers, pilot held at trim unless the monotone pilot CG
// schedule is stated. The controller operates the tail only;
// the pilot CG position is pilot-operated.
macro_rules! stage76_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage76 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage76_controller_test!(stage76_all20_default_rate, Stage61Kind::DefaultRate, false);
stage76_controller_test!(stage76_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage76_controller_test!(stage76_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage76_controller_test!(
    stage76_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage76_controller_test!(
    stage76_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage76_controller_test!(stage76_all20_dob, Stage61Kind::AutopilotDob, false);
stage76_controller_test!(stage76_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage76_controller_test!(stage76_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage76_controller_test!(stage76_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage76_controller_test!(
    stage76_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage76_controller_test!(stage76_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage76_controller_test!(
    stage76_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage76_controller_test!(stage76_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage76_controller_test!(
    stage76_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage76_controller_test!(
    stage76_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage76_controller_test!(
    stage76_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage76_controller_test!(
    stage76_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage76_controller_test!(
    stage76_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage76_controller_test!(
    stage76_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage76_controller_test!(
    stage76_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage76_variant(
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
    extra: &[(&str, &str)],
) -> String {
    stage70_variant(kind, id, candidate_id, extra)
}

#[test]
#[ignore = "stage76 measurement harness; run explicitly with --ignored --nocapture"]
fn stage76_cg_stage75b() {
    // lag026 gate doses: q_dot lag drops; evidence, window
    // and variance are the transferable subset on cg-var4
    // (evidence 0.2, window 2.7, variance 0.0004).
    for (label, candidate_id, extra) in [
        (
            "cg-lag026ev0125win27var375-plan2",
            "autopilot-cg-lag026ev0125win27var375-v1",
            vec![
                (
                    "\"evidence_floor_seconds\": 0.2",
                    "\"evidence_floor_seconds\": 0.125",
                ),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.000375",
                ),
            ],
        ),
        (
            "cg-lag026win26875var375-plan2",
            "autopilot-cg-lag026win26875var375-v1",
            vec![
                ("\"window_seconds\": 2.7", "\"window_seconds\": 2.6875"),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.000375",
                ),
            ],
        ),
        (
            "cg-lag026ev015win265var375-plan2",
            "autopilot-cg-lag026ev015win265var375-v1",
            vec![
                (
                    "\"evidence_floor_seconds\": 0.2",
                    "\"evidence_floor_seconds\": 0.15",
                ),
                ("\"window_seconds\": 2.7", "\"window_seconds\": 2.65"),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.000375",
                ),
            ],
        ),
    ] {
        let text = stage76_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            candidate_id,
            &extra,
        );
        stage68_fly5(label, &text, false, true);
    }
    // Always-on persist approximation, as stage70-75: pitch
    // gain = damper 0.08 + assist theta gain, floor gain =
    // assist alpha gain, pitch-rate gain = damper kq / 2,
    // assist limit as elevator_limit_rad, assist cmd slew as
    // command_slew_rad_per_second. Persist gate, tau, thr and
    // gate-err conditions drop. None is the measured form.
    // thr0005 and lim55thr001 are the Q1 confirm tops, kq03
    // is the Q3A top, cmdSlew08gateErr006 is the Q3B top
    // (cmd slew 8 deg/s = 0.1396 rad/s). Screen-only doses
    // thr0015 (same subset as thr0005), thr001kq0375,
    // alpha65thr001, theta04thr001, slew20theta095kq0325,
    // slew20lim105kq0325 and cmdSlew10/12gateErr004/008 are
    // priced by their distinct subsets below where they
    // differ, and share the thr0005 subset where they do not.
    for (label, id, pitch, rate, limit, slew, floor_gain) in [
        (
            "cg-persist-theta0375tau08thr0005-approx-plan2",
            "autopilot-cg-persist-theta0375tau08thr0005-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.0349",
            "6.0",
        ),
        (
            "cg-persist-theta0375lim55tau08thr001-approx-plan2",
            "autopilot-cg-persist-theta0375lim55tau08thr001-v1",
            "0.455",
            "0.175",
            "0.0960",
            "0.0349",
            "6.0",
        ),
        (
            "cg-slew20theta10lim11kq03-approx-plan2",
            "autopilot-cg-slew20theta10lim11kq03-v1",
            "1.08",
            "0.15",
            "0.1920",
            "0.3491",
            "6.0",
        ),
        (
            "cg-persist-tau08thr001cmdslew08gateerr006-approx-plan2",
            "autopilot-cg-persist-tau08thr001cmdslew08gateerr006-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.1396",
            "6.0",
        ),
        (
            "cg-persist-theta0375tau08thr001kq0375-approx-plan2",
            "autopilot-cg-persist-theta0375tau08thr001kq0375-v1",
            "0.455",
            "0.1875",
            "0.1047",
            "0.0349",
            "6.0",
        ),
        (
            "cg-persist-alpha65theta0375tau08thr001-approx-plan2",
            "autopilot-cg-persist-alpha65theta0375tau08thr001-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.0349",
            "6.5",
        ),
        (
            "cg-persist-theta04tau08thr001-approx-plan2",
            "autopilot-cg-persist-theta04tau08thr001-v1",
            "0.48",
            "0.175",
            "0.1047",
            "0.0349",
            "6.0",
        ),
        (
            "cg-slew20theta095lim11kq0325-approx-plan2",
            "autopilot-cg-slew20theta095lim11kq0325-v1",
            "1.03",
            "0.1625",
            "0.1920",
            "0.3491",
            "6.0",
        ),
        (
            "cg-slew20theta10lim105kq0325-approx-plan2",
            "autopilot-cg-slew20theta10lim105kq0325-v1",
            "1.08",
            "0.1625",
            "0.1833",
            "0.3491",
            "6.0",
        ),
    ] {
        let text = stage76_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"floor_gain\": 6.0",
                    &format!("\"floor_gain\": {floor_gain}"),
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-persist-theta0375tau08thr0005-approx-plan2"
            || label == "cg-slew20theta10lim11kq03-approx-plan2"
        {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "screen-only thr0015 shares the thr0005 subset; lag026125var375 shares the \
         window 2.7 variance 0.000375 subset; cmdSlew10gateErr004/cmdSlew12gateErr008 \
         differ only in the dropped gate-err condition and cmd slew dose between the \
         thr0005 and cmdSlew08 subsets above"
    );
}

#[test]
#[ignore = "stage76 measurement harness; run explicitly with --ignored --nocapture"]
fn stage76_gate_stage75c() {
    // Robust probe doses have no template item (probe
    // amplitude, trap, early threshold, signature ticks) and
    // drop to cg-ticks8 apart from id.
    for candidate_id in [
        "autopilot-probe-amp0490625trap0098125eth4171875-v1",
        "autopilot-probe-amp048125trap009625eth415625-v1",
        "autopilot-probe-amp049375trap009625eth4171875-v1",
        "autopilot-probe-amp048125trap0098125eth4171875-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "gate-probe-drop-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            candidate_id,
        );
    }
    // Gate doses: ticks, threshold and q_dot lag drop; the
    // window dose is the transferable subset.
    for (label, kind, id, candidate_id, from, to) in [
        (
            "quiet-win159375lag011ticks11thr17125-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks11thr17125-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win1596875lag011ticks11thr16875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win1596875lag011ticks11thr16875-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.596875",
        ),
        (
            "distance-win199375lag0115ticks10thr12625-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag0115ticks10thr12625-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.99375",
        ),
        (
            "distance-win1996875lag0115ticks10thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win1996875lag0115ticks10thr12875-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.996875",
        ),
    ] {
        let text = stage76_variant(kind, id, candidate_id, &[(from, to)]);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "quiet win159375lag011ticks10thr17 and win159375lag01075ticks11thr16875 share \
         the window 1.59375 subset; distance win199375lag01125ticks10thr12875 and \
         win199375lag011875ticks10thr12875 share the window 1.99375 subset"
    );
}

#[test]
#[ignore = "stage76 measurement harness; run explicitly with --ignored --nocapture"]
fn stage76_spanwise_stage75e() {
    // Balanced cruise doses: cruise9.6 is cruise_offset
    // 0.35 on balanced-c96, so 9.6125/9.625 are offsets
    // 0.3625/0.375. adapt-kpsi doses drop, so B1/B2 share
    // the 9.6125 subset and B5 cruise9.6+akpsi0.01875 drops
    // to balanced-c96 apart from id. B4 vfloor9.35 is priced
    // both as cruise-only (B1 subset) and cruise+speed_floor.
    stage65_byte_identical_apart_from_id(
        "balanced-cruise96akpsi001875-drop-plan2",
        Stage61Kind::AutopilotBalancedC96,
        "autopilot-balanced-c96-v1",
        "autopilot-balanced-cruise96akpsi001875-v1",
    );
    for (label, id, cruise, floor) in [
        (
            "balanced-cruise96125adaptkpsi0025-transfer-plan2",
            "autopilot-balanced-cruise96125adaptkpsi0025-v1",
            "0.3625",
            "8.2",
        ),
        (
            "balanced-cruise9625adaptkpsi001875-transfer-plan2",
            "autopilot-balanced-cruise9625adaptkpsi001875-v1",
            "0.375",
            "8.2",
        ),
        (
            "balanced-cruise96125vfloor935adaptkpsi0025-transfer-plan2",
            "autopilot-balanced-cruise96125vfloor935adaptkpsi0025-v1",
            "0.3625",
            "9.35",
        ),
    ] {
        let text = stage76_variant(
            Stage61Kind::AutopilotBalancedC96,
            "autopilot-balanced-c96-v1",
            id,
            &[
                (
                    "\"cruise_offset_mps\": 0.35",
                    &format!("\"cruise_offset_mps\": {cruise}"),
                ),
                (
                    "\"speed_floor_mps\": 8.2",
                    &format!("\"speed_floor_mps\": {floor}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "balanced-cruise96125adaptkpsi0025-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!("balanced B2 cruise9.6125+akpsi0.0125 shares the B1 subset apart from id");
    // Deep doses on the k300+akpsi0.025 base: adapt-kpsi
    // drops, so A2/A3 share the heading 3.0 subset on
    // spanwise-vf91 (cruise10.0 offset 0.75, vfloor 9.0).
    // A1 heading 2.96875, A4 cruise9.95 (offset 0.70) and
    // A5 vfloor9.15 are distinct subsets.
    for (label, id, cruise, floor, heading) in [
        (
            "spanwise-k296875akpsi00375-transfer-plan2",
            "autopilot-spanwise-k296875akpsi00375-v1",
            "0.75",
            "9.0",
            "2.96875",
        ),
        (
            "spanwise-k300akpsi001875-transfer-plan2",
            "autopilot-spanwise-k300akpsi001875-v1",
            "0.75",
            "9.0",
            "3.0",
        ),
        (
            "spanwise-k300akpsi0025cruise995-transfer-plan2",
            "autopilot-spanwise-k300akpsi0025cruise995-v1",
            "0.70",
            "9.0",
            "3.0",
        ),
        (
            "spanwise-k300akpsi0025vfloor915-transfer-plan2",
            "autopilot-spanwise-k300akpsi0025vfloor915-v1",
            "0.75",
            "9.15",
            "3.0",
        ),
    ] {
        let text = stage76_variant(
            Stage61Kind::AutopilotSpanwiseVf91,
            "autopilot-spanwise-vf91-v1",
            id,
            &[
                (
                    "\"cruise_offset_mps\": 0.75",
                    &format!("\"cruise_offset_mps\": {cruise}"),
                ),
                (
                    "\"speed_floor_mps\": 9.1",
                    &format!("\"speed_floor_mps\": {floor}"),
                ),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "spanwise-k300akpsi001875-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!("spanwise A3 k300+akpsi0.03125 shares the A2 subset apart from id");
}

#[test]
#[ignore = "stage76 measurement harness; run explicitly with --ignored --nocapture"]
fn stage76_crossdiv_stage75f() {
    // P persist tau08thr001 doses on the cg-robust (gateT2)
    // document, always-on approximation (screen-rejected in
    // the analyzer, priced here in both plans).
    for (label, id, rate) in [
        (
            "cgrob-persist-tau08thr001kq035-approx-plan2",
            "autopilot-cgrob-persist-tau08thr001kq035-v1",
            "0.175",
        ),
        (
            "cgrob-persist-tau08thr001kq0375-approx-plan2",
            "autopilot-cgrob-persist-tau08thr001kq0375-v1",
            "0.1875",
        ),
    ] {
        let text = stage76_variant(
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.455"),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    "\"elevator_limit_rad\": 0.1047",
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    // W win159375lag011ticks7 subsets on cg-robust /
    // distance / quiet documents: ticks and lag drop, window
    // 1.59375 is the subset.
    for (label, kind, id, candidate_id, from) in [
        (
            "cgrob-win159375lag011ticks7-plan2",
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            "autopilot-cgrob-win159375lag011ticks7-v1",
            "\"window_seconds\": 2.0",
        ),
        (
            "distance-win159375lag011ticks7-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win159375lag011ticks7-v1",
            "\"window_seconds\": 2.0",
        ),
        (
            "quiet-win159375lag011ticks7-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks7-v1",
            "\"window_seconds\": 1.6",
        ),
    ] {
        let text = stage76_variant(
            kind,
            id,
            candidate_id,
            &[(from, "\"window_seconds\": 1.59375")],
        );
        stage68_fly5(label, &text, false, true);
    }
    eprintln!("W ticks11 3 forms share the window subsets above apart from id");
    // B1 chassis-only stacking, E/A adapt-tau and adapt-limit
    // doses, R robust-probe and K kbank doses drop apart from
    // id on distance / quiet documents (adapt, kbank, probe
    // have no template item).
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank0125adaptend0875akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-probestack-akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adapttau05akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adapttau05akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adapttau15akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adapttau15akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-alim0045akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-alim0045akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-alim0075akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-alim0075akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap0096875ticks10eth41640625-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap0096875ticks10eth41640625-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap009625eth41796875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap009625eth41796875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank009375adaptend0875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank00625adaptend0875akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank00625adaptend0875akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank009375adaptend0875-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 77 D: re-fly all 20 bundled controllers and price
// the stage76 B/C/E/F candidates under truth observation.
// Sensor-error elements (adapt tau/limit/kpsi, persist
// gate/tau/thr, q_dot lag, probe, kbank, estimator,
// deadband, early threshold, signature ticks, gate-err
// conditions) have no template item and are dropped; the
// transferable subset / always-on approximation is flown
// in both plans (FDI on/off) at seed 42, 5 weathers, pilot
// held at trim unless the monotone pilot CG schedule is
// stated. Rudder tau, heading gain, cruise offset, speed
// floor, FDI window/evidence/variance do have template
// items and are transferred as doses. The controller
// operates the tail only; pilot CG is pilot-operated.
macro_rules! stage77_controller_test {
    ($name:ident, $kind:expr, $fdi:expr) => {
        #[test]
        #[ignore = "stage77 measurement harness; run explicitly with --ignored --nocapture"]
        fn $name() {
            stage68_measure_all20($kind, $fdi);
        }
    };
}

stage77_controller_test!(stage77_all20_default_rate, Stage61Kind::DefaultRate, false);
stage77_controller_test!(stage77_all20_slew010, Stage61Kind::AutopilotSlew010, false);
stage77_controller_test!(stage77_all20_exp06, Stage61Kind::AutopilotExp06G0110, false);
stage77_controller_test!(
    stage77_all20_guardkq,
    Stage61Kind::AutopilotGuardKqCruise87,
    false
);
stage77_controller_test!(
    stage77_all20_cruise87_quiet,
    Stage61Kind::AutopilotCruise87Slew009Flare05,
    false
);
stage77_controller_test!(stage77_all20_dob, Stage61Kind::AutopilotDob, false);
stage77_controller_test!(stage77_all20_turb212, Stage61Kind::AutopilotTurb212, false);
stage77_controller_test!(stage77_all20_quiet1, Stage61Kind::AutopilotQuiet1, false);
stage77_controller_test!(stage77_all20_turb231, Stage61Kind::AutopilotTurb231, false);
stage77_controller_test!(
    stage77_all20_quiet_relerr14,
    Stage61Kind::AutopilotQuietRelerr14,
    false
);
stage77_controller_test!(stage77_all20_ev015, Stage61Kind::AutopilotEv015, true);
stage77_controller_test!(
    stage77_all20_quiet_ev015,
    Stage61Kind::AutopilotQuietEv015,
    true
);
stage77_controller_test!(stage77_all20_cg_var4, Stage61Kind::AutopilotCgVar4, true);
stage77_controller_test!(
    stage77_all20_distance,
    Stage61Kind::AutopilotDistanceWin20Lag01,
    true
);
stage77_controller_test!(
    stage77_all20_quiet_exact,
    Stage61Kind::AutopilotQuietEv015Exact,
    true
);
stage77_controller_test!(
    stage77_all20_cg_ticks8,
    Stage61Kind::AutopilotCgTicks8,
    true
);
stage77_controller_test!(
    stage77_all20_cg_gatet2,
    Stage61Kind::AutopilotCgGateT2,
    true
);
stage77_controller_test!(
    stage77_all20_quiet_win16,
    Stage61Kind::AutopilotQuietWin16,
    true
);
stage77_controller_test!(
    stage77_all20_spanwise_vf91,
    Stage61Kind::AutopilotSpanwiseVf91,
    true
);
stage77_controller_test!(
    stage77_all20_balanced_c96,
    Stage61Kind::AutopilotBalancedC96,
    true
);

fn stage77_variant(
    kind: Stage61Kind,
    id: &str,
    candidate_id: &str,
    extra: &[(&str, &str)],
) -> String {
    stage70_variant(kind, id, candidate_id, extra)
}

#[test]
#[ignore = "stage77 measurement harness; run explicitly with --ignored --nocapture"]
fn stage77_cg_stage76b() {
    // lag026 surroundings: q_dot lag drops; evidence, window
    // and variance are the transferable subset on cg-var4
    // (evidence 0.2, window 2.7, variance 0.0004).
    for (label, candidate_id, extra) in [
        (
            "cg-lag026ev0175win26875var375-plan2",
            "autopilot-cg-lag026ev0175win26875var375-v1",
            vec![
                (
                    "\"evidence_floor_seconds\": 0.2",
                    "\"evidence_floor_seconds\": 0.175",
                ),
                ("\"window_seconds\": 2.7", "\"window_seconds\": 2.6875"),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.000375",
                ),
            ],
        ),
        (
            "cg-lag025875var375-plan2",
            "autopilot-cg-lag025875var375-v1",
            vec![(
                "\"min_demand_variance_rad2\": 0.0004",
                "\"min_demand_variance_rad2\": 0.000375",
            )],
        ),
        (
            "cg-lag026ev01875win26875var375-plan2",
            "autopilot-cg-lag026ev01875win26875var375-v1",
            vec![
                (
                    "\"evidence_floor_seconds\": 0.2",
                    "\"evidence_floor_seconds\": 0.1875",
                ),
                ("\"window_seconds\": 2.7", "\"window_seconds\": 2.6875"),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.000375",
                ),
            ],
        ),
        (
            "cg-lag026win271875var375-plan2",
            "autopilot-cg-lag026win271875var375-v1",
            vec![
                ("\"window_seconds\": 2.7", "\"window_seconds\": 2.71875"),
                (
                    "\"min_demand_variance_rad2\": 0.0004",
                    "\"min_demand_variance_rad2\": 0.000375",
                ),
            ],
        ),
    ] {
        let text = stage77_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            candidate_id,
            &extra,
        );
        stage68_fly5(label, &text, false, true);
    }
    // Always-on persist approximation, as stage70-76: pitch
    // gain = damper 0.08 + assist theta gain, floor gain =
    // assist alpha gain, pitch-rate gain = damper kq / 2,
    // assist limit as elevator_limit_rad, assist cmd slew as
    // command_slew_rad_per_second. Persist gate, tau, thr and
    // gate-err conditions drop. None is the measured form.
    // persistTheta0375Tau08Thr001 (maintained candidate),
    // persistTau08Thr002 (Q1A top) and screen tau09thr0015 /
    // tau10thr001 share the lim6 subset; persistLim55Tau10Thr002
    // (Q1B top) is lim5.5; screen lim65tau08thr001 /
    // lim65tau10thr002 share lim6.5. slew18theta10lim11Kq0325
    // is the Q3A top, screen kq03125 / alpha85 differ in rate /
    // floor gain. persistLimCmdSlew08GateErr006 is the Q3B top
    // (cmd slew 8 deg/s = 0.1396 rad/s), screen cmdSlew10/12
    // gateErr008/010 are 0.1745 / 0.2094 rad/s.
    for (label, id, pitch, rate, limit, slew, floor_gain) in [
        (
            "cg-persist-theta0375tau08thr001-approx-plan2",
            "autopilot-cg-persist-theta0375tau08thr001-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.0349",
            "6.0",
        ),
        (
            "cg-persist-lim55tau10thr002-approx-plan2",
            "autopilot-cg-persist-lim55tau10thr002-v1",
            "0.455",
            "0.175",
            "0.0960",
            "0.0349",
            "6.0",
        ),
        (
            "cg-persist-lim65-approx-plan2",
            "autopilot-cg-persist-lim65-v1",
            "0.455",
            "0.175",
            "0.1134",
            "0.0349",
            "6.0",
        ),
        (
            "cg-slew18theta10lim11kq0325-approx-plan2",
            "autopilot-cg-slew18theta10lim11kq0325-v1",
            "1.08",
            "0.1625",
            "0.1920",
            "0.3142",
            "6.0",
        ),
        (
            "cg-slew20theta10lim11kq03125-approx-plan2",
            "autopilot-cg-slew20theta10lim11kq03125-v1",
            "1.08",
            "0.15625",
            "0.1920",
            "0.3491",
            "6.0",
        ),
        (
            "cg-slew20alpha85theta10lim11kq0325-approx-plan2",
            "autopilot-cg-slew20alpha85theta10lim11kq0325-v1",
            "1.08",
            "0.1625",
            "0.1920",
            "0.3491",
            "8.5",
        ),
        (
            "cg-persistlim-cmdslew08gateerr006-approx-plan2",
            "autopilot-cg-persistlim-cmdslew08gateerr006-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.1396",
            "6.0",
        ),
        (
            "cg-persistlim-cmdslew10gateerr008-approx-plan2",
            "autopilot-cg-persistlim-cmdslew10gateerr008-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.1745",
            "6.0",
        ),
        (
            "cg-persistlim-cmdslew12gateerr010-approx-plan2",
            "autopilot-cg-persistlim-cmdslew12gateerr010-v1",
            "0.455",
            "0.175",
            "0.1047",
            "0.2094",
            "6.0",
        ),
    ] {
        let text = stage77_variant(
            Stage61Kind::AutopilotCgVar4,
            "autopilot-cg-var4-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", &format!("\"pitch_gain\": {pitch}")),
                (
                    "\"pitch_rate_gain\": 0.2",
                    &format!("\"pitch_rate_gain\": {rate}"),
                ),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"floor_gain\": 6.0",
                    &format!("\"floor_gain\": {floor_gain}"),
                ),
                (
                    "\"command_slew_rad_per_second\": 0.0349",
                    &format!("\"command_slew_rad_per_second\": {slew}"),
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "cg-persist-theta0375tau08thr001-approx-plan2"
            || label == "cg-slew18theta10lim11kq0325-approx-plan2"
        {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "persistTau08Thr002 and screen tau09thr0015/tau10thr001 share the \
         lim6 subset; screen lim65tau08thr001/lim65tau10thr002 share lim6.5"
    );
}

#[test]
#[ignore = "stage77 measurement harness; run explicitly with --ignored --nocapture"]
fn stage77_gate_stage76c() {
    // Robust probe doses have no template item (probe
    // amplitude, trap, early threshold, signature ticks) and
    // drop to cg-ticks8 apart from id.
    for candidate_id in [
        "autopilot-probe-amp0490625trap009875eth4171875-v1",
        "autopilot-probe-amp0490625trap0098125eth415625-v1",
        "autopilot-probe-amp04953125trap0099375eth4171875-v1",
        "autopilot-probe-amp049375trap0098125eth4171875-v1",
    ] {
        stage65_byte_identical_apart_from_id(
            "gate-probe-drop-plan2",
            Stage61Kind::AutopilotCgTicks8,
            "autopilot-cg-ticks8-v1",
            candidate_id,
        );
    }
    // Gate doses: ticks, threshold and q_dot lag drop; the
    // window dose is the transferable subset. win16 / win20
    // doses drop to the bundled quiet / distance documents.
    stage65_byte_identical_apart_from_id(
        "quiet-win16lag011ticks11thr16875-drop-plan2",
        Stage61Kind::AutopilotQuietWin16,
        "autopilot-quiet-win16-v1",
        "autopilot-quiet-win16lag011ticks11thr16875-v1",
    );
    stage65_byte_identical_apart_from_id(
        "distance-win20lag0115ticks10thr12875-drop-plan2",
        Stage61Kind::AutopilotDistanceWin20Lag01,
        "autopilot-distance-win20lag01-v1",
        "autopilot-distance-win20lag0115ticks10thr12875-v1",
    );
    for (label, kind, id, candidate_id, from, to) in [
        (
            "quiet-win159375lag011ticks11thr1725-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks11thr1725-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win1590625lag011ticks11thr16875-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win1590625lag011ticks11thr16875-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.590625",
        ),
        (
            "distance-win199375lag0115ticks10thr12375-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win199375lag0115ticks10thr12375-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.99375",
        ),
        (
            "distance-win1990625lag0115ticks10thr12875-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win1990625lag0115ticks10thr12875-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.990625",
        ),
    ] {
        let text = stage77_variant(kind, id, candidate_id, &[(from, to)]);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "quiet screen win159375lag011ticks12thr17125 shares the window \
         1.59375 subset; distance screen win199375lag012125ticks10thr12875 \
         shares the window 1.99375 subset"
    );
}

#[test]
#[ignore = "stage77 measurement harness; run explicitly with --ignored --nocapture"]
fn stage77_spanwise_stage76e() {
    // Deep doses on the k300+akpsi0.025 base: adapt-kpsi and
    // estimator tau drop. Heading gain, speed floor and
    // rudder tau transfer on spanwise-vf91 (cruise10.0 offset
    // 0.75, vfloor 9.1, heading 2.75, rudder tau 0.1); the
    // analyzer deep chassis vfloor is 9.0.
    for (label, id, floor, heading, rtau) in [
        (
            "spanwise-k29375akpsi00375-transfer-plan2",
            "autopilot-spanwise-k29375akpsi00375-v1",
            "9.0",
            "2.9375",
            "0.1",
        ),
        (
            "spanwise-k296875akpsi004375-transfer-plan2",
            "autopilot-spanwise-k296875akpsi004375-v1",
            "9.0",
            "2.96875",
            "0.1",
        ),
        (
            "spanwise-k300akpsi0025rtau0125-transfer-plan2",
            "autopilot-spanwise-k300akpsi0025rtau0125-v1",
            "9.0",
            "3.0",
            "0.125",
        ),
        (
            "spanwise-k300akpsi0025est015-transfer-plan2",
            "autopilot-spanwise-k300akpsi0025est015-v1",
            "9.0",
            "3.0",
            "0.1",
        ),
        (
            "spanwise-k300akpsi0025vfloor9075-transfer-plan2",
            "autopilot-spanwise-k300akpsi0025vfloor9075-v1",
            "9.075",
            "3.0",
            "0.1",
        ),
    ] {
        let text = stage77_variant(
            Stage61Kind::AutopilotSpanwiseVf91,
            "autopilot-spanwise-vf91-v1",
            id,
            &[
                (
                    "\"speed_floor_mps\": 9.1",
                    &format!("\"speed_floor_mps\": {floor}"),
                ),
                (
                    "\"heading_gain\": 2.75",
                    &format!("\"heading_gain\": {heading}"),
                ),
                (
                    "\"rudder_tau_seconds\": 0.1",
                    &format!("\"rudder_tau_seconds\": {rtau}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "spanwise-k300akpsi0025rtau0125-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "spanwise A3-75 k300+akpsi0.03125 full completion shares the \
         est015 subset apart from id (adapt-kpsi drops)"
    );
    // Balanced fine-cruise doses: cruise9.6 is cruise_offset
    // 0.35 on balanced-c96, so 9.60625/9.603125/9.6125 are
    // offsets 0.35625/0.353125/0.3625. adapt-kpsi drops, so
    // B1/B2 share the 9.60625 subset. B4 vfloor9.325 and B5
    // rudder-tau0.225 are priced both as cruise-only and as
    // cruise+floor / cruise+rtau (both plans).
    for (label, id, cruise, floor, rtau) in [
        (
            "balanced-cruise960625akpsi0025-transfer-plan2",
            "autopilot-balanced-cruise960625akpsi0025-v1",
            "0.35625",
            "8.2",
            "0.25",
        ),
        (
            "balanced-cruise9603125akpsi0025-transfer-plan2",
            "autopilot-balanced-cruise9603125akpsi0025-v1",
            "0.353125",
            "8.2",
            "0.25",
        ),
        (
            "balanced-cruise96125-only-transfer-plan2",
            "autopilot-balanced-cruise96125only-v1",
            "0.3625",
            "8.2",
            "0.25",
        ),
        (
            "balanced-cruise96125vfloor9325akpsi0025-transfer-plan2",
            "autopilot-balanced-cruise96125vfloor9325akpsi0025-v1",
            "0.3625",
            "9.325",
            "0.25",
        ),
        (
            "balanced-cruise96125rtau0225akpsi0025-transfer-plan2",
            "autopilot-balanced-cruise96125rtau0225akpsi0025-v1",
            "0.3625",
            "8.2",
            "0.225",
        ),
    ] {
        let text = stage77_variant(
            Stage61Kind::AutopilotBalancedC96,
            "autopilot-balanced-c96-v1",
            id,
            &[
                (
                    "\"cruise_offset_mps\": 0.35",
                    &format!("\"cruise_offset_mps\": {cruise}"),
                ),
                (
                    "\"speed_floor_mps\": 8.2",
                    &format!("\"speed_floor_mps\": {floor}"),
                ),
                (
                    "\"rudder_tau_seconds\": 0.25",
                    &format!("\"rudder_tau_seconds\": {rtau}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
        if label == "balanced-cruise96125rtau0225akpsi0025-transfer-plan2" {
            stage68_fly5(label, &text, true, false);
        }
    }
    eprintln!(
        "balanced B2 cruise9.60625+akpsi0.0125 shares the B1 subset; \
         B3-75 cruise9.625 and B5-75 cruise9.6 pool completions were \
         priced at stage76"
    );
}

#[test]
#[ignore = "stage77 measurement harness; run explicitly with --ignored --nocapture"]
fn stage77_crossdiv_stage76f() {
    // P2 persist thr doses on the cg-robust (gateT2)
    // document, always-on approximation (screen-rejected in
    // the analyzer, priced here in both plans).
    for (label, id, limit) in [
        (
            "cgrob-persist-thr0005kq035-approx-plan2",
            "autopilot-cgrob-persist-thr0005kq035-v1",
            "0.1047",
        ),
        (
            "cgrob-persist-lim55thr001kq035-approx-plan2",
            "autopilot-cgrob-persist-lim55thr001kq035-v1",
            "0.0960",
        ),
    ] {
        let text = stage77_variant(
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            id,
            &[
                ("\"pitch_gain\": 0.08", "\"pitch_gain\": 0.455"),
                ("\"pitch_rate_gain\": 0.2", "\"pitch_rate_gain\": 0.175"),
                (
                    "\"alpha_guard_enabled\": false",
                    "\"alpha_guard_enabled\": true",
                ),
                (
                    "\"elevator_limit_rad\": 0.15",
                    &format!("\"elevator_limit_rad\": {limit}"),
                ),
            ],
        );
        stage68_fly5(label, &text, false, true);
    }
    // W2 win159375lag011ticks10 and D distance-gate
    // win199375/win1996875lag0115ticks10 subsets on cg-robust
    // / distance / quiet documents: ticks, threshold and lag
    // drop, the window dose is the subset. The distance
    // win199375 subset is flown in stage77_gate_stage76c.
    for (label, kind, id, candidate_id, from, to) in [
        (
            "cgrob-win159375lag011ticks10-plan2",
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            "autopilot-cgrob-win159375lag011ticks10-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.59375",
        ),
        (
            "distance-win159375lag011ticks10-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win159375lag011ticks10-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.59375",
        ),
        (
            "quiet-win159375lag011ticks10-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win159375lag011ticks10-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.59375",
        ),
        (
            "cgrob-win199375lag0115ticks10-plan2",
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            "autopilot-cgrob-win199375lag0115ticks10-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.99375",
        ),
        (
            "cgrob-win1996875lag0115ticks10-plan2",
            Stage61Kind::AutopilotCgGateT2,
            "autopilot-cg-gatet2-v1",
            "autopilot-cgrob-win1996875lag0115ticks10-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.996875",
        ),
        (
            "distance-win1996875lag0115ticks10-plan2",
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-win1996875lag0115ticks10-v1",
            "\"window_seconds\": 2.0",
            "\"window_seconds\": 1.996875",
        ),
        (
            "quiet-win199375lag0115ticks10-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win199375lag0115ticks10-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.99375",
        ),
        (
            "quiet-win1996875lag0115ticks10-plan2",
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-win1996875lag0115ticks10-v1",
            "\"window_seconds\": 1.6",
            "\"window_seconds\": 1.996875",
        ),
    ] {
        let text = stage77_variant(kind, id, candidate_id, &[(from, to)]);
        stage68_fly5(label, &text, false, true);
    }
    eprintln!(
        "W2 win1596875ticks11 3 forms share window 1.596875 subsets \
         between the win159375 and bundled-window forms above"
    );
    // R2 robust-probe, E2 adapt-kpsi doses and S kbank+probe
    // combined stacking drop apart from id on distance /
    // quiet documents (probe, adapt, kbank have no template
    // item).
    for (kind, id, candidate_id) in [
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp0490625trap0098125ticks10eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp048125trap009625ticks10eth415625-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-amp048125trap009625eth415625-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-amp0490625trap0098125eth4171875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875akpsi001875-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-adaptend0875akpsi003125-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875akpsi001875-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-adaptend0875akpsi003125-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank0125probe00975adaptend0875akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotDistanceWin20Lag01,
            "autopilot-distance-win20lag01-v1",
            "autopilot-distance-kbank00625probe00975adaptend0875akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank0125probe00975adaptend0875akpsi0-v1",
        ),
        (
            Stage61Kind::AutopilotQuietWin16,
            "autopilot-quiet-win16-v1",
            "autopilot-quiet-kbank00625probe00975adaptend0875akpsi0-v1",
        ),
    ] {
        stage65_byte_identical_apart_from_id("transplant-drop-plan2", kind, id, candidate_id);
    }
}

// Stage 77 D resume tail: the service restart interrupted
// stage77_spanwise_stage76e after the cruise96125vfloor9325
// calm flight; only the unflown variants are measured here,
// in parallel tests, without re-flying completed variants.
fn stage77_balanced_tail(cruise: &str, floor: &str, rtau: &str, id: &str) -> String {
    stage77_variant(
        Stage61Kind::AutopilotBalancedC96,
        "autopilot-balanced-c96-v1",
        id,
        &[
            (
                "\"cruise_offset_mps\": 0.35",
                &format!("\"cruise_offset_mps\": {cruise}"),
            ),
            (
                "\"speed_floor_mps\": 8.2",
                &format!("\"speed_floor_mps\": {floor}"),
            ),
            (
                "\"rudder_tau_seconds\": 0.25",
                &format!("\"rudder_tau_seconds\": {rtau}"),
            ),
        ],
    )
}

#[test]
#[ignore = "stage77 measurement harness; run explicitly with --ignored --nocapture"]
fn stage77_spanwise_tail_vfloor9325() {
    let text = stage77_balanced_tail(
        "0.3625",
        "9.325",
        "0.25",
        "autopilot-balanced-cruise96125vfloor9325akpsi0025-v1",
    );
    stage68_fly5(
        "balanced-cruise96125vfloor9325akpsi0025-transfer-plan2",
        &text,
        false,
        true,
    );
}

#[test]
#[ignore = "stage77 measurement harness; run explicitly with --ignored --nocapture"]
fn stage77_spanwise_tail_rtau0225() {
    let text = stage77_balanced_tail(
        "0.3625",
        "8.2",
        "0.225",
        "autopilot-balanced-cruise96125rtau0225akpsi0025-v1",
    );
    stage68_fly5(
        "balanced-cruise96125rtau0225akpsi0025-transfer-plan2",
        &text,
        false,
        true,
    );
}

#[test]
#[ignore = "stage77 measurement harness; run explicitly with --ignored --nocapture"]
fn stage77_spanwise_tail_rtau0225_monotone() {
    let text = stage77_balanced_tail(
        "0.3625",
        "8.2",
        "0.225",
        "autopilot-balanced-cruise96125rtau0225akpsi0025-v1",
    );
    stage68_fly5(
        "balanced-cruise96125rtau0225akpsi0025-transfer-plan2",
        &text,
        true,
        false,
    );
    eprintln!(
        "balanced B2 cruise9.60625+akpsi0.0125 shares the B1 subset; \
         B3-75 cruise9.625 and B5-75 cruise9.6 pool completions were \
         priced at stage76"
    );
}
