#[cfg(unix)]
mod record;
#[cfg(unix)]
mod replay;
#[cfg(unix)]
mod storage;
#[cfg(unix)]
mod ui;
mod wire;

#[cfg(unix)]
pub use record::record;
#[cfg(unix)]
pub(crate) use record::{
    attempt, committed, finish_cycle, mark, measurement, profile, self_measurement, spawn, stage,
    stop, wait,
};
#[cfg(all(unix, feature = "typescript"))]
pub(crate) use record::{begin_cycle, local_observed};
#[cfg(unix)]
pub use wire::Mode;
#[cfg(unix)]
pub(crate) use wire::{Choice, Fault, Mark, Phase as JobPhase, Stage, WaitFor};
pub(crate) use wire::{Program, Role};

#[cfg(unix)]
pub fn tui(id: Option<&str>) -> anyhow::Result<()> {
    anyhow::ensure!(
        id.is_none_or(wire::valid_id),
        "実行 ID は小文字の16進32桁で指定してください"
    );
    ui::run(id)
}

#[cfg(all(unix, test))]
mod tests;
