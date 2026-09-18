//! Paste buffer management, reading, writing, and stack operations.

use std::path::Path;

use crate::command::{Command, RunOptions, StartPolicy};
use crate::error::{Error, Result};
use crate::server::Server;
use crate::wire::{parse_records, record_format, valid_string};

/// Identifies a tmux paste buffer by explicit name or the automatic most recent stack top.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct BufferRef {
    name: Option<String>,
}

impl BufferRef {
    /// Identifies the most recent buffer on the stack (default).
    #[must_use]
    pub const fn recent() -> Self {
        return Self { name: None };
    }

    /// Identifies an explicitly named buffer.
    pub fn name(name: impl Into<String>) -> Result<Self> {
        let s = name.into();
        if !valid_string(&s) || s.is_empty() {
            return Err(Error::InvalidArgument("invalid buffer name".to_string()));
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
    pub fn buffers(&self) -> Result<Vec<BufferInfo>> {
        let fields = ["buffer_name", "buffer_size", "buffer_created"];
        let fmt = record_format(&fields);
        let cmd = Command::new("list-buffers", &["-F", &fmt])?;

        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Ok(Vec::new());
        }

        let rows = parse_records(&res.stdout, fields.len())?;
        let mut out = Vec::with_capacity(rows.len());

        for row in rows {
            let name = match row.first() {
                Some(n) => n.clone(),
                None => continue,
            };

            let size = row
                .get(1)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);

            let created = row.get(2).and_then(|c| return c.parse::<i64>().ok());

            out.push(BufferInfo {
                name,
                size,
                created,
            });
        }

        return Ok(out);
    }

    /// Reads raw bytes from the specified buffer (or the most recent buffer).
    pub fn read_buffer(&self, buf: Option<&BufferRef>) -> Result<Vec<u8>> {
        let mut args = Vec::new();
        if let Some(b) = buf {
            if let Some(name) = b.as_name() {
                args.push("-b");
                args.push(name);
            }
        }

        let cmd = Command::new("show-buffer", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            let stderr = res.stderr_string().unwrap_or_default();
            if stderr.contains("no buffer") {
                return Err(Error::NotFound("buffer not found".to_string()));
            }
            return Err(Error::CommandFailed {
                command: "show-buffer".to_string(),
                exit_code: res.exit_code,
                stderr,
            });
        }

        return Ok(res.stdout);
    }

    /// Writes raw bytes to a paste buffer.
    pub fn write_buffer(&self, data: &[u8], name: Option<&str>) -> Result<()> {
        if data.is_empty() {
            return Err(Error::InvalidArgument(
                "cannot write empty buffer".to_string(),
            ));
        }

        let mut args = vec!["-"];
        if let Some(n) = name {
            if !valid_string(n) || n.is_empty() {
                return Err(Error::InvalidArgument("invalid buffer name".to_string()));
            }
            args.insert(0, n);
            args.insert(0, "-b");
        }

        let cmd = Command::new("load-buffer", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: Some(data.to_vec()),
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::CommandFailed {
                command: "load-buffer".to_string(),
                exit_code: res.exit_code,
                stderr: res.stderr_string().unwrap_or_default(),
            });
        }

        return Ok(());
    }

    /// Deletes a paste buffer from the server stack.
    pub fn delete_buffer(&self, buf: Option<&BufferRef>) -> Result<()> {
        let mut args = Vec::new();
        if let Some(b) = buf {
            if let Some(name) = b.as_name() {
                args.push("-b");
                args.push(name);
            }
        }

        let cmd = Command::new("delete-buffer", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            let stderr = res.stderr_string().unwrap_or_default();
            if stderr.contains("no buffer") {
                return Err(Error::NotFound("buffer not found".to_string()));
            }
            return Err(Error::CommandFailed {
                command: "delete-buffer".to_string(),
                exit_code: res.exit_code,
                stderr,
            });
        }

        return Ok(());
    }

    /// Loads paste buffer content from a file on the filesystem.
    pub fn load_buffer_file(&self, path: &Path, name: Option<&str>) -> Result<()> {
        let path_str = path.to_string_lossy();
        if !valid_string(&path_str) {
            return Err(Error::InvalidArgument("path contains NUL".to_string()));
        }

        let mut args = Vec::new();
        if let Some(n) = name {
            if !valid_string(n) || n.is_empty() {
                return Err(Error::InvalidArgument("invalid buffer name".to_string()));
            }
            args.push("-b");
            args.push(n);
        }
        args.push(&path_str);

        let cmd = Command::new("load-buffer", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::CommandFailed {
                command: "load-buffer".to_string(),
                exit_code: res.exit_code,
                stderr: res.stderr_string().unwrap_or_default(),
            });
        }

        return Ok(());
    }

    /// Saves paste buffer content to a file on the filesystem.
    pub fn save_buffer_file(&self, path: &Path, name: Option<&str>, append: bool) -> Result<()> {
        let path_str = path.to_string_lossy();
        if !valid_string(&path_str) {
            return Err(Error::InvalidArgument("path contains NUL".to_string()));
        }

        let mut args = Vec::new();
        if append {
            args.push("-a");
        }
        if let Some(n) = name {
            if !valid_string(n) || n.is_empty() {
                return Err(Error::InvalidArgument("invalid buffer name".to_string()));
            }
            args.push("-b");
            args.push(n);
        }
        args.push(&path_str);

        let cmd = Command::new("save-buffer", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::CommandFailed {
                command: "save-buffer".to_string(),
                exit_code: res.exit_code,
                stderr: res.stderr_string().unwrap_or_default(),
            });
        }

        return Ok(());
    }
}
