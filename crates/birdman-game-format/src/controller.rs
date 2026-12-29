//! Independent controller documents and aircraft/controller pair diagnostics.

use alloc::{format, string::String, vec::Vec};
use birdman_game_core::{
    AnalyzerAutopilotAlphaGuard, AnalyzerAutopilotFlare, AnalyzerAutopilotInnerLoop,
    AnalyzerAutopilotOuterLoop, AnalyzerAutopilotParams, AnalyzerAutopilotProtection,
    AnalyzerAutopilotSchedule, AnalyzerAutopilotTrim, AnalyzerHeadingHoldParams,
    AnalyzerReversalFdi, ControllerReference, PidConfig, PitchController, TailAngleOfAttackGuard,
    TailControlError, TailControlProfile, YawController,
};
use serde::{Deserialize, Serialize};

/// Supported independent controller document contract.
pub const CONTROLLER_SCHEMA_VERSION: u32 = 1;
/// Maximum original controller JSON size, before decoding.
pub const MAX_CONTROLLER_JSON_BYTES: usize = 64 * 1024;

/// Controller documents bundled with the game and selectable in Setup.
/// Selecting one persists its exact original bytes through the same
/// storage path as a loaded controller file, so record identity and
/// Personal Best separation follow the document SHA-256.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BundledControllerKind {
    /// Default two-axis rate-P controller.
    DefaultRate,
    /// Analyzer elevator autopilot, command slew 0.10 rad/s.
    AutopilotSlew010,
    /// Analyzer elevator autopilot, exponential-decay inner loop
    /// (lambda 0.6 /s) with alpha-guard threshold 0.110 rad.
    AutopilotExp06G0110,
    /// Analyzer distance lineage (guardkq-cruise87): cruise 8.7 m/s,
    /// capped/fading alpha guard, MacCready speed-to-fly. Premised on
    /// a correctly placed centre of gravity.
    AutopilotGuardKqCruise87,
    /// Analyzer quiet lineage (cruise87-slew009-flare05-kt08-kdv001):
    /// cruise 8.7 m/s, slew 0.09 rad/s, monotone flare reference and
    /// speed-derivative damping suppressing vibration in every band.
    /// Premised on a correctly placed centre of gravity.
    AutopilotCruise87Slew009Flare05,
    /// Analyzer disturbance-observer autopilot: the trim state is a
    /// disturbance estimate with a wide clamp, absorbing an unknown
    /// composite centre-of-gravity offset.
    AutopilotDob,
    /// Analyzer survival lineage (turb212): excursion-relaxed slew,
    /// speed-floor and guard protection, MacCready and energy terms
    /// for harsh environments. The heading gain is the established
    /// 0.6: the analyzer soft hold was priced for sensor heading
    /// error, and the built-in template observes true heading.
    AutopilotTurb212,
    /// Analyzer quiet survival lineage (quiet1): exponential-decay
    /// inner loop behind the same protection package as the turb
    /// lineage, with the established heading gain for true-heading
    /// observation.
    AutopilotQuiet1,
    /// Analyzer survival synthesis (turb231-rud005-rtau05-hest1)
    /// adapted to true-state observation: the transferable element
    /// is the fast MacCready estimate (tau 0.8 s) on the turb212
    /// protection package. The heading-fusion and vertical-wind
    /// estimators and the soft heading hold price sensor heading
    /// error, which the built-in template does not observe, so the
    /// established heading gain 0.6 is kept as for turb212.
    AutopilotTurb231,
    /// Analyzer quiet representative (relerr14-ev02, stage 51 C)
    /// adapted to true-state observation: the transferable element
    /// is the capped alpha guard (gcap03) on the quiet lineage; the
    /// ev02 reversal-FDI element and the guard-cap release price
    /// sensor error, so the protection block explicitly disables
    /// the FDI and the heading gain is retuned for truth to 1.0
    /// (stage 52 C sweep on the formal law).
    AutopilotQuietRelerr14,
    /// Analyzer formal balanced law (phase2-ev015win27-holdjump,
    /// stage 52 A) adapted to true-state observation as the plan-2
    /// protection-template form: the turb231 truth document plus
    /// the ev015 reversal FDI enabled and heading gain 1.0. Truth
    /// flights are identical to the FDI-off form in every weather
    /// (stage 53/54); the FDI prices the reversed-elevator fault
    /// of the sensor configuration.
    AutopilotEv015,
    /// Analyzer quiet representative with the ev015 gate
    /// (q-ev015, stage 53 D) as the plan-2 protection-template
    /// form: the quiet-relerr14 truth document with the reversal
    /// FDI enabled at the 0.15 s evidence floor.
    AutopilotQuietEv015,
    /// Analyzer CG representative tail element (sched90 damper
    /// with the ev02win27var4 detector gate, stage 52 F/53 F)
    /// adapted to true-state observation: only the tail damper
    /// (pitch-rate gain 0.2 s, attitude assist 0.08, command slew
    /// 0.0349 rad/s) and the var4 demand-variance FDI floor
    /// transfer; the pilot centre-of-gravity schedule that carries
    /// the CG division is pilot-operated in the game, so this
    /// document automates no speed, flare or centre of gravity.
    AutopilotCgVar4,
    /// Analyzer distance representative (d-win20lag01, stage 55 B:
    /// slew015-guardkq-cruise875-ksink023 law behind the
    /// ev02win20lag01-holdjump detector gate) adapted to true-state
    /// observation as the plan-2 protection-template form: cruise
    /// 8.75 m/s, sink gain 0.23, capped alpha guard, MacCready
    /// speed-to-fly, reversal FDI at the ev02 floor with window
    /// 2.0 s and the var4 demand-variance floor, heading gain 1.0.
    /// The q_dot lag 0.1 s and heading estimator price sensor error
    /// and have no template field. Premised on a correctly placed
    /// centre of gravity.
    AutopilotDistanceWin20Lag01,
    /// Analyzer quiet representative q-ev015 (stage 55 B) with the
    /// detector gate exactly as measured (evidence floor 0.15 s,
    /// window 1.5 s, phase mode 0, demand-variance floor
    /// 4e-4 rad2, hold-aware jump), as the plan-2
    /// protection-template form. The stage54 quiet-ev015 document
    /// (window 2.7 s, phase mode 2, no variance floor) is preserved
    /// unchanged.
    AutopilotQuietEv015Exact,
    /// Analyzer CG robust candidate amp05trap ticks8 (stage 55 D:
    /// sched90 damper behind the settle-probe gate, amplitude
    /// 0.05 rad, signature 8 ticks, window 1.8 s) adapted to
    /// true-state observation: only the tail damper and the
    /// window-1.8 s var4-floor reversal FDI transfer; the probe
    /// injection and the pilot centre-of-gravity schedule do not,
    /// so this document automates no speed, flare, heading hold or
    /// centre of gravity. The cg-var4 document is preserved.
    AutopilotCgTicks8,
    /// Analyzer CG robust candidate gateT2 (stage 56 D, confirmed
    /// on independent sets in stage 57 B: the ticks8 sched90
    /// damper behind the settle-probe gate with evidence start
    /// 0.15 s, window 2.0 s and q_dot lag 0.1 s) adapted to
    /// true-state observation as the plan-2 protection-template
    /// form: only the tail damper and the evidence-0.15 s,
    /// window-2.0 s var4-floor reversal FDI transfer; the q_dot
    /// lag, probe injection and pilot centre-of-gravity schedule
    /// do not, so this document automates no speed, flare,
    /// heading hold or centre of gravity. The cg-ticks8 and
    /// cg-var4 documents are preserved; win27lag01 differs from
    /// cg-var4 only in q_dot lag and is not bundled separately.
    AutopilotCgGateT2,
    /// Analyzer quiet representative candidate q-win16 (stage 59 C:
    /// relerr14 quiet law behind the ev015win16lag01thr17 detector
    /// gate, evidence floor 0.15 s, window 1.6 s, phase mode 0,
    /// demand-variance floor 4e-4 rad2, hold-aware jump, early
    /// threshold 1.7, q_dot lag 0.1 s) adapted to true-state
    /// observation as the plan-2 protection-template form: the
    /// quiet-ev015-exact document with window 1.6 s. The early
    /// threshold and q_dot lag price sensor error and have no
    /// template field. The quiet-ev015-exact and quiet-ev015
    /// documents are preserved unchanged; the CG representative
    /// candidate lag02 differs from cg-var4 only in q_dot lag
    /// (0.2 s) and is not bundled separately. The CG
    /// representative candidate lag026 (stage 61 B, q_dot lag
    /// 0.26 s) likewise differs from cg-var4 only in q_dot lag
    /// and is not bundled separately (stage 62 D).
    AutopilotQuietWin16,
    /// Analyzer spanwise deep successor vf91+kbank025 (stage
    /// 61 E: cruise 10.0 m/s, speed floor 9.1 m/s, rudder
    /// heading gain 2.75, bank gain -0.25, rudder tau 0.1 s,
    /// disturbance-observer limit 0.17, deadband and adapt
    /// limit, heading estimator, settle probe) adapted to
    /// true-state observation as the plan-2 protection-template
    /// form: the ev015 document with cruise offset for
    /// 10.0 m/s, speed floor 9.1 m/s, heading gain 2.75,
    /// rudder tau 0.1 s and disturbance limit 0.17 rad. The
    /// bank gain, deadband, adapt, estimator and probe have
    /// no template field and do not transfer, so the
    /// spanwise/crosswind sensor efficacy of the measured
    /// form is unverified in this document. The ev015 and
    /// turb231 documents are preserved unchanged.
    AutopilotSpanwiseVf91,
    /// Analyzer balanced survivor c96k275rtau025 (stage 63 E:
    /// cruise 9.6 m/s, rudder heading gain 2.75, rudder tau
    /// 0.25 s on the turb231 lineage) adapted to true-state
    /// observation as the plan-2 protection-template form: the
    /// ev015 document with cruise offset for 9.6 m/s, heading
    /// gain 2.75 and rudder tau 0.25 s, ev015 reversal FDI
    /// retained. The dobadapt, probe, settle, amp065,
    /// holdjump and estimator elements have no template field
    /// and do not transfer, so sensor efficacy of the measured
    /// form is unverified in this document. The ev015 and
    /// spanwise-vf91 documents are preserved unchanged.
    AutopilotBalancedC96,
}

impl BundledControllerKind {
    /// Every bundled controller in Setup presentation order.
    pub const ALL: [Self; 20] = [
        Self::DefaultRate,
        Self::AutopilotSlew010,
        Self::AutopilotExp06G0110,
        Self::AutopilotGuardKqCruise87,
        Self::AutopilotCruise87Slew009Flare05,
        Self::AutopilotDob,
        Self::AutopilotTurb212,
        Self::AutopilotQuiet1,
        Self::AutopilotTurb231,
        Self::AutopilotQuietRelerr14,
        Self::AutopilotEv015,
        Self::AutopilotQuietEv015,
        Self::AutopilotCgVar4,
        Self::AutopilotDistanceWin20Lag01,
        Self::AutopilotQuietEv015Exact,
        Self::AutopilotCgTicks8,
        Self::AutopilotCgGateT2,
        Self::AutopilotQuietWin16,
        Self::AutopilotSpanwiseVf91,
        Self::AutopilotBalancedC96,
    ];

    /// Stable controller identifier declared by the bundled document.
    pub const fn controller_id(self) -> &'static str {
        match self {
            Self::DefaultRate => "bpg-tail-rate-v1",
            Self::AutopilotSlew010 => "autopilot-slew010-v1",
            Self::AutopilotExp06G0110 => "autopilot-exp06-g0110-v1",
            Self::AutopilotGuardKqCruise87 => "autopilot-guardkq-cruise87-v1",
            Self::AutopilotCruise87Slew009Flare05 => "autopilot-cruise87-slew009-flare05-v1",
            Self::AutopilotDob => "autopilot-dob-v1",
            Self::AutopilotTurb212 => "autopilot-turb212-v1",
            Self::AutopilotQuiet1 => "autopilot-quiet1-v1",
            Self::AutopilotTurb231 => "autopilot-turb231-v1",
            Self::AutopilotQuietRelerr14 => "autopilot-quiet-relerr14-v1",
            Self::AutopilotEv015 => "autopilot-ev015-v1",
            Self::AutopilotQuietEv015 => "autopilot-quiet-ev015-v1",
            Self::AutopilotCgVar4 => "autopilot-cg-var4-v1",
            Self::AutopilotDistanceWin20Lag01 => "autopilot-distance-win20lag01-v1",
            Self::AutopilotQuietEv015Exact => "autopilot-quiet-ev015-exact-v1",
            Self::AutopilotCgTicks8 => "autopilot-cg-ticks8-v1",
            Self::AutopilotCgGateT2 => "autopilot-cg-gatet2-v1",
            Self::AutopilotQuietWin16 => "autopilot-quiet-win16-v1",
            Self::AutopilotSpanwiseVf91 => "autopilot-spanwise-vf91-v1",
            Self::AutopilotBalancedC96 => "autopilot-balanced-c96-v1",
        }
    }

    /// Stable presentation slug naming this bundled controller.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::DefaultRate => "default-rate",
            Self::AutopilotSlew010 => "autopilot-slew010",
            Self::AutopilotExp06G0110 => "autopilot-exp06-g0110",
            Self::AutopilotGuardKqCruise87 => "autopilot-guardkq-cruise87",
            Self::AutopilotCruise87Slew009Flare05 => "autopilot-cruise87-slew009-flare05",
            Self::AutopilotDob => "autopilot-dob",
            Self::AutopilotTurb212 => "autopilot-turb212",
            Self::AutopilotQuiet1 => "autopilot-quiet1",
            Self::AutopilotTurb231 => "autopilot-turb231",
            Self::AutopilotQuietRelerr14 => "autopilot-quiet-relerr14",
            Self::AutopilotEv015 => "autopilot-ev015",
            Self::AutopilotQuietEv015 => "autopilot-quiet-ev015",
            Self::AutopilotCgVar4 => "autopilot-cg-var4",
            Self::AutopilotDistanceWin20Lag01 => "autopilot-distance-win20lag01",
            Self::AutopilotQuietEv015Exact => "autopilot-quiet-ev015-exact",
            Self::AutopilotCgTicks8 => "autopilot-cg-ticks8",
            Self::AutopilotCgGateT2 => "autopilot-cg-gatet2",
            Self::AutopilotQuietWin16 => "autopilot-quiet-win16",
            Self::AutopilotSpanwiseVf91 => "autopilot-spanwise-vf91",
            Self::AutopilotBalancedC96 => "autopilot-balanced-c96",
        }
    }

    /// Shared presentation label naming this bundled controller.
    pub const fn label(self) -> &'static str {
        match self {
            Self::DefaultRate => "既定（rate）",
            Self::AutopilotSlew010 => "オートパイロット slew010",
            Self::AutopilotExp06G0110 => "オートパイロット exp06-g0110",
            Self::AutopilotGuardKqCruise87 => "オートパイロット guardkq-cruise87（距離）",
            Self::AutopilotCruise87Slew009Flare05 => {
                "オートパイロット cruise87-slew009-flare05（静穏）"
            }
            Self::AutopilotDob => "オートパイロット dob（重心ずれ）",
            Self::AutopilotTurb212 => "オートパイロット turb212（頑健）",
            Self::AutopilotQuiet1 => "オートパイロット quiet1（静穏・頑健）",
            Self::AutopilotTurb231 => "オートパイロット turb231（頑健・ガスト対応）",
            Self::AutopilotQuietRelerr14 => "オートパイロット quiet-relerr14（静穏・真値）",
            Self::AutopilotEv015 => "オートパイロット ev015（正式型・逆接続検知）",
            Self::AutopilotQuietEv015 => "オートパイロット quiet-ev015（静穏・逆接続検知）",
            Self::AutopilotCgVar4 => "オートパイロット cg-var4（尾翼ダンパ・逆接続検知）",
            Self::AutopilotDistanceWin20Lag01 => {
                "オートパイロット distance-win20lag01（距離・逆接続検知）"
            }
            Self::AutopilotQuietEv015Exact => {
                "オートパイロット quiet-ev015-exact（静穏・逆接続検知）"
            }
            Self::AutopilotCgTicks8 => "オートパイロット cg-ticks8（尾翼ダンパ・頑健・逆接続検知）",
            Self::AutopilotCgGateT2 => "オートパイロット cg-gatet2（尾翼ダンパ・頑健・逆接続検知）",
            Self::AutopilotQuietWin16 => "オートパイロット quiet-win16（静穏・逆接続検知）",
            Self::AutopilotSpanwiseVf91 => {
                "オートパイロット spanwise-vf91（spanwise深部・逆接続検知）"
            }
            Self::AutopilotBalancedC96 => "オートパイロット balanced-c96（均衡・逆接続検知）",
        }
    }

    /// One-line presentation description: character, strength and
    /// weakness. Every controller moves only the tail surfaces; the
    /// pilot position (centre of gravity) is always pilot-operated.
    pub const fn description(self) -> &'static str {
        match self {
            Self::DefaultRate => {
                "角速度だけの素直な減衰。速度・フレアは自動化されず、距離と失速余裕はパイロット次第。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotSlew010 => {
                "速度・フレア自動で穏やかな均衡型。厳しい環境向けの保護は最小限。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotExp06G0110 => {
                "指数減衰で滑らかに姿勢へ接近し失速余裕に寄せた型。距離は控えめ。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotGuardKqCruise87 => {
                "重心が合えば距離最優先。重心ずれと厳しい環境には弱い。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotCruise87Slew009Flare05 => {
                "重心が合えば全帯域で最も静穏。重心ずれには弱い。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotDob => {
                "未知の重心ずれを外乱推定で吸収する。距離と静穏性は中庸。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotTurb212 => {
                "厳しい環境向けの保護一式。穏やかな条件では距離・静穏で劣る。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotQuiet1 => {
                "厳環境保護に静穏な内側ループを併せ、舵移動が少ない。距離は控えめ。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotTurb231 => {
                "turb212系で下降流・ガストへの速度調整が速い。穏やかな条件の距離は控えめ。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotQuietRelerr14 => {
                "静穏代表の真値適応形で舵移動が少なく失速余裕に寄せる。重心ずれと厳しい環境には弱い。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotEv015 => {
                "正式均衡型の真値適応形で厳しい環境と下降流に強く、昇降舵逆接続を検知して反転する。穏やかな条件の距離は控えめで誤検知の残存がある。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotQuietEv015 => {
                "静穏代表へ逆接続検知を加えた形で舵移動が少なく失速余裕に寄せる。重心ずれと厳しい環境には弱い。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotCgVar4 => {
                "重心部門代表win27lag01・代表候補lag02・lag026と真値で同一の尾翼ダンパだけで振動を抑え舵移動が極めて少なく、昇降舵逆接続を検知して反転する。速度・フレア・方位保持・重心移動は自動化されず距離はパイロットの重心操作次第。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotDistanceWin20Lag01 => {
                "距離代表の真値適応形で重心が合えば距離最優先、昇降舵逆接続を検知して反転する。重心ずれと厳しい環境には弱い。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotQuietEv015Exact => {
                "静穏代表の逆接続検知ゲートを測定値どおりに持つ形で舵移動が少なく失速余裕に寄せる。重心ずれと厳しい環境には弱い。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotCgTicks8 => {
                "重心部門の頑健候補の尾翼ダンパだけで振動を抑え舵移動が極めて少なく、昇降舵逆接続を検知して反転する。速度・フレア・方位保持・重心移動は自動化されず距離はパイロットの重心操作次第。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotCgGateT2 => {
                "重心部門の頑健候補gateT2の尾翼ダンパだけで振動を抑え舵移動が極めて少なく、昇降舵逆接続を検知して反転する。速度・フレア・方位保持・重心移動は自動化されず距離はパイロットの重心操作次第。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotQuietWin16 => {
                "静穏代表候補q-win16の逆接続検知ゲート（窓1.6 s）を持つ形で舵移動が少なく失速余裕に寄せる。重心ずれと厳しい環境には弱い。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotSpanwiseVf91 => {
                "spanwise深部後継vf91+kbank025の転移可能要素（巡航10.0 m/s・速度下限9.1 m/s・方位gain2.75・方向舵時定数0.1 s・外乱推定0.17 rad）を持つ真値適応形で距離が伸び舵移動が少なく、昇降舵逆接続を検知して反転する。bank項・推定器・探査は持ち込まず、センサー・横風深部での効能は未検証。尾翼のみ操作し、重心はパイロット操作"
            }
            Self::AutopilotBalancedC96 => {
                "均衡代表候補c96k275rtau025の転移可能要素（巡航9.6 m/s・方位gain2.75・方向舵時定数0.25 s）を持つ真値適応形でev015より距離が伸び舵移動が少なく、昇降舵逆接続を検知して反転する。適応・探査・推定器は持ち込まず、センサーでの効能は未検証。尾翼のみ操作し、重心はパイロット操作"
            }
        }
    }

    /// Reference benchmark condition shared by every bundled
    /// controller: same aircraft, seed 42, pilot position held at
    /// trim, automatic tail control only.
    pub const BENCHMARK_CONDITION: &'static str =
        "参考値: 無風／typical天候、seed 42、重心trim保持、自動尾翼のみ";

    /// Measured reference flight distance in metres under
    /// [`Self::BENCHMARK_CONDITION`], as `(calm, typical)`.
    /// Single derivation table for the selection screen; values are
    /// the stage77 full reflight of all 20 bundled controllers
    /// under identical conditions.
    pub const fn benchmark_distance_m(self) -> (f64, f64) {
        match self {
            Self::DefaultRate => (391.1, 298.8),
            Self::AutopilotSlew010 => (541.1, 400.4),
            Self::AutopilotExp06G0110 => (537.9, 399.0),
            Self::AutopilotGuardKqCruise87 => (528.7, 399.0),
            Self::AutopilotCruise87Slew009Flare05 => (525.6, 396.5),
            Self::AutopilotDob => (541.2, 400.6),
            Self::AutopilotTurb212 => (523.7, 397.1),
            Self::AutopilotQuiet1 => (524.1, 395.5),
            Self::AutopilotTurb231 => (523.7, 397.1),
            Self::AutopilotQuietRelerr14 => (525.6, 396.5),
            Self::AutopilotEv015 => (523.7, 397.2),
            Self::AutopilotQuietEv015 => (525.6, 396.5),
            Self::AutopilotCgVar4 => (423.0, 322.2),
            Self::AutopilotDistanceWin20Lag01 => (529.5, 399.2),
            Self::AutopilotQuietEv015Exact => (525.6, 396.5),
            Self::AutopilotCgTicks8 => (423.0, 322.2),
            Self::AutopilotCgGateT2 => (423.0, 322.2),
            Self::AutopilotQuietWin16 => (525.6, 396.5),
            Self::AutopilotSpanwiseVf91 => (537.9, 402.0),
            Self::AutopilotBalancedC96 => (541.1, 401.9),
        }
    }
}

/// A controller's fixed legal cascade and operating limits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ControllerDocument {
    /// Independent JSON schema version.
    pub schema_version: u32,
    /// Stable author-assigned controller identifier.
    pub controller_id: String,
    /// Pitch's unit-correct cascade.
    pub pitch: PitchControllerDocument,
    /// Yaw's unit-correct cascade.
    pub yaw: YawControllerDocument,
    /// Controller usage intervals for elevator and rudder, in radians.
    pub incidence_bounds_rad: [[f64; 2]; 2],
    /// Body-q and body-r target intervals in radians per second.
    pub body_rate_bounds_rad_per_second: [[f64; 2]; 2],
    /// Feedback fraction used by the shared control mode.
    pub shared_authority: f64,
    /// Protection applied after mixing in every control mode.
    pub angle_of_attack_guard: ControllerAlphaGuardDocument,
}

/// A PID stage; integral bounds limit its already integrated output contribution.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PidDocument {
    /// Proportional gain, in the stage's output/error units.
    pub kp: f64,
    /// Integral gain, in output/(error seconds).
    pub ki: f64,
    /// Measurement-derivative gain, in output seconds/error.
    pub kd: f64,
    /// Inclusive bounds on the integrated output contribution.
    pub integral_bounds: [f64; 2],
    /// Inclusive stage-output bounds.
    pub output_bounds: [f64; 2],
    /// Nonnegative first-order measurement-derivative filter time constant.
    pub derivative_filter_seconds: f64,
}

/// Legal pitch cascades, always ending at a body-q rate PID.
#[expect(
    clippy::large_enum_variant,
    reason = "Controller documents stay Copy values without allocation."
)]
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "template", rename_all = "snake_case", deny_unknown_fields)]
pub enum PitchControllerDocument {
    /// Explicit body-q target to incidence feedback.
    Rate {
        /// Body-q rate PID.
        rate: PidDocument,
    },
    /// Analyzer cascade autopilot producing elevator incidence directly.
    AnalyzerAutopilot {
        /// Cascade parameters; aircraft trim is resolved at preparation.
        autopilot: AnalyzerAutopilotDocument,
    },
    /// Trim-relative pitch target to pitch Euler-rate, then body-q feedback.
    AttitudeRate {
        /// Pitch-angle PID.
        attitude: PidDocument,
        /// Body-q rate PID.
        rate: PidDocument,
        /// Normalized pitch input endpoints, relative to trim pitch.
        pitch_offset_bounds_rad: [f64; 2],
    },
    /// Airspeed to trim-relative pitch, then attitude and body-q feedback.
    AirspeedAttitudeRate {
        /// Airspeed PID using observed minus requested speed.
        airspeed: PidDocument,
        /// Pitch-angle PID.
        attitude: PidDocument,
        /// Body-q rate PID.
        rate: PidDocument,
        /// Positive requested airspeed range.
        airspeed_bounds_mps: [f64; 2],
        /// Permitted trim-relative pitch commands.
        pitch_offset_bounds_rad: [f64; 2],
    },
}

fn default_speed_derivative_tau_seconds() -> f64 {
    0.3
}
fn default_energy_sink_command_mps() -> f64 {
    0.25
}
fn default_energy_rate_tau_seconds() -> f64 {
    0.5
}
fn default_maccready_tau_seconds() -> f64 {
    2.5
}
fn default_maccready_cap_mps() -> f64 {
    1.5
}
fn default_maccready_fade_m() -> f64 {
    4.0
}
fn default_launch_fade_seconds() -> f64 {
    8.0
}
fn default_disturbance_rate() -> f64 {
    0.012
}
fn default_disturbance_slew_max() -> f64 {
    0.35
}
fn default_monotone_reference_tau_seconds() -> f64 {
    0.3
}
fn default_pitch_floor_rad() -> f64 {
    -1.0
}

/// Analyzer-autopilot cascade parameters. All values are controller-owned;
/// the aircraft trim table is derived from the selected aircraft.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnalyzerAutopilotDocument {
    /// Commanded-speed schedule.
    pub schedule: AnalyzerAutopilotScheduleDocument,
    /// Outer speed/flare loop.
    pub outer: AnalyzerAutopilotOuterLoopDocument,
    /// Inner attitude/rate loop.
    pub inner: AnalyzerAutopilotInnerLoopDocument,
    /// Trim feedforward and integral.
    pub trim: AnalyzerAutopilotTrimDocument,
    /// Flare schedule and phase machine.
    pub flare: AnalyzerAutopilotFlareDocument,
    /// Alpha-guard floor.
    pub alpha_guard: AnalyzerAutopilotAlphaGuardDocument,
    /// Selectable protection package. Omitted documents keep the
    /// legacy true-state behaviour (guard and speed floor on,
    /// reversal FDI off); a sensor-observation document enables
    /// the FDI gate explicitly.
    #[serde(default)]
    pub protection: AnalyzerAutopilotProtectionDocument,
}

/// JSON-selectable protection package of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AnalyzerAutopilotProtectionDocument {
    /// Apply the alpha-guard elevator floor.
    pub alpha_guard_enabled: bool,
    /// Apply the cruise-band speed-floor reduction.
    pub speed_floor_enabled: bool,
    /// Elevator-reversal fault detection gate.
    pub reversal_fdi: AnalyzerReversalFdiDocument,
}

impl Default for AnalyzerAutopilotProtectionDocument {
    fn default() -> Self {
        Self {
            alpha_guard_enabled: true,
            speed_floor_enabled: true,
            reversal_fdi: AnalyzerReversalFdiDocument::default(),
        }
    }
}

/// Elevator-reversal FDI gate; parameter vocabulary mirrors the
/// analyzer detector gate (evidence floor, window, phase mode,
/// hold-aware jump). Disabled by default: the bundled template
/// observes true state, where no reversal fault exists.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AnalyzerReversalFdiDocument {
    /// Whether reversal detection runs.
    pub enabled: bool,
    /// Seconds before evidence counts (analyzer ev02 = 0.2).
    pub evidence_floor_seconds: f64,
    /// Detection window in seconds (analyzer win27 = 2.7).
    pub window_seconds: f64,
    /// 0 = sign evidence, 2 = phase-consistent evidence.
    pub phase_mode: u8,
    /// Keep evidence across demand holds.
    pub hold_aware_jump: bool,
    /// Minimum demand variance in rad^2 (analyzer var4 = 4e-4);
    /// zero disables the floor, the legacy behaviour.
    pub min_demand_variance_rad2: f64,
}

impl Default for AnalyzerReversalFdiDocument {
    fn default() -> Self {
        Self {
            enabled: false,
            evidence_floor_seconds: 0.2,
            window_seconds: 2.7,
            phase_mode: 2,
            hold_aware_jump: true,
            min_demand_variance_rad2: 0.0,
        }
    }
}

/// Commanded-speed schedule of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnalyzerAutopilotScheduleDocument {
    /// Target airspeed in m/s.
    pub target_speed_mps: f64,
    /// Cruise offset above the target speed in m/s.
    pub cruise_offset_mps: f64,
    /// Cruise increase per m/s of headwind.
    pub headwind_gain: f64,
    /// Headwind-corrected cruise cap in m/s.
    pub cruise_speed_cap_mps: f64,
    /// Commanded-speed filter above the flare band, in seconds.
    pub commanded_speed_tau_seconds: f64,
    /// Commanded-speed filter inside the flare band, in seconds.
    pub flare_commanded_speed_tau_seconds: f64,
}

/// Outer speed/flare loop of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnalyzerAutopilotOuterLoopDocument {
    /// Pitch-command change per m/s of speed error.
    pub speed_pitch_gain_rad_per_mps: f64,
    /// Pitch-command change per m/s of flare sink excess.
    pub sink_pitch_gain_rad_per_mps: f64,
    /// Pitch-command filter time constant in seconds.
    pub pitch_command_tau_seconds: f64,
    /// Inclusive pitch-command interval in radians.
    pub pitch_command_bounds_rad: [f64; 2],
    /// Cruise-band airspeed floor in m/s.
    pub speed_floor_mps: f64,
    /// Pitch-command reduction per m/s below the speed floor.
    pub speed_floor_gain_rad_per_mps: f64,
    /// Pitch-command change per m/s^2 of filtered airspeed rate;
    /// zero disables the term.
    #[serde(default)]
    pub speed_derivative_pitch_gain_rad_per_mps2: f64,
    /// Airspeed-rate filter time constant in seconds.
    #[serde(default = "default_speed_derivative_tau_seconds")]
    pub speed_derivative_tau_seconds: f64,
    /// Pitch-command change per m/s of energy-height-rate error;
    /// zero disables the term.
    #[serde(default)]
    pub energy_rate_gain_rad_per_mps: f64,
    /// Commanded energy-height decay rate in m/s, positive downward.
    #[serde(default = "default_energy_sink_command_mps")]
    pub energy_sink_command_mps: f64,
    /// Energy-height-rate filter time constant in seconds.
    #[serde(default = "default_energy_rate_tau_seconds")]
    pub energy_rate_tau_seconds: f64,
    /// MacCready speed-to-fly gain; zero disables the term.
    #[serde(default)]
    pub maccready_gain: f64,
    /// Excess-decay averaging time constant in seconds.
    #[serde(default = "default_maccready_tau_seconds")]
    pub maccready_tau_seconds: f64,
    /// Cruise-speed increase cap in m/s.
    #[serde(default = "default_maccready_cap_mps")]
    pub maccready_cap_mps: f64,
    /// Altitude fade band in metres above the flare neighbourhood.
    #[serde(default = "default_maccready_fade_m")]
    pub maccready_fade_m: f64,
}

/// Inner attitude/rate loop of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnalyzerAutopilotInnerLoopDocument {
    /// Pitch-attitude gain, incidence per radian of pitch error.
    pub pitch_gain: f64,
    /// Pitch-rate damping, incidence per rad/s.
    pub pitch_rate_gain: f64,
    /// Exponential-decay reference rate in 1/s; zero selects attitude/rate.
    pub exp_decay_lambda_per_second: f64,
    /// Pitch-command rate feedforward weight in the exponential-decay form.
    pub exp_command_feedforward: f64,
    /// Pitch-command rate filter time constant in seconds.
    pub pitch_command_rate_tau_seconds: f64,
    /// Elevator command slew limit inside the controller in rad/s.
    pub command_slew_rad_per_second: f64,
    /// Elevator demand clamp magnitude in radians.
    pub elevator_limit_rad: f64,
    /// Slew ceiling in rad/s under a large pitch excursion; zero
    /// keeps the fixed slew.
    #[serde(default)]
    pub slew_relax_max_rad_per_second: f64,
    /// Extra pitch-attitude gain under a nose-down attitude error;
    /// zero disables the term.
    #[serde(default)]
    pub nosedown_pitch_gain_extra: f64,
    /// Restrict the nose-down extra gain to the launch window.
    #[serde(default)]
    pub nosedown_launch_only: bool,
    /// Launch-window fade duration in seconds.
    #[serde(default = "default_launch_fade_seconds")]
    pub launch_fade_seconds: f64,
}

/// Trim feedforward and integral of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnalyzerAutopilotTrimDocument {
    /// Elevator incidence per metre of trim-minus-current pilot position.
    pub feedforward_rad_per_m: f64,
    /// Trim-integral rate per (m/s) per second of speed error.
    pub integral_rad_per_mps_second: f64,
    /// Trim-integral clamp magnitude in incidence radians.
    pub integral_limit_rad: f64,
    /// Altitude margin above the flare start for trim integration, in metres.
    pub integral_altitude_margin_m: f64,
    /// Speed-error gate for trim integration in m/s.
    pub integral_speed_error_gate_mps: f64,
    /// Disturbance-observer clamp magnitude in incidence radians;
    /// zero keeps the trim integral.
    #[serde(default)]
    pub disturbance_limit_rad: f64,
    /// Disturbance-estimate rate per (m/s) per second of speed error.
    #[serde(default = "default_disturbance_rate")]
    pub disturbance_rate_rad_per_mps_second: f64,
    /// Slew ceiling in rad/s as the disturbance estimate grows.
    #[serde(default = "default_disturbance_slew_max")]
    pub disturbance_slew_max_rad_per_second: f64,
    /// Alpha search interval for solving the aircraft trim table. It spans
    /// the flare-to-cruise speed range and is wider than a launch trim
    /// interval; the analyzer solves its table over the same interval.
    pub alpha_bounds_rad: [f64; 2],
}

/// Flare schedule and phase machine of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnalyzerAutopilotFlareDocument {
    /// Commanded airspeed at contact in m/s.
    pub speed_mps: f64,
    /// Exponential sink-command coefficient in 1/s.
    pub sink_rate_gain_per_second: f64,
    /// Flare floor altitude in metres.
    pub floor_altitude_m: f64,
    /// Flare start altitude in metres.
    pub start_altitude_m: f64,
    /// Contact altitude in metres.
    pub contact_altitude_m: f64,
    /// Entry lead-in band above the flare start in metres.
    pub entry_band_m: f64,
    /// Re-entry hysteresis above the entry band in metres.
    pub reentry_hysteresis_m: f64,
    /// Representative cruise-sink averaging time constant in seconds.
    pub representative_sink_tau_seconds: f64,
    /// Sink-command ceiling in m/s.
    pub sink_command_max_mps: f64,
    /// Hold the minimum filtered altitude as the flare reference.
    #[serde(default)]
    pub monotone_reference: bool,
    /// Monotone-reference altitude filter time constant in seconds.
    #[serde(default = "default_monotone_reference_tau_seconds")]
    pub monotone_reference_tau_seconds: f64,
    /// Pitch-command filter time constant inside the flare band in
    /// seconds; zero keeps the outer-loop time constant.
    #[serde(default)]
    pub pitch_command_tau_seconds: f64,
}

/// Alpha-guard floor of the analyzer autopilot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnalyzerAutopilotAlphaGuardDocument {
    /// Datum angle of attack threshold in radians.
    pub threshold_rad: f64,
    /// Elevator floor gain beyond the threshold.
    pub floor_gain: f64,
    /// Guard-floor cap in incidence radians; zero keeps the elevator
    /// limit as the cap.
    #[serde(default)]
    pub floor_cap_rad: f64,
    /// Pitch floor in radians below which the guard fades out;
    /// -1 disables the fade.
    #[serde(default = "default_pitch_floor_rad")]
    pub pitch_floor_rad: f64,
    /// Launch-window pitch floor in radians; -1 keeps one floor.
    #[serde(default = "default_pitch_floor_rad")]
    pub pitch_floor_launch_rad: f64,
}

impl AnalyzerAutopilotDocument {
    /// Converts the document parameters to the allocation-free core type.
    pub fn core_params(self) -> AnalyzerAutopilotParams {
        AnalyzerAutopilotParams {
            schedule: AnalyzerAutopilotSchedule {
                target_speed_mps: self.schedule.target_speed_mps,
                cruise_offset_mps: self.schedule.cruise_offset_mps,
                headwind_gain: self.schedule.headwind_gain,
                cruise_speed_cap_mps: self.schedule.cruise_speed_cap_mps,
                commanded_speed_tau_seconds: self.schedule.commanded_speed_tau_seconds,
                flare_commanded_speed_tau_seconds: self.schedule.flare_commanded_speed_tau_seconds,
            },
            outer: AnalyzerAutopilotOuterLoop {
                speed_pitch_gain_rad_per_mps: self.outer.speed_pitch_gain_rad_per_mps,
                sink_pitch_gain_rad_per_mps: self.outer.sink_pitch_gain_rad_per_mps,
                pitch_command_tau_seconds: self.outer.pitch_command_tau_seconds,
                pitch_command_bounds_rad: self.outer.pitch_command_bounds_rad,
                speed_floor_mps: self.outer.speed_floor_mps,
                speed_floor_gain_rad_per_mps: self.outer.speed_floor_gain_rad_per_mps,
                speed_derivative_pitch_gain_rad_per_mps2: self
                    .outer
                    .speed_derivative_pitch_gain_rad_per_mps2,
                speed_derivative_tau_seconds: self.outer.speed_derivative_tau_seconds,
                energy_rate_gain_rad_per_mps: self.outer.energy_rate_gain_rad_per_mps,
                energy_sink_command_mps: self.outer.energy_sink_command_mps,
                energy_rate_tau_seconds: self.outer.energy_rate_tau_seconds,
                maccready_gain: self.outer.maccready_gain,
                maccready_tau_seconds: self.outer.maccready_tau_seconds,
                maccready_cap_mps: self.outer.maccready_cap_mps,
                maccready_fade_m: self.outer.maccready_fade_m,
            },
            inner: AnalyzerAutopilotInnerLoop {
                pitch_gain: self.inner.pitch_gain,
                pitch_rate_gain: self.inner.pitch_rate_gain,
                exp_decay_lambda_per_second: self.inner.exp_decay_lambda_per_second,
                exp_command_feedforward: self.inner.exp_command_feedforward,
                pitch_command_rate_tau_seconds: self.inner.pitch_command_rate_tau_seconds,
                command_slew_rad_per_second: self.inner.command_slew_rad_per_second,
                elevator_limit_rad: self.inner.elevator_limit_rad,
                slew_relax_max_rad_per_second: self.inner.slew_relax_max_rad_per_second,
                nosedown_pitch_gain_extra: self.inner.nosedown_pitch_gain_extra,
                nosedown_launch_only: self.inner.nosedown_launch_only,
                launch_fade_seconds: self.inner.launch_fade_seconds,
            },
            trim: AnalyzerAutopilotTrim {
                feedforward_rad_per_m: self.trim.feedforward_rad_per_m,
                integral_rad_per_mps_second: self.trim.integral_rad_per_mps_second,
                integral_limit_rad: self.trim.integral_limit_rad,
                integral_altitude_margin_m: self.trim.integral_altitude_margin_m,
                integral_speed_error_gate_mps: self.trim.integral_speed_error_gate_mps,
                disturbance_limit_rad: self.trim.disturbance_limit_rad,
                disturbance_rate_rad_per_mps_second: self.trim.disturbance_rate_rad_per_mps_second,
                disturbance_slew_max_rad_per_second: self.trim.disturbance_slew_max_rad_per_second,
            },
            flare: AnalyzerAutopilotFlare {
                speed_mps: self.flare.speed_mps,
                sink_rate_gain_per_second: self.flare.sink_rate_gain_per_second,
                floor_altitude_m: self.flare.floor_altitude_m,
                start_altitude_m: self.flare.start_altitude_m,
                contact_altitude_m: self.flare.contact_altitude_m,
                entry_band_m: self.flare.entry_band_m,
                reentry_hysteresis_m: self.flare.reentry_hysteresis_m,
                representative_sink_tau_seconds: self.flare.representative_sink_tau_seconds,
                sink_command_max_mps: self.flare.sink_command_max_mps,
                monotone_reference: self.flare.monotone_reference,
                monotone_reference_tau_seconds: self.flare.monotone_reference_tau_seconds,
                pitch_command_tau_seconds: self.flare.pitch_command_tau_seconds,
            },
            alpha_guard: AnalyzerAutopilotAlphaGuard {
                threshold_rad: self.alpha_guard.threshold_rad,
                floor_gain: self.alpha_guard.floor_gain,
                floor_cap_rad: self.alpha_guard.floor_cap_rad,
                pitch_floor_rad: self.alpha_guard.pitch_floor_rad,
                pitch_floor_launch_rad: self.alpha_guard.pitch_floor_launch_rad,
            },
            protection: AnalyzerAutopilotProtection {
                alpha_guard_enabled: self.protection.alpha_guard_enabled,
                speed_floor_enabled: self.protection.speed_floor_enabled,
                reversal_fdi: AnalyzerReversalFdi {
                    enabled: self.protection.reversal_fdi.enabled,
                    evidence_floor_seconds: self.protection.reversal_fdi.evidence_floor_seconds,
                    window_seconds: self.protection.reversal_fdi.window_seconds,
                    phase_mode: self.protection.reversal_fdi.phase_mode,
                    hold_aware_jump: self.protection.reversal_fdi.hold_aware_jump,
                    min_demand_variance_rad2: self.protection.reversal_fdi.min_demand_variance_rad2,
                },
            },
        }
    }

    fn collect(self, issues: &mut Vec<ControllerValidationIssue>) {
        use ControllerValidationCode::Target as C;
        let nonnegative: [(&str, f64); 24] = [
            (
                "/pitch/autopilot/schedule/headwind_gain",
                self.schedule.headwind_gain,
            ),
            (
                "/pitch/autopilot/outer/speed_pitch_gain_rad_per_mps",
                self.outer.speed_pitch_gain_rad_per_mps,
            ),
            (
                "/pitch/autopilot/outer/sink_pitch_gain_rad_per_mps",
                self.outer.sink_pitch_gain_rad_per_mps,
            ),
            (
                "/pitch/autopilot/outer/speed_floor_gain_rad_per_mps",
                self.outer.speed_floor_gain_rad_per_mps,
            ),
            ("/pitch/autopilot/inner/pitch_gain", self.inner.pitch_gain),
            (
                "/pitch/autopilot/inner/pitch_rate_gain",
                self.inner.pitch_rate_gain,
            ),
            (
                "/pitch/autopilot/inner/exp_decay_lambda_per_second",
                self.inner.exp_decay_lambda_per_second,
            ),
            (
                "/pitch/autopilot/trim/feedforward_rad_per_m",
                self.trim.feedforward_rad_per_m,
            ),
            (
                "/pitch/autopilot/trim/integral_rad_per_mps_second",
                self.trim.integral_rad_per_mps_second,
            ),
            (
                "/pitch/autopilot/trim/integral_limit_rad",
                self.trim.integral_limit_rad,
            ),
            (
                "/pitch/autopilot/trim/integral_altitude_margin_m",
                self.trim.integral_altitude_margin_m,
            ),
            (
                "/pitch/autopilot/trim/integral_speed_error_gate_mps",
                self.trim.integral_speed_error_gate_mps,
            ),
            (
                "/pitch/autopilot/alpha_guard/floor_gain",
                self.alpha_guard.floor_gain,
            ),
            (
                "/pitch/autopilot/outer/energy_rate_gain_rad_per_mps",
                self.outer.energy_rate_gain_rad_per_mps,
            ),
            (
                "/pitch/autopilot/outer/energy_sink_command_mps",
                self.outer.energy_sink_command_mps,
            ),
            (
                "/pitch/autopilot/outer/maccready_gain",
                self.outer.maccready_gain,
            ),
            (
                "/pitch/autopilot/outer/maccready_cap_mps",
                self.outer.maccready_cap_mps,
            ),
            (
                "/pitch/autopilot/inner/slew_relax_max_rad_per_second",
                self.inner.slew_relax_max_rad_per_second,
            ),
            (
                "/pitch/autopilot/inner/nosedown_pitch_gain_extra",
                self.inner.nosedown_pitch_gain_extra,
            ),
            (
                "/pitch/autopilot/trim/disturbance_limit_rad",
                self.trim.disturbance_limit_rad,
            ),
            (
                "/pitch/autopilot/trim/disturbance_rate_rad_per_mps_second",
                self.trim.disturbance_rate_rad_per_mps_second,
            ),
            (
                "/pitch/autopilot/trim/disturbance_slew_max_rad_per_second",
                self.trim.disturbance_slew_max_rad_per_second,
            ),
            (
                "/pitch/autopilot/flare/pitch_command_tau_seconds",
                self.flare.pitch_command_tau_seconds,
            ),
            (
                "/pitch/autopilot/alpha_guard/floor_cap_rad",
                self.alpha_guard.floor_cap_rad,
            ),
        ];
        for (path, value) in nonnegative {
            if !value.is_finite() || value < 0.0 {
                issue(issues, C, path, value, "finite nonnegative value");
            }
        }
        let positive: [(&str, f64); 21] = [
            (
                "/pitch/autopilot/schedule/target_speed_mps",
                self.schedule.target_speed_mps,
            ),
            (
                "/pitch/autopilot/schedule/cruise_speed_cap_mps",
                self.schedule.cruise_speed_cap_mps,
            ),
            (
                "/pitch/autopilot/schedule/commanded_speed_tau_seconds",
                self.schedule.commanded_speed_tau_seconds,
            ),
            (
                "/pitch/autopilot/schedule/flare_commanded_speed_tau_seconds",
                self.schedule.flare_commanded_speed_tau_seconds,
            ),
            (
                "/pitch/autopilot/outer/pitch_command_tau_seconds",
                self.outer.pitch_command_tau_seconds,
            ),
            (
                "/pitch/autopilot/outer/speed_floor_mps",
                self.outer.speed_floor_mps,
            ),
            (
                "/pitch/autopilot/inner/pitch_command_rate_tau_seconds",
                self.inner.pitch_command_rate_tau_seconds,
            ),
            (
                "/pitch/autopilot/inner/command_slew_rad_per_second",
                self.inner.command_slew_rad_per_second,
            ),
            (
                "/pitch/autopilot/inner/elevator_limit_rad",
                self.inner.elevator_limit_rad,
            ),
            ("/pitch/autopilot/flare/speed_mps", self.flare.speed_mps),
            (
                "/pitch/autopilot/flare/start_altitude_m",
                self.flare.start_altitude_m,
            ),
            (
                "/pitch/autopilot/flare/entry_band_m",
                self.flare.entry_band_m,
            ),
            (
                "/pitch/autopilot/flare/representative_sink_tau_seconds",
                self.flare.representative_sink_tau_seconds,
            ),
            (
                "/pitch/autopilot/flare/sink_command_max_mps",
                self.flare.sink_command_max_mps,
            ),
            (
                "/pitch/autopilot/flare/sink_rate_gain_per_second",
                self.flare.sink_rate_gain_per_second,
            ),
            (
                "/pitch/autopilot/outer/speed_derivative_tau_seconds",
                self.outer.speed_derivative_tau_seconds,
            ),
            (
                "/pitch/autopilot/outer/energy_rate_tau_seconds",
                self.outer.energy_rate_tau_seconds,
            ),
            (
                "/pitch/autopilot/outer/maccready_tau_seconds",
                self.outer.maccready_tau_seconds,
            ),
            (
                "/pitch/autopilot/outer/maccready_fade_m",
                self.outer.maccready_fade_m,
            ),
            (
                "/pitch/autopilot/inner/launch_fade_seconds",
                self.inner.launch_fade_seconds,
            ),
            (
                "/pitch/autopilot/flare/monotone_reference_tau_seconds",
                self.flare.monotone_reference_tau_seconds,
            ),
        ];
        for (path, value) in positive {
            if !value.is_finite() || value <= 0.0 {
                issue(issues, C, path, value, "finite positive value");
            }
        }
        for (path, value) in [
            (
                "/pitch/autopilot/schedule/cruise_offset_mps",
                self.schedule.cruise_offset_mps,
            ),
            (
                "/pitch/autopilot/flare/floor_altitude_m",
                self.flare.floor_altitude_m,
            ),
            (
                "/pitch/autopilot/flare/contact_altitude_m",
                self.flare.contact_altitude_m,
            ),
            (
                "/pitch/autopilot/flare/reentry_hysteresis_m",
                self.flare.reentry_hysteresis_m,
            ),
            (
                "/pitch/autopilot/alpha_guard/threshold_rad",
                self.alpha_guard.threshold_rad,
            ),
        ] {
            if !value.is_finite()
                || value < 0.0
                    && path != "/pitch/autopilot/schedule/cruise_offset_mps"
                    && path != "/pitch/autopilot/alpha_guard/threshold_rad"
            {
                issue(issues, C, path, value, "finite value in its valid range");
            }
        }
        if !self.inner.exp_command_feedforward.is_finite()
            || !(0.0..=2.0).contains(&self.inner.exp_command_feedforward)
        {
            issue(
                issues,
                C,
                "/pitch/autopilot/inner/exp_command_feedforward",
                self.inner.exp_command_feedforward,
                "finite feedforward weight in [0,2]",
            );
        }
        for (path, value, expected) in [
            (
                "/pitch/autopilot/outer/speed_derivative_pitch_gain_rad_per_mps2",
                self.outer.speed_derivative_pitch_gain_rad_per_mps2,
                "finite value",
            ),
            (
                "/pitch/autopilot/alpha_guard/pitch_floor_rad",
                self.alpha_guard.pitch_floor_rad,
                "finite value in [-1, pi/2]",
            ),
            (
                "/pitch/autopilot/alpha_guard/pitch_floor_launch_rad",
                self.alpha_guard.pitch_floor_launch_rad,
                "finite value in [-1, pi/2]",
            ),
        ] {
            let in_range =
                if path.ends_with("pitch_floor_rad") || path.ends_with("pitch_floor_launch_rad") {
                    (-1.0..=core::f64::consts::FRAC_PI_2).contains(&value)
                } else {
                    value.is_finite()
                };
            if !in_range {
                issue(issues, C, path, value, expected);
            }
        }
        if self.alpha_guard.floor_cap_rad > self.inner.elevator_limit_rad {
            issue(
                issues,
                C,
                "/pitch/autopilot/alpha_guard/floor_cap_rad",
                self.alpha_guard.floor_cap_rad,
                "at most the elevator limit",
            );
        }
        if self.trim.disturbance_limit_rad > self.inner.elevator_limit_rad {
            issue(
                issues,
                C,
                "/pitch/autopilot/trim/disturbance_limit_rad",
                self.trim.disturbance_limit_rad,
                "at most the elevator limit",
            );
        }
        interval(
            issues,
            C,
            "/pitch/autopilot/outer/pitch_command_bounds_rad",
            self.outer.pitch_command_bounds_rad,
            true,
            false,
        );
        interval(
            issues,
            C,
            "/pitch/autopilot/trim/alpha_bounds_rad",
            self.trim.alpha_bounds_rad,
            true,
            true,
        );
        if self.flare.contact_altitude_m >= self.flare.start_altitude_m {
            issue(
                issues,
                C,
                "/pitch/autopilot/flare/contact_altitude_m",
                self.flare.contact_altitude_m,
                "below the flare start altitude",
            );
        }
        if self.schedule.target_speed_mps + self.schedule.cruise_offset_mps <= 0.0 {
            issue(
                issues,
                C,
                "/pitch/autopilot/schedule/cruise_offset_mps",
                self.schedule.cruise_offset_mps,
                "target speed plus cruise offset is positive",
            );
        }
        let fdi = self.protection.reversal_fdi;
        if !fdi.evidence_floor_seconds.is_finite() || fdi.evidence_floor_seconds < 0.0 {
            issue(
                issues,
                C,
                "/pitch/autopilot/protection/reversal_fdi/evidence_floor_seconds",
                fdi.evidence_floor_seconds,
                "finite nonnegative value",
            );
        }
        if !fdi.window_seconds.is_finite() || fdi.window_seconds <= fdi.evidence_floor_seconds {
            issue(
                issues,
                C,
                "/pitch/autopilot/protection/reversal_fdi/window_seconds",
                fdi.window_seconds,
                "finite value above the evidence floor",
            );
        }
        if !fdi.min_demand_variance_rad2.is_finite() || fdi.min_demand_variance_rad2 < 0.0 {
            issue(
                issues,
                C,
                "/pitch/autopilot/protection/reversal_fdi/min_demand_variance_rad2",
                fdi.min_demand_variance_rad2,
                "finite nonnegative value",
            );
        }
        if fdi.phase_mode > 2 {
            issue(
                issues,
                C,
                "/pitch/autopilot/protection/reversal_fdi/phase_mode",
                f64::from(fdi.phase_mode),
                "phase mode in [0, 2]",
            );
        }
    }
}

/// Legal yaw cascades, always ending at a body-r rate PID.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "template", rename_all = "snake_case", deny_unknown_fields)]
pub enum YawControllerDocument {
    /// Explicit body-r target to incidence feedback.
    Rate {
        /// Body-r rate PID.
        rate: PidDocument,
    },
    /// Analyzer rudder heading hold against the sealed launch heading.
    AnalyzerHeadingHold {
        /// Proportional heading gain, incidence per radian of heading error.
        heading_gain: f64,
        /// Yaw-rate damping, incidence per rad/s.
        yaw_rate_gain: f64,
        /// Rudder demand clamp magnitude in radians.
        rudder_limit_rad: f64,
        /// Rudder-demand low-pass time constant in seconds; zero
        /// passes the demand through.
        #[serde(default)]
        rudder_tau_seconds: f64,
    },
    /// Held/integrated heading target to heading Euler-rate, then body-r feedback.
    HeadingRate {
        /// Periodic heading PID.
        heading: PidDocument,
        /// Body-r rate PID.
        rate: PidDocument,
        /// Normalized turn-input endpoints for heading target integration.
        heading_rate_bounds_rad_per_second: [f64; 2],
    },
}

/// Datum-angle protection parameters; trim alpha comes from the selected aircraft.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ControllerAlphaGuardDocument {
    /// Open operating interval inside the canonical angle-of-attack domain.
    pub alpha_interval_rad: [f64; 2],
    /// Fraction of the trim-to-endpoint alpha headroom where pilot-position
    /// attenuation begins, in [0,1).
    pub pilot_position_onset_fraction: f64,
    /// Positive look-ahead duration.
    pub preview_seconds: f64,
    /// Positive recovery gain.
    pub pitch_gain_seconds: f64,
}

/// Stable independent/pair diagnostic categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControllerValidationCode {
    /// Unsupported independent JSON document version.
    SchemaVersion,
    /// Native process/serial connection parameters.
    Transport,
    /// Controller identity.
    Identity,
    /// PID coefficient or stage-output interval.
    Pid,
    /// Requested rate, attitude or speed interval.
    Target,
    /// Controller usage incidence interval.
    Incidence,
    /// Shared feedback fraction.
    Authority,
    /// Datum-angle protection.
    Guard,
    /// A constraint involving the selected aircraft.
    Pair,
}

/// The aircraft-side parameter participating in a pair constraint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerPeerValue {
    /// Aircraft JSON pointer or explicitly derived trim quantity.
    pub path: String,
    /// Rendered aircraft value.
    pub value: String,
}

/// One independently actionable authoring or aircraft-pair diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerValidationIssue {
    /// Stable category.
    pub code: ControllerValidationCode,
    /// Controller JSON pointer.
    pub path: String,
    /// Rendered source value.
    pub value: String,
    /// Required relation.
    pub expected: String,
    /// Aircraft-side value for pair diagnostics.
    pub aircraft: Option<ControllerPeerValue>,
}

impl core::fmt::Display for ControllerValidationIssue {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{:?} {}: {}; expected {}",
            self.code, self.path, self.value, self.expected
        )?;
        if let Some(peer) = &self.aircraft {
            write!(f, " (aircraft {}: {})", peer.path, peer.value)?;
        }
        Ok(())
    }
}

/// Original JSON admission, semantic collection or core construction failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerFormatError {
    /// Original bytes exceed the document budget.
    InputTooLarge,
    /// JSON syntax, type or unknown-field diagnostic, with original location.
    Json(String),
    /// Independent semantic violations.
    Validation(Vec<ControllerValidationIssue>),
    /// A resolved numeric configuration failed core validation.
    Core(TailControlError),
}

impl core::fmt::Display for ControllerFormatError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InputTooLarge => f.write_str("Controller JSON exceeds 65536 bytes"),
            Self::Json(cause) => write!(f, "Controller JSON: {cause}"),
            Self::Core(cause) => write!(f, "Controller configuration: {cause}"),
            Self::Validation(issues) => {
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

impl core::error::Error for ControllerFormatError {}

fn issue(
    issues: &mut Vec<ControllerValidationIssue>,
    code: ControllerValidationCode,
    path: &str,
    value: impl core::fmt::Debug,
    expected: &str,
) {
    issues.push(ControllerValidationIssue {
        code,
        path: path.into(),
        value: format!("{value:?}"),
        expected: expected.into(),
        aircraft: None,
    });
}

fn interval(
    issues: &mut Vec<ControllerValidationIssue>,
    code: ControllerValidationCode,
    path: &str,
    bounds: [f64; 2],
    positive_width: bool,
    neutral: bool,
) {
    if bounds.iter().any(|v| !v.is_finite())
        || bounds[0] > bounds[1]
        || positive_width && bounds[0] == bounds[1]
        || neutral && (bounds[0] > 0.0 || bounds[1] < 0.0)
    {
        issue(
            issues,
            code,
            path,
            bounds,
            if neutral {
                "finite ordered bounds containing zero"
            } else {
                "finite strictly increasing bounds"
            },
        );
    }
}

impl PidDocument {
    /// Converts one independently validated stage to the allocation-free core type.
    pub fn core_config(self) -> Result<PidConfig, TailControlError> {
        PidConfig::try_new(
            self.kp,
            self.ki,
            self.kd,
            self.integral_bounds,
            self.output_bounds,
            self.derivative_filter_seconds,
        )
    }

    fn collect(self, path: &str, issues: &mut Vec<ControllerValidationIssue>) {
        use ControllerValidationCode::Pid as C;
        for (field, value) in [
            ("kp", self.kp),
            ("ki", self.ki),
            ("kd", self.kd),
            ("derivative_filter_seconds", self.derivative_filter_seconds),
        ] {
            if !value.is_finite() || value < 0.0 {
                issue(
                    issues,
                    C,
                    &format!("{path}/{field}"),
                    value,
                    "finite nonnegative value",
                );
            }
        }
        interval(
            issues,
            C,
            &format!("{path}/integral_bounds"),
            self.integral_bounds,
            false,
            true,
        );
        interval(
            issues,
            C,
            &format!("{path}/output_bounds"),
            self.output_bounds,
            false,
            true,
        );
    }
}

impl ControllerDocument {
    /// Decodes bounded original bytes and collects independent semantic violations.
    pub fn decode_json(bytes: &[u8]) -> Result<Self, ControllerFormatError> {
        if bytes.len() > MAX_CONTROLLER_JSON_BYTES {
            return Err(ControllerFormatError::InputTooLarge);
        }
        let text = crate::json_version::source_text(bytes)
            .map_err(|e| ControllerFormatError::Json(format!("{e}")))?;
        let version = crate::json_version::declared_schema_version(text)
            .map_err(|e| ControllerFormatError::Json(format!("{e}")))?;
        if version != CONTROLLER_SCHEMA_VERSION {
            return Err(ControllerFormatError::Validation(alloc::vec![
                ControllerValidationIssue {
                    code: ControllerValidationCode::SchemaVersion,
                    path: "/schema_version".into(),
                    value: format!("{version}"),
                    expected: format!("schema_version == {CONTROLLER_SCHEMA_VERSION}"),
                    aircraft: None,
                }
            ]));
        }
        let document: Self =
            serde_json::from_str(text).map_err(|e| ControllerFormatError::Json(format!("{e}")))?;
        document.validate()?;
        Ok(document)
    }

    /// Validates the controller independently of the currently selected aircraft.
    pub fn validate(&self) -> Result<(), ControllerFormatError> {
        let issues = self.validation_issues();
        if issues.is_empty() {
            Ok(())
        } else {
            Err(ControllerFormatError::Validation(issues))
        }
    }

    /// Returns all independent field-level authoring violations.
    pub fn validation_issues(&self) -> Vec<ControllerValidationIssue> {
        use ControllerValidationCode as C;
        let mut issues = Vec::new();
        if self.schema_version != CONTROLLER_SCHEMA_VERSION {
            issue(
                &mut issues,
                C::SchemaVersion,
                "/schema_version",
                self.schema_version,
                &format!("schema_version == {CONTROLLER_SCHEMA_VERSION}"),
            );
            return issues;
        }
        if self.controller_id.is_empty()
            || self.controller_id.len() > 128
            || !self
                .controller_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            issue(
                &mut issues,
                C::Identity,
                "/controller_id",
                &self.controller_id,
                "1..=128 ASCII letters, digits, hyphens, underscores or dots",
            );
        }
        let pitch_offsets = match self.pitch {
            PitchControllerDocument::AnalyzerAutopilot { autopilot } => {
                autopilot.collect(&mut issues);
                None
            }
            PitchControllerDocument::Rate { rate } => {
                rate.collect("/pitch/rate", &mut issues);
                None
            }
            PitchControllerDocument::AttitudeRate {
                attitude,
                rate,
                pitch_offset_bounds_rad,
            } => {
                attitude.collect("/pitch/attitude", &mut issues);
                rate.collect("/pitch/rate", &mut issues);
                Some(pitch_offset_bounds_rad)
            }
            PitchControllerDocument::AirspeedAttitudeRate {
                airspeed,
                attitude,
                rate,
                airspeed_bounds_mps,
                pitch_offset_bounds_rad,
            } => {
                airspeed.collect("/pitch/airspeed", &mut issues);
                attitude.collect("/pitch/attitude", &mut issues);
                rate.collect("/pitch/rate", &mut issues);
                interval(
                    &mut issues,
                    C::Target,
                    "/pitch/airspeed_bounds_mps",
                    airspeed_bounds_mps,
                    true,
                    false,
                );
                if airspeed_bounds_mps[0] <= 0.0 {
                    issue(
                        &mut issues,
                        C::Target,
                        "/pitch/airspeed_bounds_mps/0",
                        airspeed_bounds_mps[0],
                        "positive airspeed",
                    );
                }
                Some(pitch_offset_bounds_rad)
            }
        };
        if let Some(bounds) = pitch_offsets {
            interval(
                &mut issues,
                C::Target,
                "/pitch/pitch_offset_bounds_rad",
                bounds,
                true,
                true,
            );
        }
        match self.yaw {
            YawControllerDocument::AnalyzerHeadingHold {
                heading_gain,
                yaw_rate_gain,
                rudder_limit_rad,
                rudder_tau_seconds,
            } => {
                for (field, value) in [
                    ("heading_gain", heading_gain),
                    ("yaw_rate_gain", yaw_rate_gain),
                    ("rudder_tau_seconds", rudder_tau_seconds),
                ] {
                    if !value.is_finite() || value < 0.0 {
                        issue(
                            &mut issues,
                            C::Target,
                            &format!("/yaw/{field}"),
                            value,
                            "finite nonnegative value",
                        );
                    }
                }
                if !rudder_limit_rad.is_finite() || rudder_limit_rad <= 0.0 {
                    issue(
                        &mut issues,
                        C::Target,
                        "/yaw/rudder_limit_rad",
                        rudder_limit_rad,
                        "finite positive value",
                    );
                }
            }
            YawControllerDocument::Rate { rate } => rate.collect("/yaw/rate", &mut issues),
            YawControllerDocument::HeadingRate {
                heading,
                rate,
                heading_rate_bounds_rad_per_second,
            } => {
                heading.collect("/yaw/heading", &mut issues);
                rate.collect("/yaw/rate", &mut issues);
                interval(
                    &mut issues,
                    C::Target,
                    "/yaw/heading_rate_bounds_rad_per_second",
                    heading_rate_bounds_rad_per_second,
                    true,
                    true,
                );
            }
        }
        for axis in 0..2 {
            interval(
                &mut issues,
                C::Incidence,
                &format!("/incidence_bounds_rad/{axis}"),
                self.incidence_bounds_rad[axis],
                true,
                true,
            );
            for (index, angle) in self.incidence_bounds_rad[axis].into_iter().enumerate() {
                if angle.abs() > core::f64::consts::PI {
                    issue(
                        &mut issues,
                        C::Incidence,
                        &format!("/incidence_bounds_rad/{axis}/{index}"),
                        angle,
                        "angle in [-pi,pi]",
                    );
                }
            }
            interval(
                &mut issues,
                C::Target,
                &format!("/body_rate_bounds_rad_per_second/{axis}"),
                self.body_rate_bounds_rad_per_second[axis],
                true,
                true,
            );
        }
        if !self.shared_authority.is_finite() || !(0.0..=1.0).contains(&self.shared_authority) {
            issue(
                &mut issues,
                C::Authority,
                "/shared_authority",
                self.shared_authority,
                "finite feedback fraction in [0,1]",
            );
        }
        let guard = self.angle_of_attack_guard;
        interval(
            &mut issues,
            C::Guard,
            "/angle_of_attack_guard/alpha_interval_rad",
            guard.alpha_interval_rad,
            true,
            false,
        );
        for (index, value) in guard.alpha_interval_rad.into_iter().enumerate() {
            if value <= -core::f64::consts::FRAC_PI_2 || value >= core::f64::consts::FRAC_PI_2 {
                issue(
                    &mut issues,
                    C::Guard,
                    &format!("/angle_of_attack_guard/alpha_interval_rad/{index}"),
                    value,
                    "strictly inside (-pi/2,pi/2)",
                );
            }
        }
        for (field, value) in [
            ("preview_seconds", guard.preview_seconds),
            ("pitch_gain_seconds", guard.pitch_gain_seconds),
        ] {
            if !value.is_finite() || value <= 0.0 {
                issue(
                    &mut issues,
                    C::Guard,
                    &format!("/angle_of_attack_guard/{field}"),
                    value,
                    "finite positive value",
                );
            }
        }
        if !guard.pilot_position_onset_fraction.is_finite()
            || !(0.0..1.0).contains(&guard.pilot_position_onset_fraction)
        {
            issue(
                &mut issues,
                C::Guard,
                "/angle_of_attack_guard/pilot_position_onset_fraction",
                guard.pilot_position_onset_fraction,
                "finite fraction in [0,1)",
            );
        }
        issues
    }

    /// Reports constraints against the latest aircraft, without rejecting independent selection.
    pub fn pair_issues(
        &self,
        aircraft: &crate::aircraft::AircraftDocument,
        trim_pitch_rad: f64,
        trim_alpha_rad: f64,
    ) -> Vec<ControllerValidationIssue> {
        let mut issues = Vec::new();
        let mut pair = |path: &str,
                        value: String,
                        expected: &str,
                        aircraft_path: String,
                        aircraft_value: String| {
            issues.push(ControllerValidationIssue {
                code: ControllerValidationCode::Pair,
                path: path.into(),
                value,
                expected: expected.into(),
                aircraft: Some(ControllerPeerValue {
                    path: aircraft_path,
                    value: aircraft_value,
                }),
            });
        };
        for (axis, role) in [
            crate::aircraft::AircraftSurfaceRole::HorizontalTail,
            crate::aircraft::AircraftSurfaceRole::VerticalTail,
        ]
        .into_iter()
        .enumerate()
        {
            if let Some((index, surface)) = aircraft
                .surfaces
                .iter()
                .enumerate()
                .find(|(_, s)| s.role == role)
                && let Some(actuator) = surface.actuator
            {
                let used = self.incidence_bounds_rad[axis];
                let physical = actuator.incidence_bounds_rad;
                if used[0] < physical[0] || used[1] > physical[1] {
                    pair(
                        &format!("/incidence_bounds_rad/{axis}"),
                        format!("{used:?}"),
                        "contained in the aircraft mechanical interval",
                        format!("/surfaces/{index}/actuator/incidence_bounds_rad"),
                        format!("{physical:?}"),
                    );
                }
            }
        }
        let alpha = self.angle_of_attack_guard.alpha_interval_rad;
        if trim_alpha_rad <= alpha[0] || trim_alpha_rad >= alpha[1] {
            pair(
                "/angle_of_attack_guard/alpha_interval_rad",
                format!("{alpha:?}"),
                "strictly contains aircraft trim alpha",
                "/trim/derived_alpha_rad".into(),
                format!("{trim_alpha_rad:?}"),
            );
        }
        let offsets = match self.pitch {
            PitchControllerDocument::Rate { .. }
            | PitchControllerDocument::AnalyzerAutopilot { .. } => None,
            PitchControllerDocument::AttitudeRate {
                pitch_offset_bounds_rad,
                ..
            } => Some(pitch_offset_bounds_rad),
            PitchControllerDocument::AirspeedAttitudeRate {
                airspeed_bounds_mps,
                pitch_offset_bounds_rad,
                ..
            } => {
                if aircraft.trim.airspeed_mps < airspeed_bounds_mps[0]
                    || aircraft.trim.airspeed_mps > airspeed_bounds_mps[1]
                {
                    pair(
                        "/pitch/airspeed_bounds_mps",
                        format!("{airspeed_bounds_mps:?}"),
                        "contains aircraft trim airspeed",
                        "/trim/airspeed_mps".into(),
                        format!("{:?}", aircraft.trim.airspeed_mps),
                    );
                }
                Some(pitch_offset_bounds_rad)
            }
        };
        if let Some(offsets) = offsets {
            let resolved = [trim_pitch_rad + offsets[0], trim_pitch_rad + offsets[1]];
            if resolved
                .iter()
                .any(|v| !v.is_finite() || v.abs() >= core::f64::consts::FRAC_PI_2)
            {
                pair(
                    "/pitch/pitch_offset_bounds_rad",
                    format!("{offsets:?}"),
                    "trim plus offset remains in regular pitch (-pi/2,pi/2)",
                    "/trim/derived_pitch_rad".into(),
                    format!("{trim_pitch_rad:?}"),
                );
            }
        }
        issues
    }

    /// Resolves a validated document against the selected aircraft's actual trim.
    pub fn core_profile(
        &self,
        reference: ControllerReference,
        trim_alpha_rad: f64,
    ) -> Result<TailControlProfile, ControllerFormatError> {
        self.validate()?;
        let build = || -> Result<TailControlProfile, TailControlError> {
            let pitch = match self.pitch {
                PitchControllerDocument::AnalyzerAutopilot { autopilot } => {
                    PitchController::AnalyzerAutopilot {
                        autopilot: autopilot.core_params(),
                    }
                }
                PitchControllerDocument::Rate { rate } => PitchController::Rate {
                    rate: rate.core_config()?,
                },
                PitchControllerDocument::AttitudeRate {
                    attitude,
                    rate,
                    pitch_offset_bounds_rad,
                } => PitchController::AttitudeRate {
                    attitude: attitude.core_config()?,
                    rate: rate.core_config()?,
                    pitch_offset_bounds_rad,
                },
                PitchControllerDocument::AirspeedAttitudeRate {
                    airspeed,
                    attitude,
                    rate,
                    airspeed_bounds_mps,
                    pitch_offset_bounds_rad,
                } => PitchController::AirspeedAttitudeRate {
                    airspeed: airspeed.core_config()?,
                    attitude: attitude.core_config()?,
                    rate: rate.core_config()?,
                    airspeed_bounds_mps,
                    pitch_offset_bounds_rad,
                },
            };
            let yaw = match self.yaw {
                YawControllerDocument::AnalyzerHeadingHold {
                    heading_gain,
                    yaw_rate_gain,
                    rudder_limit_rad,
                    rudder_tau_seconds,
                } => YawController::AnalyzerHeadingHold {
                    heading_hold: AnalyzerHeadingHoldParams {
                        heading_gain,
                        yaw_rate_gain,
                        rudder_limit_rad,
                        rudder_tau_seconds,
                    },
                },
                YawControllerDocument::Rate { rate } => YawController::Rate {
                    rate: rate.core_config()?,
                },
                YawControllerDocument::HeadingRate {
                    heading,
                    rate,
                    heading_rate_bounds_rad_per_second,
                } => YawController::HeadingRate {
                    heading: heading.core_config()?,
                    rate: rate.core_config()?,
                    heading_rate_bounds_rad_per_second,
                },
            };
            let profile = TailControlProfile::try_new(
                pitch,
                yaw,
                self.incidence_bounds_rad,
                self.body_rate_bounds_rad_per_second,
                self.shared_authority,
                reference,
            )?;
            let guard = self.angle_of_attack_guard;
            let guard = TailAngleOfAttackGuard::try_new(
                guard.alpha_interval_rad,
                trim_alpha_rad,
                guard.pilot_position_onset_fraction,
                guard.preview_seconds,
                guard.pitch_gain_seconds,
            )
            .map_err(TailControlError::Actuator)?;
            Ok(profile.with_angle_of_attack_guard(guard))
        };
        build().map_err(ControllerFormatError::Core)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled() -> ControllerDocument {
        ControllerDocument::decode_json(include_bytes!(
            "../../../assets/controllers/default-rate-v1.json"
        ))
        .unwrap()
    }

    #[test]
    fn independent_document_reports_all_pid_errors_and_rejects_unknown_or_oversized_source() {
        let mut document = bundled();
        assert_eq!(
            ControllerDocument::decode_json(
                &[
                    b"\xef\xbb\xbf".as_slice(),
                    include_bytes!("../../../assets/controllers/default-rate-v1.json").as_slice(),
                ]
                .concat()
            )
            .unwrap(),
            document
        );
        assert_eq!(document.shared_authority, 0.5);
        document
            .core_profile(ControllerReference::try_new(0.0, 9.7).unwrap(), 0.0)
            .unwrap();
        if let PitchControllerDocument::Rate { ref mut rate } = document.pitch {
            rate.kp = -1.0;
            rate.ki = f64::NAN;
        }
        if let YawControllerDocument::Rate { ref mut rate } = document.yaw {
            rate.output_bounds = [1.0, 2.0];
        }
        let paths: Vec<_> = document
            .validation_issues()
            .into_iter()
            .map(|issue| issue.path)
            .collect();
        assert_eq!(
            paths,
            [
                "/pitch/rate/kp",
                "/pitch/rate/ki",
                "/yaw/rate/output_bounds"
            ]
        );
        for version in [0, CONTROLLER_SCHEMA_VERSION + 1] {
            let bytes = format!("\u{feff}{{\"schema_version\":{version}}}");
            assert!(matches!(ControllerDocument::decode_json(bytes.as_bytes()),
                Err(ControllerFormatError::Validation(issues))
                if issues.len() == 1 && issues[0].code == ControllerValidationCode::SchemaVersion));
        }
        let mut value = serde_json::to_value(bundled()).unwrap();
        value["pitch"]["extra"] = true.into();
        assert!(matches!(
            ControllerDocument::decode_json(&serde_json::to_vec(&value).unwrap()),
            Err(ControllerFormatError::Json(_))
        ));
        for bytes in [
            b"\xef\xbb\xbf{".as_slice(),
            b"\xef\xbb\xbf\xef\xbb\xbf{\"schema_version\":0}",
            b"\xef\xbb\xbf\xff",
        ] {
            assert!(matches!(
                ControllerDocument::decode_json(bytes),
                Err(ControllerFormatError::Json(_))
            ));
        }
        let mut oversized = alloc::vec![b' '; MAX_CONTROLLER_JSON_BYTES + 1];
        oversized[..3].copy_from_slice(b"\xef\xbb\xbf");
        assert_eq!(
            ControllerDocument::decode_json(&oversized),
            Err(ControllerFormatError::InputTooLarge)
        );
    }

    #[test]
    fn guard_onset_fraction_round_trips_and_reaches_the_core_profile() {
        let document = bundled();
        assert_eq!(
            document.angle_of_attack_guard.pilot_position_onset_fraction,
            0.5
        );
        let bytes = serde_json::to_vec(&document).unwrap();
        assert_eq!(ControllerDocument::decode_json(&bytes).unwrap(), document);
        let profile = document
            .core_profile(ControllerReference::try_new(0.0, 9.7).unwrap(), 0.0)
            .unwrap();
        let guard = profile.angle_of_attack_guard().unwrap();
        assert_eq!(guard.pilot_position_onset_fraction(), 0.5);
        assert_eq!(guard.trim_alpha_rad(), 0.0);

        let mut document = bundled();
        document.angle_of_attack_guard.pilot_position_onset_fraction = 0.25;
        let profile = document
            .core_profile(ControllerReference::try_new(0.0, 9.7).unwrap(), 0.0)
            .unwrap();
        assert_eq!(
            profile
                .angle_of_attack_guard()
                .unwrap()
                .pilot_position_onset_fraction(),
            0.25
        );
    }

    #[test]
    fn guard_onset_fraction_outside_the_unit_interval_is_rejected() {
        for fraction in [1.0, -0.25, f64::NAN] {
            let mut document = bundled();
            document.angle_of_attack_guard.pilot_position_onset_fraction = fraction;
            let issues = document.validation_issues();
            assert_eq!(issues.len(), 1);
            assert_eq!(issues[0].code, ControllerValidationCode::Guard);
            assert_eq!(
                issues[0].path,
                "/angle_of_attack_guard/pilot_position_onset_fraction"
            );
            assert!(matches!(
                document.core_profile(ControllerReference::try_new(0.0, 9.7).unwrap(), 0.0),
                Err(ControllerFormatError::Validation(_))
            ));
        }
    }

    #[test]
    fn bundled_autopilot_documents_decode_and_resolve_with_a_trim_table() {
        for (kind, bytes) in [
            (
                BundledControllerKind::AutopilotSlew010,
                include_bytes!("../../../assets/controllers/autopilot-slew010-v1.json").as_slice(),
            ),
            (
                BundledControllerKind::AutopilotExp06G0110,
                include_bytes!("../../../assets/controllers/autopilot-exp06-g0110-v1.json")
                    .as_slice(),
            ),
        ] {
            let document = ControllerDocument::decode_json(bytes).unwrap();
            assert_eq!(document.controller_id, kind.controller_id());
            assert_eq!(document.shared_authority, 1.0);
            let PitchControllerDocument::AnalyzerAutopilot { autopilot } = document.pitch else {
                panic!("bundled autopilot pitch template");
            };
            assert_eq!(autopilot.inner.command_slew_rad_per_second, 0.10);
            assert!(matches!(
                document.yaw,
                YawControllerDocument::AnalyzerHeadingHold { .. }
            ));
            // Without an aircraft trim table the profile cannot resolve.
            assert!(
                document
                    .core_profile(ControllerReference::try_new(0.1, 9.35).unwrap(), 0.08)
                    .is_err()
            );
            let speeds = [7.2, 7.6, 8.0, 8.6, 9.25, 10.0, 10.6, 11.2];
            let trim_table =
                birdman_game_core::AnalyzerAutopilotTrimTable::try_new(&speeds.map(|speed_mps| {
                    birdman_game_core::AnalyzerAutopilotTrimPoint {
                        speed_mps,
                        pilot_position_m: 0.0,
                        pitch_rad: 0.1,
                    }
                }))
                .unwrap();
            let profile = document
                .core_profile(
                    ControllerReference::try_new(0.1, 9.35)
                        .unwrap()
                        .with_autopilot_trim_table(trim_table),
                    0.08,
                )
                .unwrap();
            assert!(matches!(
                profile.pitch(),
                PitchController::AnalyzerAutopilot { .. }
            ));
            // Unknown fields remain rejected inside the new template.
            let mut value = serde_json::to_value(&document).unwrap();
            value["pitch"]["autopilot"]["inner"]["extra"] = true.into();
            assert!(matches!(
                ControllerDocument::decode_json(&serde_json::to_vec(&value).unwrap()),
                Err(ControllerFormatError::Json(_))
            ));
            // Invalid autopilot values are collected with their JSON path.
            let mut invalid = document.clone();
            if let PitchControllerDocument::AnalyzerAutopilot { autopilot } = &mut invalid.pitch {
                autopilot.inner.command_slew_rad_per_second = -0.1;
                autopilot.flare.contact_altitude_m = 99.0;
            }
            let paths: Vec<_> = invalid
                .validation_issues()
                .into_iter()
                .map(|issue| issue.path)
                .collect();
            assert_eq!(
                paths,
                [
                    "/pitch/autopilot/inner/command_slew_rad_per_second",
                    "/pitch/autopilot/flare/contact_altitude_m"
                ]
            );
        }
        // The default bundled document keeps its established identity.
        assert_eq!(
            bundled().controller_id,
            BundledControllerKind::DefaultRate.controller_id()
        );
    }

    #[test]
    fn diverse_bundled_autopilot_documents_decode_and_resolve() {
        // Analyzer lineages by design premise: distance and quiet
        // premised on a correctly placed centre of gravity, the
        // disturbance observer absorbing an unknown centre-of-gravity
        // offset, and the turb/quiet1 survival lineages for harsh
        // environments. Mixed mode blends half pilot intent; Automatic
        // flies the law in full.
        for (kind, bytes) in [
            (
                BundledControllerKind::AutopilotGuardKqCruise87,
                include_bytes!("../../../assets/controllers/autopilot-guardkq-cruise87-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotCruise87Slew009Flare05,
                include_bytes!(
                    "../../../assets/controllers/autopilot-cruise87-slew009-flare05-v1.json"
                )
                .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotDob,
                include_bytes!("../../../assets/controllers/autopilot-dob-v1.json").as_slice(),
            ),
            (
                BundledControllerKind::AutopilotTurb212,
                include_bytes!("../../../assets/controllers/autopilot-turb212-v1.json").as_slice(),
            ),
            (
                BundledControllerKind::AutopilotQuiet1,
                include_bytes!("../../../assets/controllers/autopilot-quiet1-v1.json").as_slice(),
            ),
            (
                BundledControllerKind::AutopilotTurb231,
                include_bytes!("../../../assets/controllers/autopilot-turb231-v1.json").as_slice(),
            ),
            (
                BundledControllerKind::AutopilotQuietRelerr14,
                include_bytes!("../../../assets/controllers/autopilot-quiet-relerr14-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotEv015,
                include_bytes!("../../../assets/controllers/autopilot-ev015-v1.json").as_slice(),
            ),
            (
                BundledControllerKind::AutopilotQuietEv015,
                include_bytes!("../../../assets/controllers/autopilot-quiet-ev015-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotCgVar4,
                include_bytes!("../../../assets/controllers/autopilot-cg-var4-v1.json").as_slice(),
            ),
            (
                BundledControllerKind::AutopilotDistanceWin20Lag01,
                include_bytes!("../../../assets/controllers/autopilot-distance-win20lag01-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotQuietEv015Exact,
                include_bytes!("../../../assets/controllers/autopilot-quiet-ev015-exact-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotCgTicks8,
                include_bytes!("../../../assets/controllers/autopilot-cg-ticks8-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotCgGateT2,
                include_bytes!("../../../assets/controllers/autopilot-cg-gatet2-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotQuietWin16,
                include_bytes!("../../../assets/controllers/autopilot-quiet-win16-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotSpanwiseVf91,
                include_bytes!("../../../assets/controllers/autopilot-spanwise-vf91-v1.json")
                    .as_slice(),
            ),
            (
                BundledControllerKind::AutopilotBalancedC96,
                include_bytes!("../../../assets/controllers/autopilot-balanced-c96-v1.json")
                    .as_slice(),
            ),
        ] {
            let document = ControllerDocument::decode_json(bytes).unwrap();
            assert_eq!(document.controller_id, kind.controller_id(), "{kind:?}");
            assert_eq!(document.shared_authority, 0.5, "{kind:?}");
            assert!(matches!(
                document.pitch,
                PitchControllerDocument::AnalyzerAutopilot { .. }
            ));
            assert!(matches!(
                document.yaw,
                YawControllerDocument::AnalyzerHeadingHold { .. }
            ));
            let speeds = [7.2, 7.6, 8.0, 8.6, 9.25, 10.0, 10.6, 11.2];
            let trim_table =
                birdman_game_core::AnalyzerAutopilotTrimTable::try_new(&speeds.map(|speed_mps| {
                    birdman_game_core::AnalyzerAutopilotTrimPoint {
                        speed_mps,
                        pilot_position_m: 0.0,
                        pitch_rad: 0.1,
                    }
                }))
                .unwrap();
            document
                .core_profile(
                    ControllerReference::try_new(0.1, 9.35)
                        .unwrap()
                        .with_autopilot_trim_table(trim_table),
                    0.08,
                )
                .unwrap();
        }
        // The disturbance observer document carries its wide clamp;
        // the survival documents carry the established heading gain
        // for true-heading observation.
        let dob = ControllerDocument::decode_json(include_bytes!(
            "../../../assets/controllers/autopilot-dob-v1.json"
        ))
        .unwrap();
        let PitchControllerDocument::AnalyzerAutopilot { autopilot } = dob.pitch else {
            panic!("dob pitch template");
        };
        assert_eq!(autopilot.trim.disturbance_limit_rad, 0.14);
        for bytes in [
            include_bytes!("../../../assets/controllers/autopilot-turb212-v1.json").as_slice(),
            include_bytes!("../../../assets/controllers/autopilot-quiet1-v1.json").as_slice(),
            include_bytes!("../../../assets/controllers/autopilot-turb231-v1.json").as_slice(),
        ] {
            let document = ControllerDocument::decode_json(bytes).unwrap();
            let YawControllerDocument::AnalyzerHeadingHold {
                heading_gain,
                rudder_tau_seconds,
                ..
            } = document.yaw
            else {
                panic!("survival yaw template");
            };
            assert_eq!(heading_gain, 0.6);
            assert_eq!(rudder_tau_seconds, 0.0);
        }
        // The turb231 synthesis document differs from turb212 only in
        // the fast MacCready estimate: the heading-fusion and
        // vertical-wind estimators price sensor error that the
        // true-state template does not observe.
        let turb231 = ControllerDocument::decode_json(include_bytes!(
            "../../../assets/controllers/autopilot-turb231-v1.json"
        ))
        .unwrap();
        let PitchControllerDocument::AnalyzerAutopilot { autopilot } = turb231.pitch else {
            panic!("turb231 pitch template");
        };
        assert_eq!(autopilot.outer.maccready_tau_seconds, 0.8);
        // Documents written before the protection fields existed keep
        // decoding with the established behaviour as defaults.
        let legacy = ControllerDocument::decode_json(include_bytes!(
            "../../../assets/controllers/autopilot-slew010-v1.json"
        ))
        .unwrap();
        let PitchControllerDocument::AnalyzerAutopilot { autopilot } = legacy.pitch else {
            panic!("legacy pitch template");
        };
        assert_eq!(autopilot.trim.disturbance_limit_rad, 0.0);
        assert_eq!(autopilot.alpha_guard.pitch_floor_rad, -1.0);
        assert_eq!(autopilot.outer.maccready_gain, 0.0);
    }

    #[test]
    fn protection_block_defaults_to_legacy_and_selects_sensor_fdi() {
        // Omitted protection block (every pre-existing document):
        // legacy true-state behaviour, FDI off.
        let legacy = ControllerDocument::decode_json(include_bytes!(
            "../../../assets/controllers/autopilot-turb231-v1.json"
        ))
        .unwrap();
        let PitchControllerDocument::AnalyzerAutopilot { autopilot } = legacy.pitch else {
            panic!("turb231 pitch template");
        };
        assert_eq!(
            autopilot.protection,
            AnalyzerAutopilotProtectionDocument::default()
        );
        assert_eq!(
            autopilot.core_params().protection,
            AnalyzerAutopilotProtection::LEGACY
        );
        // Bundled quiet-relerr14 carries the explicit truth
        // configuration, identical in effect to the legacy default
        // (plan 1 = same document without the block; plan 2 = the
        // block selecting it).
        let quiet = ControllerDocument::decode_json(include_bytes!(
            "../../../assets/controllers/autopilot-quiet-relerr14-v1.json"
        ))
        .unwrap();
        let PitchControllerDocument::AnalyzerAutopilot { autopilot } = quiet.pitch else {
            panic!("quiet pitch template");
        };
        assert_eq!(autopilot.alpha_guard.floor_cap_rad, 0.03);
        assert!(!autopilot.protection.reversal_fdi.enabled);
        assert_eq!(
            autopilot.protection.reversal_fdi.evidence_floor_seconds,
            0.2
        );
        assert_eq!(autopilot.protection.reversal_fdi.window_seconds, 2.7);
        assert_eq!(
            autopilot.core_params().protection,
            AnalyzerAutopilotProtection::LEGACY
        );
        // Sensor configuration: FDI enabled at ev01/ev015/ev02
        // evidence floors decodes and validates; a window at or
        // below the floor and a bad phase mode are collected as
        // issues with stable paths.
        for evidence_floor_seconds in [0.1, 0.15, 0.2] {
            let mut sensor = quiet.clone();
            let PitchControllerDocument::AnalyzerAutopilot { autopilot } = &mut sensor.pitch else {
                panic!("quiet pitch template");
            };
            autopilot.protection.reversal_fdi.enabled = true;
            autopilot.protection.reversal_fdi.evidence_floor_seconds = evidence_floor_seconds;
            sensor.validate().unwrap();
        }
        let mut bad = quiet.clone();
        let PitchControllerDocument::AnalyzerAutopilot { autopilot } = &mut bad.pitch else {
            panic!("quiet pitch template");
        };
        autopilot.protection.reversal_fdi.window_seconds = 0.2;
        autopilot.protection.reversal_fdi.phase_mode = 3;
        let issues = bad.validation_issues();
        assert!(
            issues.iter().any(
                |issue| issue.path == "/pitch/autopilot/protection/reversal_fdi/window_seconds"
            ),
            "{issues:?}"
        );
        assert!(
            issues
                .iter()
                .any(|issue| issue.path == "/pitch/autopilot/protection/reversal_fdi/phase_mode"),
            "{issues:?}"
        );
        // Stage 54 plan-2 bundled forms: ev015 and quiet-ev015
        // enable the FDI at the 0.15 s floor; cg-var4 enables it
        // at ev02 with the var4 demand-variance floor and no
        // alpha/speed protection (tail damper only).
        for (bytes, evidence, variance) in [
            (
                include_bytes!("../../../assets/controllers/autopilot-ev015-v1.json").as_slice(),
                0.15,
                0.0,
            ),
            (
                include_bytes!("../../../assets/controllers/autopilot-quiet-ev015-v1.json")
                    .as_slice(),
                0.15,
                0.0,
            ),
            (
                include_bytes!("../../../assets/controllers/autopilot-cg-var4-v1.json").as_slice(),
                0.2,
                0.0004,
            ),
        ] {
            let document = ControllerDocument::decode_json(bytes).unwrap();
            let PitchControllerDocument::AnalyzerAutopilot { autopilot } = document.pitch else {
                panic!("autopilot pitch template");
            };
            assert!(autopilot.protection.reversal_fdi.enabled);
            assert_eq!(
                autopilot.protection.reversal_fdi.evidence_floor_seconds,
                evidence
            );
            assert_eq!(
                autopilot.protection.reversal_fdi.min_demand_variance_rad2,
                variance
            );
            assert_eq!(
                autopilot.core_params().protection.reversal_fdi,
                birdman_game_core::AnalyzerReversalFdi {
                    enabled: true,
                    evidence_floor_seconds: evidence,
                    window_seconds: 2.7,
                    phase_mode: autopilot.protection.reversal_fdi.phase_mode,
                    hold_aware_jump: true,
                    min_demand_variance_rad2: variance,
                }
            );
        }
        // Stage 56 plan-2 bundled forms: the stage55
        // representatives with the detector gate values the
        // template can express (distance ev02/window2.0, quiet
        // q-ev015 exact ev015/window1.5/phase0, CG ticks8
        // window1.8; all var4 floor, hold-aware jump). Existing
        // 13 documents are preserved unchanged.
        for (bytes, evidence, window, phase) in [
            (
                include_bytes!("../../../assets/controllers/autopilot-distance-win20lag01-v1.json")
                    .as_slice(),
                0.2,
                2.0,
                0,
            ),
            (
                include_bytes!("../../../assets/controllers/autopilot-quiet-ev015-exact-v1.json")
                    .as_slice(),
                0.15,
                1.5,
                0,
            ),
            (
                include_bytes!("../../../assets/controllers/autopilot-cg-ticks8-v1.json")
                    .as_slice(),
                0.2,
                1.8,
                0,
            ),
            // Stage 58 gateT2 plan-2 form: evidence 0.15 s,
            // window 2.0 s; existing 16 documents preserved.
            (
                include_bytes!("../../../assets/controllers/autopilot-cg-gatet2-v1.json")
                    .as_slice(),
                0.15,
                2.0,
                0,
            ),
            // Stage 60 q-win16 plan-2 form: evidence 0.15 s,
            // window 1.6 s; existing 17 documents preserved.
            (
                include_bytes!("../../../assets/controllers/autopilot-quiet-win16-v1.json")
                    .as_slice(),
                0.15,
                1.6,
                0,
            ),
        ] {
            let document = ControllerDocument::decode_json(bytes).unwrap();
            let PitchControllerDocument::AnalyzerAutopilot { autopilot } = document.pitch else {
                panic!("autopilot pitch template");
            };
            assert_eq!(
                autopilot.core_params().protection.reversal_fdi,
                birdman_game_core::AnalyzerReversalFdi {
                    enabled: true,
                    evidence_floor_seconds: evidence,
                    window_seconds: window,
                    phase_mode: phase,
                    hold_aware_jump: true,
                    min_demand_variance_rad2: 0.0004,
                }
            );
        }
        // Every bundled description states tail-only control and
        // pilot-operated centre of gravity.
        for kind in BundledControllerKind::ALL {
            assert!(
                kind.description()
                    .contains("尾翼のみ操作し、重心はパイロット操作"),
                "{kind:?}: {}",
                kind.description()
            );
        }
        // Every bundled controller carries a positive measured
        // benchmark distance for the selection screen.
        assert_eq!(BundledControllerKind::ALL.len(), 20);
        for kind in BundledControllerKind::ALL {
            let (calm, typical) = kind.benchmark_distance_m();
            assert!(calm > 0.0 && typical > 0.0, "{kind:?}: {calm} {typical}");
        }
    }

    #[test]
    fn intrinsic_selection_and_pair_constraints_are_independent() {
        let mut controller = bundled();
        let mut aircraft = crate::aircraft::AircraftDocument::decode_json(include_bytes!(
            "../../../assets/aircraft/playable-glider-v7.json"
        ))
        .unwrap();
        controller.incidence_bounds_rad[0] = [-0.3, 0.3];
        controller.validate().unwrap();
        let issues = controller.pair_issues(&aircraft, 0.0, 0.0);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].path, "/incidence_bounds_rad/0");
        assert!(
            issues[0]
                .aircraft
                .as_ref()
                .unwrap()
                .path
                .ends_with("/actuator/incidence_bounds_rad")
        );
        let tail = aircraft
            .surfaces
            .iter_mut()
            .find(|surface| surface.role == crate::aircraft::AircraftSurfaceRole::HorizontalTail)
            .unwrap();
        tail.actuator.as_mut().unwrap().incidence_bounds_rad = [-0.4, 0.4];
        assert!(controller.pair_issues(&aircraft, 0.0, 0.0).is_empty());
    }
}
