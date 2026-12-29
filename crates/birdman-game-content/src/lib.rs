#![no_std]
//! Registered physical content prepared independently of platform and rendering resources.

extern crate alloc;

mod aircraft;
mod shape;
mod structure;

pub use aircraft::{
    AircraftContactBuffer, AircraftContactShape, AircraftDefinition, AircraftDefinitionError,
    PLAYABLE_AIRCRAFT_JSON, playable_aircraft,
};
pub use shape::{AircraftShape, AirfoilFace, ContactSampling, ShapeError, SurfaceShape};
pub use structure::{StructuralAttachment, StructuralGeometry, StructuralPart, StructuralPartKind};

/// Original registered geographic features and their source metadata.
pub const VENUE_FEATURES_JSON: &[u8] = include_bytes!("../../../assets/biwa-venue-features.json");

/// Original registered Analysis map and fixed-camera source metadata.
pub const VENUE_ANALYSIS_JSON: &[u8] = include_bytes!("../../../assets/biwa-analysis-map.json");

/// Original default controller, decoded through the same contract as selected files.
pub const DEFAULT_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/default-rate-v1.json");

/// Original bundled analyzer-autopilot controller (command slew 0.10 rad/s).
pub const AUTOPILOT_SLEW010_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-slew010-v1.json");

/// Original bundled analyzer-autopilot controller (exponential-decay inner
/// loop, alpha-guard threshold 0.110 rad).
pub const AUTOPILOT_EXP06_G0110_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-exp06-g0110-v1.json");

/// Original bundled analyzer distance-lineage controller
/// (guardkq-cruise87), premised on a correctly placed centre of gravity.
pub const AUTOPILOT_GUARDKQ_CRUISE87_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-guardkq-cruise87-v1.json");

/// Original bundled analyzer quiet-lineage controller
/// (cruise87-slew009-flare05), premised on a correctly placed centre
/// of gravity.
pub const AUTOPILOT_CRUISE87_SLEW009_FLARE05_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-cruise87-slew009-flare05-v1.json");

/// Original bundled analyzer disturbance-observer controller, absorbing
/// an unknown composite centre-of-gravity offset.
pub const AUTOPILOT_DOB_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-dob-v1.json");

/// Original bundled analyzer survival-lineage controller (turb212)
/// for harsh environments.
pub const AUTOPILOT_TURB212_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-turb212-v1.json");

/// Original bundled analyzer quiet survival-lineage controller
/// (quiet1) for harsh environments.
pub const AUTOPILOT_QUIET1_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-quiet1-v1.json");

/// Original bundled analyzer survival-synthesis controller (turb231)
/// for harsh environments, adapted to true-state observation.
pub const AUTOPILOT_TURB231_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-turb231-v1.json");

/// Original bundled analyzer quiet-representative controller
/// (relerr14-ev02) adapted to true-state observation.
pub const AUTOPILOT_QUIET_RELERR14_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-quiet-relerr14-v1.json");

/// Original bundled analyzer formal balanced controller
/// (phase2-ev015win27-holdjump) as the protection-template form.
pub const AUTOPILOT_EV015_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-ev015-v1.json");

/// Original bundled analyzer quiet controller with the ev015
/// reversal-FDI gate enabled.
pub const AUTOPILOT_QUIET_EV015_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-quiet-ev015-v1.json");

/// Original bundled analyzer CG-representative tail damper with
/// the var4 demand-variance FDI floor.
pub const AUTOPILOT_CG_VAR4_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-cg-var4-v1.json");

/// Original bundled analyzer distance representative
/// (d-win20lag01) as the protection-template form.
pub const AUTOPILOT_DISTANCE_WIN20LAG01_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-distance-win20lag01-v1.json");

/// Original bundled analyzer quiet representative q-ev015 with
/// the detector gate exactly as measured.
pub const AUTOPILOT_QUIET_EV015_EXACT_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-quiet-ev015-exact-v1.json");

/// Original bundled analyzer CG robust candidate amp05trap
/// ticks8 tail damper with the window-1.8 s var4 FDI floor.
pub const AUTOPILOT_CG_TICKS8_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-cg-ticks8-v1.json");

/// Original bundled analyzer CG robust candidate gateT2 tail
/// damper with the evidence-0.15 s, window-2.0 s var4 FDI floor.
pub const AUTOPILOT_CG_GATET2_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-cg-gatet2-v1.json");

/// Original bundled analyzer quiet representative candidate
/// q-win16 with the evidence-0.15 s, window-1.6 s var4 FDI floor.
pub const AUTOPILOT_QUIET_WIN16_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-quiet-win16-v1.json");

/// Original bundled analyzer spanwise deep successor
/// vf91+kbank025 transferable elements on the ev015 form.
pub const AUTOPILOT_SPANWISE_VF91_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-spanwise-vf91-v1.json");

/// Original bundled analyzer balanced survivor c96k275rtau025
/// transferable elements on the ev015 form.
pub const AUTOPILOT_BALANCED_C96_CONTROLLER_JSON: &[u8] =
    include_bytes!("../../../assets/controllers/autopilot-balanced-c96-v1.json");
