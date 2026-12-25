//! Read both protocol outcomes before deciding how to recover.

use grafton_visca::{
    operation::{DriveApplication, DriveReport, DriveStopReason},
    Error,
};

pub fn inspect(report: DriveReport) -> Result<(), Error> {
    // Preserve all evidence, including simultaneous drive and STOP failures.
    println!("Drive and STOP evidence: {report:?}");
    if let Some(halt) = report.halt {
        halt.into_result()?;
    }
    if let DriveApplication::Failed(error) = report.application {
        return Err(error);
    }
    if !matches!(report.application, DriveApplication::Applied)
        || !matches!(report.stop_reason, DriveStopReason::Expired)
        || report.replacement_unconfirmed
    {
        eprintln!("Check position and motion before continuing.");
    }
    Ok(())
}
