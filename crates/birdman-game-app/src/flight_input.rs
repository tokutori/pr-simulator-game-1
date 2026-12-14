//! Shared keyboard admission, per-channel device ownership and per-tick pilot demand.
//!
//! Surface demand (nose-up/right-turn) and pilot-position demand are
//! independent channels. Each channel has one owner at a time: keyboard,
//! gamepad, or touch. Taking one channel never retires the other channel;
//! a pilot-channel conflict only rearms gamepad body-axis pickup.

use birdman_game_core::{
    PHYSICS_HZ, TailControlError, TailFlightTickInput, TailPilotIntent, TailPilotMotionAdmission,
    TailPilotPositionCommand, TailPilotPositionIntent, TailRateTarget,
};
use serde::{Deserialize, Serialize};

mod settings;
pub use settings::{KeyboardControlSettings, KeyboardResponseCurve};

/// Physical target used to acquire an absolute input device without changing held demand.
/// A certified protection stop is the pickup point while protection remains latched.
pub fn pilot_position_pickup_target(
    state: birdman_game_core::TailFlightTickState,
) -> birdman_game_core::PilotPositionTarget {
    state
        .pilot_stopping_target()
        .filter(|_| state.pilot_motion_limited())
        .unwrap_or(state.pilot_position_demand())
}

/// Inclusive neutral band for the shared standard-gamepad axes.
const GAMEPAD_DEAD_ZONE: f64 = 0.08;

/// Logical flight demand resolved from the admitted physical keys.
#[derive(Clone, Copy)]
enum FlightControl {
    NoseUp,
    NoseDown,
    TurnRight,
    TurnLeft,
    PilotIncrease,
    PilotDecrease,
}

impl FlightControl {
    const fn mask(self) -> u16 {
        match self {
            Self::NoseUp => FlightControlKey::ArrowUp.bit() | FlightControlKey::KeyW.bit(),
            Self::NoseDown => FlightControlKey::ArrowDown.bit() | FlightControlKey::KeyS.bit(),
            Self::TurnRight => FlightControlKey::ArrowRight.bit() | FlightControlKey::KeyD.bit(),
            Self::TurnLeft => FlightControlKey::ArrowLeft.bit() | FlightControlKey::KeyA.bit(),
            Self::PilotIncrease => FlightControlKey::KeyL.bit(),
            Self::PilotDecrease => FlightControlKey::KeyJ.bit(),
        }
    }
}

/// Physical control key, retained independently from every alias of its demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum FlightControlKey {
    /// Up arrow.
    ArrowUp,
    /// Down arrow.
    ArrowDown,
    /// Left arrow.
    ArrowLeft,
    /// Right arrow.
    ArrowRight,
    /// Move the pilot target backward.
    KeyJ,
    /// Move the pilot target forward.
    KeyL,
    /// W key.
    KeyW,
    /// S key.
    KeyS,
    /// A key.
    KeyA,
    /// D key.
    KeyD,
}

impl FlightControlKey {
    const fn bit(self) -> u16 {
        1 << self as u8
    }
}

/// Keyboard actions admitted by the shared runtime during flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightActionKey {
    /// Switch the camera.
    Camera,
    /// Pause or resume with P.
    Pause,
    /// Pause or resume with Escape.
    Escape,
}

impl FlightActionKey {
    const fn bit(self) -> u8 {
        match self {
            Self::Camera => 1,
            Self::Pause => 2,
            Self::Escape => 4,
        }
    }
}

/// One keyboard transition in platform event order.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FlightKeyObservation {
    /// The physical key observed by the platform.
    pub key: FlightControlKey,
    /// Whether the key is being pressed or released.
    pub pressed: bool,
    /// Whether a pressed event repeats an existing physical hold.
    pub repeat: bool,
}

/// Exact platform device identity, including entity and reconnection generations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FlightDeviceIdentity {
    /// Low word of a browser slot or native entity identity.
    pub slot_low: u32,
    /// High word of a native entity identity; zero for browser slots.
    pub slot_high: u32,
    /// Adapter-observed connection generation for this slot.
    pub generation: u32,
}

/// Unfiltered gamepad axes in common nose-up, right-turn and pilot-target directions.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FlightGamepadObservation {
    /// Identity of this physical connection.
    pub identity: FlightDeviceIdentity,
    /// Whether the platform currently observes the device as connected.
    pub connected: bool,
    /// Raw normalized axes; an unavailable/non-finite reading is represented by None.
    pub axes: [Option<f64>; 3],
}

impl FlightGamepadObservation {
    /// Reports neutral pickup using the shared finite axis dead zone.
    pub fn is_neutral(&self) -> bool {
        !self.connected
            || self.axes.iter().all(|axis| {
                axis.is_some_and(|value| value.is_finite() && value.abs() <= GAMEPAD_DEAD_ZONE)
            })
    }
}

/// Independent channels belonging to one touch flight device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FlightTouchControl {
    /// Relative nose-up/right-turn drag.
    Stick,
    /// Absolute normalized pilot-position slider.
    PilotSlider,
}

/// A fresh gesture, an update, or retirement of one owned touch channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightTouchPhase {
    /// Fresh pointer acquisition, never inferred from repeated values.
    Acquire,
    /// Movement within the same admitted pointer lease.
    Change,
    /// Up, cancellation, or lost capture.
    Release,
}

/// Rust-normalized observation from a raw pointer lease, not a gamepad connection.
#[derive(Clone, Copy, Debug)]
pub struct FlightTouchObservation {
    /// Monotonic gesture-device lifetime owned by the application runtime.
    pub generation: u32,
    /// Independent channel affected by this observation.
    pub control: FlightTouchControl,
    /// Explicit gesture lifetime transition.
    pub phase: FlightTouchPhase,
    /// Unfiltered normalized stick `[nose-up, right-turn]` or slider `[position, 0]`.
    pub axes: [f64; 2],
}

#[derive(Clone, Copy, Debug)]
struct FlightTouchDevice {
    generation: u32,
    stick: Option<[f64; 2]>,
    pilot: Option<f64>,
    previous_pilot: Option<f64>,
    pilot_picked_up: bool,
    pilot_offset: f64,
    pilot_drag_direction: i8,
    pilot_retake: Option<f64>,
}

/// Owner of one input channel. Surface and pilot-position channels are
/// owned independently, so devices may split the two channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ChannelOwner {
    /// No device currently supplies this channel.
    #[default]
    None,
    /// Accepted keyboard keys supply this channel.
    Keyboard,
    /// The selected gamepad supplies this channel.
    Gamepad,
    /// An admitted touch control supplies this channel.
    Touch,
}

/// Gamepad surface-channel acquisition for the selected connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum GamepadSurfaceAcquisition {
    /// No connected gamepad is selected.
    #[default]
    Unselected,
    /// Surface axes must first return to their neutral zone.
    WaitingNeutral,
    /// Surface axes are admitted; ownership is tracked separately because an
    /// armed gamepad may still yield the channel to touch until deflected.
    Active,
}

/// Gamepad pilot-channel acquisition for the selected connection.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum GamepadPilotAcquisition {
    /// No connected gamepad is selected.
    #[default]
    Unselected,
    /// The body axis must first return to its neutral zone.
    WaitingNeutral,
    /// The body axis must cross the held target before it supplies demand.
    /// `previous` is the last axis sample observed while another owner held
    /// the channel; absent until such a sample exists.
    WaitingPickup {
        /// Previous normalized body-axis position.
        previous: Option<f64>,
    },
    /// The body axis supplies pilot-position demand.
    Active,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PilotRearmSource {
    Keyboard,
    Gamepad,
    Touch,
}

const SURFACE_KEY_MASK: u16 = FlightControlKey::ArrowUp.bit()
    | FlightControlKey::ArrowDown.bit()
    | FlightControlKey::ArrowLeft.bit()
    | FlightControlKey::ArrowRight.bit()
    | FlightControlKey::KeyW.bit()
    | FlightControlKey::KeyS.bit()
    | FlightControlKey::KeyA.bit()
    | FlightControlKey::KeyD.bit();
const PILOT_KEY_MASK: u16 = FlightControlKey::KeyJ.bit() | FlightControlKey::KeyL.bit();

/// Owns fresh-key admission and per-channel takeover independently of platform APIs.
#[derive(Debug, Default)]
pub(crate) struct FlightInputState {
    active: bool,
    held_keys: u16,
    accepted_keys: u16,
    accepted_action_keys: u8,
    keyboard_ramp: [f64; 2],
    surface_owner: ChannelOwner,
    pilot_owner: ChannelOwner,
    gamepad_identity: Option<FlightDeviceIdentity>,
    gamepad_surface: GamepadSurfaceAcquisition,
    gamepad_pilot: GamepadPilotAcquisition,
    pilot_rearm_pending: Option<PilotRearmSource>,
    gamepad_pilot_direction: i8,
    pilot_stop_observed: bool,
    touch: Option<FlightTouchDevice>,
    touch_generation: u32,
}

impl FlightInputState {
    /// Admits a running interval or retires controls when its availability changes.
    pub(crate) fn set_active(&mut self, active: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.pilot_stop_observed = false;
        self.pilot_rearm_pending = None;
        self.touch = None;
        self.accepted_keys = 0;
        self.keyboard_ramp = [0.0; 2];
        self.surface_owner = ChannelOwner::None;
        self.pilot_owner = ChannelOwner::None;
        if !active {
            self.held_keys = 0;
        }
        self.rearm_gamepad();
    }

    /// Admits explicit pointer leases, one independent channel per control.
    pub(crate) fn observe_touch(&mut self, sample: FlightTouchObservation) -> bool {
        if !self.active {
            return false;
        }
        if sample.phase != FlightTouchPhase::Release && !sample.axes.into_iter().all(f64::is_finite)
        {
            if self
                .touch
                .is_some_and(|touch| touch.generation == sample.generation)
            {
                match sample.control {
                    FlightTouchControl::Stick => self.retire_touch_stick(),
                    FlightTouchControl::PilotSlider => self.retire_touch_slider(),
                }
            }
            return false;
        }
        if sample.phase == FlightTouchPhase::Acquire {
            if sample.control == FlightTouchControl::Stick
                && sample
                    .axes
                    .iter()
                    .any(|value| value.abs() > GAMEPAD_DEAD_ZONE)
            {
                return false;
            }
            if sample.generation < self.touch_generation || sample.generation == 0 {
                return false;
            }
            if self.touch.is_none() {
                if sample.generation == self.touch_generation {
                    return false;
                }
                self.touch_generation = sample.generation;
                self.touch = Some(FlightTouchDevice {
                    generation: sample.generation,
                    stick: None,
                    pilot: None,
                    previous_pilot: None,
                    pilot_picked_up: false,
                    pilot_offset: 0.0,
                    pilot_drag_direction: 0,
                    pilot_retake: None,
                });
            }
        }
        let Some(touch) = self
            .touch
            .as_mut()
            .filter(|touch| touch.generation == sample.generation)
        else {
            return false;
        };
        match (sample.control, sample.phase) {
            (FlightTouchControl::Stick, FlightTouchPhase::Acquire) => {
                if touch.stick.is_some()
                    || sample
                        .axes
                        .iter()
                        .any(|value| value.abs() > GAMEPAD_DEAD_ZONE)
                {
                    return false;
                }
                touch.stick = Some([0.0; 2]);
                // Surface channel only: pilot demand keeps its current owner.
                self.accepted_keys &= !SURFACE_KEY_MASK;
                self.keyboard_ramp = [0.0; 2];
                self.surface_owner = ChannelOwner::Touch;
                self.rearm_gamepad_surface();
            }
            (FlightTouchControl::Stick, FlightTouchPhase::Change) => {
                if touch.stick.is_none() {
                    return false;
                }
                touch.stick = Some(sample.axes.map(normalized_axis));
            }
            (FlightTouchControl::Stick, FlightTouchPhase::Release) => {
                touch.stick = None;
                if self.surface_owner == ChannelOwner::Touch {
                    self.surface_owner = ChannelOwner::None;
                }
            }
            (FlightTouchControl::PilotSlider, FlightTouchPhase::Acquire) => {
                if touch.pilot.is_some() {
                    return false;
                }
                let value = sample.axes[0].clamp(-1.0, 1.0);
                touch.pilot = Some(value);
                touch.previous_pilot = Some(value);
                touch.pilot_picked_up = false;
                touch.pilot_offset = 0.0;
                touch.pilot_drag_direction = 0;
                touch.pilot_retake = None;
                // Pilot channel only: surface demand keeps its current owner.
                self.accepted_keys &= !PILOT_KEY_MASK;
                self.pilot_owner = ChannelOwner::Touch;
                self.conflict_gamepad_pilot();
                self.pilot_rearm_pending = Some(PilotRearmSource::Touch);
            }
            (FlightTouchControl::PilotSlider, FlightTouchPhase::Change) => {
                let Some(previous) = touch.pilot else {
                    return false;
                };
                let value = sample.axes[0].clamp(-1.0, 1.0);
                let direction = pilot_direction(value - previous);
                if direction != 0 {
                    if self.pilot_stop_observed
                        && touch.pilot_drag_direction != 0
                        && direction != touch.pilot_drag_direction
                    {
                        touch.pilot_retake = Some(previous);
                    }
                    touch.pilot_drag_direction = direction;
                }
                touch.pilot = Some(value);
            }
            (FlightTouchControl::PilotSlider, FlightTouchPhase::Release) => {
                touch.pilot = None;
                touch.previous_pilot = None;
                touch.pilot_picked_up = false;
                touch.pilot_offset = 0.0;
                touch.pilot_drag_direction = 0;
                touch.pilot_retake = None;
                if self.pilot_owner == ChannelOwner::Touch {
                    self.pilot_owner = ChannelOwner::None;
                }
                if self.pilot_rearm_pending == Some(PilotRearmSource::Touch) {
                    self.pilot_rearm_pending = None;
                }
            }
        }
        self.retire_empty_touch();
        true
    }

    pub(crate) fn next_touch_generation(&self) -> Option<u32> {
        self.touch_generation.checked_add(1)
    }

    pub(crate) fn touch_generation(&self) -> Option<u32> {
        self.touch.map(|touch| touch.generation)
    }

    fn retire_empty_touch(&mut self) {
        if self
            .touch
            .is_some_and(|touch| touch.stick.is_none() && touch.pilot.is_none())
        {
            self.touch = None;
        }
    }

    fn retire_touch_stick(&mut self) {
        if let Some(touch) = &mut self.touch {
            touch.stick = None;
        }
        if self.surface_owner == ChannelOwner::Touch {
            self.surface_owner = ChannelOwner::None;
        }
        self.retire_empty_touch();
    }

    fn retire_touch_slider(&mut self) {
        if let Some(touch) = &mut self.touch {
            touch.pilot = None;
            touch.previous_pilot = None;
            touch.pilot_picked_up = false;
            touch.pilot_offset = 0.0;
            touch.pilot_drag_direction = 0;
            touch.pilot_retake = None;
        }
        if self.pilot_owner == ChannelOwner::Touch {
            self.pilot_owner = ChannelOwner::None;
        }
        if self.pilot_rearm_pending == Some(PilotRearmSource::Touch) {
            self.pilot_rearm_pending = None;
        }
        self.retire_empty_touch();
    }

    fn retire_touch(&mut self) {
        self.retire_touch_stick();
        self.retire_touch_slider();
        self.touch = None;
    }

    fn touch_pilot_demand(&mut self, held_target: f64) -> TailPilotPositionCommand {
        let Some(touch) = self.touch.as_mut() else {
            return TailPilotPositionCommand::Hold;
        };
        let mut position = TailPilotPositionCommand::Hold;
        if let Some(value) = touch.pilot {
            if let Some(anchor) = touch.pilot_retake.take() {
                // Retake relative to the certified stop, not the outstanding absolute demand.
                touch.pilot_offset = held_target - anchor;
                touch.pilot_picked_up = true;
                self.pilot_rearm_pending = Some(PilotRearmSource::Touch);
            }
            let previous =
                (touch.previous_pilot.unwrap_or(value) + touch.pilot_offset).clamp(-1.0, 1.0);
            let demand = (value + touch.pilot_offset).clamp(-1.0, 1.0);
            if touch.pilot_picked_up {
                position = TailPilotPositionCommand::Set(
                    TailPilotPositionIntent::try_new(demand).expect("normalized finite touch axis"),
                );
            } else if ((previous <= held_target && held_target <= demand)
                || (demand <= held_target && held_target <= previous))
                && (previous != demand || self.pilot_rearm_pending == Some(PilotRearmSource::Touch))
            {
                touch.pilot_picked_up = true;
                self.pilot_rearm_pending = Some(PilotRearmSource::Touch);
            }
            touch.previous_pilot = Some(value);
        }
        position
    }

    /// Records one ordered keyboard observation, accepting fresh presses while active.
    ///
    /// A fresh surface key takes only the surface channel; a fresh J/L press
    /// takes only the pilot channel and rearms gamepad body-axis pickup.
    pub(crate) fn observe_key(&mut self, observation: FlightKeyObservation) {
        let bit = observation.key.bit();
        if observation.pressed {
            if self.active && !observation.repeat && self.held_keys & bit == 0 {
                if matches!(
                    observation.key,
                    FlightControlKey::KeyJ | FlightControlKey::KeyL
                ) {
                    self.retire_touch_slider();
                    self.pilot_owner = ChannelOwner::Keyboard;
                    self.conflict_gamepad_pilot();
                    self.pilot_rearm_pending = Some(PilotRearmSource::Keyboard);
                } else {
                    self.retire_touch_stick();
                    self.surface_owner = ChannelOwner::Keyboard;
                    self.rearm_gamepad_surface();
                }
                self.accepted_keys |= bit;
            }
            self.held_keys |= bit;
        } else {
            self.held_keys &= !bit;
            self.accepted_keys &= !bit;
            if self.pilot_rearm_pending == Some(PilotRearmSource::Keyboard)
                && self.accepted_keys & PILOT_KEY_MASK == 0
            {
                self.pilot_rearm_pending = None;
            }
            if self.accepted_keys & PILOT_KEY_MASK == 0
                && self.pilot_owner == ChannelOwner::Keyboard
            {
                self.pilot_owner = ChannelOwner::None;
            }
            if self.accepted_keys & SURFACE_KEY_MASK == 0
                && self.keyboard_ramp == [0.0; 2]
                && self.surface_owner == ChannelOwner::Keyboard
            {
                self.surface_owner = ChannelOwner::None;
            }
        }
    }

    /// Retires keyboard and touch controls while preserving gamepad channel ownership.
    pub(crate) fn retire_surface(&mut self) {
        self.retire_touch();
        self.held_keys = 0;
        self.accepted_keys = 0;
        self.accepted_action_keys = 0;
        self.keyboard_ramp = [0.0; 2];
        if self.surface_owner != ChannelOwner::Gamepad {
            self.surface_owner = ChannelOwner::None;
        }
        if self.pilot_owner != ChannelOwner::Gamepad {
            self.pilot_owner = ChannelOwner::None;
        }
        if self.pilot_rearm_pending == Some(PilotRearmSource::Keyboard) {
            self.pilot_rearm_pending = None;
        }
    }

    /// Retires observations after focus loss, reset or a changed input owner.
    pub(crate) fn invalidate(&mut self) {
        self.retire_surface();
        self.pilot_stop_observed = false;
        self.pilot_rearm_pending = None;
        self.rearm_gamepad();
    }

    pub(crate) fn observe_action_key(&mut self, key: FlightActionKey, pressed: bool) {
        if pressed {
            self.accepted_action_keys |= key.bit();
        } else {
            self.accepted_action_keys &= !key.bit();
        }
    }

    pub(crate) fn clear_action_keys(&mut self) {
        self.accepted_action_keys = 0;
    }

    pub(crate) fn accepted_keys(&self) -> [bool; 13] {
        let controls = [
            FlightControlKey::ArrowUp,
            FlightControlKey::ArrowDown,
            FlightControlKey::ArrowLeft,
            FlightControlKey::ArrowRight,
            FlightControlKey::KeyJ,
            FlightControlKey::KeyL,
            FlightControlKey::KeyW,
            FlightControlKey::KeyS,
            FlightControlKey::KeyA,
            FlightControlKey::KeyD,
        ];
        let actions = [
            FlightActionKey::Camera,
            FlightActionKey::Pause,
            FlightActionKey::Escape,
        ];
        core::array::from_fn(|index| {
            if (6..9).contains(&index) {
                self.accepted_action_keys & actions[index - 6].bit() != 0
            } else {
                let control = controls[if index < 6 { index } else { index - 3 }];
                self.accepted_keys & control.bit() != 0
            }
        })
    }

    /// Resolves one physical tick against the target confirmed immediately before it.
    pub(crate) fn tick_input(
        &mut self,
        body_rate_bounds: [[f64; 2]; 2],
        gamepads: &[FlightGamepadObservation],
        held_target_normalized: f64,
        settings: KeyboardControlSettings,
        pilot_target: impl FnOnce(f64) -> Result<TailPilotPositionIntent, TailControlError>,
    ) -> Result<TailFlightTickInput, TailControlError> {
        if !settings.is_valid() {
            return Err(TailControlError::InvalidPilotIntent);
        }
        let held = TailPilotPositionIntent::try_new(held_target_normalized)?.value();
        let mut nose_up = 0.0;
        let mut turn_right = 0.0;
        let mut pilot_position = TailPilotPositionCommand::Hold;
        if self.active {
            let selected = self.select_gamepad(gamepads).copied();
            // Surface channel.
            if self.surface_owner == ChannelOwner::Keyboard {
                let pitch = self.keyboard_axis(FlightControl::NoseUp, FlightControl::NoseDown);
                let targets = [
                    if settings.invert_pitch { -pitch } else { pitch },
                    self.keyboard_axis(FlightControl::TurnRight, FlightControl::TurnLeft),
                ];
                let step = 1.0 / (settings.ramp_seconds * f64::from(PHYSICS_HZ));
                for (ramp, target) in self.keyboard_ramp.iter_mut().zip(targets) {
                    *ramp += (target - *ramp).clamp(-step, step);
                }
                nose_up = settings.demand(self.keyboard_ramp[0]);
                turn_right = settings.demand(self.keyboard_ramp[1]);
                if self.accepted_keys & SURFACE_KEY_MASK == 0 && self.keyboard_ramp == [0.0; 2] {
                    self.surface_owner = ChannelOwner::None;
                }
            } else if self.surface_owner == ChannelOwner::Touch {
                // An armed gamepad takes the surface channel on deflection;
                // the pilot channel keeps its owner either way.
                let stolen = selected.and_then(|sample| self.gamepad_surface_steal(&sample));
                if let Some(demand) = stolen {
                    self.retire_touch_stick();
                    self.surface_owner = ChannelOwner::Gamepad;
                    (nose_up, turn_right) = demand;
                } else if let Some(stick) = self.touch.and_then(|touch| touch.stick) {
                    (nose_up, turn_right) = (stick[0], stick[1]);
                }
            } else if let Some(sample) = selected
                && let Some(demand) = self.gamepad_surface_demand(&sample)
            {
                (nose_up, turn_right) = demand;
            }
            // Pilot channel.
            match self.pilot_owner {
                ChannelOwner::Keyboard => {
                    let movement = self
                        .keyboard_axis(FlightControl::PilotIncrease, FlightControl::PilotDecrease);
                    if movement != 0.0 {
                        pilot_position = TailPilotPositionCommand::Set(pilot_target(
                            movement * settings.pilot_target_rate_mps / f64::from(PHYSICS_HZ),
                        )?);
                    }
                    if let Some(sample) = selected {
                        self.track_gamepad_pilot_axis(&sample);
                    }
                }
                ChannelOwner::Touch => {
                    pilot_position = self.touch_pilot_demand(held);
                    if let Some(sample) = selected {
                        self.track_gamepad_pilot_axis(&sample);
                    }
                }
                ChannelOwner::None | ChannelOwner::Gamepad => {
                    if let Some(sample) = selected {
                        pilot_position = self.gamepad_pilot_demand(&sample, held);
                    }
                }
            }
        }
        let target = |value: f64, bounds: [f64; 2]| {
            if value < 0.0 {
                -value * bounds[0]
            } else {
                value * bounds[1]
            }
        };
        Ok(TailFlightTickInput::new(
            TailPilotIntent::try_new(nose_up, turn_right)?,
            TailRateTarget::try_new(
                target(nose_up, body_rate_bounds[0]),
                target(turn_right, body_rate_bounds[1]),
            )?,
            pilot_position,
        )
        .with_pilot_motion_admission(
            if self.pilot_rearm_pending.is_some()
                && matches!(pilot_position, TailPilotPositionCommand::Set(_))
            {
                TailPilotMotionAdmission::Rearmed
            } else {
                TailPilotMotionAdmission::Continued
            },
        ))
    }

    /// A protective stop retires gamepad pilot pickup until neutral/crossing admission.
    /// Surface ownership is unaffected.
    pub(crate) fn observe_pilot_stop(&mut self, stopped: bool) {
        if stopped && !self.pilot_stop_observed {
            self.rearm_gamepad_pilot();
            if let Some(touch) = &mut self.touch {
                touch.pilot_picked_up = false;
                touch.previous_pilot = touch.pilot;
                touch.pilot_retake = None;
            }
        }
        self.pilot_stop_observed = stopped;
    }

    /// Consumes a one-shot observation only after an elapsed physics interval commits.
    pub(crate) fn confirm_tick(&mut self, input: TailFlightTickInput, stopped: bool) {
        if input.pilot_motion_admission() == TailPilotMotionAdmission::Rearmed {
            if stopped && self.pilot_rearm_pending == Some(PilotRearmSource::Gamepad) {
                self.rearm_gamepad_pilot();
                self.pilot_stop_observed = true;
            }
            self.pilot_rearm_pending = None;
        }
        if stopped {
            self.observe_pilot_stop(true);
        }
    }

    fn keyboard_axis(&self, positive: FlightControl, negative: FlightControl) -> f64 {
        f64::from(self.accepted_keys & positive.mask() != 0)
            - f64::from(self.accepted_keys & negative.mask() != 0)
    }

    fn rearm_gamepad_surface(&mut self) {
        if self.gamepad_identity.is_some() {
            self.gamepad_surface = GamepadSurfaceAcquisition::WaitingNeutral;
        }
        if self.surface_owner == ChannelOwner::Gamepad {
            self.surface_owner = ChannelOwner::None;
        }
    }

    /// Pilot-channel conflict: another owner took the channel, so the body
    /// axis must pick up the held target again after that owner releases.
    fn conflict_gamepad_pilot(&mut self) {
        self.gamepad_pilot_direction = 0;
        if self.pilot_rearm_pending == Some(PilotRearmSource::Gamepad) {
            self.pilot_rearm_pending = None;
        }
        if self.gamepad_identity.is_some() {
            self.gamepad_pilot = GamepadPilotAcquisition::WaitingPickup { previous: None };
        }
    }

    /// Full pilot rearm after a protective stop or owner reset: neutral
    /// confirmation precedes body-axis pickup.
    fn rearm_gamepad_pilot(&mut self) {
        self.gamepad_pilot_direction = 0;
        if self.pilot_rearm_pending == Some(PilotRearmSource::Gamepad) {
            self.pilot_rearm_pending = None;
        }
        if self.gamepad_identity.is_some() {
            self.gamepad_pilot = GamepadPilotAcquisition::WaitingNeutral;
        }
        if self.pilot_owner == ChannelOwner::Gamepad {
            self.pilot_owner = ChannelOwner::None;
        }
    }

    fn rearm_gamepad(&mut self) {
        self.rearm_gamepad_surface();
        self.rearm_gamepad_pilot();
    }

    fn select_gamepad<'sample>(
        &mut self,
        gamepads: &'sample [FlightGamepadObservation],
    ) -> Option<&'sample FlightGamepadObservation> {
        if let Some(identity) = self.gamepad_identity
            && let Some(current) = gamepads
                .iter()
                .find(|sample| sample.connected && sample.identity == identity)
        {
            return Some(current);
        }
        self.gamepad_pilot_direction = 0;
        if self.pilot_rearm_pending == Some(PilotRearmSource::Gamepad) {
            self.pilot_rearm_pending = None;
        }
        if self.surface_owner == ChannelOwner::Gamepad {
            self.surface_owner = ChannelOwner::None;
        }
        if self.pilot_owner == ChannelOwner::Gamepad {
            self.pilot_owner = ChannelOwner::None;
        }
        let selected = gamepads.iter().find(|sample| sample.connected);
        self.gamepad_identity = selected.map(|sample| sample.identity);
        if selected.is_some() {
            self.gamepad_surface = GamepadSurfaceAcquisition::WaitingNeutral;
            self.gamepad_pilot = GamepadPilotAcquisition::WaitingNeutral;
        } else {
            self.gamepad_surface = GamepadSurfaceAcquisition::Unselected;
            self.gamepad_pilot = GamepadPilotAcquisition::Unselected;
        }
        selected
    }

    fn gamepad_surface_axes(&mut self, sample: &FlightGamepadObservation) -> Option<[f64; 2]> {
        let [Some(nose_up), Some(turn_right), _] = sample.axes else {
            self.rearm_gamepad_surface();
            return None;
        };
        if ![nose_up, turn_right].into_iter().all(f64::is_finite) {
            self.rearm_gamepad_surface();
            return None;
        }
        Some([nose_up, turn_right])
    }

    /// Surface demand while no keyboard/touch owner holds the channel.
    fn gamepad_surface_demand(&mut self, sample: &FlightGamepadObservation) -> Option<(f64, f64)> {
        let axes = self.gamepad_surface_axes(sample)?;
        match self.gamepad_surface {
            GamepadSurfaceAcquisition::Unselected => None,
            GamepadSurfaceAcquisition::WaitingNeutral => {
                if axes.iter().all(|axis| axis.abs() <= GAMEPAD_DEAD_ZONE) {
                    self.gamepad_surface = GamepadSurfaceAcquisition::Active;
                    self.surface_owner = ChannelOwner::Gamepad;
                    Some((0.0, 0.0))
                } else {
                    None
                }
            }
            GamepadSurfaceAcquisition::Active => {
                self.surface_owner = ChannelOwner::Gamepad;
                Some((normalized_axis(axes[0]), normalized_axis(axes[1])))
            }
        }
    }

    /// Armed-gamepad deflection that takes the surface channel from touch.
    fn gamepad_surface_steal(&mut self, sample: &FlightGamepadObservation) -> Option<(f64, f64)> {
        let axes = self.gamepad_surface_axes(sample)?;
        match self.gamepad_surface {
            GamepadSurfaceAcquisition::WaitingNeutral => {
                if axes.iter().all(|axis| axis.abs() <= GAMEPAD_DEAD_ZONE) {
                    self.gamepad_surface = GamepadSurfaceAcquisition::Active;
                }
                None
            }
            GamepadSurfaceAcquisition::Active => axes
                .iter()
                .any(|axis| axis.abs() > GAMEPAD_DEAD_ZONE)
                .then(|| (normalized_axis(axes[0]), normalized_axis(axes[1]))),
            GamepadSurfaceAcquisition::Unselected => None,
        }
    }

    /// Records the body axis while keyboard/touch owns the pilot channel, so
    /// pickup after release is judged from movement after the conflict.
    fn track_gamepad_pilot_axis(&mut self, sample: &FlightGamepadObservation) {
        if self.pilot_stop_observed {
            // A protective stop keeps the neutral-confirmation requirement;
            // tracking must not downgrade it to pickup alone.
            if self.gamepad_identity.is_some() {
                self.gamepad_pilot = GamepadPilotAcquisition::WaitingNeutral;
            }
            return;
        }
        match sample.axes[2] {
            Some(axis) if axis.is_finite() => {
                if self.gamepad_identity.is_some() {
                    self.gamepad_pilot = GamepadPilotAcquisition::WaitingPickup {
                        previous: Some(normalized_axis(axis)),
                    };
                }
            }
            _ => {
                if self.gamepad_identity.is_some() {
                    self.gamepad_pilot = GamepadPilotAcquisition::WaitingNeutral;
                }
            }
        }
    }

    /// Pilot demand while no keyboard/touch owner holds the channel.
    fn gamepad_pilot_demand(
        &mut self,
        sample: &FlightGamepadObservation,
        held_target: f64,
    ) -> TailPilotPositionCommand {
        let Some(axis) = sample.axes[2].filter(|axis| axis.is_finite()) else {
            self.rearm_gamepad_pilot();
            return TailPilotPositionCommand::Hold;
        };
        let position = normalized_axis(axis);
        match self.gamepad_pilot {
            GamepadPilotAcquisition::Unselected => TailPilotPositionCommand::Hold,
            GamepadPilotAcquisition::WaitingNeutral => {
                if axis.abs() <= GAMEPAD_DEAD_ZONE {
                    if position == held_target {
                        self.gamepad_pilot = GamepadPilotAcquisition::Active;
                        self.pilot_owner = ChannelOwner::Gamepad;
                    } else {
                        self.gamepad_pilot = GamepadPilotAcquisition::WaitingPickup {
                            previous: Some(position),
                        };
                    }
                }
                TailPilotPositionCommand::Hold
            }
            GamepadPilotAcquisition::WaitingPickup { previous } => {
                let picked_up = previous.is_some_and(|previous| {
                    (previous <= held_target && held_target <= position)
                        || (position <= held_target && held_target <= previous)
                });
                if picked_up {
                    self.gamepad_pilot = GamepadPilotAcquisition::Active;
                    self.pilot_owner = ChannelOwner::Gamepad;
                } else {
                    self.gamepad_pilot = GamepadPilotAcquisition::WaitingPickup {
                        previous: Some(position),
                    };
                }
                TailPilotPositionCommand::Hold
            }
            GamepadPilotAcquisition::Active => {
                self.pilot_owner = ChannelOwner::Gamepad;
                let direction = pilot_direction(position);
                if direction != 0 && direction != self.gamepad_pilot_direction {
                    self.pilot_rearm_pending = Some(PilotRearmSource::Gamepad);
                }
                self.gamepad_pilot_direction = direction;
                TailPilotPositionCommand::Set(
                    TailPilotPositionIntent::try_new(position).expect("normalized finite axis"),
                )
            }
        }
    }
}

fn pilot_direction(value: f64) -> i8 {
    if value > 0.0 {
        1
    } else if value < 0.0 {
        -1
    } else {
        0
    }
}

fn normalized_axis(value: f64) -> f64 {
    let clamped = value.clamp(-1.0, 1.0);
    if clamped.abs() <= GAMEPAD_DEAD_ZONE {
        0.0
    } else {
        clamped.signum() * (clamped.abs() - GAMEPAD_DEAD_ZONE) / (1.0 - GAMEPAD_DEAD_ZONE)
    }
}

#[cfg(test)]
mod tests;
