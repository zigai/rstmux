//! Ordered, bounded subprocess capture of multiple panes.

use std::fmt::Write as _;
use std::ops::Range;
use std::os::unix::ffi::OsStrExt;
use std::thread;

use parking_lot::Mutex;

use crate::command::{Command, CommandResult, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::executor::OperationBudget;
use crate::guard::{self, GuardScope, GuardSet};
use crate::handles::Pane;
use crate::input::{CaptureOptions, CaptureResult, capture_command, validate_byte_capture};
use crate::server::{Server, Transport};
use crate::wire::record_format;
use crate::wire::records::read_record_bytes_fields;

const COMMAND_BYTES: usize = 12 << 10;

/// The result of capturing one requested pane, including any pane-local failure.
#[derive(Debug)]
pub struct PaneCapture {
    /// Original handle, preserving request order and duplicates.
    pub pane: Pane,
    /// Captured bytes and title; the title is empty when omitted.
    pub result: CaptureResult,
    /// Missing/refused pane or per-pane output limit, without discarding other entries.
    pub error: Option<Error>,
}

struct Chunk {
    command: Command,
    panes: Range<usize>,
}

impl Server {
    /// Captures several panes of one daemon in bounded, guarded subprocess requests.
    ///
    /// Missing panes and individual byte limits are reported in their entries. A
    /// transport, framing, daemon, timeout or aggregate resource failure fails the
    /// entire operation. Control-backed servers require explicit subprocess routing.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid options or provenance, unsupported transport,
    /// malformed replies, or exhausted shared operation resources.
    pub fn capture_panes(&self, panes: &[Pane], opts: CaptureOptions) -> Result<Vec<PaneCapture>> {
        let budget = OperationBudget::new(self.limits())?;
        return self.capture_panes_with_budget(panes, opts, &budget);
    }

    pub(crate) fn capture_panes_with_budget(
        &self,
        panes: &[Pane],
        opts: CaptureOptions,
        budget: &OperationBudget,
    ) -> Result<Vec<PaneCapture>> {
        if self.transport() == Transport::Control {
            return Err(Error::TransportUnsupported("pane capture".to_string()));
        }
        let max_bytes = validate_byte_capture(&opts, self.limits().output_bytes)?;
        // Validate history bounds even for an empty request.
        opts.to_args()?;

        self.check_lifetime()?;

        let mut guards = GuardSet::default();

        if let Some(identity) = self.bound_identity() {
            guards.add_identity(identity)?;
        }
        for pane in panes {
            pane.batch_guards(self)?;
            pane.server().check_lifetime()?;
            guards.add_identity(pane.observed_identity())?;
        }
        if panes.is_empty() {
            return Ok(Vec::new());
        }
        let marker = fresh_marker()?;
        let chunks = chunks(self, panes, &opts, &guards, &marker)?;
        let workers = self.limits().concurrent.max(1).min(chunks.len());
        let state = Mutex::new(Work {
            next: 0,
            results: (0..chunks.len()).map(|_| return None).collect(),
            error: None,
        });
        thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);

            for _ in 0..workers {
                let worker = thread::Builder::new().spawn_scoped(scope, || {
                    loop {
                        let index = {
                            let mut work = state.lock();

                            if work.error.is_some() || work.next == chunks.len() {
                                return;
                            }
                            let index = work.next;
                            work.next += 1;

                            index
                        };
                        let result = chunks
                            .get(index)
                            .ok_or_else(|| {
                                return Error::Protocol("missing capture chunk".to_string());
                            })
                            .and_then(|chunk| {
                                return run_chunk(
                                    self, chunk, panes, &marker, &opts, max_bytes, budget,
                                );
                            });

                        let mut work = state.lock();

                        let result = result.and_then(|entries| {
                            let slot = work.results.get_mut(index).ok_or_else(|| {
                                return Error::Protocol("missing capture chunk".to_string());
                            })?;
                            *slot = Some(entries);
                            return Ok(());
                        });
                        match result {
                            Ok(()) => {}
                            Err(error) => {
                                if work.error.is_none() {
                                    work.error = Some(error);
                                }
                                drop(work);

                                budget.cancel();
                                return;
                            }
                        }
                    }
                });
                match worker {
                    Ok(handle) => handles.push(handle),
                    Err(error) => {
                        let mut work = state.lock();
                        if work.error.is_none() {
                            work.error = Some(Error::Io(error));
                        }
                        drop(work);

                        budget.cancel();

                        break;
                    }
                }
            }

            for handle in handles {
                if handle.join().is_err() {
                    let mut work = state.lock();
                    if work.error.is_none() {
                        work.error = Some(Error::Protocol("capture worker panicked".to_string()));
                    }
                    drop(work);

                    budget.cancel();
                }
            }
        });

        let work = state.into_inner();
        if let Some(error) = work.error {
            return Err(error);
        }
        let mut captures = Vec::with_capacity(panes.len());
        for entries in work.results {
            captures.extend(
                entries
                    .ok_or_else(|| return Error::Protocol("missing capture chunk".to_string()))?,
            );
        }

        return Ok(captures);
    }
}

struct Work {
    next: usize,
    results: Vec<Option<Vec<PaneCapture>>>,
    error: Option<Error>,
}

fn fresh_marker() -> Result<String> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random)
        .map_err(|error| return Error::Protocol(format!("capture marker entropy: {error}")))?;

    let mut marker = String::from("TRST-CAPTURE-1:");
    for byte in random {
        write!(&mut marker, "{byte:02x}")
            .map_err(|_| return Error::Protocol("capture marker formatting".to_string()))?;
    }

    marker.push(':');
    return Ok(marker);
}

fn marker_command(marker: &str, suffix: &str) -> Result<Command> {
    return Command::with_args("display-message", &["-p", &format!("{marker}{suffix}")]);
}

fn pane_command(pane: &Pane, opts: &CaptureOptions, marker: &str) -> Result<Command> {
    let target = pane.id().as_str();
    let header = if opts.omit_title {
        marker_command(marker, "body")?
    } else {
        Command::with_args(
            "display-message",
            &[
                "-p",
                "-t",
                target,
                &format!("{marker}pane:{}", record_format(&["pane_title"])),
            ],
        )?
    };
    let body = CommandSequence::new(vec![
        header,
        capture_command(target, opts)?,
        marker_command(marker, "end")?,
    ])
    .to_command_text()?;
    let missing = marker_command(marker, "missing")?.to_control_line()?;

    return Command::with_args(
        "if-shell",
        &[
            "-t",
            target,
            "-F",
            &format!("#{{==:#{{pane_id}},{target}}}"),
            &body,
            &missing,
        ],
    );
}

fn argv_size(server: &Server, command: &Command) -> Result<usize> {
    return server
        .base_args(StartPolicy::ExistingOnly)
        .iter()
        .chain(command.wire_args().iter())
        .try_fold(0usize, |size, arg| {
            return size
                .checked_add(arg.as_os_str().as_bytes().len())
                .and_then(|size| return size.checked_add(1))
                .ok_or(Error::InputLimit);
        });
}

fn chunks(
    server: &Server,
    panes: &[Pane],
    opts: &CaptureOptions,
    guards: &GuardSet,
    marker: &str,
) -> Result<Vec<Chunk>> {
    let mut chunks = Vec::new();
    let mut commands = Vec::new();
    let mut accepted = None;
    let mut start = 0;

    for (index, pane) in panes.iter().enumerate() {
        commands.push(pane_command(pane, opts, marker)?);
        let mut candidate = guard::wrap(&CommandSequence::new(commands.clone()), guards)?;
        if argv_size(server, &candidate)? > COMMAND_BYTES {
            let last = commands.pop().ok_or(Error::InputLimit)?;
            let command = accepted.take().ok_or(Error::InputLimit)?;
            chunks.push(Chunk {
                command,
                panes: start..index,
            });
            commands.clear();
            commands.push(last);
            start = index;
            candidate = guard::wrap(&CommandSequence::new(commands.clone()), guards)?;

            if argv_size(server, &candidate)? > COMMAND_BYTES {
                return Err(Error::InputLimit);
            }
        }
        accepted = Some(candidate);
    }
    if let Some(command) = accepted {
        chunks.push(Chunk {
            command,
            panes: start..panes.len(),
        });
    }
    return Ok(chunks);
}

fn run_chunk(
    server: &Server,
    chunk: &Chunk,
    panes: &[Pane],
    marker: &str,
    opts: &CaptureOptions,
    max_bytes: usize,
    budget: &OperationBudget,
) -> Result<Vec<PaneCapture>> {
    let chunk_panes = panes.get(chunk.panes.clone()).ok_or_else(protocol)?;
    let mut reply = server.run_with_budget(
        &chunk.command,
        RunOptions {
            start: StartPolicy::ExistingOnly,
            input: None,
        },
        budget,
    )?;
    guard::unwrap(&mut reply, GuardScope::Server)?;
    return decode(&reply, chunk_panes, marker, opts.omit_title, max_bytes);
}

fn protocol() -> Error {
    return Error::Protocol("invalid multi-pane capture framing".to_string());
}

fn decode_title(data: &mut &[u8], max_bytes: usize) -> Result<String> {
    let mut fields = read_record_bytes_fields(data, max_bytes)?.into_iter();
    let title = fields.next().ok_or_else(protocol)?;

    if fields.next().is_some() {
        return Err(protocol());
    }
    return String::from_utf8(title).map_err(Error::RecordEncoding);
}

fn decode(
    reply: &CommandResult,
    panes: &[Pane],
    marker: &str,
    omit_title: bool,
    max_bytes: usize,
) -> Result<Vec<PaneCapture>> {
    let mut data = reply.stdout.as_slice();
    let marker = marker.as_bytes();
    let mut out = Vec::with_capacity(panes.len());
    let mut rejected = Vec::new();

    for pane in panes {
        data = data.strip_prefix(marker).ok_or_else(protocol)?;

        let mut entry = PaneCapture {
            pane: pane.clone(),
            result: CaptureResult {
                output: Vec::new(),
                title: String::new(),
            },
            error: None,
        };
        if let Some(rest) = data.strip_prefix(b"missing\n") {
            entry.error = Some(Error::NotFound(pane.id().as_str().to_string()));
            data = rest;
            out.push(entry);
            continue;
        }
        if omit_title {
            data = data.strip_prefix(b"body\n").ok_or_else(protocol)?;
        } else {
            data = data.strip_prefix(b"pane:").ok_or_else(protocol)?;
            entry.result.title = decode_title(&mut data, reply.stdout.len())?;
        }

        let boundary = data
            .windows(marker.len())
            .position(|bytes| return bytes == marker);
        let (output, ended) = match boundary {
            Some(index) => {
                let (output, marker_and_after) =
                    data.split_at_checked(index).ok_or_else(protocol)?;
                let after = marker_and_after.strip_prefix(marker).ok_or_else(protocol)?;

                if let Some(rest) = after.strip_prefix(b"end\n") {
                    data = rest;
                    (output, true)
                } else if index == 0 {
                    (&[][..], false)
                } else {
                    return Err(protocol());
                }
            }
            None if data.is_empty() => (&[][..], false),
            None => return Err(protocol()),
        };
        entry.result.output.extend_from_slice(
            output
                .get(..output.len().min(max_bytes))
                .ok_or_else(protocol)?,
        );

        if output.len() > max_bytes {
            entry.error = Some(Error::Capture {
                result: Box::new(entry.result.clone()),
                source: Box::new(Error::OutputLimit),
            });
        }

        if !ended {
            rejected.push(out.len());
        }
        out.push(entry);
    }

    if !data.is_empty() {
        return Err(protocol());
    }
    let failed = reply.exit_code != Some(0);

    if failed != !rejected.is_empty() {
        reply.check_success("capture-pane")?;
        return Err(protocol());
    }
    let lines: Vec<&[u8]> = reply
        .stderr
        .split_inclusive(|byte| return *byte == b'\n')
        .collect();
    let rejected_count = rejected.len();

    for (position, index) in rejected.into_iter().enumerate() {
        let diagnostic = if lines.len() == rejected_count {
            lines.get(position).copied().ok_or_else(protocol)?
        } else {
            &reply.stderr
        };
        let result = CommandResult {
            stdout: Vec::new(),
            stderr: diagnostic.to_vec(),
            exit_code: reply.exit_code,
        };
        out.get_mut(index).ok_or_else(protocol)?.error = result.check_success("capture-pane").err();
    }

    return Ok(out);
}

#[cfg(test)]
mod tests {
    use super::decode_title;

    #[test]
    fn title_record_preserves_actual_newline_and_following_body() {
        let mut wire = &b"TRST1:1:=first \xce\xa9\nTRST-CAPTURE-1:body|\ncontent\n"[..];
        let title = decode_title(&mut wire, 128).unwrap();
        assert_eq!(title, "first \u{3a9}\nTRST-CAPTURE-1:body");
        assert_eq!(wire, b"content\n");
    }
}
