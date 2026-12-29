pub mod execution;
mod wasm;

use birdman_game_content::{
    AUTOPILOT_BALANCED_C96_CONTROLLER_JSON, AUTOPILOT_CG_GATET2_CONTROLLER_JSON,
    AUTOPILOT_CG_TICKS8_CONTROLLER_JSON, AUTOPILOT_CG_VAR4_CONTROLLER_JSON,
    AUTOPILOT_CRUISE87_SLEW009_FLARE05_CONTROLLER_JSON,
    AUTOPILOT_DISTANCE_WIN20LAG01_CONTROLLER_JSON, AUTOPILOT_DOB_CONTROLLER_JSON,
    AUTOPILOT_EV015_CONTROLLER_JSON, AUTOPILOT_EXP06_G0110_CONTROLLER_JSON,
    AUTOPILOT_GUARDKQ_CRUISE87_CONTROLLER_JSON, AUTOPILOT_QUIET_EV015_CONTROLLER_JSON,
    AUTOPILOT_QUIET_EV015_EXACT_CONTROLLER_JSON, AUTOPILOT_QUIET_RELERR14_CONTROLLER_JSON,
    AUTOPILOT_QUIET_WIN16_CONTROLLER_JSON, AUTOPILOT_QUIET1_CONTROLLER_JSON,
    AUTOPILOT_SLEW010_CONTROLLER_JSON, AUTOPILOT_SPANWISE_VF91_CONTROLLER_JSON,
    AUTOPILOT_TURB212_CONTROLLER_JSON, AUTOPILOT_TURB231_CONTROLLER_JSON, AircraftDefinition,
    AircraftDefinitionError, DEFAULT_CONTROLLER_JSON,
};
use birdman_game_core::{
    AnalyzerAutopilotTrimPoint, AnalyzerAutopilotTrimTable, ControllerReference, TailControlProfile,
};
use birdman_game_format::controller::{
    BundledControllerKind, ControllerDocument, ControllerFormatError, ControllerValidationIssue,
    PitchControllerDocument,
};

/// Commanded speeds of the aircraft trim table resolved for the analyzer
/// autopilot, covering the flare speed through the headwind cruise cap.
const AUTOPILOT_TRIM_SPEEDS_MPS: [f64; 8] = [7.2, 7.6, 8.0, 8.6, 9.25, 10.0, 10.6, 11.2];

/// Original bytes of one bundled controller document.
pub fn bundled_controller_json(kind: BundledControllerKind) -> &'static [u8] {
    match kind {
        BundledControllerKind::DefaultRate => DEFAULT_CONTROLLER_JSON,
        BundledControllerKind::AutopilotSlew010 => AUTOPILOT_SLEW010_CONTROLLER_JSON,
        BundledControllerKind::AutopilotExp06G0110 => AUTOPILOT_EXP06_G0110_CONTROLLER_JSON,
        BundledControllerKind::AutopilotGuardKqCruise87 => {
            AUTOPILOT_GUARDKQ_CRUISE87_CONTROLLER_JSON
        }
        BundledControllerKind::AutopilotCruise87Slew009Flare05 => {
            AUTOPILOT_CRUISE87_SLEW009_FLARE05_CONTROLLER_JSON
        }
        BundledControllerKind::AutopilotDob => AUTOPILOT_DOB_CONTROLLER_JSON,
        BundledControllerKind::AutopilotTurb212 => AUTOPILOT_TURB212_CONTROLLER_JSON,
        BundledControllerKind::AutopilotQuiet1 => AUTOPILOT_QUIET1_CONTROLLER_JSON,
        BundledControllerKind::AutopilotTurb231 => AUTOPILOT_TURB231_CONTROLLER_JSON,
        BundledControllerKind::AutopilotQuietRelerr14 => AUTOPILOT_QUIET_RELERR14_CONTROLLER_JSON,
        BundledControllerKind::AutopilotEv015 => AUTOPILOT_EV015_CONTROLLER_JSON,
        BundledControllerKind::AutopilotQuietEv015 => AUTOPILOT_QUIET_EV015_CONTROLLER_JSON,
        BundledControllerKind::AutopilotCgVar4 => AUTOPILOT_CG_VAR4_CONTROLLER_JSON,
        BundledControllerKind::AutopilotDistanceWin20Lag01 => {
            AUTOPILOT_DISTANCE_WIN20LAG01_CONTROLLER_JSON
        }
        BundledControllerKind::AutopilotQuietEv015Exact => {
            AUTOPILOT_QUIET_EV015_EXACT_CONTROLLER_JSON
        }
        BundledControllerKind::AutopilotCgTicks8 => AUTOPILOT_CG_TICKS8_CONTROLLER_JSON,
        BundledControllerKind::AutopilotCgGateT2 => AUTOPILOT_CG_GATET2_CONTROLLER_JSON,
        BundledControllerKind::AutopilotQuietWin16 => AUTOPILOT_QUIET_WIN16_CONTROLLER_JSON,
        BundledControllerKind::AutopilotSpanwiseVf91 => AUTOPILOT_SPANWISE_VF91_CONTROLLER_JSON,
        BundledControllerKind::AutopilotBalancedC96 => AUTOPILOT_BALANCED_C96_CONTROLLER_JSON,
    }
}
use sha2::{Digest, Sha256};

/// Selected independently validated controller and its exact original bytes.
pub struct SelectedController {
    original: Vec<u8>,
    document: ControllerDocument,
    raw_sha256: String,
    identity: [u8; 32],
}

impl SelectedController {
    /// Validates the document independently of the selected aircraft.
    pub fn decode(original: Vec<u8>) -> Result<Self, ControllerFormatError> {
        let document = ControllerDocument::decode_json(&original)?;
        let raw_sha256: String = Sha256::digest(&original)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let identity =
            birdman_game_format::controller_identity(&document.controller_id, &raw_sha256);
        Ok(Self {
            original,
            document,
            raw_sha256,
            identity,
        })
    }

    /// Selects the bundled document through the same independent validation path.
    pub fn bundled() -> Result<Self, ControllerFormatError> {
        Self::from_bundled(BundledControllerKind::DefaultRate)
    }

    /// Selects one bundled document through the same independent validation
    /// path as a loaded controller file.
    pub fn from_bundled(kind: BundledControllerKind) -> Result<Self, ControllerFormatError> {
        Self::decode(bundled_controller_json(kind).to_vec())
    }

    /// Borrows independently validated settings.
    pub fn document(&self) -> &ControllerDocument {
        &self.document
    }
    /// Borrows exact source bytes for persistence.
    pub fn original(&self) -> &[u8] {
        &self.original
    }
    /// Original source SHA-256, independently of the selected aircraft.
    pub fn raw_sha256(&self) -> &str {
        &self.raw_sha256
    }
    /// Fixed-size controller identity sealed into a flight.
    pub const fn identity(&self) -> [u8; 32] {
        self.identity
    }

    /// Identifies the actual bundled source without interpreting matching user identifiers.
    pub fn is_bundled(&self) -> bool {
        self.original == DEFAULT_CONTROLLER_JSON
    }

    /// Identifies which bundled document this selection's exact bytes are,
    /// when they match one; a loaded file with a bundled identifier but
    /// different bytes is not a bundled selection.
    pub fn bundled_kind(&self) -> Option<BundledControllerKind> {
        BundledControllerKind::ALL
            .into_iter()
            .find(|kind| self.original == bundled_controller_json(*kind))
    }

    /// Resolves the current pair; failure blocks flight preparation, not selection.
    pub fn prepare(
        &self,
        aircraft: &AircraftDefinition,
    ) -> Result<TailControlProfile, ControllerPreparationError> {
        let trim = aircraft
            .trim()
            .map_err(ControllerPreparationError::Aircraft)?;
        let issues =
            self.document
                .pair_issues(aircraft.document(), trim.theta_rad(), trim.alpha_rad());
        if !issues.is_empty() {
            return Err(ControllerPreparationError::Pair(issues));
        }
        let mut reference =
            ControllerReference::try_new(trim.theta_rad(), trim.conditions().airspeed_mps())
                .map_err(|cause| {
                    ControllerPreparationError::Document(ControllerFormatError::Core(cause))
                })?;
        if let PitchControllerDocument::AnalyzerAutopilot { autopilot } = self.document.pitch {
            // The trim table is aircraft-derived: solve the movable-pilot
            // trim position and pitch at each commanded speed of the
            // selected aircraft. Speeds whose trim does not solve (below
            // the aircraft's minimum trim speed) are omitted and the
            // table clamps to its lowest row, as in the analyzer.
            let mut points = Vec::new();
            let mut last_error = None;
            for speed_mps in AUTOPILOT_TRIM_SPEEDS_MPS {
                match aircraft.trim_at_speed(speed_mps, autopilot.trim.alpha_bounds_rad) {
                    Ok(solved) => points.push(AnalyzerAutopilotTrimPoint {
                        speed_mps,
                        pilot_position_m: solved.pilot_position_m(),
                        pitch_rad: solved.theta_rad(),
                    }),
                    Err(cause) => last_error = Some(cause),
                }
            }
            if points.len() < 2 {
                return Err(ControllerPreparationError::Aircraft(
                    last_error.expect("fewer than two solved speeds implies a trim failure"),
                ));
            }
            let trim_table = AnalyzerAutopilotTrimTable::try_new(&points).map_err(|cause| {
                ControllerPreparationError::Document(ControllerFormatError::Core(cause))
            })?;
            reference = reference.with_autopilot_trim_table(trim_table);
        }
        self.document
            .core_profile(reference, trim.alpha_rad())
            .map_err(ControllerPreparationError::Document)
    }
}

/// A selected controller's intrinsic preparation or latest aircraft-pair diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerPreparationError {
    /// Controller source is unavailable or intrinsically invalid.
    Document(ControllerFormatError),
    /// Aircraft source is unavailable or could not resolve its trim.
    Aircraft(AircraftDefinitionError),
    /// Independently valid sources violate one or more pair constraints.
    Pair(Vec<ControllerValidationIssue>),
}

impl core::fmt::Display for ControllerPreparationError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Document(cause) => write!(f, "{cause}"),
            Self::Aircraft(cause) => write!(f, "{cause}"),
            Self::Pair(issues) => {
                for (index, issue) in issues.iter().enumerate() {
                    if index > 0 {
                        f.write_str("\n")?;
                    }
                    write!(f, "{issue}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for ControllerPreparationError {}
