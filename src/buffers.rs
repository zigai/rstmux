//! Paste buffer management, reading, writing, and stack operations.

use std::path::Path;

use crate::command::{Command, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::server::Server;
use crate::wire::{
    literal_format, parse_field, parse_optional_field, parse_records, path_to_str, record_format,
    valid_string,
};

/// Identifies a tmux paste buffer by explicit name or the automatic most recent stack top.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct BufferRef {
    name: Option<String>,
}

// Control clients report buffer names in line-based notifications.
fn valid_buffer_name(name: &str) -> bool {
    return !name.is_empty() && valid_string(name) && !name.contains(['\r', '\n']);
}

impl BufferRef {
    /// Identifies the top automatic buffer on the stack (default). Named buffers are not on this stack.
    #[must_use]
    pub const fn recent() -> Self {
        return Self { name: None };
    }

    /// Identifies an explicitly named buffer.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidName`] for an empty name or one containing NUL, CR, or LF.
    pub fn name(name: impl Into<String>) -> Result<Self> {
        let s = name.into();
        if !valid_buffer_name(&s) {
            return Err(Error::InvalidName {
                kind: "buffer",
                value: s,
            });
        }
        return Ok(Self { name: Some(s) });
    }

    /// Returns the explicit buffer name, or `None` if targeting the recent stack top.
    #[must_use]
    pub fn as_name(&self) -> Option<&str> {
        return self.name.as_deref();
    }

    /// Returns true if this references the recent stack top.
    #[must_use]
    pub const fn is_recent(&self) -> bool {
        return self.name.is_none();
    }
}

/// Metadata snapshot of a paste buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferInfo {
    /// Buffer name (e.g. "buffer0").
    pub name: String,
    /// Length of the buffer content in bytes (`#{buffer_size}`).
    pub size: usize,
    /// Timestamp when the buffer was populated in epoch seconds (`#{buffer_created}`).
    pub created: Option<i64>,
}

/// Options for setting or modifying a paste buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SetBufferOptions {
    /// Append data to an existing buffer rather than overwriting it (`-a` flag).
    pub append: bool,
}

/// Options for pasting a buffer's content into a target pane via [`crate::handles::Pane::paste_buffer`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PasteOptions {
    /// Explicit buffer name to paste from (`-b` flag). If `None`, most recent is used.
    pub buffer: Option<String>,
    /// Delete the buffer immediately after pasting (`-d` flag).
    pub delete: bool,
    /// Wrap pasted text in bracketed paste escape sequences (`-p` flag).
    pub bracketed_paste: bool,
    /// Prevent replacing LF with CR when pasting (`-r` flag).
    pub replace_escapes: bool,
    /// Line separator string (`-s` flag).
    pub separator: Option<String>,
}

impl Server {
    /// Lists all paste buffers currently retained by the tmux server.
    ///
    /// # Errors
    ///
    /// Returns an error if the list command fails or buffer records have invalid
    /// sizes, timestamps, or encoding.
    pub fn buffers(&self) -> Result<Vec<BufferInfo>> {
        let fields = ["buffer_name", "buffer_size", "buffer_created"];
        let fmt = record_format(&fields);
        let cmd = Command::with_args("list-buffers", &["-F", &fmt])?;

        let res = self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        let rows = parse_records(&res.stdout, fields.len())?;
        let mut out = Vec::with_capacity(rows.len());

        for row in rows {
            let name = match row.first() {
                Some(n) => n.clone(),
                None => continue,
            };

            let size = parse_field::<usize>(row.get(1).map(String::as_str), "buffer_size")?;

            let created =
                parse_optional_field::<i64>(row.get(2).map(String::as_str), "buffer_created")?;

            out.push(BufferInfo {
                name,
                size,
                created,
            });
        }

        return Ok(out);
    }

    /// Reads raw bytes from the specified buffer (or the most recent buffer).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotFound`] if tmux reports no buffer, or an error if
    /// the `show-buffer` command cannot be executed successfully.
    pub fn read_buffer(&self, buf: Option<&BufferRef>) -> Result<Vec<u8>> {
        let mut args = Vec::new();

        if let Some(b) = buf
            && let Some(name) = b.as_name()
        {
            args.push("-b");
            args.push(name);
        }

        let cmd = Command::with_args("show-buffer", &args)?;
        let res = self.run_typed(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            let stderr = String::from_utf8_lossy(&res.stderr);
            if stderr.contains("no buffer") {
                return Err(Error::NotFound("buffer not found".to_string()));
            }
        }
        res.check_success(cmd.name())?;

        return Ok(res.stdout);
    }

    /// Writes raw bytes to a paste buffer.
    ///
    /// # Errors
    ///
    /// Returns an error for empty data, an empty or NUL-containing name, or
    /// failure to send the bytes to tmux via `load-buffer`.
    pub fn write_buffer(&self, data: &[u8], name: Option<&str>) -> Result<()> {
        if data.is_empty() {
            return Err(Error::InvalidArgument(
                "cannot write empty buffer".to_string(),
            ));
        }

        let mut args = vec!["-"];
        if let Some(n) = name {
            if !valid_buffer_name(n) {
                return Err(Error::InvalidName {
                    kind: "buffer",
                    value: n.to_string(),
                });
            }
            args.insert(0, n);
            args.insert(0, "-b");
        }

        let cmd = Command::with_args("load-buffer", &args)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: Some(data.to_vec()),
            },
        )?;

        return Ok(());
    }

    /// Deletes a paste buffer from the server stack.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotFound`] if tmux reports no buffer, or an error if
    /// `delete-buffer` cannot be executed successfully.
    pub fn delete_buffer(&self, buf: Option<&BufferRef>) -> Result<()> {
        let mut args = Vec::new();

        if let Some(b) = buf
            && let Some(name) = b.as_name()
        {
            args.push("-b");
            args.push(name);
        }

        let cmd = Command::with_args("delete-buffer", &args)?;
        let res = self.run_typed(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            let stderr = String::from_utf8_lossy(&res.stderr);
            if stderr.contains("no buffer") {
                return Err(Error::NotFound("buffer not found".to_string()));
            }
        }
        res.check_success(cmd.name())?;

        return Ok(());
    }

    /// Loads paste buffer content from a file on the filesystem.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-UTF-8 or NUL-containing path, an empty or
    /// NUL-containing name, or a failed `load-buffer` command (including file read failure).
    pub fn load_buffer_file(&self, path: &Path, name: Option<&str>) -> Result<()> {
        let path_str = path_to_str(path, "path")?;

        let mut args = Vec::new();

        if let Some(n) = name {
            if !valid_buffer_name(n) {
                return Err(Error::InvalidName {
                    kind: "buffer",
                    value: n.to_string(),
                });
            }
            args.push("-b");
            args.push(n);
        }

        // tmux expands formats in buffer file paths; `--` keeps a leading dash literal.
        let literal_path = literal_format(path_str);

        args.push("--");
        args.push(&literal_path);
        let cmd = Command::with_args("load-buffer", &args)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        return Ok(());
    }

    /// Saves paste buffer content to a file on the filesystem.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-UTF-8 or NUL-containing path, an empty or
    /// NUL-containing name, or a failed `save-buffer` command (including file write failure).
    pub fn save_buffer_file(&self, path: &Path, name: Option<&str>, append: bool) -> Result<()> {
        let path_str = path_to_str(path, "path")?;

        let mut args = Vec::new();

        if append {
            args.push("-a");
        }
        if let Some(n) = name {
            if !valid_buffer_name(n) {
                return Err(Error::InvalidName {
                    kind: "buffer",
                    value: n.to_string(),
                });
            }
            args.push("-b");
            args.push(n);
        }

        // tmux expands formats in buffer file paths; `--` keeps a leading dash literal.
        let literal_path = literal_format(path_str);

        args.push("--");
        args.push(&literal_path);
        let cmd = Command::with_args("save-buffer", &args)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        return Ok(());
    }
}
