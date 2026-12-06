//! Server and client reports and prompt history.

use std::str;

use crate::command::{Command, CommandResult, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::executor::OperationBudget;
use crate::guard::{self, GuardScope, GuardSet};
use crate::handles::Client;
use crate::server::{ReplyMode, Server};
use crate::wire::valid_string;

/// Selects additional information for a `show-messages` report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MessagesOptions {
    /// Include background jobs.
    pub jobs: bool,
    /// Include terminal capabilities.
    pub terminal: bool,
}

impl Server {
    /// Returns server messages in their native order.
    ///
    /// # Errors
    /// Returns an error if querying fails or the report is not UTF-8.
    pub fn messages(&self, opts: MessagesOptions) -> Result<Vec<String>> {
        let cmd = Command::with_args("show-messages", &messages_args(opts))?;
        let result = self.run_report(&cmd, None)?;
        return decode_messages(&result.stdout);
    }

    /// Returns history entries for one prompt type, or all types when absent or empty.
    ///
    /// # Errors
    /// Returns an error for NUL, an unknown prompt type, a failed query, or invalid UTF-8.
    pub fn prompt_history(&self, prompt_type: Option<&str>) -> Result<Vec<String>> {
        let args = history_args(prompt_type)?;
        let result = self.run_report(&Command::with_args("show-prompt-history", &args)?, None)?;
        return decode_history(&result.stdout);
    }

    /// Clears prompt history for one type, or all types when absent or empty.
    ///
    /// # Errors
    /// Returns an error for NUL, an unknown prompt type, or a rejected mutation.
    pub fn clear_prompt_history(&self, prompt_type: Option<&str>) -> Result<()> {
        let args = history_args(prompt_type)?;
        self.run_checked(
            &Command::with_args("clear-prompt-history", &args)?,
            existing(),
        )?;
        return Ok(());
    }

    pub(crate) fn run_report(
        &self,
        cmd: &Command,
        checks: Option<&GuardSet>,
    ) -> Result<CommandResult> {
        let budget = OperationBudget::new(self.limits())?;
        let sequence = CommandSequence::new(vec![cmd.clone()]);
        let (wrapped, scope) = if let Some(checks) = checks {
            (guard::wrap(&sequence, checks)?, checks.scope())
        } else if let Some(identity) = self.bound_identity() {
            (
                guard::wrap(&sequence, &GuardSet::new(identity))?,
                GuardScope::Server,
            )
        } else {
            (guard::wrap_version(&sequence)?, GuardScope::Server)
        };
        let mut result = self
            .run_dispatched(
                &CommandSequence::new(vec![wrapped]),
                existing(),
                &budget,
                ReplyMode::Raw,
            )
            .map_err(|error| return error.relabel_command(cmd.name()))?;
        guard::unwrap(&mut result, scope)?;
        result.check_success(cmd.name())?;

        return Ok(result);
    }
}

impl Client {
    /// Returns messages or terminal capabilities for this exact client incarnation.
    ///
    /// # Errors
    /// Returns an error if the client changes, the query fails, or the report is not UTF-8.
    pub fn messages(&self, opts: MessagesOptions) -> Result<Vec<String>> {
        let mut args = vec!["-t".to_string(), self.name().as_str().to_string()];
        args.extend(messages_args(opts));

        let checks = self.batch_guards(self.server())?;
        let result = self
            .server()
            .run_report(&Command::with_args("show-messages", &args)?, Some(&checks))?;
        return decode_messages(&result.stdout);
    }
}

fn existing() -> RunOptions {
    return RunOptions {
        start: StartPolicy::ExistingOnly,
        input: None,
    };
}

fn messages_args(opts: MessagesOptions) -> Vec<String> {
    let mut args = Vec::new();

    if opts.jobs {
        args.push("-J".to_string());
    }
    if opts.terminal {
        args.push("-T".to_string());
    }
    return args;
}

fn history_args(prompt_type: Option<&str>) -> Result<Vec<String>> {
    match prompt_type {
        Some(value) if !valid_string(value) => {
            return Err(Error::InvalidArgument("invalid prompt type".to_string()));
        }
        Some(value) if !value.is_empty() => return Ok(vec!["-T".to_string(), value.to_string()]),
        _ => return Ok(Vec::new()),
    }
}

pub(crate) fn decode_messages(stdout: &[u8]) -> Result<Vec<String>> {
    let text = str::from_utf8(stdout)
        .map_err(|error| return Error::Protocol(format!("invalid report UTF-8: {error}")))?;
    return Ok(text
        .split('\n')
        .filter(|line| return !line.is_empty())
        .map(str::to_string)
        .collect());
}

fn decode_history(stdout: &[u8]) -> Result<Vec<String>> {
    let text = str::from_utf8(stdout)
        .map_err(|error| return Error::Protocol(format!("invalid history UTF-8: {error}")))?;
    return Ok(text
        .split('\n')
        .filter_map(|line| {
            let (ordinal, value) = line.split_once(": ")?;
            if ordinal.is_empty() || !ordinal.bytes().all(|byte| return byte.is_ascii_digit()) {
                return None;
            }
            return Some(value.to_string());
        })
        .collect());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_keep_content_and_skip_only_empty_lines() {
        assert_eq!(
            decode_messages("\n first \n\t\nλ\r\n\n".as_bytes()).unwrap(),
            vec![" first ", "\t", "λ\r"]
        );
        assert!(decode_messages(&[0xff]).is_err());
    }

    #[test]
    fn history_keeps_empty_entries_and_ignores_non_ascii_ordinals() {
        assert_eq!(
            decode_history(
                "command:\n0: first  \n1: \n٢: ignored\n2:no separator\n33: λ\n".as_bytes()
            )
            .unwrap(),
            vec!["first  ", "", "λ"]
        );
        assert!(decode_history(&[0xff]).is_err());
    }
}
