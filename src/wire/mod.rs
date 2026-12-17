//! Wire-level protocol encoding, decoding, and argument handling.

pub(crate) mod argv;
pub(crate) mod records;
pub(crate) mod words;

pub(crate) use argv::{
    escape_argv, fits_client_command, literal_format, literal_format_os, literal_time_format,
    path_contains_nul, valid_command_name, valid_session_name, valid_string, valid_window_name,
};
pub(crate) use records::{
    decode_octal, expressions_format, parse_field, parse_optional_field, parse_records,
    record_format,
};
pub(crate) use words::{
    next_word, parse_byte_words, parse_words, split_binding_sequence, split_sequence,
};
