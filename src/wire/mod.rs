//! Wire-level protocol encoding, decoding, and argument handling.

pub mod argv;
pub mod records;
pub mod words;

pub use argv::{escape_argv, literal_format, quote_command_text, valid_command_name, valid_string};
pub use records::{
    COMPAT_RECORD_PREFIX, RECORD_PREFIX, decode_octal, encode_record, expression_format,
    expressions_format, parse_records, read_record_fields, record_format,
};
pub use words::{parse_words, split_sequence};
