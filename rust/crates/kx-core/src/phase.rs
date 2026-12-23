//! Raw printer states to [`PrinterPhase`] (docs/rewrite/protocol.md §7).

use kx_types::{JobStatus, PrinterPhase};

/// The phase of a raw state, or `None` for a string this bridge does not
/// know: the previous phase then stays (scope item 13).
pub fn from_raw(raw: &str) -> Option<PrinterPhase> {
    Some(match raw {
        "free" => PrinterPhase::Idle,
        "busy" => PrinterPhase::Busy,
        "preheating" | "auto_leveling" | "checking" | "updated" | "init" => PrinterPhase::Preparing,
        // Firmware 2.0.x reports each preparation step.
        "nozzle_heating"
        | "nozzle_cooling"
        | "nozzle_wiping"
        | "nozzle_purging"
        | "hotbed_heating"
        | "hotbed_cooling_off"
        | "z_offset_calibrating"
        | "frequency_sweeping"
        | "extfilbox_filament_feeding" => PrinterPhase::Preparing,
        "printing" | "resumed" => PrinterPhase::Printing,
        "pausing" => PrinterPhase::Pausing,
        "paused" | "pause" => PrinterPhase::Paused,
        "resuming" => PrinterPhase::Resuming,
        "stopping" => PrinterPhase::Stopping,
        "finished" => PrinterPhase::Finished,
        "stoped" | "canceled" => PrinterPhase::Cancelled,
        "failed" => PrinterPhase::Failed,
        _ => return None,
    })
}

/// A print is running, in whatever step.
pub fn is_printing(phase: PrinterPhase) -> bool {
    matches!(
        phase,
        PrinterPhase::Preparing
            | PrinterPhase::Printing
            | PrinterPhase::Pausing
            | PrinterPhase::Paused
            | PrinterPhase::Resuming
            | PrinterPhase::Stopping
    )
}

pub fn is_terminal(phase: PrinterPhase) -> bool {
    matches!(phase, PrinterPhase::Finished | PrinterPhase::Cancelled | PrinterPhase::Failed)
}

/// The status of a job in `current` once the printer shows `phase`, or `None`
/// for no change (jobs.md §2, "Printer phase -> job status").
///
/// `preparing` only counts before the job first printed or paused: firmware
/// 2.x runs preparation steps again after a resume, which is not a step back.
pub fn job_status(phase: PrinterPhase, current: JobStatus) -> Option<JobStatus> {
    let next = match phase {
        PrinterPhase::Preparing if matches!(current, JobStatus::Starting | JobStatus::Preparing) => {
            JobStatus::Preparing
        }
        PrinterPhase::Preparing | PrinterPhase::Printing | PrinterPhase::Resuming => JobStatus::Printing,
        PrinterPhase::Pausing | PrinterPhase::Paused => JobStatus::Paused,
        PrinterPhase::Finished => JobStatus::Completed,
        PrinterPhase::Cancelled => JobStatus::Cancelled,
        PrinterPhase::Failed => JobStatus::Failed,
        PrinterPhase::Stopping | PrinterPhase::Idle | PrinterPhase::Busy | PrinterPhase::Unknown => return None,
    };
    (next != current).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scope item 12: every row of the table, firmware 2.0.x steps included.
    #[test]
    fn raw_states_map_as_the_protocol_table_says() {
        use PrinterPhase::*;
        for (raws, phase) in [
            (&["free"][..], Idle),
            (&["busy"], Busy),
            (&["preheating", "auto_leveling", "checking", "updated", "init"], Preparing),
            (
                &[
                    "nozzle_heating",
                    "nozzle_cooling",
                    "nozzle_wiping",
                    "nozzle_purging",
                    "hotbed_heating",
                    "z_offset_calibrating",
                    "frequency_sweeping",
                    "extfilbox_filament_feeding",
                    "hotbed_cooling_off",
                ],
                Preparing,
            ),
            (&["printing", "resumed"], Printing),
            (&["pausing"], Pausing),
            (&["paused", "pause"], Paused),
            (&["resuming"], Resuming),
            (&["stopping"], Stopping),
            (&["finished"], Finished),
            (&["stoped", "canceled"], Cancelled),
            (&["failed"], Failed),
        ] {
            for raw in raws {
                assert_eq!(from_raw(raw), Some(phase), "{raw}");
            }
        }
        assert_eq!(from_raw("weird"), None);
    }

    #[test]
    fn preparation_after_printing_is_not_a_step_back() {
        assert_eq!(job_status(PrinterPhase::Preparing, JobStatus::Starting), Some(JobStatus::Preparing));
        assert_eq!(job_status(PrinterPhase::Preparing, JobStatus::Printing), None);
        assert_eq!(job_status(PrinterPhase::Preparing, JobStatus::Paused), Some(JobStatus::Printing));
        assert_eq!(job_status(PrinterPhase::Stopping, JobStatus::Printing), None);
    }
}
