# rstmux

[![docs.rs](https://img.shields.io/docsrs/rstmux?label=docs.rs&logo=docsdotrs&labelColor=30363d)](https://docs.rs/rstmux)
[![crates.io](https://img.shields.io/crates/v/rstmux?label=crates.io&color=blue&logo=rust&labelColor=30363d)](https://crates.io/crates/rstmux)
[![Rust](https://img.shields.io/badge/Rust-1.96.0+-blue?logo=rust&logoColor=white&labelColor=30363d)](Cargo.toml)
[![license](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-green?labelColor=30363d)](#license)

rstmux is a modern, idiomatic Rust library for controlling, inspecting, and automating [tmux](https://github.com/tmux/tmux) sessions, windows, panes, and buffers.

## Features

- **Deep tmux coverage:** Controls sessions, windows, shared window links, pane splits, layouts, paste buffer stacks, and terminal history capture.
- **Control mode streaming:** Connects through tmux control mode (`-C` / `-CC`) for push-based automation, command dispatch, and real-time event notifications without polling.
- **Typed options:** Reads and sets native tmux options and custom `@user` options using native Rust types across server, session, window, and pane scopes.
- **Environment discovery:** Detects the ambient session, window, and pane from `$TMUX` and `$TMUX_PANE`.
- **Testing fixtures:** With the `testing` feature, launches isolated tmux daemons via [`TmuxTestServer`](#testing-fixtures-tmuxtestserver) with automatic RAII cleanup for reliable integration tests.

## Installation

```sh
cargo add rstmux
```

Requires Rust 1.96+ (Edition 2024) and tmux 3.7+.

## Examples

### Session, window, and pane automation

```rust
use rstmux::{
    Config, Direction, NewSessionOptions, NewWindowOptions, Program, Server, SplitOptions, SplitSize,
};

fn main() -> rstmux::Result<()> {
    let server = Server::new(Config::new().socket_name("dev"))?;

    let session = server.new_session(NewSessionOptions::default().name("dev"))?;
    session.options().set_mouse(true)?;

    let link = session.new_window(
        NewWindowOptions::default()
            .name("editor")
            .program(Program::exec("vim").arg("main.rs")?),
    )?;

    let active_pane = link.window()?.active_pane()?;
    active_pane.split(
        SplitOptions::default()
            .direction(Direction::Horizontal)
            .size(SplitSize::Percent(30)),
    )?;

    Ok(())
}
```

### Real-time control mode streaming

Connect to a running server, using an existing session or creating one if absent:

```rust
use rstmux::{Config, ControlOptions, EventOptions, NewSessionOptions, Server};

fn main() -> rstmux::Result<()> {
    let server = Server::new(Config::new().socket_name("dev"))?;
    let session = match server.find_session("dev")? {
        Some(session) => session,
        None => server.new_session(NewSessionOptions::default().name("dev"))?,
    };

    let conn = server.open_control(session.id(), ControlOptions::default())?;
    let stream = conn.events(EventOptions::default())?;

    for event in &stream {
        println!("Notification: %{}", event.raw_name());
    }

    conn.close()?;
    Ok(())
}
```

### Strongly-typed target identifiers

```rust
use rstmux::PaneId;

fn main() -> rstmux::Result<()> {
    let pane_id: PaneId = "%42".parse()?;
    println!("Targeting pane: {pane_id}");

    Ok(())
}
```

### Ambient environment discovery

```rust
use rstmux::{Error, current};

fn main() -> rstmux::Result<()> {
    match current() {
        Ok(current) => {
            println!(
                "Current pane {} in window {}",
                current.pane.id(),
                current.window.name()?
            );
        }
        Err(Error::NotInsideTmux) => {
            println!("Process is not running inside tmux");
        }
        Err(err) => return Err(err),
    }

    Ok(())
}
```

### Testing fixtures (`TmuxTestServer`)

Enable the `testing` feature for the fixture, usually as a dev-dependency:

```sh
cargo add rstmux --dev --git https://github.com/zigai/rstmux --features testing
```

```rust
use rstmux::TmuxTestServer;

#[test]
fn test_my_tmux_integration() {
    // Starts an isolated tmux daemon on a private socket and registers cleanup via Drop.
    let server = TmuxTestServer::new().unwrap();

    let sessions = server.sessions().unwrap();
    assert!(!sessions.is_empty(), "expected at least one fixture session");
}
```


## License

[Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT).
