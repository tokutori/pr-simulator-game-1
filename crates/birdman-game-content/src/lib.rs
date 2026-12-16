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
