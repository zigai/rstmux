//! Metamorphic partition corpus integration tests.
//!
//! Tests round-trip property invariants against the comprehensive value partition corpus
//! from gotmux: semicolons, quoting styles, whitespace, formats, backslashes, and UTF-8.

use rstmux::buffers::BufferRef;
use rstmux::testing::TmuxTestServer;
use std::ffi::OsStr;

const METAMORPHIC_CORPUS: &[&str] = &[
    // Semicolons
    ";",
    r"\;",
    "trailing;",
    ";leading",
    "mid;dle",
    ";;",
    "x; y; z",
    r"\\;",
    // Quotes
    "'single'",
    r#""double""#,
    r#"'"mixed"'"#,
    "unmatched ' quote",
    r#"unmatched " quote"#,
    // Whitespace
    "",
    "  leading space",
    "trailing space  ",
    "\twith\ttabs\t",
    // Expansions & formats
    "$HOME",
    "$(touch /tmp/bad)",
    "`date`",
    "#{pane_id}",
    "#{==:1,1}",
    // Backslashes & escapes
    r"\",
    r"\\",
    r"\t",
    // Non-ASCII & UTF-8
    "日本語",
    "emoji 🚀",
    "àáâãäå",
];

#[test]
fn test_metamorphic_user_options_roundtrip() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    for (idx, &val) in METAMORPHIC_CORPUS.iter().enumerate() {
        let opt_name = format!("@meta_opt_{idx}");
        opts.set_user(&opt_name, val).unwrap();

        let retrieved = opts.user(&opt_name).unwrap();
        assert_eq!(
            retrieved.effective.as_deref(),
            Some(OsStr::new(val)),
            "user option roundtrip mismatch for partition value {val:?}"
        );
    }
}

#[test]
fn test_metamorphic_environment_roundtrip() {
    let server = TmuxTestServer::new().unwrap();
    let env_scope = server.global_environment();

    for (idx, &val) in METAMORPHIC_CORPUS.iter().enumerate() {
        let var_name = format!("META_VAR_{idx}");
        env_scope.set(&var_name, val).unwrap();

        let retrieved = env_scope.get(&var_name).unwrap();
        assert_eq!(
            retrieved.value.as_deref(),
            Some(val),
            "environment roundtrip mismatch for partition value {val:?}"
        );
    }
}

#[test]
fn test_metamorphic_buffers_roundtrip() {
    let server = TmuxTestServer::new().unwrap();

    for (idx, &val) in METAMORPHIC_CORPUS.iter().enumerate() {
        if val.is_empty() {
            continue;
        }
        let buf_name = format!("meta_buf_{idx}");
        let buf_ref = BufferRef::name(&buf_name).unwrap();

        server
            .write_buffer(val.as_bytes(), Some(&buf_name))
            .unwrap();

        let read_back = server.read_buffer(Some(&buf_ref)).unwrap();
        assert_eq!(
            read_back,
            val.as_bytes(),
            "buffer roundtrip mismatch for partition value {val:?}"
        );

        server.delete_buffer(Some(&buf_ref)).unwrap();
    }
}
