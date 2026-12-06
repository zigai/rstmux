//! Displays the rstmux package description, help, and build version.
//! Tmux control and inspection are provided by the library API.

use clap::Command;

fn main() {
    Command::new("rstmux")
        .about("Rust library for controlling and inspecting tmux")
        .version(concat!(
            env!("RSTMUX_BUILD_VERSION"),
            " (",
            env!("RSTMUX_BUILD_COMMIT"),
            env!("RSTMUX_BUILD_DIRTY_SUFFIX"),
            ")"
        ))
        .get_matches();
}
