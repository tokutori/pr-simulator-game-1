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
