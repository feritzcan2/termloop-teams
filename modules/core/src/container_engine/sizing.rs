//! How much memory the container engine should have. Plain arithmetic on what
//! is known, so the same facts always give the same advice.

use serde::Serialize;

use termloop_teams_containers::images::{EngineKind, EngineMachine};
use termloop_teams_containers::memory_gate::ENGINE_RESERVE_MB;

/// Advice is given in steps a person sets easily.
const STEP_MB: u32 = 2_048;
/// A virtual machine shows up to this part less than it was given.
const LOST_PART: u32 = 25;
/// What the server and its agents keep of the computer: the larger of both.
const COMPUTER_KEEPS_MB: u32 = 4_096;
const COMPUTER_KEEPS_PERCENT: u64 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Basis {
    Measured,
    RunLimit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reason {
    code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mb: Option<u64>,
}

impl Reason {
    pub(crate) fn mb(code: &'static str, mb: impl Into<u64>) -> Self {
        Self {
            code,
            name: None,
            count: None,
            mb: Some(mb.into()),
        }
    }

    pub(crate) fn peak(mb: u32, count: usize) -> Self {
        Self {
            count: Some(count),
            ..Self::mb("measuredPeak", mb)
        }
    }
}

/// What one run needs, and how that is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Need {
    pub(crate) basis: Basis,
    pub(crate) per_run_mb: u32,
    pub(crate) reasons: Vec<Reason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sizing {
    pub(crate) basis: Basis,
    pub(crate) per_run_mb: u32,
    pub(crate) engine_kind: EngineKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) engine_memory_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) engine_cpus: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) computer_memory_mb: Option<u32>,
    pub(crate) runs_at_once: u32,
    pub(crate) one_run_mb: u32,
    pub(crate) all_runs_mb: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) recommended_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) runs_that_fit: Option<u32>,
    pub(crate) larger_computer_needed: bool,
    pub(crate) reasons: Vec<Reason>,
}

/// What a computer can give while the server and its agents work.
fn can_give(computer_mb: u32) -> u32 {
    let share = (u64::from(computer_mb) * COMPUTER_KEEPS_PERCENT / 100) as u32;
    computer_mb.saturating_sub(share.max(COMPUTER_KEEPS_MB))
}

/// The most any advice or change gives the engine, in whole GB.
pub(crate) fn most_for_engine(computer_mb: u32) -> u32 {
    can_give(computer_mb) / 1_024 * 1_024
}

pub(crate) fn sizing(
    need: Need,
    machine: Option<EngineMachine>,
    computer_memory_mb: Option<u32>,
    runs_at_once: u32,
) -> Sizing {
    let Need {
        basis,
        per_run_mb,
        mut reasons,
    } = need;
    let one_run_mb = per_run_mb.saturating_add(ENGINE_RESERVE_MB);
    let all_runs_mb = per_run_mb
        .saturating_mul(runs_at_once)
        .saturating_add(ENGINE_RESERVE_MB);
    let has = machine.map(|machine| machine.memory_mb);
    let kind = machine.map_or(EngineKind::Unknown, |machine| machine.kind);
    let is_enough = has.is_some_and(|has| has >= all_runs_mb);
    let can_give = computer_memory_mb.map(can_give);
    let (recommended_mb, larger_computer_needed) = if is_enough {
        (None, false)
    } else if kind == EngineKind::NativeLinux {
        // It has all of the computer already.
        (None, true)
    } else {
        let wanted = all_runs_mb
            .saturating_add(all_runs_mb / LOST_PART)
            .div_ceil(STEP_MB)
            .saturating_mul(STEP_MB);
        let given = computer_memory_mb.map_or(wanted, |mb| wanted.min(most_for_engine(mb)));
        (
            Some(given).filter(|given| {
                let has = has.unwrap_or(0);
                *given > has.saturating_add(has / LOST_PART)
            }),
            given < all_runs_mb,
        )
    };
    if larger_computer_needed && let Some(can_give) = can_give {
        reasons.push(Reason::mb("computerLimit", can_give));
    }
    Sizing {
        basis,
        per_run_mb,
        engine_kind: kind,
        engine_memory_mb: has,
        engine_cpus: machine.map(|machine| machine.cpus),
        computer_memory_mb,
        runs_at_once,
        one_run_mb,
        all_runs_mb,
        recommended_mb,
        runs_that_fit: recommended_mb
            .or(has)
            .map(|mb| (mb.saturating_sub(ENGINE_RESERVE_MB) / per_run_mb.max(1)).min(runs_at_once)),
        larger_computer_needed,
        reasons,
    }
}

/// What a run that reaches its limit is given next: half as much more, in steps of 512 MB.
pub(crate) fn higher_limit(limit_mb: u32) -> u32 {
    (limit_mb / 2 * 3).div_ceil(512).saturating_mul(512)
}
