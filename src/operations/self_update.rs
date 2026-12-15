use crate::style::STATUS;
use anyhow::Result;

/// Install the latest release
pub(crate) fn self_update() -> Result<bool> {
    let status = self_update::backends::github::Update::configure()
        .repo_owner("adoreblvnk")
        .repo_name("cozydot")
        .bin_name("cozydot")
        .unattended()
        .show_download_progress(true)
        .current_version(env!("CARGO_PKG_VERSION"))
        .build()?
        .update()?;
    if status.is_up_to_date() {
        anstream::eprintln!("{STATUS}✓{STATUS:#} cozydot is already up to date (v{})", status.version());
    } else {
        anstream::eprintln!("{STATUS}✓{STATUS:#} Updated cozydot to v{}", status.version());
    }
    Ok(!status.is_up_to_date())
}
