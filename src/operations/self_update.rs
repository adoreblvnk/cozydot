//! Update the cozydot binary from GitHub Releases

use crate::style::STATUS;
use anyhow::Result;

/// Install the latest release
pub(crate) fn self_update() -> Result<bool> {
    let mut builder = self_update::backends::github::Update::configure();
    builder.repo_owner("adoreblvnk");
    builder.repo_name("cozydot");
    builder.bin_name("cozydot");
    builder.unattended();
    builder.show_download_progress(true);
    builder.current_version(env!("CARGO_PKG_VERSION"));
    let status = builder.build()?.update()?;
    if status.is_up_to_date() {
        anstream::eprintln!("{STATUS}✓{STATUS:#} cozydot is already up to date (v{})", status.version());
    } else {
        anstream::eprintln!("{STATUS}✓{STATUS:#} Updated cozydot to v{}", status.version());
    }
    Ok(!status.is_up_to_date())
}
