//! Wire-level protocol encoding, decoding, and argument handling.

pub(crate) mod argv;
pub(crate) mod records;
pub(crate) mod words;

pub(crate) use argv::{
    escape_argv, literal_format, path_contains_nul, path_to_str, quote_command_text,
    valid_command_name, valid_string, valid_window_name,
};
pub(crate) use records::{
    decode_octal, expressions_format, parse_field, parse_optional_field, parse_path_field,
    parse_records, record_format,
};
pub(crate) use words::{parse_words, split_sequence};
